import assert from "node:assert/strict";
import test from "node:test";
import { planCardState, progressOf } from "../src/lib/plan.ts";

const plan = {
  steps: [
    { text: "Read the source", status: "done" },
    { text: "Check the data", status: "in_progress" },
    { text: "Report results", status: "pending" },
  ],
};
const state = (overrides = {}) =>
  planCardState({ plan, goal: null, busy: true, replied: false, scrolled: false, choice: null, ...overrides });

test("the compact plan shows a real completed fraction and a nonduplicated current step", () => {
  assert.deepEqual(state(), {
    progress: { done: 1, total: 3, now: "Check the data" },
    finished: false,
    folded: true,
    title: "Plan",
    preview: "Check the data",
  });
  assert.equal(state({ goal: "Check the data" }).preview, null);
  assert.equal(state({ choice: false }).folded, false);
});

test("progress follows real updates, not whether the agent is busy", () => {
  const updated = { steps: plan.steps.map((step) => ({ ...step, status: "done" })) };
  assert.deepEqual(state({ plan: updated }).progress, { done: 3, total: 3, now: null });
  assert.equal(state({ plan: updated }).finished, true);
  assert.equal(state({ plan: updated }).folded, true);
  assert.equal(state({ plan: updated }).preview, null);
  assert.equal(state({ busy: false, replied: true }).finished, false);
  assert.equal(state({ busy: false, replied: true }).preview, "Check the data");
});

test("a pending step can be previewed even before it is started", () => {
  const pending = { steps: plan.steps.map((step) => ({ ...step, status: "pending" })) };
  assert.deepEqual(progressOf(pending), { done: 0, total: 3, now: "Read the source" });
  assert.equal(state({ plan: pending }).preview, "Read the source");
});

test("brief-only threads retain the brief and fold on scroll or completion; empty plans have no progress", () => {
  const brief = { plan: null, goal: "Compare sources\nReport outcomes" };
  assert.equal(state(brief).folded, false);
  assert.equal(state(brief).title, "Compare sources");
  assert.equal(state({ ...brief, scrolled: true }).folded, true);
  assert.equal(state({ ...brief, busy: false, replied: true }).folded, true);
  assert.equal(state({ ...brief, scrolled: true, choice: false }).folded, false);
  assert.equal(progressOf({ steps: [] }), null);
  assert.equal(progressOf(null), null);
});
