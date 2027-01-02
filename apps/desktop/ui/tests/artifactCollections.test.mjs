import assert from "node:assert/strict";
import test from "node:test";
import {
  artifactIdentity,
  canvasPreviewLines,
  collectArtifacts,
  ownArtifact,
  sourceArtifact,
} from "../src/lib/artifactCollections.ts";

const canvas = (session, id, created, updated) => ({
  id,
  kind: "canvas",
  title: "Release readiness",
  made_by: { session },
  created,
  updated,
});
test("Bot Canvas is a distinct collection sorted by last edit, without changing general Artifacts", () => {
  const main = canvas("main", "same", 3, 4);
  const task = canvas("task", "same", 1, 8);
  const file = { ...main, kind: "file", id: "file" };
  const rows = [main, file, task];
  assert.deepEqual(collectArtifacts(rows, "canvas"), [task, main]);
  assert.deepEqual(collectArtifacts(rows, "files"), [file]);
  assert.equal(collectArtifacts(rows, "all"), rows);
  assert.deepEqual(rows, [main, file, task]); // no mutation
});
test("an equal title and id from another task cannot be mistaken for the main chat's artifact", () => {
  const main = canvas("main", "same", 1, 2);
  const task = canvas("task", "same", 1, 2);
  assert.notEqual(artifactIdentity(main), artifactIdentity(task));
  assert.equal(artifactIdentity(task), sourceArtifact("task", "same"));
  assert.equal(ownArtifact(main, "main", [main]), true);
  assert.equal(ownArtifact(task, "main", [main]), false);
  assert.equal(ownArtifact(main, "task", [main]), false);
  assert.notEqual(sourceArtifact("a:b", "c"), sourceArtifact("a", "b:c"));
});
test("canvas card previews are bounded plain text, not rendered widgets or media", () => {
  const page = {
    blocks: [
      {
        type: "checklist",
        items: [{ text: "Build", state: "done" }, { text: "Native smoke" }],
      },
      {
        type: "markdown",
        text: "# Readiness\n<iframe>should not render</iframe>",
      },
      { type: "image", title: "ignored after limit" },
    ],
  };
  assert.deepEqual(canvasPreviewLines(page), ["✓ Build", "□ Native smoke", "Readiness"]);
  assert.deepEqual(
    canvasPreviewLines({
      blocks: [
        {
          type: "table",
          columns: ["Suite", "Result"],
          rows: [["Native", "Pending"]],
        },
      ],
    }),
    ["Suite · Result", "Native · Pending"],
  );
});
