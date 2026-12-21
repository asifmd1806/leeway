// Loaded before the tests (`node --import`): resolves the window's imports, and gives the code the little of the
// desktop app it reads when it loads. `backend` (tests/support/backend.mjs) stands in for the app's backend.
import { register } from "node:module";
import { backend } from "./backend.mjs";

register("./resolve.mjs", import.meta.url);

class MemoryStorage {
  #items = new Map();
  getItem(k) {
    return this.#items.has(k) ? this.#items.get(k) : null;
  }
  setItem(k, v) {
    this.#items.set(k, String(v));
  }
  removeItem(k) {
    this.#items.delete(k);
  }
  clear() {
    this.#items.clear();
  }
}

globalThis.window = globalThis;
const events = new EventTarget();
globalThis.addEventListener = events.addEventListener.bind(events);
globalThis.removeEventListener = events.removeEventListener.bind(events);
globalThis.dispatchEvent = events.dispatchEvent.bind(events);
const page = new EventTarget();
globalThis.document = Object.assign(page, {
  visibilityState: "visible",
  hidden: false,
  documentElement: {
    style: { setProperty() {}, removeProperty() {} },
    classList: { add() {}, remove() {}, toggle() {} },
    dataset: {},
  },
  cookie: "",
});
globalThis.localStorage = new MemoryStorage();
globalThis.sessionStorage = new MemoryStorage();
// The window paints once a frame; here a frame is the next turn of the event loop.
globalThis.requestAnimationFrame = (cb) => setTimeout(() => cb(performance.now()), 0);
globalThis.cancelAnimationFrame = (id) => clearTimeout(id);
// The app sends the backend's commands to Leeway's daemon through `call`; the stand-in answers them as the daemon would.
globalThis.__TAURI__ = {
  core: { invoke: (cmd, args) => (cmd === "call" ? backend.invoke(args.cmd, args.args) : backend.invoke(cmd, args)) },
  event: { listen: async () => () => undefined, emitTo: async () => undefined },
};
