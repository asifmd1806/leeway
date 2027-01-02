import "../../src/styles/index.css";
import type { SpaceRow, ProjectArtifact } from "../../src/lib/types";

const localSkill = { name: "Local skill", origin: "project", path: "cwd/.leeway/skills/local/SKILL.md" };
const otherSkill = { name: "Unselected skill", origin: "builtin", path: "other/SKILL.md" };
let selectedSkills = [localSkill];
const project = (id: string): SpaceRow => ({
  id,
  name: id === "A" ? "Project Northstar" : id === "B" ? "Second Space" : id,
  workdir:
    id === "remote" || id === "offline"
      ? { kind: "ssh", host: "build", path: "/demo" }
      : { kind: "local", path: `/demo/${id}` },
  offline: id === "offline" || id === "remote",
  sources: [],
  workbench: "dev",
  pinned: false,
  archived: false,
  chats: 1,
  archived_chats: 0,
  last_active: 0,
  skills: id === "A" ? selectedSkills : [],
  plugins: id === "A" ? ["test"] : [],
  resource_version: 1,
});
const contents = new Map<string, string>([
  [
    "A/experiment-constraints.md",
    "- Same architecture and tokenizer\n- Fixed token budget\n- Held-out evaluation\n- Do not scale compute yet",
  ],
  ["A/dataset-decisions.md", "A dataset decision."],
  ["A/research-context.md", "Research context."],
  ["B/notes.md", "Second Space only."],
  ["remote/host-notes.md", "Remote Space only."],
]);
const calls: { cmd: string; action?: string; args: Record<string, unknown> }[] = [];
const pending = new Map<string, ((value: unknown) => void)[]>();
let hold: string | null = null;
let artifactRevision = 1;
const artifact = (id: string, title: string, kind: ProjectArtifact["kind"]): ProjectArtifact => ({
  id,
  kind,
  title,
  source: `/demo/${title}`,
  mime: kind === "canvas" ? "application/json" : "text/plain",
  size: 120,
  created: 1760000000,
  made_by: { session: "A-session" },
  chat: "Primary conversation",
  turn: 1,
  how: "saved",
  hash: id,
  gone: false,
});

Object.assign(window, {
  fixtureCalls: () => calls,
  fixtureHold: (id: string | null) => {
    hold = id;
  },
  fixturePending: (id: string) => pending.get(id)?.length || 0,
  fixtureResolve: (id: string) => {
    for (const resolve of pending.get(id) || [])
      resolve({ enabled: true, files: [{ path: "stale.md", bytes: 5, tokens: 2 }] });
    pending.delete(id);
  },
  __TAURI__: {
    core: {
      invoke: async (command: string, payload: { cmd?: string; args?: Record<string, unknown> }) => {
        const cmd = command === "call" ? payload.cmd : command;
        const outer = (command === "call" ? payload.args || {} : payload) as Record<string, unknown>;
        const args = (outer.args || {}) as Record<string, unknown>;
        calls.push({ cmd: cmd || "", action: typeof outer.action === "string" ? outer.action : undefined, args });
        if (cmd === "space_page") {
          const id = String(args.space);
          if (outer.action === "memory") {
            if (hold === id)
              return new Promise((resolve) => {
                pending.set(id, [...(pending.get(id) || []), resolve]);
              });
            return {
              enabled: true,
              files: [...contents.keys()]
                .filter((k) => k.startsWith(`${id}/`))
                .map((k) => ({ path: k.slice(id.length + 1), bytes: 120, tokens: 24 })),
            };
          }
          if (outer.action === "memory_read") return contents.get(`${id}/${args.path}`) || "";
          if (outer.action === "memory_save") {
            contents.set(`${id}/${args.path}`, String(args.text));
            return [];
          }
          if (outer.action === "context")
            return {
              model: "model",
              project_model: "",
              settings_model: "model",
              models: [],
              agents_md: { path: "/demo/AGENTS.md", exists: true, words: 1, tokens: 2, text: "Rules." },
              claude_md: null,
              memory_md: null,
            };
        }
        if (cmd === "space_resource_inventory") {
          const id = String(outer.id);
          return {
            skills: [localSkill, otherSkill].map((selection) => ({
              name: selection.name, selection, kind: selection.origin, from: "", description: "", model_invocation: true,
            })),
            plugins: [
              { id: "test", name: "Space plugin", marketplace: "Local", enabled: true, project_only: true, error: null },
              { id: "unselected", name: "Unselected plugin", marketplace: "Local", enabled: true, project_only: false, error: null },
            ],
            selected_skills: id === "A" ? selectedSkills : [],
            selected_plugins: id === "A" ? ["test"] : [],
          };
        }
        if (cmd === "artifacts") {
          if (outer.action === "space")
            return {
              artifacts: [
                { ...artifact("canvas1", "Experiment outline", "canvas"), hash: `canvas-${artifactRevision}` },
                artifact("file1", "Dataset notes", "file"),
                ...(artifactRevision >= 2 ? [artifact("file2", "New dataset artifact", "file")] : []),
              ],
            };
          if (outer.action === "canvas")
            return {
              id: "canvas1",
              title: "Experiment outline",
              kind: "plan",
              version: artifactRevision,
              created: 1760000000,
              updated: 1760000000,
              blocks: [
                {
                  id: "b1",
                  type: "markdown",
                  v: 1,
                  text: artifactRevision >= 3 ? "Updated canvas content." : "Canvas plan content.",
                },
              ],
            };
          if (outer.action === "text") return { text: "Artifact file content.", cut: false };
        }
        return [];
      },
    },
    event: { listen: async () => () => {}, emitTo: async () => {} },
  },
});

const { createRoot } = await import("react-dom/client");
const { StrictMode, useState } = await import("react");
const { SpaceWorkspaceDock } = await import("../../src/components/spaces/SpaceWorkspaceDock");
const { ProjectSettingsDialog } = await import("../../src/components/dialogs/ProjectSettingsDialog");
const { TipProvider } = await import("../../src/components/ui/tip");
const { useApp } = await import("../../src/store/app");
const { useArt } = await import("../../src/store/artifacts");
const { applyUi, useUi, setUi } = await import("../../src/store/ui");
applyUi();
useApp.setState({
  projectId: null,
  spaceId: "A",
  sessionId: "A-session",
  spaces: ["A", "B", "remote", "offline"].map(project),
});

function Fixture() {
  const [id, setID] = useState("A");
  const selected = useApp((s) => s.spaces.find((p) => p.id === id));
  Object.assign(window, {
    fixtureSwitch: (id: string) => {
      useApp.setState({
        spaceId: id === "bot" ? null : id,
        projectId: id === "bot" ? id : null,
        sessionId: `${id}-session`,
      });
      setID(id);
    },
    fixtureDetachSkill: () => {
      selectedSkills = [];
      useApp.setState((s) => ({ spaces: s.spaces.map((p) => p.id === "A" ? { ...p, skills: [], resource_version: 2 } : p) }));
    },
    fixtureConnectivity: (id: string, offline: boolean) =>
      useApp.setState((s) => ({
        spaces: s.spaces.map((p) => (p.id === id ? { ...p, offline } : p)),
      })),
    fixtureArtifactRevision: (revision: number) => {
      artifactRevision = revision;
      useArt.setState({
        list: [{ ...artifact("canvas1", "Experiment outline", "canvas"), hash: `canvas-${revision}` }],
      });
    },
    fixtureActivity: (open: boolean) => useApp.setState({ activityOpen: open }),
    fixtureTheme: (style: "glass" | "classic", theme: "light" | "dark") => {
      setUi({ look: { ...useUi.getState().look, style, theme } });
    },
  });
  return (
    <TipProvider>
      <main className="appearance-shell flex h-screen gap-1.5 p-1.5 font-ui text-text">
        <aside className="appearance-pane w-[300px] shrink-0 bg-side p-4">Spaces</aside>
        <section className="appearance-pane flex min-w-0 flex-1 flex-col">
          <header className="h-[53px] shrink-0 border-b border-border p-4">Primary conversation</header>
          <div className="relative min-h-0 flex-1">
            <article className="mx-auto flex h-full max-w-[780px] flex-col gap-6 p-7">
              <h2 className="m-0 text-xl">Primary conversation</h2>
              <p>Plan a small training run and compare datasets.</p>
              <p>I'll compare the documentation and run a baseline check.</p>
              <div className="rounded-xl border border-border bg-surface p-4">Training experiment plan</div>
              <textarea
                aria-label="Chat composer"
                className="mt-auto rounded-full border border-border bg-bg px-4 py-3"
              />
            </article>
            {selected && <SpaceWorkspaceDock project={selected} />}
          </div>
        </section>
      </main>
      <ProjectSettingsDialog />
    </TipProvider>
  );
}
createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <Fixture />
  </StrictMode>,
);
