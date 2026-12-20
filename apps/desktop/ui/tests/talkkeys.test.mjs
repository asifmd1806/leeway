// Run with `npm test` (Node 22 strips the TypeScript types itself).
import { test } from "node:test";
import assert from "node:assert/strict";
import { shortcutClash, shortcutFrom, shortcutKeys, shortcutLabel, TALK_SHORTCUT } from "../src/lib/talkKeys.ts";

const press = (key, code, mods = {}) => ({
  key,
  code,
  ctrlKey: false,
  metaKey: false,
  altKey: false,
  shiftKey: false,
  ...mods,
});

test("the default shows as the system shows it", () => {
  assert.deepEqual(shortcutKeys(TALK_SHORTCUT, true), ["⇧", "⌘", "L"]);
  assert.deepEqual(shortcutKeys(TALK_SHORTCUT, false), ["Ctrl", "Shift", "L"]);
  assert.equal(shortcutLabel(TALK_SHORTCUT, true), "⇧⌘L");
  assert.equal(shortcutLabel(TALK_SHORTCUT, false), "Ctrl+Shift+L");
});

test("a key press makes the shortcut it shows", () => {
  const mac = shortcutFrom(press("L", "KeyL", { metaKey: true, shiftKey: true }), true);
  assert.deepEqual(shortcutKeys(mac, true), ["⇧", "⌘", "L"]);
  assert.equal(shortcutClash(mac, true), null);
  const pc = shortcutFrom(press("l", "KeyL", { ctrlKey: true, shiftKey: true }), false);
  assert.deepEqual(shortcutKeys(pc, false), ["Ctrl", "Shift", "L"]);
  assert.equal(shortcutFrom(press("Shift", "ShiftLeft", { shiftKey: true }), true), null);
});

test("keys something else uses are refused, with what uses them", () => {
  const spotlight = shortcutFrom(press(" ", "Space", { metaKey: true }), true);
  assert.equal(shortcutClash(spotlight, true), "Spotlight already uses this shortcut");
  const copy = shortcutFrom(press("c", "KeyC", { ctrlKey: true }), false);
  assert.match(shortcutClash(copy, false), /Copy/);
  const palette = shortcutFrom(press("k", "KeyK", { metaKey: true }), true);
  assert.equal(shortcutClash(palette, true), "Leeway already uses this shortcut");
  const bare = shortcutFrom(press("l", "KeyL", { shiftKey: true }), true);
  assert.ok(shortcutClash(bare, true));
});
