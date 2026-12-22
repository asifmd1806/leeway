// Updating the desktop app from Leeway's releases (see the app's update.rs). Kept here, not in the Settings dialog, so
// a download goes on, and shows where it is, when the dialog closes and opens again.

import { create } from "zustand";
import { invoke, listenTo, WEB } from "@/lib/transport";

export type UpdateStep =
  | { kind: "idle" }
  | { kind: "checking" }
  | { kind: "latest" }
  | { kind: "found"; version: string }
  | { kind: "downloading"; version: string; percent: number | null }
  | { kind: "installing"; version: string }
  | { kind: "failed"; error: string };

interface UpdateState {
  // Whether this build updates itself: release builds of the desktop app do, builds from source and the web app don't.
  offered: boolean;
  step: UpdateStep;
  check: () => Promise<void>;
  install: () => Promise<void>;
}

const message = (e: unknown) => (e instanceof Error ? e.message : String(e));

export const useUpdate = create<UpdateState>((set, get) => ({
  offered: false,
  step: { kind: "idle" },
  async check() {
    set({ step: { kind: "checking" } });
    try {
      const r = await invoke<{ version: string | null }>("update_check");
      set({ step: r.version ? { kind: "found", version: r.version } : { kind: "latest" } });
    } catch (e) {
      set({ step: { kind: "failed", error: message(e) } });
    }
  },
  async install() {
    const step = get().step;
    if (step.kind !== "found") return;
    set({ step: { kind: "downloading", version: step.version, percent: null } });
    try {
      // The app starts again once the new version is installed, so a call that returns has failed.
      await invoke("update_install");
    } catch (e) {
      set({ step: { kind: "failed", error: message(e) } });
    }
  },
}));

if (!WEB) {
  invoke<boolean>("update_offered")
    .then((offered) => useUpdate.setState({ offered }))
    .catch(() => undefined);
  void listenTo("leeway://update", (p) => {
    const step = useUpdate.getState().step;
    if (step.kind !== "downloading" && step.kind !== "installing") return;
    const ev = p as { done?: number; total?: number | null; installing?: boolean };
    if (ev.installing) {
      useUpdate.setState({ step: { kind: "installing", version: step.version } });
    } else if (step.kind === "downloading" && ev.done !== undefined) {
      const percent = ev.total ? Math.min(100, Math.floor((ev.done / ev.total) * 100)) : null;
      if (percent !== step.percent) useUpdate.setState({ step: { ...step, percent } });
    }
  });
}
