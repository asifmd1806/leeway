// Render the production dialogs, full project memory and compact bot memory with a controllable local fake backend.
import "../../src/styles/index.css";
import type { AppInfo, Bot, Project } from "../../src/lib/types";
import type { ProjectMemory } from "../../src/store/projectPage";

const project = (id: string, workbench = "installed"): Project => ({
  id,
  name: id,
  workbench,
  workdir: { kind: "local", path: "/demo/" + id },
  sources: [],
  pinned: false,
  archived: false,
  chats: 0,
  archived_chats: 0,
  last_active: 0,
});
const bot = (id: string): Bot => ({
  ...project(id),
  kind: "bot",
  picture: { kind: "letter", tone: 0 },
  purpose: "Test memory",
  permissions: "allow_safe",
  paused: false,
  dismissed: [],
});
type Pending = { resolve: (value: ProjectMemory) => void; reject: (error: Error) => void };
const pending = new Map<string, Pending[]>();
const calls: { action: string; args: Record<string, unknown> }[] = [];
const created: { cmd: string; args: Record<string, unknown> }[] = [];
let catalogMode = "defer";
const inventoryCalls: Record<string, unknown>[] = [];
const inventory = {
  skills: [
    {
      name: "workspace-skill",
      selection: { name: "workspace-skill", origin: "project", path: "cwd/skills/workspace-skill/SKILL.md" },
      description: "From the chosen folder",
      kind: "project",
      from: "Workspace",
      model_invocation: true,
    },
    {
      name: "workspace-skill",
      selection: { name: "workspace-skill", origin: "builtin", path: "workspace-skill/SKILL.md" },
      description: "Bundled alternative",
      kind: "builtin",
      from: "Built-in",
      model_invocation: true,
    },
  ],
  configured_plugins: ["builtin-local"],
  plugins: [
    {
      id: "scoped@local",
      name: "Scoped plugin",
      marketplace: "local",
      enabled: true,
      project_only: true,
      has_hooks: false,
      hooks_allowed: false,
      error: null,
    },
    {
      id: "global@local",
      name: "Global plugin",
      marketplace: "local",
      enabled: true,
      project_only: false,
      has_hooks: false,
      hooks_allowed: false,
      error: null,
    },
    {
      id: "disabled@local",
      name: "Disabled plugin",
      marketplace: "local",
      enabled: false,
      project_only: true,
      has_hooks: false,
      hooks_allowed: false,
      error: null,
    },
    {
      id: "broken@local",
      name: "Broken plugin",
      marketplace: "local",
      enabled: true,
      project_only: true,
      has_hooks: false,
      hooks_allowed: false,
      error: "invalid",
    },
  ],
};
const catalog = {
  dir: "/demo",
  workbenches: [
    { name: "installed", title: "Installed Lab", installed: true },
    { name: "fallback-name", installed: true },
    { name: "hidden", title: "Not Installed", installed: false },
  ],
};
const folderCalls: { start: string | null; title: string }[] = [];
const folderPending: ((path: string | null) => void)[] = [];
let catalogPending: { resolve: (value: unknown) => void; reject: (error: Error) => void }[] = [];
Object.assign(window, {
  fixturePending: (id: string) => pending.get(id)?.length || 0,
  fixtureCalls: () => calls,
  fixtureCreated: () => created,
  fixtureInventoryCalls: () => inventoryCalls,
  fixtureCatalogPending: () => catalogPending.length,
  fixtureFolderCalls: () => folderCalls,
  fixtureFolderPending: () => folderPending.length,
  fixtureResolveFolder: (path: string | null) => folderPending.shift()?.(path),
  fixtureCatalogMode: (mode: string) => {
    catalogMode = mode;
  },
  fixtureResolveCatalog: () => {
    for (const p of catalogPending) p.resolve(catalog);
    catalogPending = [];
  },
  fixtureResolveMemory: (id: string, paths: string[], selection = "all", enabled = true) => {
    const list = pending.get(id) || [];
    const chosen = selection === "last" ? list.splice(-1) : selection === "first" ? list.splice(0, 1) : list.splice(0);
    for (const p of chosen)
      p.resolve({ enabled, dir: "/memory/" + id, files: paths.map((path) => ({ path, bytes: 1024, tokens: 12 })) });
  },
  fixtureRejectMemory: (id: string) => {
    for (const p of (pending.get(id) || []).splice(0)) p.reject(new Error("memory unavailable"));
  },
  __TAURI__: {
    core: {
      invoke: async (command: string, payload: { cmd?: string; args?: Record<string, any> }) => {
        const cmd = command === "call" ? payload.cmd : command;
        const args = command === "call" ? payload.args || {} : payload;
        switch (cmd) {
          case "pick_folder":
            folderCalls.push(args as { start: string | null; title: string });
            return new Promise<string | null>((resolve) => folderPending.push(resolve));
          case "list_workbenches":
            if (catalogMode === "error") throw new Error("catalog unavailable");
            if (catalogMode === "success") return catalog;
            return new Promise((resolve, reject) => catalogPending.push({ resolve, reject }));
          case "project_page": {
            const target = args.args;
            calls.push({ action: args.action, args: target });
            if (args.action === "memory")
              return new Promise<ProjectMemory>((resolve, reject) => {
                const list = pending.get(target.project) || [];
                list.push({ resolve, reject });
                pending.set(target.project, list);
              });
            if (args.action === "memory_read") return "Content for " + target.project + "/" + target.path;
            if (args.action === "memory_save") return null;
            return null;
          }
          case "update_project":
            created.push({ cmd, args });
            return project(args.id);
          case "space_creation_resources":
            inventoryCalls.push(args);
            return inventory;
          case "create_space_with_resources":
            created.push({ cmd, args });
            return { ...project("created"), ...args.draft, primary_session_id: "primary-created" };
          case "open_space_primary":
            created.push({ cmd, args });
            throw new Error("synthetic opening failure");
          case "create_project":
            created.push({ cmd, args });
            return { ...project("created"), ...args };
          case "create_bot":
            created.push({ cmd, args });
            return { ...bot("created-bot"), ...args };
          case "space_at":
          case "bot_chat":
            return null;
          case "hosts":
            return {
              hosts: [{ name: "research-node", status: { connection: "offline", relay: "stopped" } }],
              importable: [],
              passwords: false,
            };
          case "get_app_info":
            return { version: "demo", settings: {}, effective: {}, providers: [] };
          case "schedules":
            return { schedules: [], runs: [] };
          case "get_bot":
            return bot(args.id || "created-bot");
          default:
            return [];
        }
      },
    },
    event: { listen: async () => () => {}, emitTo: async () => {} },
  },
});

const { createRoot } = await import("react-dom/client");
const { StrictMode, useState } = await import("react");
const { BotDialog } = await import("../../src/components/dialogs/BotDialog");
const { ProjectDialog } = await import("../../src/components/dialogs/ProjectDialog");
const { ProjectMemoryTab } = await import("../../src/components/pages/ProjectExtras");
const { BotMemoryView } = await import("../../src/components/bots/BotViews");
const { TipProvider } = await import("../../src/components/ui/tip");
const { useApp } = await import("../../src/store/app");
const { applyUi } = await import("../../src/store/ui");
applyUi();
useApp.setState({ projects: [project("A"), project("B")], bots: [bot("BA"), bot("BB")], workdirInput: "/demo/new" });

Object.assign(window, {
  fixtureProjectDialog: (id: string | null, workbench?: string) =>
    useApp.setState({ projectDialog: { project: id ? project(id, workbench) : null, space: null } }),
  fixtureWorkdirDefaults: (current: string, last: string) =>
    useApp.setState({ workdirInput: current, info: { settings: { last_workdir: last } } as AppInfo }),
  fixtureBotDialog: () => useApp.setState({ botDialog: true }),
  fixtureCloseDialogs: () => useApp.setState({ projectDialog: null, botDialog: false }),
});
function Fixture() {
  const [id, setID] = useState("A");
  const [botID, setBotID] = useState("BA");
  Object.assign(window, { fixtureSetProject: setID, fixtureSetBot: setBotID });
  return (
    <TipProvider>
      <main className="min-h-screen bg-bg p-4 text-text">
        <div className="flex gap-8">
          <section aria-label="Full memory" className="w-[500px]">
            <ProjectMemoryTab p={project(id)} scope={{ project: id }} />
          </section>
          <section aria-label="Compact memory" className="w-[350px]">
            <BotMemoryView b={bot(botID)} />
          </section>
        </div>
        <BotDialog />
        <ProjectDialog />
      </main>
    </TipProvider>
  );
}
createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <Fixture />
  </StrictMode>,
);
