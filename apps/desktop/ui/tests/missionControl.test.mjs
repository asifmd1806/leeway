import { test } from "node:test";
import assert from "node:assert/strict";
import { missionControl, overviewLine } from "../src/lib/missionControl.ts";

const task = (id, state, updated, more = {}) => ({ id, title: id, state, started: 1, updated, unread: 0, ...more });
test("aggregates distinct bots' recorded tasks, excludes stale working tasks and orders latest updates", () => {
  const bots = [
    { id: "a", chat: "chat-a" },
    { id: "b", chat: "chat-b", offline: true },
  ];
  const result = missionControl(bots, {
    a: {
      chat: "chat-a",
      tasks: [task("start", "starting", 1), task("review", "done", 3), task("resolved", "done", 2, { complete: true })],
    },
    b: { chat: "chat-b", tasks: [task("old", "working", 4), task("approve", "waiting", 5)], error: true },
  });
  assert.equal(result.working, 1);
  assert.equal(result.unavailable, 1);
  assert.deepEqual(
    result.rows.map(({ task: t }) => t.id),
    ["approve", "old", "review", "resolved", "start"],
  );
  assert.deepEqual(
    result.attention.map(({ task: t }) => t.id),
    ["approve", "review"],
  );
  assert.equal(result.cards[0].counts.complete, 1);
  assert.equal(result.rows[0].stale, true);
});

test("discards snapshots for replaced chats and doesn't expose tool arguments", () => {
  const result = missionControl([{ id: "a", chat: "next" }], {
    a: { chat: "old", tasks: [task("old", "working", 1)] },
  });
  assert.equal(result.rows.length, 0);
  assert.equal(
    overviewLine(task("x", "working", 1, { doing: { tool: "bash", args: { command: "secret" } } })),
    "Using bash",
  );
  assert.equal(
    overviewLine(task("x", "waiting", 1, { waiting: { tool: "bash", what: "secret" } })),
    "Waiting to use bash",
  );
});
