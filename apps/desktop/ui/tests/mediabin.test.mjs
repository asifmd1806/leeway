// Run with `npm test` (Node 22 strips the TypeScript types itself).
import { test } from "node:test";
import assert from "node:assert/strict";
import { ALL, inPlace, order, tree, UNUSED, USED } from "../src/lib/mediabin.ts";

const row = (name, folder, more = {}) => ({
  path: `/p/${folder ? `${folder}/` : ""}${name}`,
  name,
  folder,
  kind: "video",
  width: null,
  height: null,
  duration: null,
  size: 0,
  used: false,
  ...more,
});

const media = [
  row("a.mp4", "footage", { used: true, modified: 30, size: 5, duration: 9 }),
  row("b.wav", "audio", { kind: "sound", modified: 10, size: 9, duration: 20 }),
  row("c.png", "media/images", { kind: "picture", modified: 20, size: 1 }),
  row("d.mp4", "media/video", { modified: 40, size: 2, duration: 3 }),
  row("e.mp4", ""),
];

test("folders list each folder with its parents, under them, with their files and their subfolders' files", () => {
  assert.deepEqual(
    tree(media).map((f) => [f.path, f.name, f.depth, f.count]),
    [
      ["audio", "audio", 0, 1],
      ["footage", "footage", 0, 1],
      ["media", "media", 0, 2],
      ["media/images", "images", 1, 1],
      ["media/video", "video", 1, 1],
    ],
  );
});

test("a place holds every file, a folder's files, or the used or unused ones", () => {
  const names = (place) => media.filter((m) => inPlace(m, place)).map((m) => m.name);
  assert.deepEqual(names(ALL), ["a.mp4", "b.wav", "c.png", "d.mp4", "e.mp4"]);
  assert.deepEqual(names("media"), ["c.png", "d.mp4"]);
  assert.deepEqual(names("media/video"), ["d.mp4"]);
  assert.deepEqual(names(USED), ["a.mp4"]);
  assert.deepEqual(names(UNUSED), ["b.wav", "c.png", "d.mp4", "e.mp4"]);
});

test("files sort by name, date, length, file size or kind, ties by name", () => {
  const sorted = (by) => [...media].sort(order(by)).map((m) => m.name);
  assert.deepEqual(sorted("name"), ["a.mp4", "b.wav", "c.png", "d.mp4", "e.mp4"]);
  assert.deepEqual(sorted("newest"), ["d.mp4", "a.mp4", "c.png", "b.wav", "e.mp4"]);
  assert.deepEqual(sorted("oldest"), ["e.mp4", "b.wav", "c.png", "a.mp4", "d.mp4"]);
  assert.deepEqual(sorted("longest"), ["b.wav", "a.mp4", "d.mp4", "c.png", "e.mp4"]);
  assert.deepEqual(sorted("largest"), ["b.wav", "a.mp4", "d.mp4", "c.png", "e.mp4"]);
  assert.deepEqual(sorted("kind"), ["a.mp4", "d.mp4", "e.mp4", "b.wav", "c.png"]);
  assert.deepEqual(
    [row("clip10", ""), row("clip9", "")].sort(order("name")).map((m) => m.name),
    ["clip9", "clip10"],
  );
});
