// Exercise TaskHead through the production App, including real side-panel tab navigation.
import "../../src/styles/index.css";
import type { Bot, ThreadInfo } from "../../src/lib/types";

const bot: Bot = {
  id: "bot",
  name: "Atlas",
  kind: "bot",
  picture: { kind: "letter", tone: 0 },
  purpose: "Independent research bot",
  permissions: "allow_safe",
  paused: false,
  dismissed: [],
  chat: "bot-chat",
  workdir: { kind: "local", path: "/demo" },
  sources: [],
  pinned: false,
  archived: false,
  chats: 1,
  archived_chats: 0,
  last_active: 1,
};
const now = Math.floor(Date.now() / 1000);
const threads: ThreadInfo[] = [
  {
    id: "task-1",
    title: "Dataset documentation",
    state: "done",
    complete: false,
    started: now - 300,
    updated: now - 60,
    unread: 0,
  },
  {
    id: "task-2",
    title: "Quality comparison",
    state: "working",
    started: now - 120,
    updated: now - 30,
    unread: 0,
  },
];
Object.assign(window, {
  __TAURI__: {
    core: {
      invoke: async (command: string, payload: { cmd?: string; args?: Record<string, unknown> }) => {
        const cmd = command === "call" ? payload.cmd : command;
        const args = command === "call" ? payload.args || {} : (payload as Record<string, unknown>);
        switch (cmd) {
          case "list_projects":
            return [bot];
          case "list_bots":
            return [bot];
          case "read_session":
            return {
              id: String(args.id),
              title: threads.find((t) => t.id === args.id)?.title,
              history: [
                {
                  kind: "from_parent",
                  from: "Atlas",
                  text: "Review the generated dataset and report the evaluation constraints.",
                },
                {
                  kind: "assistant",
                  text: "The evaluation uses a fixed token budget and a consistent set of metrics.",
                },
              ],
              busy: false,
              waiting: false,
              thread_of: { id: "bot-chat", title: "Atlas" },
              project: bot.id,
              provider: "fixture",
              model: "fixture-model",
              models: [],
              permission: "ask",
              plan: null,
            };
          case "session_threads":
            return { parent: null, threads: args.id === "bot-chat" ? threads : [] };
          case "notifications":
            return { items: [], unread: 0 };
          case "artifacts":
            return { artifacts: [] };
          case "get_app_info":
            return { version: "fixture", settings: {}, effective: {}, providers: [] };
          case "schedules":
            return { schedules: [], runs: [] };
          case "hosts":
            return { hosts: [], importable: [], passwords: false };
          case "session_activity":
          case "session_spend":
            return null;
          case "complete_task": {
            const task = threads.find((t) => t.id === args.id);
            if (task) task.complete = args.complete === true;
            return null;
          }
          default:
            return [];
        }
      },
    },
    event: { listen: async () => () => {}, emitTo: async () => {} },
  },
});
const { createRoot } = await import("react-dom/client");
const { App } = await import("../../src/App");
const { useApp } = await import("../../src/store/app");
const { openChatTab } = await import("../../src/store/workbench");
const { applyUi, setUi, useUi } = await import("../../src/store/ui");
applyUi();
useApp.setState({
  projects: [bot],
  chats: [],
  bots: [bot],
  sections: [],
  page: null,
  worker: 1,
  projectId: bot.id,
  sessionId: "bot-chat",
  title: "Atlas",
  workdir: "/demo",
  sidebarOpen: true,
  activityOpen: false,
  right: null,
  model: { provider: "fixture", model: "fixture-model" },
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
Object.assign(window, {
  fixtureAppearance: (appearance: "classic" | "glass") =>
    setUi({ look: { ...useUi.getState().look, style: appearance, theme: "dark" } }),
});
openChatTab("task-2", "Quality comparison");
createRoot(document.getElementById("root")!).render(<App />);
