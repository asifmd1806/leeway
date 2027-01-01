import { test } from "node:test";
import assert from "node:assert/strict";
import {
  canMarkTaskDone,
  taskLabel,
  taskNeedsYou,
  taskOutcomeDetail,
  taskStand,
  tasksByStand,
  visibleTasks,
} from "../src/lib/botTasks.ts";

const task = (id, state, updated, complete = false) => ({
  id,
  title: id,
  state,
  started: updated,
  updated,
  complete,
  unread: 0,
});
const tasks = [
  task("Build", "starting", 1),
  task("Review", "done", 4),
  task("Deploy", "working", 2),
  task("Approve", "waiting", 6),
  task("Stop", "stopped", 3),
  task("Failed", "failed", 5),
  task("Published", "done", 7, true),
];

test("legacy threads keep the existing board state and manual resolution", () => {
  assert.equal(taskStand(tasks[0]), "working");
  assert.equal(taskStand(tasks[1]), "done");
  assert.equal(taskStand(tasks[6]), "complete");
  const columns = tasksByStand(visibleTasks(tasks, "", []));
  assert.deepEqual(
    columns.get("working").map((t) => t.id),
    ["Deploy", "Build"],
  );
  assert.deepEqual(
    columns.get("waiting").map((t) => t.id),
    ["Approve"],
  );
  assert.deepEqual(
    columns.get("done").map((t) => t.id),
    ["Review"],
  );
  assert.deepEqual(
    columns.get("complete").map((t) => t.id),
    ["Published"],
  );
  assert.deepEqual(
    columns.get("stopped").map((t) => t.id),
    ["Stop"],
  );
  assert.deepEqual(
    columns.get("failed").map((t) => t.id),
    ["Failed"],
  );
  assert.equal([...columns.values()].flat().length, tasks.length);
});

test("search and status filters apply to both layouts, without changing source tasks", () => {
  assert.deepEqual(
    visibleTasks(tasks, "  bUiLd ", ["working"]).map((t) => t.id),
    ["Build"],
  );
  assert.deepEqual(visibleTasks(tasks, "build", ["done"]), []);
  assert.deepEqual(
    visibleTasks(tasks, "", ["working", "complete"]).map((t) => t.id),
    ["Published", "Deploy", "Build"],
  );
  assert.equal(tasks[0].id, "Build");
  const unnamed = { ...task("id-only", "done", 8), title: "" };
  assert.deepEqual(visibleTasks([unnamed], "ID-ONLY", []), [unnamed]);
});

const receipt = (t, outcome) => ({
  ...t,
  attempt_id: "attempt-1",
  outcome: { task_id: t.id, attempt_id: "attempt-1", at: t.updated, outcome },
});
const verified = {
  kind: "verified",
  summary: "Saved and checked the CSV",
  evidence: [{ kind: "tool_output", reference: "save-1" }],
};
const reviewOnly = { kind: "review", reason: "Review the delivered draft", requires_action: false };
const reviewNext = { kind: "review", reason: "Choose before publication", requires_action: true };
const input = { kind: "input", reason: "Which source should be used?" };
const blocked = { kind: "blocked", reason: "Publication receipt was lost" };

test("verified, unread completion is resolved without asking the user to inspect the result", () => {
  const complete = { ...receipt(task("CSV", "done", 10, true), verified), unread: 4 };
  assert.equal(taskStand(complete), "complete");
  assert.equal(taskLabel(complete), "Complete");
  assert.equal(taskNeedsYou(complete), false);
  assert.equal(canMarkTaskDone(complete), false);
  assert.equal(taskOutcomeDetail(complete), verified.summary);
  assert.deepEqual(tasksByStand([complete]).get("complete"), [complete]);
  const pending = receipt(task("Hook veto", "done", 11), verified);
  assert.equal(taskStand(pending), "blocked");
  assert.equal(taskNeedsYou(pending), false);
  assert.equal(canMarkTaskDone(pending), false);
  assert.equal(taskOutcomeDetail(pending), "Completion has not been confirmed.");
});

test("review and input are actionable regardless of unread status; unknown outcome is not review", () => {
  const only = receipt(task("Draft review", "done", 12), reviewOnly);
  const next = receipt(task("Review to publish", "done", 13), reviewNext);
  const question = receipt(task("More input", "done", 14), input);
  const unknown = receipt(task("Unknown effect", "done", 15), blocked);
  assert.equal(taskLabel(only), "Ready for review");
  assert.equal(taskLabel(next), "Ready for review");
  assert.equal(taskLabel(question), "Waiting on you");
  assert.equal(taskLabel(unknown), "Blocked");
  assert.equal(taskNeedsYou(only), true);
  assert.equal(taskNeedsYou(next), true);
  assert.equal(taskNeedsYou(question), true);
  assert.equal(taskNeedsYou(unknown), false);
  assert.equal(canMarkTaskDone(only), true);
  assert.equal(canMarkTaskDone(next), false);
  assert.equal(canMarkTaskDone(question), false);
  assert.equal(canMarkTaskDone(unknown), false);
  assert.equal(canMarkTaskDone(tasks[1]), true); // legacy unresolved task still offers the old control
  assert.equal(taskOutcomeDetail(unknown), blocked.reason);
  assert.deepEqual(visibleTasks([only, next, question, unknown], "", ["blocked"]), [unknown]);
  assert.equal(taskStand({ ...only, complete: true }), "complete"); // backend accepted this exact review-only attempt
});

test("live execution and failure outrank old receipts, unknown effects remain visible after failure", () => {
  for (const state of ["starting", "working", "waiting", "failed", "stopped"]) {
    const row = receipt(task(state, state, 16, true), verified);
    assert.equal(taskStand(row), state === "starting" ? "working" : state);
    assert.equal(canMarkTaskDone(row), false);
  }
  const failed = receipt(task("Unknown and stopped", "stopped", 17), blocked);
  assert.equal(taskStand(failed), "stopped");
  assert.equal(taskOutcomeDetail(failed), blocked.reason);
  assert.equal(taskNeedsYou(failed), false);
});

test("a new attempt without a current receipt stays blocked instead of borrowing a prior result or asking for review", () => {
  const noReceipt = { ...task("Restarted", "done", 17), attempt_id: "attempt-2" };
  const prior = { ...receipt(task("Rerun", "done", 18, true), verified), attempt_id: "attempt-2" };
  const other = { ...receipt(task("Wrong task", "done", 19, true), verified), id: "different" };
  const corrupt = { ...task("Unreadable lifecycle", "done", 20), lifecycle_known: true };
  const noAttempt = {
    ...receipt(task("Missing attempt ID", "done", 20, true), verified),
    attempt_id: null,
    lifecycle_known: true,
  };
  for (const row of [noReceipt, prior, other, corrupt, noAttempt]) {
    assert.equal(taskStand(row), "blocked");
    assert.equal(taskNeedsYou(row), false);
    assert.equal(taskOutcomeDetail(row), "Completion has not been confirmed.");
    assert.equal(canMarkTaskDone(row), false);
  }
});

test("a completion veto keeps its reason visible and cannot be accepted again", () => {
  const row = receipt(task("Review vetoed", "done", 21), reviewOnly);
  row.outcome.completion_error = "Completion hook requires the validated document.";
  assert.equal(taskStand(row), "blocked");
  assert.equal(taskNeedsYou(row), false);
  assert.equal(canMarkTaskDone(row), false);
  assert.equal(taskOutcomeDetail(row), row.outcome.completion_error);
});

test("acceptance of one attempt is never repeated when its completion is no longer confirmed", () => {
  const row = receipt(task("Already accepted", "done", 22), reviewOnly);
  row.outcome.accepted_at = 23;
  assert.equal(taskStand(row), "blocked");
  assert.equal(canMarkTaskDone(row), false);
  assert.equal(taskNeedsYou(row), false);
  assert.equal(taskOutcomeDetail(row), "Completion is no longer confirmed.");
  assert.equal(taskStand({ ...row, state: "waiting" }), "waiting");
  assert.equal(taskStand({ ...row, complete: true }), "complete");
});

test("unrecognized remote execution state or outcome kind fails closed, even with complete set", () => {
  const futureState = task("Future state", "unknown-new-state", 24, true);
  const futureOutcome = receipt(task("Future outcome", "done", 25, true), { kind: "unknown-new-outcome" });
  for (const row of [futureState, futureOutcome]) {
    assert.equal(taskStand(row), "blocked");
    assert.equal(taskLabel(row), "Blocked");
    assert.equal(taskNeedsYou(row), false);
    assert.equal(canMarkTaskDone(row), false);
    assert.deepEqual(tasksByStand([row]).get("blocked"), [row]);
  }
});
