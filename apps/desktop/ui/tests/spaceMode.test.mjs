import assert from "node:assert/strict";
import { test } from "node:test";
import { canCreateSpace, effectiveSpaceMode, SPACE_MODES } from "../src/lib/spaceMode.ts";

test("legacy projects are Collaborative; bots remain independent", () => {
  assert.equal(effectiveSpaceMode({}), "collaborative");
  assert.equal(effectiveSpaceMode({ space_mode: "managed" }), "managed");
  assert.equal(effectiveSpaceMode({ kind: "bot" }), null);
});
test("only an explicit available mode passes the foundation creation guard", () => {
  assert.equal(canCreateSpace(""), false);
  assert.equal(canCreateSpace("managed"), false);
  assert.equal(canCreateSpace("collaborative"), true);
  assert.deepEqual(
    SPACE_MODES.map((m) => [m.id, m.available]),
    [
      ["collaborative", true],
      ["managed", false],
    ],
  );
});
