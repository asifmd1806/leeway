import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { FONTS, fontStack } from "../src/lib/appearance.ts";

test("curated UI fonts are available to chat and all bundled modern faces have a local WOFF2 and OFL notice", () => {
  const ui = FONTS.ui.map((f) => f.id);
  assert.equal(ui.length, 18);
  assert.equal(new Set(ui).size, ui.length);
  const css = readFileSync(new URL("../src/styles/index.css", import.meta.url), "utf8");
  for (const f of FONTS.ui) {
    assert.ok(FONTS.chat.some((chat) => chat.id === f.id));
    if (["system", "inter", "plex-sans"].includes(f.id)) continue;
    assert.match(fontStack("ui", f.id), /Leeway /);
    const file = `${f.id}-latin-wght-normal.woff2`;
    const bytes = readFileSync(new URL(`../public/fonts/${file}`, import.meta.url));
    assert.equal(bytes.subarray(0, 4).toString(), "wOF2");
    assert.ok(css.includes(`/fonts/${file}`));
    assert.match(
      readFileSync(new URL(`../public/fonts/${f.id}-OFL.txt`, import.meta.url), "utf8"),
      /SIL Open Font License/,
    );
  }
});
