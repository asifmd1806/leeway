// Browser fixture only: render the actual bot task list and ChatTab together, with synthetic backend records.
import "../../src/styles/index.css";
import type { Bot } from "../../src/lib/types";
const now = Date.now() / 1000;
const bot: Bot = {
  id: "demo-bot",
  name: "Atlas",
  kind: "bot",
  purpose: "Coordinate project tasks",
  picture: { kind: "icon", name: "bot" },
  workdir: { kind: "local", path: "/demo" },
  sources: [],
  pinned: false,
  archived: false,
  chats: 1,
  archived_chats: 0,
  last_active: now,
  permissions: "allow_safe",
  paused: false,
  chat: "bot-chat",
  dismissed: [],
};
let complete = false;
let threadsReads = 0;
const times: number[] = [];
const tasks = () => [
  { id: "old", title: "Earlier task", state: "done", complete: true, started: now - 100, updated: now - 40, unread: 0 },
  {
    id: "demo-task",
    title: "Review implementation",
    state: "done",
    complete,
    started: now - 5,
    updated: now,
    unread: 0,
  },
];
const parent = { id: bot.chat!, title: "Atlas", exists: true };
const info = { settings: {}, effective: {}, version: "demo", providers: [] };
Object.assign(window, {
  __fixtureReads: () => threadsReads,
  __fixtureTimes: () => times,
  __TAURI__: {
    core: {
      invoke: async (command: string, payload: { cmd?: string; args?: { id?: string }; id?: string }) => {
        const cmd = command === "call" ? payload.cmd : command;
        const args = command === "call" ? payload.args || {} : payload;
        switch (cmd) {
          case "session_threads":
            if (args.id !== bot.chat) throw new Error("Unexpected task key");
            threadsReads++;
            times.push(Date.now());
            return { threads: tasks() };
          case "read_session":
            return {
              id: args.id,
              title: "Review implementation",
              history: [],
              busy: false,
              waiting: false,
              thread_of: parent,
              project: bot.id,
              provider: "",
              model: "",
              models: [],
              permission: "allow_safe",
            };
          case "complete_task":
            complete = true;
            return null;
          case "get_app_info":
            return info;
          case "schedules":
            return { schedules: [], runs: [] };
          default:
            return [];
        }
      },
    },
    event: { listen: async () => () => {}, emitTo: async () => {} },
  },
});

const { createRoot } = await import("react-dom/client");
const { useState, StrictMode } = await import("react");
const { BotTasks } = await import("../../src/components/bots/BotTasks");
const { ChatTab } = await import("../../src/components/side/ChatTab");
const { TipProvider } = await import("../../src/components/ui/tip");
const { useApp } = await import("../../src/store/app");
const { applyUi } = await import("../../src/store/ui");
applyUi();
useApp.setState({ bots: [bot], projects: [bot] });

function Fixture() {
  const [visible, setVisible] = useState(true);
  return (
    <TipProvider>
      <div className="flex h-screen flex-col bg-bg font-ui text-text">
        <button type="button" onClick={() => setVisible(!visible)}>
          {visible ? "Hide task views" : "Show task views"}
        </button>
        {visible && (
          <div className="flex min-h-0 flex-1">
            <section aria-label="Task list" className="w-[360px] shrink-0 overflow-auto border-r border-border">
              <BotTasks b={bot} />
            </section>
            <section aria-label="Task chat" className="flex min-w-0 flex-1 flex-col">
              <ChatTab id="demo-task" />
            </section>
          </div>
        )}
      </div>
    </TipProvider>
  );
}
createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <Fixture />
  </StrictMode>,
);
