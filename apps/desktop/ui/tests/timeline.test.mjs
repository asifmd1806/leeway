// Run with `npm test` (Node 22 strips the TypeScript types itself).
import { test } from "node:test";
import assert from "node:assert/strict";
import { clock, fit, moved, shape, snap, snapSpan, tickStep, US } from "../src/lib/timeline.ts";

test("times read as a clock", () => {
  assert.equal(clock(58 * US), "0:58");
  assert.equal(clock(62.4 * US, true), "1:02.4");
  assert.equal(clock(3723 * US), "1:02:03");
  assert.equal(clock(-5), "0:00");
});

test("frame shapes", () => {
  assert.equal(shape(1920, 1080), "16:9");
  assert.equal(shape(1080, 1920), "9:16");
  assert.equal(shape(1001, 1000), "1001×1000");
});

test("snapping takes the nearest mark within reach", () => {
  const perUs = 100 / US; // 100 pixels a second
  assert.equal(snap(1.05 * US, [1 * US, 2 * US], perUs), 1 * US);
  assert.equal(snap(1.2 * US, [1 * US, 2 * US], perUs), 1.2 * US);
  // A clip's end can snap as well as its start.
  assert.equal(snapSpan(0.3 * US, 0.65 * US, [1 * US], perUs), 0.05 * US);
  assert.equal(snapSpan(0.3 * US, 0.3 * US, [2 * US], perUs), 0);
});

test("the ruler and zoom", () => {
  assert.equal(tickStep(100 / US), 1 * US);
  assert.equal(tickStep(10 / US), 10 * US);
  assert.equal(fit(10 * US, 500), 50 / US);
});

test("a drag keeps clips at or after zero and on lanes of their kind", () => {
  const lanes = [
    { id: "v1", kind: "video" },
    { id: "v2", kind: "video" },
    { id: "a1", kind: "audio" },
  ];
  const picked = [
    { id: "x", lane: "v1", start: 1 * US, duration: US },
    { id: "y", lane: "v2", start: 3 * US, duration: US },
  ];
  assert.deepEqual(moved(picked, -2 * US, 0, lanes), [
    { clip: "x", lane: "v1", start: 0 },
    { clip: "y", lane: "v2", start: 2 * US },
  ]);
  // One lane down: v1 to v2 is fine, v2 to a1 is not the same kind.
  assert.deepEqual(
    moved(picked, 0, 1, lanes).map((m) => m.lane),
    ["v2", "v2"],
  );
});
