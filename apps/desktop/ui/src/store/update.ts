// Desktop updater state outlives Settings and the header popover. No automatic download or install.
import { create } from "zustand";
import { invoke, listenTo, WEB, windowLabel } from "@/lib/transport";
import { toast } from "@/store/toast";

export const UPDATE_INTERVAL = 60 * 60 * 1000;
export type UpdateInfo = { version: string; notes: string | null };
export type UpdateStep =
  | { kind: "idle" }
  | { kind: "checking" }
  | { kind: "latest" }
  | { kind: "found"; version: string }
  | { kind: "downloading"; version: string; percent: number | null }
  | { kind: "installing"; version: string }
  | { kind: "failed"; error: string; during: "check" | "install" };

type Progress = { done?: number; total?: number | null; installing?: boolean };
type CheckResult = { version: string | null; notes?: string | null };
interface UpdateState {
  offered: boolean;
  // A successful check is the only way to acquire or clear an offer. A failed refresh does not invent a new one.
  available: UpdateInfo | null;
  step: UpdateStep;
  check: () => Promise<void>;
  install: () => Promise<void>;
}
interface Dependencies {
  offered: () => Promise<boolean>;
  check: () => Promise<CheckResult>;
  install: (version: string) => Promise<void>;
  notify: (version: string) => void;
  wasNotified: (version: string) => boolean;
  markNotified: (version: string) => void;
  now: () => number;
  later: (fn: () => void, ms: number) => ReturnType<typeof setTimeout>;
  cancel: (timer: ReturnType<typeof setTimeout>) => void;
  wake: (fn: () => void) => () => void;
  progress: (fn: (event: Progress) => void) => Promise<() => void>;
}
const message = (e: unknown) => (e instanceof Error ? e.message : String(e));
export const isInstalling = (step: UpdateStep) => step.kind === "downloading" || step.kind === "installing";
export const canInstall = (step: UpdateStep) =>
  step.kind === "found" || (step.kind === "failed" && step.during === "install");

// Dependency injection makes the interval, disposal, retry and notification behavior testable without a real release
// endpoint or installer. One loop per main window; asynchronous check and install operations are single-flight.
export function createUpdater(deps: Dependencies) {
  let users = 0;
  let generation = 0;
  let timer: ReturnType<typeof setTimeout> | undefined;
  let lastAttempt: number | null = null;
  let checkTask: Promise<void> | null = null;
  let capability: Promise<boolean> | null = null;
  let removeWake: (() => void) | undefined;
  let removeProgress: (() => void) | undefined;
  const notified = new Set<string>();
  const clearTimer = () => {
    if (timer !== undefined) deps.cancel(timer);
    timer = undefined;
  };
  const active = () => users > 0;
  const wait = () => {
    if (lastAttempt === null) return 0;
    const elapsed = deps.now() - lastAttempt;
    return elapsed < 0 ? 0 : Math.max(0, UPDATE_INTERVAL - elapsed);
  };
  const schedule = () => {
    clearTimer();
    if (!active() || !store.getState().offered || checkTask || isInstalling(store.getState().step)) return;
    timer = deps.later(() => {
      timer = undefined;
      void check(false);
    }, wait());
  };
  const notifyOnce = (version: string) => {
    if (notified.has(version)) return;
    notified.add(version);
    try {
      if (deps.wasNotified(version)) return;
    } catch {
      /* Storage unavailable: still deduplicate in this process. */
    }
    try {
      deps.markNotified(version);
    } catch {
      /* Notification still works if storage is unavailable. */
    }
    deps.notify(version);
  };
  function check(manual: boolean): Promise<void> {
    const { offered, step } = store.getState();
    if (!active() || !offered || isInstalling(step)) return Promise.resolve();
    if (checkTask) return checkTask;
    if (step.kind === "checking" && lastAttempt !== null) return Promise.resolve();
    if (!manual && wait() > 0) {
      schedule();
      return Promise.resolve();
    }
    clearTimer();
    lastAttempt = deps.now();
    store.setState({ step: { kind: "checking" } });
    checkTask = (async () => {
      try {
        const r = await deps.check();
        if (!active()) {
          lastAttempt = null;
          return;
        }
        if (typeof r.version !== "string" && r.version !== null)
          throw new Error("The updater returned invalid version metadata.");
        if (typeof r.version === "string" && !r.version.trim())
          throw new Error("The updater returned an empty version.");
        const available =
          r.version === null
            ? null
            : { version: r.version, notes: typeof r.notes === "string" && r.notes.trim() ? r.notes : null };
        store.setState({
          available,
          step: available ? { kind: "found", version: available.version } : { kind: "latest" },
        });
        if (available) notifyOnce(available.version);
      } catch (e) {
        if (active()) store.setState({ step: { kind: "failed", error: message(e), during: "check" } });
        else lastAttempt = null;
      }
    })().finally(() => {
      checkTask = null;
      schedule();
    });
    return checkTask;
  }
  const store = create<UpdateState>((set, get) => ({
    offered: false,
    available: null,
    step: { kind: "idle" },
    check: () => check(true),
    async install() {
      const { available, step, offered } = get();
      if (!active() || !offered || !available || checkTask || !canInstall(step)) return;
      clearTimer();
      set({ step: { kind: "downloading", version: available.version, percent: null } });
      try {
        // The native call verifies that the cached offer has exactly this version and uses the signed artifact path.
        // On successful install the app restarts (or the Windows installer exits it), so returning is not success.
        await deps.install(available.version);
        set({
          step: {
            kind: "failed",
            during: "check",
            error: "The installer returned without restarting Leeway. Check for updates again.",
          },
        });
      } catch (e) {
        set({ step: { kind: "failed", during: "install", error: message(e) } });
      } finally {
        // Give the explicit install error time to remain actionable; do not automatically retry/download.
        lastAttempt = deps.now();
        schedule();
      }
    },
  }));
  const onProgress = (ev: Progress) => {
    const step = store.getState().step;
    if (!isInstalling(step)) return;
    if (step.kind !== "downloading") return;
    if (ev.installing) store.setState({ step: { kind: "installing", version: step.version } });
    else if (typeof ev.done === "number" && Number.isFinite(ev.done)) {
      const percent =
        typeof ev.total === "number" && ev.total > 0
          ? Math.max(0, Math.min(100, Math.floor((ev.done / ev.total) * 100)))
          : null;
      if (percent !== step.percent) store.setState({ step: { ...step, percent } });
    }
  };
  const start = () => {
    users += 1;
    if (users === 1) {
      const thisGeneration = ++generation;
      removeWake = deps.wake(() => {
        void check(false);
      });
      void deps
        .progress((ev) => {
          if (active() && thisGeneration === generation) onProgress(ev);
        })
        .then((off) => {
          if (active() && thisGeneration === generation) removeProgress = off;
          else off();
        })
        .catch(() => undefined);
      // StrictMode and window remounts share the local capability probe and the in-flight startup check.
      capability ??= deps.offered().catch(() => false);
      void capability.then((offered) => {
        if (!active() || thisGeneration !== generation) return;
        store.setState({ offered });
        if (offered) void check(false);
      });
    }
    let stopped = false;
    return () => {
      if (stopped) return;
      stopped = true;
      users -= 1;
      if (users !== 0) return;
      generation += 1;
      clearTimer();
      removeWake?.();
      removeWake = undefined;
      removeProgress?.();
      removeProgress = undefined;
      // An accepted native install can continue after navigation/unmount. Only stop background discovery/notifications.
    };
  };
  return { store, start };
}

const notificationKey = (version: string) => `leeway.update.notified.${version}`;
const updater = createUpdater({
  offered: () => invoke<boolean>("update_offered"),
  check: () => invoke<CheckResult>("update_check"),
  install: (version) => invoke<void>("update_install", { version }),
  notify: (v) => toast(`Leeway ${v} is available to install.`, 6000),
  wasNotified: (v) => localStorage.getItem(notificationKey(v)) === "1",
  markNotified: (v) => localStorage.setItem(notificationKey(v), "1"),
  now: () => Date.now(),
  later: (fn, ms) => setTimeout(fn, ms),
  cancel: (timer) => clearTimeout(timer),
  wake: (fn) => {
    const visible = () => {
      if (document.visibilityState === "visible") fn();
    };
    window.addEventListener("focus", fn);
    document.addEventListener("visibilitychange", visible);
    return () => {
      window.removeEventListener("focus", fn);
      document.removeEventListener("visibilitychange", visible);
    };
  },
  progress: (fn) => listenTo("leeway://update", (p) => fn(p as Progress)),
});
export const useUpdate = updater.store;
export function startUpdateMonitor() {
  if (WEB || windowLabel() !== "main") return () => undefined;
  return updater.start();
}
