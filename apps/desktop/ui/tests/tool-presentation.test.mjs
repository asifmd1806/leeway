import { test } from "node:test";
import assert from "node:assert/strict";
import {
  toolLayout,
  toolOutcome,
  attention,
  toolTitle,
  toolHeadline,
  toolDetail,
  toolArgsText,
  safeToolText,
  isReceipt,
} from "../src/lib/toolPresentation.ts";

const tool = (id, name, outcome, args = {}, extra = {}) => ({
  id,
  kind: "tool",
  level: "normal",
  name,
  done: !!outcome,
  waiting: false,
  ok: outcome === "succeeded",
  outcome,
  args,
  ...extra,
});
const user = (id) => ({ id, kind: "user", level: "normal", text: "Task" });
const reply = (id) => ({ id, kind: "assistant", level: "normal", text: "Done" });

test("each turn has a single collapsed execution record including hidden routine calls", () => {
  const calls = [
    user(1),
    tool(2, "find_skills", "succeeded"),
    tool(3, "update_plan", "succeeded"),
    reply(4),
    tool(5, "bash", "succeeded", { command: "browser snapshot" }),
    tool(6, "artifact_read", "succeeded"),
    reply(7),
    user(8),
    tool(9, "search_tools", "succeeded"),
    reply(10),
  ];
  const normal = toolLayout(calls, "normal", null);
  assert.deepEqual(
    normal.filter((b) => b.kind === "group").map((b) => b.tools.map((t) => t.id)),
    [[2, 3, 5, 6], [9]],
  );
  assert.deepEqual(
    normal.filter((b) => b.kind === "item").map((b) => b.item.id),
    [1, 4, 7, 8, 10],
  );
  assert.deepEqual(
    toolLayout(calls, "focused", null)
      .filter((b) => b.kind === "item")
      .map((b) => b.item.id),
    [1, 7, 8, 10],
  );
  assert.equal(toolLayout(calls, "verbose", null).length, calls.length);
});
test("all detail levels preserve attention even for quiet plan/canvas operations", () => {
  const issue = [
    user(1),
    tool(2, "update_plan", "failed"),
    tool(3, "canvas_edit", "blocked"),
    tool(4, "artifact_read", "declined"),
    tool(5, "load_skill", "not_run"),
    tool(6, "bash", "cancelled"),
    tool(7, "find_skills", undefined, {}, { waiting: true }),
    reply(8),
  ];
  for (const detail of ["focused", "normal", "thinking", "verbose"]) {
    const shown = toolLayout(issue, detail, null)
      .filter((b) => b.kind === "item")
      .map((b) => b.item.id);
    for (const id of [2, 3, 4, 5, 6, 7]) assert.ok(shown.includes(id), `${detail} hides ${id}`);
  }
});
test("ambiguous historic calls never become success and old safety stops remain visible", () => {
  const old = tool(1, "bash", "unknown", {}, { output: "some ordinary log" });
  assert.equal(toolOutcome(old), "unknown");
  assert.equal(attention(old), false);
  assert.equal(attention({ ...old, output: "bash: blocked by hook: Stopped: outside scope" }), true);
  assert.equal(attention({ ...old, output: "[sandbox] blocked: file" }), true);
});
test("only known test commands and verified artifact receipts surface as outcomes", () => {
  assert.equal(isReceipt(tool(1, "bash", "succeeded", { command: "npm test" })), true);
  assert.equal(toolTitle("bash", { command: "npm test" }), "Test command");
  assert.equal(isReceipt(tool(2, "bash", "succeeded", { command: "npm test; curl whatever" })), false);
  assert.equal(isReceipt(tool(3, "unknown__write", "succeeded")), false);
  assert.equal(isReceipt(tool(4, "artifact_save", "succeeded")), false);
  assert.equal(
    isReceipt(tool(5, "artifact_save", "succeeded", {}, { evidence: { kind: "artifact", id: "a1" } })),
    true,
  );
  assert.equal(toolArgsText({ command: "echo once", description: "purpose" }).match(/echo once/g).length, 1);
});
test("a delegation report supersedes the redundant visible start receipt, not its execution record", () => {
  const started = tool(2, "start_thread", "succeeded", {}, { evidence: { kind: "thread", id: "t" } });
  const report = { id: 4, kind: "report", level: "normal", thread: "t", first: true, text: "Result" };
  const blocks = toolLayout([user(1), started, reply(3), report], "normal", null);
  assert.equal(
    blocks.some((b) => b.kind === "item" && b.item.id === 2),
    false,
  );
  assert.equal(blocks.find((b) => b.kind === "group").tools[0].id, 2);
});

test("legacy checked routine proposals are still actionable without calling the outcome successful", () => {
  const proposal = tool(
    2,
    "suggest_routine",
    "unknown",
    { name: "Weekly report" },
    { evidence: { kind: "routine_proposal" } },
  );
  assert.equal(isReceipt(proposal), true);
  assert.equal(toolOutcome(proposal), "unknown");
  assert.equal(
    toolLayout([user(1), proposal], "focused", null).some((b) => b.kind === "item" && b.item.id === 2),
    true,
  );
});
test("internal thread messages and repeated canvas edits are only execution details", () => {
  const a = { kind: "artifact", id: "a" };
  const calls = [
    user(1),
    tool(2, "message_thread", "succeeded"),
    tool(3, "notify", "succeeded"),
    tool(4, "canvas_write", "succeeded", {}, { evidence: a }),
    tool(5, "canvas_edit", "succeeded", {}, { evidence: a }),
    tool(6, "canvas_write", "succeeded", {}, { evidence: a }),
    reply(7),
  ];
  const shown = toolLayout(calls, "normal", null)
    .filter((b) => b.kind === "item")
    .map((b) => b.item.id);
  assert.deepEqual(shown, [1, 6, 7]);
});

test("legacy mixed-version payloads redact common credentials while preserving action target", () => {
  const payload = toolArgsText({
    command: "curl -H 'Authorization: Bearer private-token' https://example.com/path",
    nested: { password: "tiny", url: "https://user:secret@host/repo" },
  });
  assert.ok(!payload.includes("private-token") && !payload.includes("tiny") && !payload.includes("user:secret"));
  assert.ok(payload.includes("https://example.com/path") && payload.includes("host/repo"));
  assert.ok(!safeToolText("TOKEN=abc password=de").includes("abc"));
});

test("headlines lead with factual result and don't invent passing tests from arbitrary overrides", () => {
  assert.equal(toolHeadline(tool(1, "bash", "succeeded", { command: "npm test" })), "Tests passed");
  assert.equal(toolHeadline(tool(2, "run_tests", "failed")), "Test run failed");
  assert.equal(toolHeadline(tool(3, "run_tests", "succeeded", { command: "echo fake\nexit 0" })), "Test run completed");
  assert.equal(toolHeadline(tool(7, "bash", "succeeded", { command: "cargo test --no-run" })), "Test run completed");
  assert.equal(toolHeadline(tool(4, "bash", "succeeded", { command: "cat src/main.rs" })), "Command completed");
  assert.equal(toolHeadline(tool(5, "mcp__write", "blocked")), "Connected tool blocked");
  assert.equal(toolHeadline(tool(6, "bash", "unknown")), "Command result unavailable");
});
test("compact result keeps a readable command once, shows only primary args, and raw retains full sanitized output", () => {
  const t = tool(
    1,
    "run_tests",
    "failed",
    { command: "cargo test", timeout_s: 30, raw: "extra" },
    { output: "$ cargo test\nexit 1\nfailed: test_case" },
  );
  const d = toolDetail(t);
  assert.equal(d.command, "cargo test");
  assert.equal(d.result, "exit 1\nfailed: test_case");
  assert.equal(d.raw, "$ cargo test\nexit 1\nfailed: test_case");
  assert.equal(d.fields.length, 0);
  const approval = toolDetail(
    {
      ...t,
      args: { command: "cargo test", timeout_s: 30, scope: "workspace", credentials: { password: "secret-value" } },
    },
    true,
  );
  assert.deepEqual(
    approval.fields.map((x) => x.label),
    ["timeout s", "scope", "credentials"],
  );
  assert.ok(!approval.fields[2].value.includes("secret-value"));
  const connector = toolDetail(
    tool(2, "mcp__search", "succeeded", { query: "status", token: "private" }, { output: "TOKEN=private\nresult" }),
  );
  assert.deepEqual(connector.fields, [{ label: "query", value: "status" }]);
  assert.ok(!connector.raw.includes("private"));
});

test("legacy JSON output and unusual approval inputs remain reviewable and masked", () => {
  const t = tool(1, "mcp__request", "succeeded", {}, { output: '{"password":"secret","status":"done"}' });
  assert.ok(!toolDetail(t).raw.includes('"secret"'));
  assert.ok(toolDetail(t).raw.includes('"done"'));
  assert.deepEqual(toolDetail({ ...t, args: ["target", "TOKEN=private"] }, true).fields, [
    { label: "input", value: '[\n  "target",\n  "TOKEN=[redacted]"\n]' },
  ]);
});
