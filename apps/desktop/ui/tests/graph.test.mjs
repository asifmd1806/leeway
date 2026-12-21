// Run with `npm test`. The commit graph's lanes (components/review/graph.ts).
import { test } from "node:test";
import assert from "node:assert/strict";
import { layout } from "../src/components/review/graph.ts";

const c = (commit, ...parents) => ({ commit, parents });

test("a straight history stays in one lane", () => {
  const g = layout([c("c", "b"), c("b", "a"), c("a")]);
  assert.equal(g.width, 1);
  assert.deepEqual(
    g.rows.map((r) => r.lane),
    [0, 0, 0],
  );
  // The first commit has a line down only; the last, a line in from above only.
  assert.deepEqual(g.rows[0].segs, [{ from: 0, fromY: 1, to: 0, toY: 2 }]);
  assert.deepEqual(g.rows[2].segs, [{ from: 0, fromY: 0, to: 0, toY: 1 }]);
});

test("a merge opens a lane for its second parent, which joins back where the branches parted", () => {
  // m merges x into b; x and b both come from a.
  const g = layout([c("m", "b", "x"), c("x", "a"), c("b", "a"), c("a")]);
  assert.equal(g.width, 2);
  assert.ok(g.rows[0].merge);
  assert.deepEqual(
    g.rows.map((r) => r.lane),
    [0, 1, 0, 0],
  );
  // At b, lane 1 (x's line down to a) passes by.
  assert.ok(g.rows[2].segs.some((s) => s.from === 1 && s.to === 1 && s.fromY === 0 && s.toY === 2));
  // At a, lane 1 ends in a's dot.
  assert.ok(g.rows[3].segs.some((s) => s.from === 1 && s.fromY === 0 && s.to === 0 && s.toY === 1));
});

test("two branch tips take two lanes and free one when they meet", () => {
  const g = layout([c("t1", "a"), c("t2", "a"), c("a")]);
  assert.deepEqual(
    g.rows.map((r) => r.lane),
    [0, 1, 0],
  );
});
