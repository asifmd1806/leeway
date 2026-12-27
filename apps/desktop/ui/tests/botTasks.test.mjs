import { test } from "node:test";
import assert from "node:assert/strict";
import { taskStand, tasksByStand, visibleTasks } from "../src/lib/botTasks.ts";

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

test("the board uses the existing visible task states, not new lifecycle states", () => {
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
