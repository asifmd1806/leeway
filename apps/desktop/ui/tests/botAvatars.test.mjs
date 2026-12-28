import { test } from "node:test";
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { BOT_AVATARS, avatarSource } from "../src/lib/botAvatars.ts";

test("bundled avatar IDs are unique and point to compact local transparent PNGs", () => {
  assert.equal(BOT_AVATARS.length, 64);
  assert.equal(new Set(BOT_AVATARS.map((a) => a.id)).size, 64);
  const backend = readFileSync(new URL("../../../../crates/leeway-core/src/bot.rs", import.meta.url), "utf8");
  const hashes = new Set();
  let totalBytes = 0;
  for (const avatar of BOT_AVATARS) {
    assert.ok(backend.includes('"' + avatar.id + '"'));
    assert.equal(avatarSource({ kind: "icon", name: avatar.id }), avatar.path);
    const png = readFileSync(new URL("../public" + avatar.path, import.meta.url));
    assert.equal(png.toString("hex", 0, 8), "89504e470d0a1a0a");
    assert.equal(png.readUInt32BE(16), 256);
    assert.equal(png.readUInt32BE(20), 256);
    assert.equal(png[25], 6);
    assert.ok(png.length < 150000);
    totalBytes += png.length;
    hashes.add(createHash("sha256").update(png).digest("hex"));
  }
  assert.equal(hashes.size, BOT_AVATARS.length);
  assert.ok(totalBytes < 7_000_000);
});
test("legacy, custom, and unknown icons do not become arbitrary image URLs", () => {
  for (const picture of [
    undefined,
    { kind: "letter", tone: 0 },
    { kind: "image", data: "data:fake" },
    { kind: "icon", name: "search" },
    { kind: "icon", name: "../../secret" },
  ])
    assert.equal(avatarSource(picture), undefined);
});

test("search supports aliases, multiple words, categories and empty results", async () => {
  const { filterAvatars, matchesPictureStyle } = await import("../src/lib/botAvatars.ts");
  assert.equal(filterAvatars("").length, 64);
  assert.equal(filterAvatars("", "Knowledge").length, 8);
  assert.equal(filterAvatars("developer laptop")[0].id, "avatar-echo");
  assert.equal(filterAvatars("BOTANIST")[0].id, "avatar-botanist");
  assert.equal(filterAvatars("botanist", "Entertainment").length, 0);
  assert.equal(filterAvatars("not-found-xyz").length, 0);
  assert.equal(matchesPictureStyle("upload photo", "Custom", "upload image photo"), true);
  assert.equal(matchesPictureStyle("garden", "Custom", "upload image photo"), false);
});
