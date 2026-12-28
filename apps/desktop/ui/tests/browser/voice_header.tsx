// Actual header, composer and global Talk panel; no microphone or provider connection is used.
import "../../src/styles/index.css";
import type { Bot } from "../../src/lib/types";

const atlas: Bot = {
  id: "atlas",
  name: "Atlas",
  kind: "bot",
  purpose: "Coordinate project tasks",
  picture: { kind: "letter", tone: 0 },
  workdir: { kind: "local", path: "/demo" },
  sources: [],
  pinned: false,
  archived: false,
  chats: 1,
  archived_chats: 0,
  last_active: Date.now() / 1000,
  permissions: "allow_safe",
  paused: false,
  primary: true,
  chat: "chat-atlas",
  dismissed: [],
};
const remote: Bot = {
  ...atlas,
  id: "remote",
  name: "Remote",
  chat: "chat-remote",
  primary: false,
  workdir: { kind: "ssh", path: "/demo", host: "remote" },
};
const events = new Map<string, (event: { payload: unknown }) => void>();
const starts: string[] = [];
let stops = 0;
const phase = (value: string) => events.get("leeway://talk-state")?.({ payload: { bot: atlas.id, phase: value } });
Object.assign(window, {
  fixtureLive: () => phase("live"),
  fixtureCalls: () => ({ starts, stops }),
  __TAURI__: {
    core: {
      invoke: async (command: string, args: { cmd?: string; bot?: string }) => {
        const cmd = command === "call" ? args.cmd : command;
        if (cmd === "voice_status") return { listen: true };
        if (cmd === "talk_start") {
          starts.push(args.bot || "");
          phase("starting");
        }
        return [];
      },
    },
    event: {
      listen: async (name: string, cb: (event: { payload: unknown }) => void) => {
        events.set(name, cb);
        return () => events.delete(name);
      },
      emitTo: async (_target: string, name: string) => {
        if (name === "leeway://talk-stop") {
          stops++;
          phase("off");
        }
      },
    },
  },
});
const { createRoot } = await import("react-dom/client");
const { TitleBar } = await import("../../src/components/shell/TitleBar");
const { Composer } = await import("../../src/components/chat/Composer");
const { TalkPanel } = await import("../../src/components/talk/TalkPanel");
const { TipProvider } = await import("../../src/components/ui/tip");
const { useApp } = await import("../../src/store/app");
const { applyUi } = await import("../../src/store/ui");
applyUi();
useApp.setState({
  bots: [atlas, remote],
  projects: [atlas, remote],
  worker: 1,
  sessionId: atlas.chat,
  projectId: atlas.id,
  title: atlas.name,
  page: null,
});
createRoot(document.getElementById("root")!).render(
  <TipProvider>
    <div className="flex h-screen flex-col bg-bg font-ui text-text">
      <TitleBar />
      <div className="flex gap-2">
        <button
          type="button"
          onClick={() => useApp.setState({ sessionId: "task", threadOf: { id: "chat-atlas", exists: true } })}
        >
          Task fixture
        </button>
        <button
          type="button"
          onClick={() => useApp.setState({ sessionId: remote.chat, projectId: remote.id, threadOf: null })}
        >
          Remote fixture
        </button>
        <button
          type="button"
          onClick={() => useApp.setState({ sessionId: "project-chat", projectId: "project", threadOf: null })}
        >
          Project fixture
        </button>
        <button
          type="button"
          onClick={() => useApp.setState({ sessionId: atlas.chat, projectId: atlas.id, threadOf: null })}
        >
          Bot fixture
        </button>
      </div>
      <div className="flex-1">
        <TalkPanel />
      </div>
      <Composer />
    </div>
  </TipProvider>,
);
