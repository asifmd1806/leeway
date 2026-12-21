// How a terminal's font stack is made: the icon font goes in before the closing generic family.
import assert from "node:assert/strict";
import { test } from "node:test";
import { SYMBOLS_FONT, terminalFont, withSymbols } from "../src/components/terminal/look.ts";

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
