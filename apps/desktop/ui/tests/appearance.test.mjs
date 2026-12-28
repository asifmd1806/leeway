import { test } from "node:test";
import assert from "node:assert/strict";
import {
  appearanceStyle,
  applyAppearance,
  cleanLook,
  DEFAULT_LOOK,
  fontStack,
  GLASS_BACKGROUNDS,
  glassFrostVariables,
} from "../src/lib/appearance.ts";
import { lookFrom } from "../src/components/settings/form.ts";
import { setUi, useUi } from "../src/store/ui.ts";

test("unset and unknown appearance choices default to Dark Glass", () => {
  assert.equal(cleanLook({}).style, "glass");
  assert.equal(cleanLook({}).theme, "dark");
  assert.equal(cleanLook({ style: "bad", theme: "bad" }).style, "glass");
  assert.equal(cleanLook({ style: "bad", theme: "bad" }).theme, "dark");
  assert.equal(lookFrom({}).theme, "dark");
  assert.equal(lookFrom({}).style, "glass");
  assert.equal(
    cleanLook({ style: "bad", glass_background: "url(https://example.invalid)" }).glass_background,
    "sunset",
  );
  assert.deepEqual(appearanceStyle(DEFAULT_LOOK, false), {
    "data-appearance": "glass",
    "data-background": "sunset",
  });
});

test("explicit existing themes and appearance selections survive defaults", () => {
  for (const theme of ["system", "light", "dark"]) {
    const look = cleanLook({ theme, style: "classic", classic_background: "warm", glass_background: "forest" });
    assert.equal(look.theme, theme);
    assert.equal(look.style, "classic");
    setUi({ look });
    const saved = JSON.parse(localStorage.getItem("leeway-ui")).d.look;
    assert.equal(cleanLook(saved).theme, theme);
    assert.equal(cleanLook(saved).style, "classic");
    assert.equal(cleanLook(saved).classic_background, "warm");
    assert.equal(cleanLook(saved).glass_background, "forest");
  }
  setUi({ look: DEFAULT_LOOK });
});

test("each mode preserves its own background and can be applied", () => {
  const classic = cleanLook({ style: "classic", classic_background: "slate", glass_background: "ocean" });
  const glass = cleanLook({ ...classic, style: "glass" });
  assert.deepEqual(appearanceStyle(classic, false), {
    "data-appearance": "classic",
    "data-background": "slate",
  });
  assert.deepEqual(appearanceStyle(glass, false), { "data-appearance": "glass", "data-background": "ocean" });
  applyAppearance(glass);
  assert.equal(document.documentElement.dataset.background, "ocean");
  applyAppearance(classic);
  assert.equal(document.documentElement.dataset.background, "slate");
});

test("transparency and contrast preferences disable glass without discarding the selection", () => {
  const glass = cleanLook({ style: "glass", glass_background: "forest" });
  for (const reduced of [
    appearanceStyle(glass, true),
    appearanceStyle({ ...glass, high_contrast: true }, false),
    appearanceStyle({ ...glass, reduce_transparency: true }, false),
  ])
    assert.deepEqual(reduced, { "data-appearance": "classic", "data-background": "theme" });
  assert.equal(cleanLook({ ...glass, high_contrast: true }).style, "glass");
});

test("the settings form and existing persisted UI store retain the selected appearance", () => {
  const look = lookFrom({
    style: "glass",
    classic_background: "warm",
    glass_background: "ocean",
    reduce_transparency: true,
  });
  setUi({ look });
  assert.equal(useUi.getState().look.style, "glass");
  const stored = JSON.parse(localStorage.getItem("leeway-ui")).d.look;
  assert.equal(stored.classic_background, "warm");
  assert.equal(stored.glass_background, "ocean");
  assert.equal(stored.reduce_transparency, true);
  setUi({ look: DEFAULT_LOOK });
});

test("Geist defaults only unset interface and chat choices; existing explicit fonts survive migration", () => {
  assert.equal(DEFAULT_LOOK.ui_font, "geist");
  assert.equal(cleanLook({}).chat_font, "geist");
  const old = cleanLook({ chat_font: "inter", chat_size: 18, code_font: "plex-mono", terminal_font: "code" });
  assert.equal(old.ui_font, "geist");
  assert.equal(old.chat_font, "inter");
  assert.equal(old.chat_size, 18);
  assert.equal(old.code_font, "plex-mono");
  assert.equal(old.terminal_font, "code");
  assert.equal(cleanLook({ ui_font: "system", chat_font: "system" }).ui_font, "system");
  assert.equal(cleanLook({ ui_font: "system", chat_font: "system" }).chat_font, "system");
});

test("interface selection is independently persisted, applied, and restored", () => {
  const look = lookFrom({ ui_font: "manrope", chat_font: "inter", code_font: "plex-mono", terminal_font: "code" });
  setUi({ look });
  assert.equal(useUi.getState().look.ui_font, "manrope");
  const saved = JSON.parse(localStorage.getItem("leeway-ui")).d.look;
  assert.equal(saved.ui_font, "manrope");
  assert.equal(saved.chat_font, "inter");
  assert.equal(saved.code_font, "plex-mono");
  assert.equal(saved.terminal_font, "code");
  assert.match(fontStack("ui", saved.ui_font), /Leeway Manrope/);
  assert.match(fontStack("chat", saved.chat_font), /Leeway Inter/);
  assert.equal(cleanLook({ ui_font: "My Installed Font" }).ui_font, "My Installed Font");
  assert.equal(lookFrom({ ui_font: "__other__", ui_custom: "Custom Font" }).ui_font, "Custom Font");
  setUi({ look: DEFAULT_LOOK });
});

test("all curated wallpapers have unique supported IDs and retain their choice", () => {
  assert.equal(new Set(GLASS_BACKGROUNDS.map((b) => b.id)).size, GLASS_BACKGROUNDS.length);
  assert.equal(GLASS_BACKGROUNDS.length, 12);
  for (const { id } of GLASS_BACKGROUNDS) {
    const look = cleanLook({ style: "glass", glass_background: id });
    assert.equal(appearanceStyle(look, false)["data-background"], id);
    assert.equal(lookFrom({ style: "glass", glass_background: id }).glass_background, id);
  }
});

test("glass transparency is bounded, previewable, and independently persisted", () => {
  assert.equal(cleanLook({}).glass_transparency, DEFAULT_LOOK.glass_transparency);
  assert.equal(cleanLook({ glass_transparency: -10 }).glass_transparency, 0);
  assert.equal(cleanLook({ glass_transparency: 110 }).glass_transparency, 100);
  assert.equal(cleanLook({ glass_transparency: NaN }).glass_transparency, DEFAULT_LOOK.glass_transparency);
  const solid = glassFrostVariables(0);
  const clear = glassFrostVariables(100);
  assert.ok(Number(solid["--frost-alpha-dark"]) > Number(clear["--frost-alpha-dark"]));
  assert.ok(Number(clear["--frost-alpha-dark"]) >= 0.65);
  assert.ok(Number(clear["--frost-alpha-light"]) >= 0.74);
  const look = lookFrom({ style: "glass", glass_transparency: 75 });
  setUi({ look });
  const saved = JSON.parse(localStorage.getItem("leeway-ui")).d.look;
  assert.equal(saved.glass_transparency, 75);
  assert.equal(cleanLook({ ...saved, style: "classic" }).glass_transparency, 75);
  setUi({ look: DEFAULT_LOOK });
});
