// The window's store as the backend's events drive it: the transcript, the activity line and whether a turn runs.
import assert from "node:assert/strict";
import { beforeEach, test } from "node:test";
import { resetStream } from "../src/store/app/transcript.ts";
import { onEvent, useApp } from "../src/store/app/index.ts";
import { backend } from "./support/backend.mjs";

const frame = () => new Promise((res) => setTimeout(res, 5));
const items = () => useApp.getState().items.map(({ id, ...rest }) => rest);
const send = (ev) => onEvent({ worker: 0, ...ev });

beforeEach(() => {
  resetStream();
  backend.reset();
  backend.answer("list_sessions", []);
  useApp.setState({ worker: 0, items: [], busy: false, waiting: null, plan: null, sessionId: null });
});

test("streamed text shows as it comes and the reply replaces it", async () => {
  send({ kind: "model_call" });
  assert.equal(useApp.getState().busy, true);
  assert.equal(useApp.getState().waiting, "Waiting for the model");
  send({ kind: "delta", text: "Hel" });
  send({ kind: "delta", text: "lo" });
  await frame();
  assert.deepEqual(items(), [{ kind: "assistant", text: "Hello", level: "normal", streaming: true }]);
  assert.equal(useApp.getState().waiting, null);
  send({ kind: "assistant", text: "Hello there." });
  assert.deepEqual(items(), [{ kind: "assistant", text: "Hello there.", level: "normal", streaming: false }]);
  send({ kind: "turn_end", ok: true, status: "done", summary: "" });
  assert.equal(useApp.getState().busy, false);
});

test("thinking shows as its own block, and one with nothing readable is dropped", async () => {
  send({ kind: "model_call" });
  send({ kind: "delta", text: "Looking at the tests", reasoning: true });
  assert.equal(useApp.getState().waiting, "Thinking");
  send({ kind: "delta", text: "Done." });
  await frame();
  assert.deepEqual(
    items().map((i) => [i.kind, i.text]),
    [
      ["reasoning", "Looking at the tests"],
      ["assistant", "Done."],
    ],
  );
  send({ kind: "delta", text: "  ", reasoning: true });
  send({ kind: "assistant", text: "Done." });
  assert.equal(items().filter((i) => i.kind === "reasoning").length, 1);
});

test("a tool call is one card, open while it runs and finished by its result", () => {
  send({ kind: "model_call" });
  send({ kind: "tool_start", name: "bash", args: { command: "npm test" } });
  assert.equal(useApp.getState().waiting, "Running npm test");
  assert.deepEqual(items(), [
    {
      kind: "tool",
      level: "normal",
      name: "bash",
      args: { command: "npm test" },
      output: undefined,
      ok: true,
      done: false,
      waiting: false,
    },
  ]);
  send({ kind: "tool_end", name: "bash", ok: false, output: "1 failed" });
  const [card] = items();
  assert.equal(items().length, 1);
  assert.equal(card.done, true);
  assert.equal(card.ok, false);
  assert.equal(card.output, "1 failed");
});

test("a question for the person goes under the tool's card, and the activity line comes back after", () => {
  send({ kind: "model_call" });
  send({ kind: "tool_start", name: "bash", args: { command: "rm -r build" } });
  send({ kind: "approval", tool: "bash", args: { command: "rm -r build" }, reason: "deletes files" });
  assert.equal(useApp.getState().waiting, "Waiting for your answer");
  assert.equal(items()[0].waiting, true);
  assert.equal(items()[0].reason, "deletes files");
  send({ kind: "approval_done" });
  assert.equal(items()[0].waiting, false);
  assert.equal(useApp.getState().waiting, "Running rm -r build");
});

test("a failed turn says why, and a stopped one says only that", () => {
  send({ kind: "model_call" });
  send({ kind: "turn_end", ok: false, status: "provider_error", summary: "the model's service is down" });
  send({ kind: "model_call" });
  send({ kind: "turn_end", ok: false, status: "interrupted", summary: "" });
  assert.deepEqual(
    items().map((i) => [i.kind, i.text]),
    [
      ["error", "provider_error: the model's service is down"],
      ["note", "Stopped."],
    ],
  );
  assert.equal(useApp.getState().busy, false);
});

test("an empty plan clears the plan", () => {
  const plan = { steps: [{ text: "Read the file", status: "done" }] };
  send({ kind: "plan", plan });
  assert.deepEqual(useApp.getState().plan, plan);
  send({ kind: "plan", plan: { steps: [] } });
  assert.equal(useApp.getState().plan, null);
});

test("events from a session that isn't open are left out", () => {
  onEvent({ kind: "assistant", worker: 7, text: "From another chat" });
  assert.deepEqual(items(), []);
});
