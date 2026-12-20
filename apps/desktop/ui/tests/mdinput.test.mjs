// Run with `npm test` (Node 22 strips the TypeScript types itself).
import { test } from "node:test";
import assert from "node:assert/strict";
import { mdLines, onEnter, onTab, wrap } from "../src/lib/mdinput.ts";

// Applies an edit and shows the caret (or the selection) with | marks.
function run(text, edit) {
  if (!edit) return null;
  const out = text.slice(0, edit.from) + edit.insert + text.slice(edit.to);
  const [a, b] = edit.select ?? [edit.from + edit.insert.length, edit.from + edit.insert.length];
  return a === b ? `${out.slice(0, a)}|${out.slice(a)}` : `${out.slice(0, a)}|${out.slice(a, b)}|${out.slice(b)}`;
}
const enter = (text) => {
  const at = text.indexOf("|");
  const t = text.replace("|", "");
  return run(t, onEnter(t, at, at));
};

test("the pieces put back together give the text", () => {
  const text =
    "# Plan\n\n- **one** and `two`\n1. [x](y) *it* _too_ ~~no~~\n> quote\n```js\nconst a = 1;\n```\nsnake_case 2*3\n";
  assert.equal(
    mdLines(text)
      .map((l) => l.map((t) => t[0]).join(""))
      .join("\n"),
    text,
  );
});

test("markers, bold, code and headings get their looks", () => {
  const [h] = mdLines("# Title **x**");
  assert.deepEqual(h, [
    ["#", "h mk"],
    [" ", "h"],
    ["Title ", "h"],
    ["**", "h mk"],
    ["x", "h b"],
    ["**", "h mk"],
  ]);
  const [l] = mdLines("- use `cargo` now");
  assert.deepEqual(l, [
    ["-", "mk"],
    [" ", ""],
    ["use ", ""],
    ["`", "c mk"],
    ["cargo", "c"],
    ["`", "c mk"],
    [" now", ""],
  ]);
  const [w] = mdLines("snake_case_name and 2*3*4");
  assert.deepEqual(w, [["snake_case_name and 2*3*4", ""]]);
});

test("lines inside a code block are code, not Markdown", () => {
  const lines = mdLines("```\n# not a heading\n```\n# heading");
  assert.deepEqual(lines[1], [["# not a heading", "f"]]);
  assert.equal(lines[3][0][1], "h mk");
});

test("Enter carries a list on and ends it on an empty item", () => {
  assert.equal(enter("- one|"), "- one\n- |");
  assert.equal(enter("  * one|"), "  * one\n  * |");
  assert.equal(enter("3. three|"), "3. three\n4. |");
  assert.equal(enter("1) a|"), "1) a\n2) |");
  assert.equal(enter("- [x] done|"), "- [x] done\n- [ ] |");
  assert.equal(enter("- one\n- |"), "- one\n|");
  assert.equal(enter("- sp|lit"), "- sp\n- |lit");
});

test("Enter carries a quote on and adds lines in a code block", () => {
  assert.equal(enter("> said|"), "> said\n> |");
  assert.equal(enter("> |"), "|");
  assert.equal(enter("```rust|"), "```rust\n|");
  assert.equal(enter("```\n    let x = 1;|"), "```\n    let x = 1;\n    |");
});

test("Enter sends everywhere else", () => {
  assert.equal(enter("hello|"), null);
  assert.equal(enter("```\ncode\n```|"), null);
  assert.equal(enter("|- one"), null);
  assert.equal(onEnter("- a", 0, 3), null);
});

test("Tab and Shift+Tab move list items in and out", () => {
  assert.equal(run("- a\n- b", onTab("- a\n- b", 7, 7, false)), "- a\n  - b|");
  assert.equal(run("1. a\n1. b", onTab("1. a\n1. b", 9, 9, false)), "1. a\n   1. b|");
  assert.equal(run("- a\n  - b", onTab("- a\n  - b", 9, 9, true)), "- a\n- b|");
  assert.equal(onTab("plain", 2, 2, false), null);
  assert.equal(onTab("- a", 3, 3, true), null);
  assert.equal(run("- x\n- a\n- b", onTab("- x\n- a\n- b", 4, 11, false)), "- x\n|  - a\n  - b|");
});

test("bold, italic and link wrap the selection and unwrap it", () => {
  const t = "make this bold";
  assert.equal(run(t, wrap(t, 5, 9, "bold")), "make **|this|** bold");
  assert.equal(run("make **this** bold", wrap("make **this** bold", 7, 11, "bold")), "make |this| bold");
  assert.equal(run("make **this** bold", wrap("make **this** bold", 5, 13, "bold")), "make |this| bold");
  assert.equal(run(t, wrap(t, 5, 10, "italic")), "make *|this|* bold");
  assert.equal(run("a **b** c", wrap("a **b** c", 4, 5, "italic")), "a ***|b|*** c");
  assert.equal(run(t, wrap(t, 5, 9, "link")), "make [this](|url|) bold");
  assert.equal(run("see https://x.dev", wrap("see https://x.dev", 4, 17, "link")), "see [|](https://x.dev)");
});

test("with nothing selected only italic acts", () => {
  assert.equal(wrap("ab", 1, 1, "bold"), null);
  assert.equal(wrap("ab", 1, 1, "link"), null);
  assert.equal(run("ab", wrap("ab", 1, 1, "italic")), "a*|*b");
});

test("review fixes: inline ``` is not a block, nested lists and quotes, rules, numbering", () => {
  assert.equal(enter("```npm test``` fails|"), null);
  assert.equal(enter("```npm test``` fails\nhello|"), null);
  assert.deepEqual(mdLines("```npm``` x")[0][0][1], "c mk");
  assert.equal(enter(">> reply|"), ">> reply\n>> |");
  assert.equal(enter("- - -|"), null);
  assert.equal(
    enter("1. a|\n2. b\n   more\n   - sub\n3. c\n\nafter"),
    "1. a\n2. |\n3. b\n   more\n   - sub\n4. c\n\nafter",
  );
  assert.equal(enter("1. a|\n2. b"), "1. a\n2. |\n3. b");
  const t = "- a\n  - b\n    - c";
  assert.equal(run(t, onTab(t, 4, t.length, true)), "- a\n|- b\n  - c|");
  assert.equal(onTab("- a\n  - b", 9, 9, false), null); // already one level under a
  assert.equal(onTab("- first", 3, 3, false), null); // nothing above to go under
  assert.equal(run("**a** and **b**", wrap("**a** and **b**", 0, 15, "bold")), "**|**a** and **b**|**");
  assert.deepEqual(mdLines("*.ts and *.tsx")[0], [["*.ts and *.tsx", ""]]);
});
