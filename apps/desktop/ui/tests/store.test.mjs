// The window's store as the backend's events drive it: the transcript, the activity line and whether a turn runs.
import assert from "node:assert/strict";
import { beforeEach, test } from "node:test";
import { openSpacePrimary, newChatInSpace, newChatIn, resume, setPermission } from "../src/store/app/chat.ts";
import { resetStream } from "../src/store/app/transcript.ts";
import { railConversations, railPage } from "../src/store/app/layout.ts";
import { onEvent, useApp } from "../src/store/app/index.ts";
import { backend } from "./support/backend.mjs";

const frame = () => new Promise((res) => setTimeout(res, 5));
const items = () => useApp.getState().items.map(({ id, ...rest }) => rest);
const send = (ev) => onEvent({ worker: 0, ...ev });

beforeEach(() => {
  resetStream();
  backend.reset();
  backend.answer("list_sessions", []);
  backend.answer("list_spaces", []);
  backend.answer("list_projects", []);
  backend.answer("list_bots", []);
  backend.answer("list_sections", []);
  useApp.setState({
    worker: 0,
    items: [],
    busy: false,
    waiting: null,
    plan: null,
    sessionId: null,
    projectId: null,
    spaceId: null,
    spaces: [],
  });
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

test("reopening an idle Space Primary keeps the chosen permission, worker and draft", async () => {
  const id = "p-space";
  const primary = "primary-p-space";
  useApp.setState({
    worker: 42,
    busy: false,
    sessionId: primary,
    projectId: null,
    spaceId: id,
    spaces: [{ id, primary_session_id: primary }],
    page: { kind: "all" },
    sidebarOpen: false,
    collapsed: { [`space:${id}`]: true },
    perm: "bypass",
    permOwn: false,
    draft: "my unsent message",
  });
  backend.answer("set_permission", "ask");
  await setPermission("ask");
  // An erroneous replacement worker would use the machine-wide Bypass setting.
  backend.answer("open_space_primary", {
    worker: 43,
    session_id: primary,
    space: id,
    workdir: "/tmp/space",
    provider: "fixture",
    model: "m",
    permission: "bypass",
  });
  await openSpacePrimary(id);
  assert.deepEqual(backend.sent("open_space_primary"), []);
  const state = useApp.getState();
  assert.equal(state.worker, 42);
  assert.equal(state.perm, "ask");
  assert.equal(state.permOwn, true);
  assert.equal(state.draft, "my unsent message");
  assert.equal(state.page, null);
  assert.equal(state.sidebarOpen, true);
  assert.equal(state.collapsed[`space:${id}`], undefined);

  // Different session (or not materialized) still takes the real opening path.
  useApp.setState({ sessionId: "ordinary" });
  await openSpacePrimary(id);
  assert.deepEqual(backend.sent("open_space_primary"), [{ id }]);
  assert.equal(useApp.getState().worker, 43);
});

test("roster rail entries open their overview and ordinary Chats returns without losing the worker or draft", () => {
  useApp.setState({
    worker: 31,
    sessionId: null,
    projectId: null,
    spaceId: null,
    page: null,
    navigation: "conversations",
    sidebarOpen: false,
    draft: "unsent",
  });
  railPage("all");
  assert.deepEqual(useApp.getState().page, { kind: "all" });
  assert.equal(useApp.getState().navigation, "conversations");
  assert.equal(useApp.getState().sidebarOpen, true);
  railPage("all");
  assert.deepEqual(useApp.getState().page, { kind: "all" });
  railPage("bots");
  assert.deepEqual(useApp.getState().page, { kind: "bots" });
  assert.equal(useApp.getState().navigation, "conversations");
  railConversations();
  assert.equal(useApp.getState().page, null);
  assert.equal(useApp.getState().navigation, "conversations");
  assert.equal(useApp.getState().worker, 31);
  assert.equal(useApp.getState().draft, "unsent");
});

test("covering a retained Space chat with Bots and Scheduled does not replace its roster", async () => {
  useApp.setState({
    worker: 42,
    sessionId: "space-primary",
    projectId: null,
    spaceId: "space-id",
    navigation: "spaces",
    page: null,
    spaces: [{ id: "space-id" }],
    bots: [{ id: "bot-id" }],
    draft: "retained",
  });
  railPage("bots");
  railPage("scheduled");
  railPage("scheduled");
  assert.equal(useApp.getState().page, null);
  assert.equal(useApp.getState().navigation, "spaces");
  railPage("bots");
  await resume("space-primary");
  assert.equal(useApp.getState().page, null);
  assert.equal(useApp.getState().navigation, "spaces");
  assert.equal(useApp.getState().worker, 42);
  assert.equal(useApp.getState().draft, "retained");
});

test("new Space conversations send the distinct owner and do not adopt a legacy project", async () => {
  const id = "same-id";
  const opened = {
    worker: 44,
    session_id: "space-chat",
    space: id,
    workdir: "/tmp/space",
    provider: "fixture",
    model: "m",
    permission: "ask",
  };
  useApp.setState({ spaces: [{ id }], projects: [{ id, kind: "bot" }], bots: [{ id }], page: { kind: "all" } });
  backend.answer("new_session", opened);
  await newChatInSpace(id);
  assert.deepEqual(backend.sent("new_session"), [{ space: id }]);
  assert.equal(useApp.getState().spaceId, id);
  assert.equal(useApp.getState().projectId, null);
  assert.equal(useApp.getState().navigation, "spaces");
  backend.answer("new_session", { ...opened, session_id: "legacy-chat", space: null, project: id });
  await newChatIn(id);
  assert.deepEqual(backend.sent("new_session"), [{ space: id }, { project: id }]);
  assert.equal(useApp.getState().spaceId, null);
  assert.equal(useApp.getState().projectId, id);
});

test("Chats opens a standalone landing while preserving the retained workspace worker and draft", () => {
  useApp.setState({
    worker: 55,
    sessionId: "bot-chat",
    projectId: "bot",
    spaceId: null,
    bots: [{ id: "bot", chat: "bot-chat" }],
    navigation: "bots",
    page: null,
    draft: "unsent",
  });
  railConversations();
  assert.deepEqual(useApp.getState().page, { kind: "chats" });
  assert.equal(useApp.getState().worker, 55);
  assert.equal(useApp.getState().draft, "unsent");
  railPage("bots");
  assert.deepEqual(useApp.getState().page, { kind: "bots" });
});
