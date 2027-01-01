// Test the actual App mounting points and the typed Space routes with a synthetic local backend.
import "../../src/styles/index.css";
import type { Bot, Opened, Project, SessionRow, Settings } from "../../src/lib/types";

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

const project = (id: string, name: string): Project => ({
  id,
  name,
  primary_session_id: `primary-${id}`,
  workdir: { kind: "local", path: `/demo/${id}` },
  sources: [],
  pinned: false,
  archived: false,
  chats: 1,
  archived_chats: 0,
  last_active: 1,
});
const a = project("northstar", "Project Northstar");
const b = project("notebook", "Research notebook");
const remote: Project = {
  ...project("remote", "Remote Space"),
  primary_session_id: undefined,
  workdir: { kind: "ssh", host: "remote", path: "/remote" },
};
const bot: Bot = {
  ...project("bot", "Atlas"),
  primary_session_id: undefined,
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
const projects = [a, b, remote, bot, secondBot];
const ordinary: SessionRow = {
  id: "ordinary",
  title: "Dataset experiment",
  project: a.id,
  cwd: a.workdir.path,
  updated: 1,
  turns: 1,
  status: "idle",
};
const primary: SessionRow = {
  id: a.primary_session_id!,
  title: "Primary conversation",
  project: a.id,
  cwd: a.workdir.path,
  updated: 2,
  turns: 2,
  status: "idle",
  threads: 2,
};
const botRow = { ...ordinary, id: "bot-chat", title: "Atlas", project: bot.id, threads: 1 };
const botTask = { ...ordinary, id: "bot-working", title: "Review integration tests", project: bot.id, running: true };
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
const attention = {
  kind: "approval",
  session: "bot-chat",
  title: "Approve deployment review",
  thread_of: { id: "bot-chat", title: "Atlas", exists: true },
  tool: "bash",
  what: "Review",
  since: 1,
} as const;
let chats = [ordinary, primary, botRow];
const calls: { cmd: string; args: Record<string, unknown> }[] = [];
let workerSerial = 0;
const opened = (id: string | null, proj: Project | null, title: string): Opened => ({
  worker: ++workerSerial,
  session_id: id,
  workdir: proj?.workdir.path || "/demo",
  project: proj?.id,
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
          case "list_bots":
            return [bot, secondBot];
          case "list_bot_channels":
            return [
              {
                id: "legacy-discussion",
                name: "Existing discussion",
                participants: [],
                messages: [{ id: "legacy-note", author: "person", text: "Historical channel note", t: 1 }],
              },
            ];
          case "list_sessions":
            return args.include_threads ? [...chats, botTask] : chats;
          case "bot_chat":
            return args.id === "bot-lumen" ? "bot-lumen-chat" : "bot-chat";
          case "list_sections":
            return [];
          case "open_space_primary": {
            const p = projects.find((x) => x.id === args.id);
            if (!p?.primary_session_id) throw Error("Coordinator unavailable on remote host");
            if (!chats.some((c) => c.id === p.primary_session_id))
              chats = [...chats, { ...primary, id: p.primary_session_id, project: p.id }];
            return opened(p.primary_session_id, p, "Primary conversation");
          }
          case "new_session":
            return opened(null, projects.find((p) => p.id === args.project) || null, "New session");
          case "resume_session":
            return opened(
              String(args.id),
              args.id === "bot-chat" || args.id === "bot-working" ? bot : args.id === "bot-lumen-chat" ? secondBot : a,
              String(args.id),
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
          case "project_page": {
            const scoped = args.args as { project: string; path?: string };
            if (args.action === "memory")
              return {
                enabled: true,
                dir: `/memory/${scoped.project}`,
                files: [
                  { path: "experiment-constraints.md", bytes: 50, tokens: 12 },
                  { path: "dataset-decisions.md", bytes: 40, tokens: 10 },
                ],
              };
            if (args.action === "memory_read") return `Fixed token budget for ${scoped.project}`;
            if (args.action === "usage")
              return {
                total: 2.12,
                chats: { sessions: 3, usd: 1.48 },
                schedules: [],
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
          case "waiting_on_you":
            return [attention];
          case "notifications":
            return { items: [], unread: 0 };
          case "session_spend":
            return null;
          case "artifacts":
            return { artifacts: [] };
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
const { useApp, newChatIn, onEvent, showPage } = await import("../../src/store/app");
const { applyUi, setUi, useUi } = await import("../../src/store/ui");
const { useSched } = await import("../../src/store/schedules");
const { useThreads } = await import("../../src/store/threads");
applyUi();
if (chromePlatform) setUi({ look: { ...useUi.getState().look, style: "glass", theme: "dark" } });
const show = (p: Project | null, sessionId: string, title: string) =>
  useApp.setState({
    page: null,
    worker: ++workerSerial,
    projectId: p?.id || null,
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
  fixtureCurrent: () => useApp.getState().sessionId,
  fixtureWorker: () => useApp.getState().worker,
  fixtureBotOverview: () => showPage({ kind: "bots" }),
  fixturePaletteOpen: () => useApp.getState().palette,
  fixtureOpenLegacyChannels: () => showPage({ kind: "channels" }),
  fixtureNewChat: () => newChatIn(a.id),
  fixturePersist: () =>
    onEvent({ kind: "session", worker: useApp.getState().worker, id: "newly-saved", title: "Saved experiment" }),
  fixtureReload: () => onEvent({ kind: "reload_session" }),
  fixtureShow: (id: string) => {
    if (id === "bot") show(bot, "bot-chat", "Atlas");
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
  fixtureAppearance: (appearance: "classic" | "glass") =>
    setUi({ look: { ...useUi.getState().look, style: appearance } }),
});
createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
