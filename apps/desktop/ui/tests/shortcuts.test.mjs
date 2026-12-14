// Run with `npm test` (Node 22 strips the TypeScript types itself).
import { test } from "node:test";
import assert from "node:assert/strict";
import { panelShortcut, shortcutLabel } from "../src/lib/shortcuts.ts";

const press = (key, code, mods = {}) => ({ key, code, ctrlKey: false, metaKey: false, altKey: false, shiftKey: false, ...mods });

test("Windows and Linux use Ctrl", () => {
  assert.equal(panelShortcut(press("`", "Backquote", { ctrlKey: true }), false), "terminal");
  assert.equal(panelShortcut(press("E", "KeyE", { ctrlKey: true, shiftKey: true }), false), "files");
  assert.equal(panelShortcut(press("B", "KeyB", { ctrlKey: true, shiftKey: true }), false), "browser");
  assert.equal(panelShortcut(press("E", "KeyE", { metaKey: true, shiftKey: true }), false), null);
});

test("a Mac uses Cmd for files and browser, Ctrl for the terminal", () => {
  assert.equal(panelShortcut(press("`", "Backquote", { ctrlKey: true }), true), "terminal");
  assert.equal(panelShortcut(press("E", "KeyE", { metaKey: true, shiftKey: true }), true), "files");
  assert.equal(panelShortcut(press("B", "KeyB", { metaKey: true, shiftKey: true }), true), "browser");
  assert.equal(panelShortcut(press("E", "KeyE", { ctrlKey: true, shiftKey: true }), true), null);
});

test("the app's other keys are left alone", () => {
  // Ctrl+B sessions, Ctrl+Alt+B activity, Ctrl+E and Ctrl+Shift+` belong to others.
  assert.equal(panelShortcut(press("b", "KeyB", { ctrlKey: true }), false), null);
  assert.equal(panelShortcut(press("b", "KeyB", { ctrlKey: true, altKey: true }), false), null);
  assert.equal(panelShortcut(press("B", "KeyB", { ctrlKey: true, altKey: true, shiftKey: true }), false), null);
  assert.equal(panelShortcut(press("e", "KeyE", { ctrlKey: true }), false), null);
  assert.equal(panelShortcut(press("~", "Backquote", { ctrlKey: true, shiftKey: true }), false), null);
  assert.equal(panelShortcut(press("E", "KeyE", { shiftKey: true }), false), null);
});

test("labels follow each system", () => {
  assert.equal(shortcutLabel("files", false), "Ctrl+Shift+E");
  assert.equal(shortcutLabel("browser", false), "Ctrl+Shift+B");
  assert.equal(shortcutLabel("terminal", false), "Ctrl+`");
  assert.equal(shortcutLabel("files", true), "⇧⌘E");
  assert.equal(shortcutLabel("browser", true), "⇧⌘B");
  assert.equal(shortcutLabel("terminal", true), "⌃`");
});
