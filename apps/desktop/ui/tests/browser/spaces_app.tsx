// Test the actual App mounting points and the typed Space routes with a synthetic local backend.
import "../../src/styles/index.css";
import type { Bot, Opened, Project, SpaceRow, WorkspaceRow, SessionRow, Settings } from "../../src/lib/types";

// Opt-in window chrome simulation. Production transport computes the platform before App imports.
// The ordinary fixture still has synthetic IPC but no AppWindow, exactly as before.
const chromePlatform = new URLSearchParams(location.search).get("chrome");
let fullscreen = false;
let maximized = false;
const resizeListeners = new Set<() => void>();
const resizeWindow = () => {
  for (const listener of resizeListeners) listener();
};
if (chromePlatform) {
  const platform = chromePlatform === "windows" ? "Win32" : chromePlatform === "linux" ? "Linux x86_64" : "MacIntel";
  Object.defineProperty(navigator, "platform", { configurable: true, get: () => platform });
}
const mockWindow = {
  label: "main",
  minimize: async () => {},
  close: async () => {},
  toggleMaximize: async () => {
    maximized = !maximized;
    resizeWindow();
  },
  isMaximized: async () => maximized,
  isFullscreen: async () => fullscreen,
  onResized: async (listener: () => void) => {
    resizeListeners.add(listener);
    return () => void resizeListeners.delete(listener);
  },
};

const workspace = (id: string, name: string): WorkspaceRow => ({
  id,
  name,
  workdir: { kind: "local", path: `/demo/${id}` },
  sources: [],
  pinned: false,
  archived: false,
  chats: 1,
  archived_chats: 0,
  last_active: 1,
});
const space = (id: string, name: string): SpaceRow => ({ ...workspace(id, name), primary_session_id: `primary-${id}` });
const a = { ...space("northstar", "Project Northstar"), pinned: true };
const b = space("notebook", "Research notebook");
const remote: SpaceRow = {
  ...space("remote", "Remote Space"),
  offline: true,
  primary_session_id: undefined,
  workdir: { kind: "ssh", host: "remote", path: "/remote" },
};
const bot: Bot = {
  ...workspace("bot", "Atlas"),
  kind: "bot",
  picture: { kind: "icon", name: "avatar-atlas" },
  purpose: "Software engineering",
  permissions: "allow_safe",
  paused: false,
  dismissed: [],
  chat: "bot-chat",
};
const secondBot: Bot = {
  ...bot,
  id: "bot-lumen",
  name: "Lumen",
  purpose: "Research and analysis",
  chat: "bot-lumen-chat",
  picture: { kind: "icon", name: "avatar-lumen" },
  workdir: { kind: "local", path: "/demo/lumen" },
};
const legacy: Project = { ...workspace("legacy", "Legacy project") };
const projects = [legacy, bot, secondBot];
let spaces = [a, b, remote, { ...space("archive", "Archived experiment"), archived: true }];
const ordinary: SessionRow = {
  id: "ordinary",
  title: "Dataset experiment",
  space: a.id,
  cwd: a.workdir.path,
  updated: 1,
  turns: 1,
  status: "idle",
};
const primary: SessionRow = {
  id: a.primary_session_id!,
  title: "Primary conversation",
  space: a.id,
  cwd: a.workdir.path,
  updated: 2,
  turns: 2,
  status: "idle",
  threads: 2,
};
const botRow = { ...ordinary, id: "bot-chat", title: "Atlas", space: undefined, project: bot.id, threads: 1 };
const botTask = {
  ...ordinary,
  id: "bot-working",
  title: "Review integration tests",
  space: undefined,
  project: bot.id,
  running: true,
};
const routine = {
  id: "routine-1",
  name: "Repository status review",
  bot: bot.id,
  project: bot.id,
  next_run: 1800000000,
  paused: false,
  ended: false,
  description: "Review",
  instructions: "Review repository",
  when: { every: "daily", times: ["09:00"] },
  permissions: { mode: "auto" },
  created: 1,
  updated: 1,
  runs: [],
  describe: "Daily",
  allows: "Ask",
} as const;
const toolbarSpend = {
  enabled: true,
  session_usd: 0.42,
  session_cap: 5,
  warn_percent: 90,
  warning: false,
  reached: false,
  reported_usd: 0.42,
  reported_calls: 3,
  unpriced_calls: 0,
  parts: { turns: 0.42 },
  input_tokens: 12400,
  cached_tokens: 2400,
  cache_write_tokens: 0,
  output_tokens: 800,
  models: [],
};
const attention = {
  kind: "approval",
  session: "bot-chat",
  title: "Approve deployment review",
  thread_of: { id: "bot-chat", title: "Atlas", exists: true },
  tool: "bash",
  what: "Review",
  since: 1,
} as const;
const legacyRow = {
  ...ordinary,
  id: "legacy-chat",
  title: "Existing legacy conversation",
  space: undefined,
  project: legacy.id,
};
const standaloneRow = {
  ...ordinary,
  id: "standalone",
  title: "Standalone learning notes",
  space: undefined,
  project: undefined,
};
let chats = [ordinary, primary, botRow, legacyRow, standaloneRow];
const calls: { cmd: string; args: Record<string, unknown> }[] = [];
let workerSerial = 0;
const opened = (
  id: string | null,
  record: WorkspaceRow | null,
  title: string,
  owner: "space" | "project" = "space",
): Opened => ({
  worker: ++workerSerial,
  session_id: id,
  workdir: record?.workdir.path || "/demo",
  project: owner === "project" ? record?.id : undefined,
  space: owner === "space" ? record?.id : undefined,
  title,
  provider: "fixture",
  model: "fixture-model",
  history: [],
  workbenches: [],
  permission: "ask",
});
let fixtureSettings = {
  notifications: { bots: { "bot-lumen": "urgent" } },
} as unknown as Settings; // exercise conservative handling of older preferences
Object.assign(window, {
  fixtureCalls: () => calls,
  __TAURI__: {
    core: {
      invoke: async (command: string, payload: { cmd?: string; args?: Record<string, unknown> }) => {
        const cmd = command === "call" ? payload.cmd : command;
        const args = command === "call" ? payload.args || {} : (payload as Record<string, unknown>);
        calls.push({ cmd: cmd || "", args });
        switch (cmd) {
          case "list_projects":
            return projects;
          case "list_spaces":
            return spaces;
          case "update_space": {
            const edit = args.edit as Partial<SpaceRow>;
            const updated = spaces.find((x) => x.id === args.id);
            if (!updated) throw Error("Unknown synthetic Space");
            spaces = spaces.map((x) => x.id === args.id ? { ...x, ...edit } : x);
            return spaces.find((x) => x.id === args.id);
          }
          case "list_bots":
            return [bot, secondBot];
          case "update_bot": {
            const updated = args.id === bot.id ? bot : args.id === secondBot.id ? secondBot : null;
            if (!updated || typeof args.paused !== "boolean") throw Error("Unexpected synthetic Bot update");
            updated.paused = args.paused;
            return updated;
          }
          case "list_sessions":
            return args.include_threads ? [...chats, botTask] : chats;
          case "bot_chat":
            return args.id === "bot-lumen" ? "bot-lumen-chat" : "bot-chat";
          case "list_sections":
            return [];
          case "open_space_primary": {
            const p = spaces.find((x) => x.id === args.id);
            if (!p?.primary_session_id) throw Error("Coordinator unavailable on remote host");
            if (!chats.some((c) => c.id === p.primary_session_id))
              chats = [...chats, { ...primary, id: p.primary_session_id, space: p.id }];
            return opened(p.primary_session_id, p, "Primary conversation");
          }
          case "new_session":
            return opened(
              null,
              (args.space ? spaces.find((p) => p.id === args.space) : projects.find((p) => p.id === args.project)) ||
                null,
              "New session",
              args.space ? "space" : "project",
            );
          case "resume_session":
            return opened(
              String(args.id),
              args.id === "bot-chat" || args.id === "bot-working"
                ? bot
                : args.id === "bot-lumen-chat"
                  ? secondBot
                  : args.id === "legacy-chat"
                    ? legacy
                    : args.id === "standalone"
                      ? null
                      : a,
              String(args.id),
              String(args.id).startsWith("bot-") || args.id === "legacy-chat" ? "project" : "space",
            );
          case "session_threads":
            return {
              parent: null,
              threads:
                args.id === primary.id
                  ? [
                      {
                        id: "task-1",
                        title: "Dataset documentation",
                        state: "done",
                        complete: true,
                        started: 1,
                        updated: 1,
                        unread: 0,
                      },
                      {
                        id: "task-2",
                        title: "Quality comparison",
                        state: "working",
                        started: 1,
                        updated: 2,
                        unread: 0,
                      },
                    ]
                  : [],
            };
          case "space_page":
          case "project_page": {
            const scoped = args.args as { project?: string; space?: string; path?: string };
            const owner = cmd === "space_page" ? scoped.space : scoped.project;
            if (!owner || (cmd === "space_page" && scoped.project) || (cmd === "project_page" && scoped.space))
              throw Error("Wrong scoped route");
            if (args.action === "memory")
              return {
                enabled: true,
                dir: `/memory/${owner}`,
                files: [
                  { path: "experiment-constraints.md", bytes: 50, tokens: 12 },
                  { path: "dataset-decisions.md", bytes: 40, tokens: 10 },
                ],
              };
            if (args.action === "memory_read") return `Fixed token budget for ${owner}`;
            if (args.action === "media") return { slots: [], generation: false, studio: false };
            if (args.action === "skills") return { skills: [] };
            if (args.action === "plugins") return { plugins: [] };
            if (args.action === "usage")
              return {
                total: 2.12,
                chats: { sessions: 3, usd: 1.48 },
                schedules:
                  owner === "bot"
                    ? [{ id: "routine-1", name: "Repository status review", sessions: 1, usd: 0.64 }]
                    : [],
                bars: [],
                models: [],
                unpriced: false,
              };
            if (args.action === "context")
              return {
                model: "fixture-model",
                project_model: "",
                settings_model: "fixture-model",
                models: [],
                agents_md: { path: "/demo/AGENTS.md", exists: false, words: 0, tokens: 0, text: "" },
                claude_md: null,
                memory_md: null,
              };
            return null;
          }
          case "space_network":
            return {
              sandbox: true,
              app: { mode: "all", allow: [] },
              project: null,
              limit: null,
              effective: { mode: "all", allow: [] },
            };
          case "space_at":
            return null;
          case "space_creation_resources":
            return { skills: [], plugins: [], configured_plugins: [] };
          case "list_workbenches":
            return { workbenches: [], dir: "/demo/benches" };
          case "create_space_with_resources": {
            const draft = args.draft as {
              name: string;
              description: string;
              workdir: WorkspaceRow["workdir"];
              sources: WorkspaceRow["sources"];
            };
            if ("kind" in draft || "section" in draft) throw Error("Project fields in Space draft");
            const created = { ...space("created-space", draft.name), ...draft };
            spaces = [...spaces, created];
            return created;
          }
          case "waiting_on_you":
            return [attention];
          case "notifications":
            return { items: [], unread: 0 };
          case "voice_status":
            return { listen: !!chromePlatform, models: [], voice: null, voices: [] };
          case "session_spend":
            return chromePlatform ? toolbarSpend : null;
          case "configured_models":
            return [
              { value: "fixture/fixture-model", provider: "fixture", model: "fixture-model", name: "Fixture model" },
            ];
          case "artifacts": {
            const scoped = args.args as { project?: string; session?: string };
            if (args.action === "project" && scoped.project === "bot")
              return {
                artifacts: [
                  {
                    id: "notes-artifact",
                    kind: "file",
                    title: "Evaluation notes",
                    source: "/demo/notes.md",
                    mime: "text/markdown",
                    size: 1024,
                    made_by: { session: "bot-chat" },
                    turn: 1,
                    how: "saved",
                    created: 1800000000,
                    hash: "fixture",
                    chat: "Atlas",
                    gone: false,
                  },
                ],
              };
            if (args.action === "text" && scoped.session === "bot-chat")
              return { text: "Synthetic artifact evaluation findings", cut: false };
            return { artifacts: [] };
          }
          case "save_settings":
            fixtureSettings = args.settings as Settings;
            return { version: "fixture", settings: fixtureSettings, effective: {}, providers: [] };
          case "get_app_info":
            return { version: "fixture", settings: fixtureSettings, effective: {}, providers: [] };
          case "schedules":
            return { schedules: [routine], runners: [], timezone: "UTC" };
          case "hosts":
            return { hosts: [], importable: [], passwords: false };
          case "session_activity":
            return null;
          default:
            return [];
        }
      },
    },
    event: { listen: async () => () => {}, emitTo: async () => {} },
    ...(chromePlatform && chromePlatform !== "web" ? { window: { getCurrentWindow: () => mockWindow } } : {}),
  },
});
const { createRoot } = await import("react-dom/client");
const { StrictMode } = await import("react");
const { App } = await import("../../src/App");
const { useApp, newChatInSpace, onEvent, showPage } = await import("../../src/store/app");
const { applyUi, setUi, useUi } = await import("../../src/store/ui");
const { useSched } = await import("../../src/store/schedules");
const { useThreads } = await import("../../src/store/threads");
applyUi();
if (chromePlatform) setUi({ look: { ...useUi.getState().look, style: "glass", theme: "dark" } });
const show = (p: WorkspaceRow | null, sessionId: string, title: string, owner: "space" | "project" = "space") =>
  useApp.setState({
    page: null,
    worker: ++workerSerial,
    projectId: owner === "project" ? p?.id || null : null,
    spaceId: owner === "space" ? p?.id || null : null,
    navigation: p && owner === "space" ? "spaces" : "conversations",
    sessionId,
    title,
    workdir: p?.workdir.path || "/demo",
    sidebarOpen: true,
    activityOpen: false,
    right: null,
    items: [
      { id: 1, kind: "user", text: "Plan a small training run and compare two datasets.", level: "normal" },
      {
        id: 2,
        kind: "assistant",
        text: "I’ll compare the dataset documentation and evaluation constraints.",
        level: "normal",
      },
    ],
  });
useApp.setState({
  projects,
  spaces,
  chats,
  bots: [bot, secondBot],
  sections: [],
  model: { provider: "fixture", model: "fixture-model" },
});
show(a, primary.id, "Primary conversation");
useSched.setState({
  list: [routine as unknown as import("../../src/lib/types").Schedule],
  loaded: true,
  timezone: "UTC",
});
useThreads.setState({ waiting: [attention] });
Object.assign(window, {
  fixtureShowToolbarBot: () => {
    show(bot, "bot-chat", "Atlas", "project");
    useApp.setState({ spend: toolbarSpend, navigation: "bots" });
  },
  fixtureCurrent: () => useApp.getState().sessionId,
  fixtureOwner: () => ({ space: useApp.getState().spaceId, project: useApp.getState().projectId }),
  fixtureWorker: () => useApp.getState().worker,
  fixtureBotOverview: () => showPage({ kind: "bots" }),
  fixturePaletteOpen: () => useApp.getState().palette,
  fixtureNewChat: () => newChatInSpace(a.id),
  fixturePersist: () =>
    onEvent({ kind: "session", worker: useApp.getState().worker, id: "newly-saved", title: "Saved experiment" }),
  fixtureReload: () => onEvent({ kind: "reload_session" }),
  fixtureShow: (id: string) => {
    if (id === "bot") show(bot, "bot-chat", "Atlas", "project");
    else if (id === "legacy") show(legacy, "legacy-chat", "Existing legacy conversation", "project");
    else if (id === "none") show(null, "standalone", "Standalone");
    else if (id === "notebook") show(b, "ordinary-b", "Research notes");
    else if (id === "page") useApp.setState({ page: { kind: "all" } });
    else show(a, ordinary.id, ordinary.title!);
  },
  ...(chromePlatform
    ? {
        fixtureFullscreen: (value: boolean) => {
          fullscreen = value;
          resizeWindow();
        },
        fixtureChromePanels: (sidebar: boolean, panel: boolean, maximizePanel = false) =>
          useApp.setState({ sidebarOpen: sidebar, right: panel ? "workbench" : null, panelMaximized: maximizePanel }),
      }
    : {}),
  fixtureTheme: (theme: "light" | "dark") => setUi({ look: { ...useUi.getState().look, theme } }),
  fixtureAppearance: (appearance: "classic" | "glass") =>
    setUi({ look: { ...useUi.getState().look, style: appearance } }),
  fixtureTheme: (theme: "light" | "dark") => setUi({ look: { ...useUi.getState().look, theme } }),
});
createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
