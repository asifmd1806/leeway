// Render the real review routes using synthetic comparison and file responses. Keep actual browser IntersectionObserver
// behavior, but record its root and margin for regression assertions.
import "../../src/styles/index.css";
import type { Compared, FileChange, Refs } from "../../src/store/compare";
const query = new URLSearchParams(location.search);
const route = query.get("route") || "review";
const assessmentCalls: unknown[] = [];
const assessmentWork = {
  assessments: [
    {
      id: "A-01",
      file: "assessments/A-01.md",
      target: "https://demo.example",
      assessed: "Access policy review",
      status: "done",
      by: "Fixture",
      updated: "2027-01-02",
      fields: {},
      text: "## Summary\nReviewed synthetic access-policy records against the agreed checklist. The review identified one documentation gap.\n\n## Follow-up\n- Confirm the review owner.\n- Record the next scheduled review date.",
    },
    {
      id: "A-02",
      file: "assessments/A-02.md",
      target: "https://demo.example",
      assessed: "Dependency inventory",
      status: "in progress",
      by: "Fixture",
      updated: "2027-01-02",
      fields: {},
      text: "## Notes\nSynthetic dependency inventory is being documented.",
    },
    {
      id: "A-03",
      file: "assessments/A-03.md",
      target: "https://demo.example",
      assessed: "Configuration checklist",
      status: "planned",
      by: "Fixture",
      updated: "",
      fields: {},
      text: "",
    },
  ],
  findings: [
    {
      id: "F-01",
      file: "assessments/findings/F-01.md",
      title: "Review owner is not recorded",
      severity: "medium",
      target: "https://demo.example",
      verified: "confirmed",
      found_in: "A-01",
      confirmed_in: "",
      cvss: "",
      cve: "",
      evidence: [],
      by: "Fixture",
      updated: "2027-01-02",
      fields: {},
      text: "",
    },
  ],
  targets: [{ value: "https://demo.example", kind: "web", in_scope: true }],
};

const first = "00-first.txt";
const binary = "01-binary.bin";
const failure = "02-error.txt";
const files: FileChange[] = [
  { path: first, status: "modified", additions: 0, deletions: 3, binary: false },
  { path: binary, status: "modified", additions: null, deletions: null, binary: true },
  { path: failure, status: "modified", additions: 2, deletions: 0, binary: false },
  ...Array.from({ length: query.has("fallback") ? 1 : 38 }, (_, i) => ({
    path: `${String(i + 3).padStart(2, "0")}-fixture.txt`,
    status: "modified",
    additions: 1,
    deletions: 1,
    binary: false,
  })),
];
const compared: Compared = {
  root: "/demo",
  base: { ref: "main", commit: "base" },
  target: { ref: "feature", commit: "head" },
  merge_base: null,
  files,
  additions: 12,
  deletions: 12,
  truncated: false,
};
const refs: Refs = {
  folder: "/demo",
  root: "/demo",
  host: "this computer",
  current: "feature",
  head: "head",
  branches: [
    { name: "main", remote: false, commit: "base", date: 0, subject: "Base" },
    { name: "feature", remote: false, commit: "head", date: 0, subject: "Feature" },
  ],
  default_base: "main",
  changed: files.length,
};
const requests: { path: string; context: number; target: string }[] = [];
const observers: { path: string | null; scrollRoot: boolean; margin: string }[] = [];
if (query.has("fallback")) {
  Object.defineProperty(window, "IntersectionObserver", { value: undefined });
} else {
  const NativeObserver = window.IntersectionObserver;
  class RecordingObserver extends NativeObserver {
    override observe(target: Element) {
      if (target.hasAttribute("data-file"))
        observers.push({
          path: target.getAttribute("data-file"),
          scrollRoot:
            this.root instanceof Element &&
            this.root.contains(target) &&
            ["auto", "scroll"].includes(getComputedStyle(this.root).overflowY),
          margin: this.rootMargin,
        });
      super.observe(target);
    }
  }
  window.IntersectionObserver = RecordingObserver;
}
Object.assign(window, {
  fixtureReviewCalls: () => requests,
  fixtureAssessmentCalls: () => assessmentCalls,
  fixtureReviewObservers: () => observers,
  __TAURI__: {
    core: {
      invoke: async (
        command: string,
        payload: { cmd?: string; args?: { action?: string; args?: { path: string; context: number; target: string } } },
      ) => {
        const cmd = command === "call" ? payload.cmd : command;
        if (cmd === "security" && route === "assessments" && payload.args?.action === "assessments") {
          assessmentCalls.push(payload.args.args);
          return assessmentWork;
        }
        if (cmd === "review") {
          const request = payload.args;
          if (request?.action === "file" && request.args) {
            const { path, context, target } = request.args;
            requests.push({ path, context, target });
            if (path === failure) throw new Error("Synthetic diff read failed");
            return {
              path,
              binary: path === binary,
              truncated: false,
              hunks:
                path === binary
                  ? []
                  : [
                      {
                        old_start: 1,
                        old_lines: 13,
                        new_start: 1,
                        new_lines: 13,
                        section: "",
                        lines: [
                          { kind: "del", old: 1, text: "old fixture line" },
                          { kind: "add", new: 1, text: "new fixture line" },
                          ...Array.from({ length: 12 }, (_, i) => ({
                            kind: "context",
                            old: i + 2,
                            new: i + 2,
                            text: "context fixture line",
                          })),
                        ],
                      },
                    ],
            };
          }
        }
        return [];
      },
    },
    event: { listen: async () => () => {}, emitTo: async () => {} },
  },
});
const { createRoot } = await import("react-dom/client");
const { StrictMode } = await import("react");
const { ReviewPage } = await import("../../src/components/review/ReviewPage");
const { ChangesView } = await import("../../src/components/review/ChangesView");
const { FileDiffTab } = await import("../../src/components/review/FileDiffTab");
const { TipProvider } = await import("../../src/components/ui/tip");
const { useReview } = await import("../../src/store/compare");
const { applyUi, setUi, useUi } = await import("../../src/store/ui");
applyUi();
useReview.setState({
  ready: true,
  folders: [{ path: "/demo", root: "/demo", host: "this computer" }],
  folder: "/demo",
  refs,
  base: "main",
  target: "feature",
  mergeBase: false,
  compared,
  loading: false,
  files: {},
  collapsed: {},
});
const root = createRoot(document.getElementById("root")!);
if (route === "assessments") {
  // Exercise the actual workbench entry point and appearance-pane; only IPC is synthetic.
  const { WorkbenchPanel } = await import("../../src/components/side/Workbench");
  const { useApp } = await import("../../src/store/app");
  const { useWb } = await import("../../src/store/workbench");
  const look = useUi.getState().look;
  const appearance = query.get("appearance") === "classic" ? "classic" : "glass";
  const theme = query.get("scheme") === "light" ? "light" : "dark";
  setUi({
    look: {
      ...look,
      style: appearance,
      theme,
      reduce_transparency: false,
      high_contrast: false,
      glass_dark: { ...look.glass_dark, gradient: "jade", transparency: 55 },
      glass_light: { ...look.glass_light, gradient: "ocean", transparency: 55 },
    },
  });
  useApp.setState({
    worker: 1,
    sessionId: "fixture-security",
    projectId: null,
    spaceId: "space-fixture",
    right: "workbench",
    panelMaximized: true,
    page: null,
  });
  useWb.setState({
    session: [
      {
        name: "security",
        title: "Security",
        panels: [{ id: "assessments", title: "Assessments", view: "assessments" }],
      },
    ],
    order: ["p:security/assessments"],
    active: "p:security/assessments",
  });
  root.render(
    <StrictMode>
      <TipProvider>
        <main className="appearance-shell flex h-screen min-h-0 justify-center font-ui text-text">
          <div className="h-full w-full max-w-[780px]">
            <WorkbenchPanel />
          </div>
        </main>
      </TipProvider>
    </StrictMode>,
  );
} else {
  root.render(
    <StrictMode>
      <TipProvider>
        <div className="flex h-screen min-h-0 flex-col bg-bg font-ui text-text">
          <div className="flex gap-3">
            <button
              type="button"
              onClick={() => useReview.setState({ loading: true, files: {}, target: "new-feature" })}
            >
              Begin fixture comparison
            </button>
            <button
              type="button"
              onClick={() =>
                useReview.setState({
                  loading: false,
                  compared: { ...compared, target: { ref: "new-feature", commit: "next" } },
                })
              }
            >
              Finish fixture comparison
            </button>
          </div>
          {route === "review" ? (
            <ReviewPage />
          ) : route === "changes" ? (
            <ChangesView />
          ) : (
            <FileDiffTab path={query.get("path") || first} />
          )}
        </div>
      </TipProvider>
    </StrictMode>,
  );
}
