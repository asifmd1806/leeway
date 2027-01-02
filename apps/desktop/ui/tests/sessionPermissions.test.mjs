import assert from "node:assert/strict";
import { beforeEach, test } from "node:test";
import { showOpened, setPermission } from "../src/store/app/chat.ts";
import { useApp, onEvent, saveSettings } from "../src/store/app/index.ts";
import { backend } from "./support/backend.mjs";

const opened = (worker, mode, own) => ({
  worker, session_id: `chat-${worker}`, workdir: "/fixture", provider: "fixture", model: "m",
  permission: mode, permission_own: own,
});

beforeEach(() => {
  backend.reset();
  backend.answer("list_sessions", []);
  backend.answer("session_model_choices", { worker: 10, models: [] });
  backend.answer("save_settings", { settings: { session: {}, permissions: "ask" } });
  showOpened(opened(10, "bypass", true));
});

test("a restored explicit permission survives unrelated settings saves", async () => {
  assert.equal(useApp.getState().permOwn, true);
  await saveSettings({}, {});
  assert.equal(useApp.getState().perm, "bypass");
  assert.equal(useApp.getState().permOwn, true);
  onEvent({ kind: "permission", worker: 10, mode: "ask", own: false });
  await saveSettings({}, {});
  assert.equal(useApp.getState().perm, "ask");
  assert.equal(useApp.getState().permOwn, false);
});

test("a policy event is scoped to its worker and invalidates a slower permission response", async () => {
  let finish;
  backend.answer("set_permission", () => new Promise((r) => { finish = r; }));
  const pending = setPermission("bypass");
  onEvent({ kind: "permission", worker: 99, mode: "auto", own: false });
  assert.equal(useApp.getState().perm, "bypass");
  onEvent({ kind: "permission", worker: 10, mode: "ask", own: false });
  finish("bypass");
  await pending;
  assert.equal(useApp.getState().perm, "ask");
  assert.equal(useApp.getState().permOwn, false);
});

test("opening another session rejects a late pick reply from the previous session", async () => {
  let finish;
  backend.answer("set_permission", () => new Promise((r) => { finish = r; }));
  const pending = setPermission("auto");
  showOpened(opened(11, "ask", false));
  finish("auto");
  await pending;
  assert.equal(useApp.getState().perm, "ask");
  assert.equal(useApp.getState().permOwn, false);
});
