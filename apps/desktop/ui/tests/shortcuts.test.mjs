// Run with `npm test` (Node 22 strips the TypeScript types itself).
import { test } from "node:test";
import assert from "node:assert/strict";
import { readdirSync, readFileSync, statSync } from "node:fs";
import { join } from "node:path";
import { keyLabel, panelShortcut, shortcutLabel, SHORTCUTS } from "../src/lib/shortcuts.ts";

const press = (key, code, mods = {}) => ({
  key,
  code,
  ctrlKey: false,
  metaKey: false,
  altKey: false,
  shiftKey: false,
  ...mods,
});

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

test("a Mac writes every key with Mac symbols, in Apple's order", () => {
  assert.equal(shortcutLabel("palette", true), "⌘K");
  assert.equal(shortcutLabel("settings", true), "⌘,");
  assert.equal(shortcutLabel("transcript", true), "⌘O");
  assert.equal(shortcutLabel("sessions", true), "⌘B");
  assert.equal(shortcutLabel("activity", true), "⌥⌘B");
  assert.equal(shortcutLabel("save", true), "⌘S");
  assert.equal(shortcutLabel("commentSave", true), "⌘↩");
  assert.equal(keyLabel("Ctrl+Alt+Shift+Mod+X", true), "⌃⌥⇧⌘X");
  for (const k of Object.keys(SHORTCUTS)) assert.doesNotMatch(shortcutLabel(k, true), /Ctrl|Alt|Shift|Cmd|\+/, k);
});

test("Windows and Linux write Ctrl, Alt and Shift in order", () => {
  assert.equal(shortcutLabel("palette", false), "Ctrl+K");
  assert.equal(shortcutLabel("settings", false), "Ctrl+,");
  assert.equal(shortcutLabel("sessions", false), "Ctrl+B");
  assert.equal(shortcutLabel("activity", false), "Ctrl+Alt+B");
  assert.equal(shortcutLabel("commentSave", false), "Ctrl+Enter");
  assert.equal(keyLabel("Mod+Shift+Alt+X", false), "Ctrl+Alt+Shift+X");
  for (const k of Object.keys(SHORTCUTS)) assert.doesNotMatch(shortcutLabel(k, false), /[⌃⌥⇧⌘]/, k);
});

// lib/talkKeys.ts is the other place keys are written: the system-wide shortcut to talk to the primary bot, and the
// keys the system and other apps already hold.
test("no screen writes a key by hand: every shown key comes from lib/shortcuts.ts or lib/talkKeys.ts", () => {
  const src = new URL("../src/", import.meta.url).pathname;
  const files = [];
  const walk = (d) => {
    for (const n of readdirSync(d)) {
      const p = join(d, n);
      if (statSync(p).isDirectory()) walk(p);
      else if (/\.tsx?$/.test(n) && !p.endsWith(join("lib", "shortcuts.ts")) && !p.endsWith(join("lib", "talkKeys.ts")))
        files.push(p);
    }
  };
  walk(src);
  const bad = [];
  for (const f of files) {
    readFileSync(f, "utf8")
      .split("\n")
      .forEach((line, i) => {
        const code = line.replace(/\/\/.*$/, "").replace(/^\s*\*.*$/, "");
        if (/Ctrl\+|Cmd\+|⌘|⌥|⌃|⇧/.test(code)) bad.push(`${f.slice(src.length)}:${i + 1}: ${line.trim()}`);
      });
  }
  assert.deepEqual(bad, []);
});
