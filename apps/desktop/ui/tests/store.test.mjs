// The window's store as the backend's events drive it: the transcript, the activity line and whether a turn runs.
import assert from "node:assert/strict";
import { beforeEach, test } from "node:test";
import {
  openSpacePrimary,
  newChatInSpace,
  newChatIn,
  resume,
  setPermission,
  showOpened,
} from "../src/store/app/chat.ts";
import { historyItems, resetStream } from "../src/store/app/transcript.ts";
import { railConversations, railPage } from "../src/store/app/layout.ts";
import { answerApproval, onEvent, useApp } from "../src/store/app/index.ts";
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

test("a tool call is recorded once and finished by its result", () => {
  send({ kind: "model_call" });
  send({ kind: "tool_start", name: "bash", args: { command: "npm test" } });
  assert.equal(useApp.getState().waiting, "Running tests");
  assert.deepEqual(items(), [
    {
      kind: "tool",
      level: "normal",
      name: "bash",
      args: { command: "npm test" },
      output: undefined,
      ok: false,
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
  assert.equal(useApp.getState().waiting, "Running commands");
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

test("typed outcome distinguishes a sandbox block from a successful process and survives history", () => {
  send({ kind: "tool_start", name: "bash", args: { command: "x" }, call_id: "one" });
  send({ kind: "tool_end", name: "bash", ok: true, outcome: "blocked", output: "sandbox blocked", call_id: "one" });
  assert.equal(items()[0].outcome, "blocked");
  assert.equal(items()[0].ok, false);
  const [blocked, legacy, success] = historyItems([
    { kind: "tool", name: "bash", outcome: "blocked", output: "sandbox blocked", call_id: "one" },
    { kind: "tool", name: "bash", output: "arbitrary output" },
    { kind: "tool", name: "bash", outcome: "succeeded", output: "", call_id: "two" },
  ]);
  assert.equal(blocked.outcome, "blocked");
  assert.equal(legacy.outcome, "unknown");
  assert.equal(legacy.ok, false);
  assert.equal(success.ok, true);
});
test("approval renders the effective checked input and an interrupted tool stays unknown", () => {
  send({ kind: "tool_start", name: "bash", args: { command: "original" }, call_id: "one" });
  send({ kind: "approval", tool: "bash", args: { command: "effective" }, reason: "permission" });
  assert.equal(items()[0].args.command, "effective");
  send({ kind: "turn_end", ok: false, status: "interrupted", summary: "" });
  assert.equal(items()[0].outcome, "unknown");
  assert.equal(items()[0].waiting, false);
});

test("a rejected approval response does not hide the active question", async () => {
  send({ kind: "tool_start", name: "bash", args: { command: "effective" }, call_id: "one" });
  send({ kind: "approval", tool: "bash", args: { command: "effective" }, reason: "permission" });
  backend.answer("answer_approval", false);
  const id = useApp.getState().items[0].id;
  await answerApproval(id, true);
  assert.equal(items()[0].waiting, true);
  assert.equal(items()[0].approvalPending, false);
  backend.answer("answer_approval", true);
  await answerApproval(id, true);
  assert.equal(items()[0].waiting, true);
  assert.equal(items()[0].approvalPending, true);
  send({ kind: "approval_done" });
  assert.equal(items()[0].waiting, false);
});
test("a typed result closes the active approval with no legacy call id instead of duplicating", () => {
  send({ kind: "approval", tool: "bash", args: { command: "effective" }, reason: "permission" });
  send({ kind: "tool_end", name: "bash", call_id: "one", ok: true, outcome: "succeeded", output: "" });
  assert.equal(items().length, 1);
  assert.equal(items()[0].callId, "one");
  assert.equal(items()[0].outcome, "succeeded");
});

test("an older live host's partial sandbox block cannot appear successful", () => {
  send({ kind: "tool_start", name: "bash", args: { command: "x" } });
  send({ kind: "tool_end", name: "bash", ok: true, output: "output\n[sandbox] blocked: path" });
  assert.equal(items()[0].outcome, "blocked");
  assert.equal(items()[0].ok, false);
});

test("reopened approval selects the exact call among same-name queued calls", () => {
  showOpened({
    worker: 0,
    session_id: "queued",
    title: "Queued",
    provider: "fixture",
    model: "m",
    workdir: "/tmp/fixture",
    busy: true,
    history: [
      { kind: "user", text: "do both" },
      { kind: "tool", name: "bash", call_id: "first", args: { command: "one" }, outcome: "unknown" },
      { kind: "tool", name: "bash", call_id: "second", args: { command: "two" }, outcome: "unknown" },
    ],
    asking: { tool: "bash", call_id: "first", args: { command: "approved one" } },
  });
  let calls = items().filter((it) => it.kind === "tool");
  assert.equal(calls.length, 2);
  assert.equal(calls[0].waiting, true);
  assert.equal(calls[0].args.command, "approved one");
  assert.equal(calls[1].waiting, false);
  send({ kind: "approval_done" });
  send({ kind: "tool_end", name: "bash", call_id: "first", ok: true, outcome: "succeeded", output: "one done" });
  send({ kind: "tool_start", name: "bash", call_id: "second", args: { command: "two" } });
  send({ kind: "tool_end", name: "bash", call_id: "second", ok: false, outcome: "blocked", output: "blocked" });
  calls = items().filter((it) => it.kind === "tool");
  assert.equal(calls.length, 2);
  assert.deepEqual(
    calls.map((it) => it.outcome),
    ["succeeded", "blocked"],
  );
});

test("a stale approval_done for another call cannot dismiss the current approval", () => {
  send({ kind: "tool_start", name: "bash", args: {}, call_id: "one" });
  send({ kind: "approval", tool: "bash", call_id: "one", args: {} });
  send({ kind: "approval_done", call_id: "one" });
  send({ kind: "tool_end", name: "bash", call_id: "one", ok: true, outcome: "succeeded", output: "" });
  send({ kind: "tool_start", name: "bash", args: {}, call_id: "two" });
  send({ kind: "approval", tool: "bash", call_id: "two", args: {} });
  send({ kind: "approval_done", call_id: "one" });
  assert.equal(items()[1].waiting, true);
  send({ kind: "approval_done", call_id: "two" });
  assert.equal(items()[1].waiting, false);
});

test("provider call IDs reused in separate model responses within one turn do not hide approval or overwrite cards", async () => {
  send({ kind: "model_call", turn: 1 });
  send({ kind: "tool_start", name: "bash", call_id: "call_0", args: { command: "first" } });
  send({ kind: "approval", tool: "bash", call_id: "call_0", approval_id: "request-first", args: { command: "first" } });
  send({ kind: "approval_done", call_id: "call_0", approval_id: "request-first" });
  send({ kind: "tool_end", name: "bash", call_id: "call_0", ok: true, outcome: "succeeded", output: "first result" });
  send({ kind: "model_call", turn: 2 });
  send({ kind: "tool_start", name: "bash", call_id: "call_0", args: { command: "second" } });
  send({
    kind: "approval",
    tool: "bash",
    call_id: "call_0",
    approval_id: "request-second",
    args: { command: "second" },
  });
  assert.equal(items().length, 2);
  assert.equal(items()[0].outcome, "succeeded");
  assert.equal(items()[1].waiting, true);
  assert.equal(items()[1].args.command, "second");
  send({ kind: "approval_done", call_id: "call_0", approval_id: "request-first" });
  assert.equal(items()[1].waiting, true);
  backend.answer("answer_approval", true);
  await answerApproval(useApp.getState().items[1].id, false);
  assert.equal(items()[1].approvalPending, true);
  send({ kind: "approval_done", call_id: "call_0", approval_id: "request-second" });
  send({ kind: "tool_end", name: "bash", call_id: "call_0", ok: false, outcome: "declined", output: "declined" });
  assert.deepEqual(
    items().map((it) => [it.outcome, it.output]),
    [
      ["succeeded", "first result"],
      ["declined", "declined"],
    ],
  );
});

test("a replayed model_call notification does not erase an active approval namespace", () => {
  send({ kind: "model_call", turn: 9 });
  send({ kind: "tool_start", name: "bash", call_id: "call_0", args: {} });
  send({ kind: "approval", tool: "bash", call_id: "call_0", approval_id: "request" });
  send({ kind: "model_call", turn: 9 });
  assert.equal(items().length, 1);
  assert.equal(items()[0].waiting, true);
});

test("reopening while a later response is already running excludes completed reused history IDs", () => {
  showOpened({
    worker: 0,
    session_id: "later-model",
    title: "Later",
    provider: "fixture",
    model: "m",
    workdir: "/tmp/fixture",
    busy: true,
    history: [
      { kind: "user", text: "do both" },
      {
        kind: "tool",
        name: "bash",
        call_id: "call_0",
        outcome: "succeeded",
        output: "first result",
        args: { command: "first" },
      },
    ],
    doing: { response_turn: 8 },
  });
  // The model_call notification preceded reopening. No fresh event is required to start/approve this call.
  send({ kind: "tool_start", name: "bash", call_id: "call_0", args: { command: "second" } });
  send({ kind: "approval", tool: "bash", call_id: "call_0", approval_id: "new-request", args: { command: "second" } });
  let calls = items().filter((it) => it.kind === "tool");
  assert.equal(calls.length, 2);
  assert.equal(calls[0].output, "first result");
  assert.equal(calls[1].waiting, true);
  // Replaying the current response notification cannot evict the active waiting record.
  send({ kind: "model_call", turn: 8 });
  assert.equal(items().filter((it) => it.kind === "tool")[1].waiting, true);
  send({ kind: "approval_done", call_id: "call_0", approval_id: "new-request" });
  send({
    kind: "tool_end",
    name: "bash",
    call_id: "call_0",
    ok: false,
    outcome: "declined",
    output: "second declined",
  });
  calls = items().filter((it) => it.kind === "tool");
  assert.deepEqual(
    calls.map((it) => it.outcome),
    ["succeeded", "declined"],
  );
});
test("reopening during a later active tool absent from the saved history uses actual Doing metadata", () => {
  showOpened({
    worker: 0,
    session_id: "later-tool",
    title: "Later",
    provider: "fixture",
    model: "m",
    workdir: "/tmp/fixture",
    busy: true,
    history: [
      { kind: "user", text: "do both" },
      { kind: "tool", name: "bash", call_id: "call_0", outcome: "succeeded", output: "first" },
    ],
    doing: { tool: "bash", call_id: "call_0", response_turn: 9, args: { command: "second" } },
  });
  assert.equal(items().filter((it) => it.kind === "tool")[1].args.command, "second");
  send({ kind: "tool_end", name: "bash", call_id: "call_0", ok: true, outcome: "succeeded", output: "second" });
  assert.deepEqual(
    items()
      .filter((it) => it.kind === "tool")
      .map((it) => it.output),
    ["first", "second"],
  );
});
test("reopening reattaches only actual pending history records, never completed same-ID entries", () => {
  showOpened({
    worker: 0,
    session_id: "pending",
    title: "Pending",
    provider: "fixture",
    model: "m",
    workdir: "/tmp/fixture",
    busy: true,
    history: [
      { kind: "user", text: "do both" },
      { kind: "tool", name: "bash", call_id: "call_0", outcome: "succeeded", output: "first" },
      { kind: "tool", name: "bash", call_id: "call_0", outcome: "unknown", args: { command: "second" } },
    ],
    doing: { tool: "bash", call_id: "call_0", response_turn: 10 },
    asking: { tool: "bash", call_id: "call_0", approval_id: "pending-second", args: { command: "second" } },
  });
  const calls = items().filter((it) => it.kind === "tool");
  assert.equal(calls.length, 2);
  assert.equal(calls[0].waiting, false);
  assert.equal(calls[1].waiting, true);
  send({ kind: "approval_done", call_id: "call_0", approval_id: "pending-second" });
  send({ kind: "tool_end", name: "bash", call_id: "call_0", ok: true, outcome: "succeeded", output: "second" });
  assert.deepEqual(
    items()
      .filter((it) => it.kind === "tool")
      .map((it) => it.output),
    ["first", "second"],
  );
});

test("a live history refresh preserves the outstanding effective approval and excludes earlier completed ID", () => {
  send({ kind: "model_call", turn: 11 });
  send({ kind: "tool_start", name: "bash", call_id: "call_0", args: { command: "effective" } });
  send({
    kind: "approval",
    tool: "bash",
    call_id: "call_0",
    approval_id: "request",
    args: { command: "effective" },
    reason: "scope",
  });
  send({
    kind: "history",
    entries: [
      { kind: "user", text: "both" },
      { kind: "tool", name: "bash", call_id: "call_0", outcome: "succeeded", output: "first" },
      { kind: "tool", name: "bash", call_id: "call_0", outcome: "unknown", args: { command: "old" } },
    ],
  });
  const calls = items().filter((it) => it.kind === "tool");
  assert.equal(calls.length, 2);
  assert.equal(calls[0].output, "first");
  assert.equal(calls[1].args.command, "effective");
  assert.equal(calls[1].approvalId, "request");
  assert.equal(calls[1].waiting, true);
});

test("steering during a real response does not split a running tool or lose its arguments", () => {
  send({ kind: "model_call", turn: 21 });
  send({ kind: "tool_start", name: "bash", call_id: "call_0", args: { command: "run test" } });
  send({ kind: "sent", text: "Please also check edge cases" });
  send({ kind: "tool_end", name: "bash", call_id: "call_0", ok: true, outcome: "succeeded", output: "done" });
  const calls = items().filter((it) => it.kind === "tool");
  assert.equal(calls.length, 1);
  assert.equal(calls[0].args.command, "run test");
  assert.equal(calls[0].outcome, "succeeded");
});
test("steering while an approval waits does not leave the completed approval visible", () => {
  send({ kind: "model_call", turn: 22 });
  send({ kind: "tool_start", name: "bash", call_id: "call_0", args: { command: "touch file" } });
  send({
    kind: "approval",
    tool: "bash",
    call_id: "call_0",
    approval_id: "approval-one",
    args: { command: "touch file" },
  });
  send({ kind: "sent", text: "Use the working folder" });
  send({ kind: "approval_done", call_id: "call_0", approval_id: "approval-one" });
  send({ kind: "tool_end", name: "bash", call_id: "call_0", ok: false, outcome: "declined", output: "declined" });
  const calls = items().filter((it) => it.kind === "tool");
  assert.equal(calls.length, 1);
  assert.equal(calls[0].waiting, false);
  assert.equal(calls[0].outcome, "declined");
});
test("reopening a pending approval appearing before a steering message reuses its original card", () => {
  showOpened({
    worker: 0,
    session_id: "steered",
    title: "Steered",
    provider: "fixture",
    model: "m",
    workdir: "/tmp/fixture",
    busy: true,
    history: [
      { kind: "user", text: "start" },
      { kind: "tool", name: "bash", call_id: "call_0", outcome: "unknown", args: { command: "run" } },
      { kind: "user", text: "steer" },
    ],
    doing: { tool: "bash", call_id: "call_0", response_turn: 23 },
    asking: { tool: "bash", call_id: "call_0", approval_id: "pending", args: { command: "run" } },
  });
  let calls = items().filter((it) => it.kind === "tool");
  assert.equal(calls.length, 1);
  assert.equal(calls[0].waiting, true);
  send({ kind: "approval_done", call_id: "call_0", approval_id: "pending" });
  send({ kind: "tool_end", name: "bash", call_id: "call_0", ok: true, outcome: "succeeded", output: "done" });
  calls = items().filter((it) => it.kind === "tool");
  assert.equal(calls.length, 1);
  assert.equal(calls[0].outcome, "succeeded");
});

test("a replayed ToolStart cannot overwrite the effective input or hide the active approval", () => {
  send({ kind: "model_call", turn: 31 });
  send({ kind: "tool_start", name: "bash", call_id: "call_0", args: { command: "original" } });
  send({
    kind: "approval",
    tool: "bash",
    call_id: "call_0",
    approval_id: "actual",
    args: { command: "effective" },
    reason: "scope",
  });
  send({ kind: "tool_start", name: "bash", call_id: "call_0", args: { command: "original" } });
  const calls = items().filter((it) => it.kind === "tool");
  assert.equal(calls.length, 1);
  assert.equal(calls[0].waiting, true);
  assert.equal(calls[0].args.command, "effective");
});
