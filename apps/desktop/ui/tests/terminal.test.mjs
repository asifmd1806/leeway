// How a terminal's font stack is made, and where a new terminal opens.
import assert from "node:assert/strict";
import { test } from "node:test";
import { folderOf, SYMBOLS_FONT, terminalFont, withSymbols } from "../src/components/terminal/look.ts";
import { folderForNew, setFolder } from "../src/store/terminal.ts";

const icons = `"${SYMBOLS_FONT}"`;

test("the icon font comes after the named fonts and before the generic family", () => {
  assert.equal(withSymbols('"SF Mono", Menlo, monospace'), `"SF Mono", Menlo, ${icons}, monospace`);
  assert.equal(withSymbols("monospace"), `${icons}, monospace`);
  assert.equal(withSymbols('"MesloLGS NF"'), `"MesloLGS NF", ${icons}, monospace`);
  assert.equal(withSymbols(""), `${icons}, monospace`);
});

test("every terminal font choice carries the icon font", () => {
  for (const choice of ["system", "", "jetbrains-mono", "plex-mono", "MesloLGS NF"]) {
    const stack = terminalFont(choice);
    assert.ok(stack.includes(icons), stack);
    assert.ok(stack.endsWith("monospace"), stack);
  }
  assert.ok(terminalFont("MesloLGS NF").startsWith('"MesloLGS NF", '));
});

test("a shell's folder report is read as the path on its computer", () => {
  assert.equal(folderOf("file://vm/tmp/thome/demo"), "/tmp/thome/demo");
  assert.equal(folderOf("file:///Users/me/My%20Project"), "/Users/me/My Project");
  assert.equal(folderOf("file://box.local/home/me/%E6%97%A5%E6%9C%AC"), "/home/me/日本");
  assert.equal(folderOf("http://vm/tmp"), null);
  assert.equal(folderOf("file://vm"), null);
  assert.equal(folderOf("file://vm/bad%zz"), null);
  assert.equal(folderOf("file://vm/a%00b"), null);
});

test("a new terminal opens where the terminal in front is, for the same project only", () => {
  const list = [
    { id: 1, title: "a", folder: "/w", host: "this computer", remote: false, project: "p1", cols: 80, rows: 24 },
    { id: 2, title: "b", folder: "/w", host: "this computer", remote: false, cols: 80, rows: 24, exited: 0 },
  ];
  setFolder(1, "/w/src");
  setFolder(2, "/w/docs");
  assert.equal(folderForNew("p1", { list, active: 1 }), "/w/src");
  assert.equal(folderForNew("p2", { list, active: 1 }), null);
  assert.equal(folderForNew(null, { list, active: 2 }), null, "not from a shell that ended");
  assert.equal(folderForNew("p1", { list, active: null }), null);
  setFolder(3, "/x");
  const fresh = [{ id: 3, title: "c", folder: "/w", host: "this computer", remote: false, cols: 80, rows: 24 }];
  assert.equal(folderForNew(null, { list: fresh, active: 3 }), "/x");
});
