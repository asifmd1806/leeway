// Actual Island and voice store against a synthetic voice backend; no mic or provider.
import "../../src/styles/index.css";
import type { Bot, VoiceLive } from "../../src/lib/types";
const atlas: Bot = {
  id: "atlas", name: "Atlas", kind: "bot", purpose: "Coordinate projects",
  picture: { kind: "icon", name: "avatar-atlas" },
  workdir: { kind: "local", path: "/demo" }, sources: [],
  pinned: false, archived: false, chats: 1, archived_chats: 0, last_active: 0,
  permissions: "allow_safe", paused: false, primary: true, chat: "chat-atlas", dismissed: [],
};
const listeners = new Map<string, (event: { payload: unknown }) => void>();
let voice: VoiceLive = { active: false };
let stops = 0;
let hushes = 0;
const sizes: unknown[] = [];
Object.assign(window, {
  fixtureStart: (style = "notch", place = "top-centre") => {
    voice = { active: true, session: "chat-atlas", connecting: true };
    listeners.get("leeway://talk-island")?.({ payload: { bot: atlas.id, style, place } });
  },
  fixtureVoice: (next: Partial<VoiceLive>) => { voice = { ...voice, ...next }; },
  fixtureCalls: () => ({ stops, hushes, sizes }),
  __TAURI__: {
    core: {
      invoke: async (command: string, payload: { cmd?: string; width?: number; height?: number }) => {
        const cmd = command === "call" ? payload.cmd : command;
        switch (cmd) {
          case "list_bots": return [atlas];
          case "voice_start": return { session: "chat-atlas" };
          case "voice_poll": return voice;
          case "voice_stop": stops++; voice.active = false; return null;
          case "voice_hush": hushes++; return null;
          case "island_fit": sizes.push(payload); return null;
          default: return null;
        }
      },
    },
    event: { listen: async (name: string, cb: (event: { payload: unknown }) => void) => {
      listeners.set(name, cb); return () => listeners.delete(name);
    }, emitTo: async () => {} },
  },
});
const { createRoot } = await import("react-dom/client");
const { Island } = await import("../../src/components/talk/Island");
createRoot(document.getElementById("root")!).render(<Island />);
