import { test } from "node:test";
import assert from "node:assert/strict";
import { deliveryFeedback } from "../src/lib/channelDelivery.ts";
const a = (bot, delivery, status, interaction = false, outcome) => ({ bot, task: `${bot}-id`, delivery, status, interaction, outcome });
const taskWarning = "Delivery uncertain. Check linked task before sending again.";
const conversationWarning = "Delivery uncertain. Review before sending again.";

test("old single-target task preserves uncertainty, active and completed visibility", () => {
  const person = (delivery, task_status) => deliveryFeedback({ author: "person", delivery, task_status });
  assert.deepEqual(person("pending", "working"), [{ key: "legacy", text: taskWarning, emphasis: true }]);
  assert.deepEqual(person("submitted", "uncertain · task unavailable"), [{ key: "legacy", text: taskWarning, emphasis: true }]);
  assert.deepEqual(person("submitted", "waiting on you"), [{ key: "legacy", text: "waiting on you", emphasis: false }]);
  assert.deepEqual(person("submitted", "turn finished · no channel result"), [{ key: "legacy", text: "turn finished · no channel result", emphasis: false }]);
  assert.deepEqual(person("submitted", "completed"), []);
});

test("structured task receipts preserve separate target labels and legacy uncertainty", () => {
  const rows = deliveryFeedback({ author: "person", assignments: [a("one", "pending", "working"), a("two", "submitted", "completed"), a("three", "submitted", "failed")] });
  assert.deepEqual(rows, [
    { key: "one-id", bot: "one", text: taskWarning, emphasis: false },
    { key: "three-id", bot: "three", text: "failed", emphasis: false },
  ]);
});

test("hidden conversations expose required missing/failed/approval but hide routine progress/silence", () => {
  const receipts = [a("queue", "queued", "queued", true), a("work", "submitted", "working", true),
    a("quiet", "submitted", "working", true, "no reply"), a("reaction", "submitted", "reacted", true),
    a("done", "submitted", "done", true), a("missing", "submitted", "required response missing", true),
    a("uncertain", "uncertain", "delivery uncertain", true), a("approval", "submitted", "waiting on you", true)];
  assert.deepEqual(deliveryFeedback({ author: "person", assignments: receipts }), [
    { key: "missing-id", bot: "missing", text: "required response missing", emphasis: false },
    { key: "uncertain-id", bot: "uncertain", text: conversationWarning, emphasis: false },
    { key: "approval-id", bot: "approval", text: "waiting on you", emphasis: false },
  ]);
  assert.deepEqual(deliveryFeedback({ author: "bot", delivery: "uncertain", assignments: receipts }), []);
});
