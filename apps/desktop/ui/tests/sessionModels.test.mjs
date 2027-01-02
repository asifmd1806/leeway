import assert from "node:assert/strict";
import { beforeEach, test } from "node:test";
import { refreshSessionModels, showOpened, useApp, onEvent, saveSettings } from "../src/store/app/index.ts";
import { backend } from "./support/backend.mjs";

const model = (provider, id, name) => ({ value: `${provider}/${id}`, provider, model: id, ...(name ? { name } : {}) });
const base = model("old", "base");
const first = model("fresh", "org/new", "New Model");
const second = model("fresh", "org/second", "Second");
const task = () => new Promise((r) => setTimeout(r, 0));

beforeEach(() => {
  backend.reset();
  useApp.setState({
    worker: 10, sessionId: "existing", models: [base], model: { provider: "old", model: "base" },
    modelsLoading: false, modelsError: false, draft: "unsent", perm: "ask", permOwn: true, busy: false,
  });
  backend.answer("session_model_choices", { worker: 10, models: [base, first, second] });
});

test("settings save refreshes active choices but never changes selection, worker, transcript, or draft", async () => {
  backend.answer("save_settings", { settings: { session: {}, permissions: "auto" } });
  backend.answer("list_sessions", []);
  await saveSettings({}, {});
  await task();
  const s = useApp.getState();
  assert.deepEqual(s.models, [base, first, second]);
  assert.deepEqual(s.model, { provider: "old", model: "base" });
  assert.equal(s.worker, 10);
  assert.equal(s.draft, "unsent");
  assert.equal(s.perm, "ask");
  assert.equal(backend.sent("resume_session").length, 0);
  assert.equal(backend.sent("set_model").length, 0);
});

test("unlisting the selected model keeps its identity and display, with new choices", async () => {
  useApp.setState({ model: { provider: "fresh", model: "org/new" }, models: [first, base] });
  backend.answer("session_model_choices", { worker: 10, models: [base, second] });
  await refreshSessionModels();
  assert.deepEqual(useApp.getState().models, [{ ...first, unlisted: true }, base, second]);
  assert.deepEqual(useApp.getState().model, { provider: "fresh", model: "org/new" });
  assert.equal(useApp.getState().modelsError, false);
});

test("worker change and late or mismatched replies cannot overwrite another host or session", async () => {
  let resolve;
  backend.answer("session_model_choices", () => new Promise((r) => (resolve = r)));
  const old = refreshSessionModels();
  useApp.setState({ worker: 11, sessionId: "remote", models: [second], model: { provider: "fresh", model: "org/second" } });
  backend.answer("session_model_choices", { worker: 11, models: [second] });
  await refreshSessionModels();
  resolve({ worker: 10, models: [first] });
  await old;
  assert.deepEqual(useApp.getState().models, [second]);
  backend.answer("session_model_choices", { worker: 10, models: [first] });
  await refreshSessionModels();
  assert.deepEqual(useApp.getState().models, [second]);
  assert.equal(useApp.getState().modelsError, true);
});

test("offline host error preserves current catalog state and never tries this computer's global catalog", async () => {
  backend.answer("session_model_choices", () => Promise.reject(Error("Remote host isn't connected")));
  await refreshSessionModels();
  assert.deepEqual(useApp.getState().models, [base]);
  assert.equal(useApp.getState().modelsError, true);
  assert.equal(useApp.getState().modelsLoading, false);
  assert.equal(backend.sent("configured_models").length, 0);
  // A settings synchronization completion or the next menu open refreshes again.
  backend.answer("session_model_choices", { worker: 10, models: [base, first] });
  onEvent({ kind: "session_models_changed" });
  await task();
  assert.deepEqual(useApp.getState().models, [base, first]);
  assert.equal(useApp.getState().modelsError, false);
});

test("a newer same-worker catalog response wins even if the earlier save refresh lands last", async () => {
  let resolve;
  backend.answer("session_model_choices", () => new Promise((r) => (resolve = r)));
  const old = refreshSessionModels();
  backend.answer("session_model_choices", { worker: 10, models: [base, second] });
  await refreshSessionModels();
  resolve({ worker: 10, models: [base, first] });
  await old;
  assert.deepEqual(useApp.getState().models, [base, second]);
});

test("a reconnect snapshot of the same worker invalidates an older pending catalog refresh", async () => {
  let resolve;
  backend.answer("session_model_choices", () => new Promise((r) => (resolve = r)));
  backend.answer("list_sessions", []);
  const pending = refreshSessionModels();
  showOpened({
    worker: 10, session_id: "existing", workdir: "/fixture",
    provider: "old", model: "base", permission: "ask", models: [base, second],
  });
  resolve({ worker: 10, models: [base, first] });
  await pending;
  assert.deepEqual(useApp.getState().models, [base, second]);
  assert.equal(useApp.getState().modelsLoading, false);
});
