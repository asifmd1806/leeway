import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import {
  appearanceStyle,
  applyAppearance,
  cleanLook,
  DEFAULT_LOOK,
  desktopGlassActive,
  fontStack,
  GLASS_BACKGROUNDS,
  glassFrostVariables,
  DEFAULT_GLASS_SCHEME,
  glassSchemeOf,
  glassStyleVariables,
} from "../src/lib/appearance.ts";
import {
  cleanGlassImage,
  cleanGlassColor,
  MAX_GLASS_IMAGE_CHARS,
  prepareGlassWallpaper,
} from "../src/lib/glassWallpaper.ts";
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
  assert.equal(solid["--glass-wallpaper-alpha"], "1.000");
  assert.equal(glassFrostVariables(50)["--glass-wallpaper-alpha"], "0.500");
  assert.equal(clear["--glass-wallpaper-alpha"], "0.000");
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

test("the macOS main window enables native compositing without changing other platform configuration", () => {
  const config = JSON.parse(readFileSync(new URL("../../tauri.conf.json", import.meta.url), "utf8"));
  const mac = JSON.parse(readFileSync(new URL("../../tauri.macos.conf.json", import.meta.url), "utf8"));
  const main = mac.app.windows.find((window) => window.label === "main");
  assert.equal(main.transparent, true);
  assert.equal(main.decorations, true);
  assert.equal(main.titleBarStyle, "Overlay");
  assert.notEqual(config.app.windows.find((window) => window.label === "main").transparent, true);
});

test("native desktop transparency is limited to supported Glass windows and respects accessibility", () => {
  const look = cleanLook({ style: "glass", theme: "dark" });
  assert.equal(desktopGlassActive(appearanceStyle(look, false), true), true);
  assert.equal(desktopGlassActive(appearanceStyle(look, false), false), false);
  assert.equal(desktopGlassActive(appearanceStyle({ ...look, style: "classic" }, false), true), false);
  assert.equal(desktopGlassActive(appearanceStyle(look, true), true), false);
  assert.equal(desktopGlassActive(appearanceStyle({ ...look, high_contrast: true }, false), true), false);
  assert.equal(desktopGlassActive(appearanceStyle({ ...look, reduce_transparency: true }, false), true), false);
});

test("legacy shared wallpaper and transparency migrate independently to both color schemes", () => {
  const legacy = cleanLook({ theme: "system", style: "glass", glass_background: "ocean", glass_transparency: 65 });
  for (const scheme of ["light", "dark"]) {
    const p = glassSchemeOf(legacy, scheme);
    assert.equal(p.gradient, "ocean");
    assert.equal(p.transparency, 65);
    assert.equal(appearanceStyle(legacy, false, scheme)["data-background"], "ocean");
  }
  const edited = cleanLook({
    ...legacy,
    glass_light: { ...legacy.glass_light, mode: "solid", color: "#123456", transparency: 15 },
  });
  assert.equal(appearanceStyle(edited, false, "light")["data-background"], "custom-solid");
  assert.equal(appearanceStyle(edited, false, "dark")["data-background"], "ocean");
  assert.equal(glassStyleVariables(edited, "light")["--glass-custom-color"], "#123456");
  assert.equal(
    glassStyleVariables(edited, "light")["--frost-alpha-light"],
    glassFrostVariables(15)["--frost-alpha-light"],
  );
  assert.equal(
    glassStyleVariables(edited, "dark")["--frost-alpha-dark"],
    glassFrostVariables(65)["--frost-alpha-dark"],
  );
});

test("per-scheme mode, image and opacity persist, while Classic and accessibility fallbacks remain unchanged", () => {
  // JPEG-shaped encoding fixture for the pure validator; actual decoding/re-encoding is tested in the browser.
  const image = "data:image/jpeg;base64,/9j/AA==";
  const look = lookFrom({
    style: "glass",
    theme: "dark",
    classic_background: "warm",
    glass_light: { ...DEFAULT_GLASS_SCHEME("light"), mode: "image", image, transparency: 95 },
    glass_dark: { ...DEFAULT_GLASS_SCHEME("dark"), mode: "solid", color: "#203040", transparency: 5 },
  });
  setUi({ look }, true);
  const saved = JSON.parse(localStorage.getItem("leeway-ui")).d.look;
  assert.equal(saved.glass_light.image, image);
  assert.equal(saved.glass_light.transparency, 95);
  assert.equal(saved.glass_dark.color, "#203040");
  assert.equal(saved.glass_dark.transparency, 5);
  assert.equal(appearanceStyle(saved, false, "light")["data-background"], "custom-image");
  assert.equal(glassStyleVariables(saved, "light")["--glass-custom-image"], `url("${image}")`);
  assert.equal(glassStyleVariables(saved, "dark")["--glass-custom-image"], "none");
  assert.deepEqual(appearanceStyle({ ...saved, style: "classic" }, false, "dark"), {
    "data-appearance": "classic",
    "data-background": "warm",
  });
  assert.deepEqual(appearanceStyle(saved, true, "light"), { "data-appearance": "classic", "data-background": "theme" });
  setUi({ look: DEFAULT_LOOK });
});

test("only bounded JPEG image data and six-digit colors can reach the CSS variables", async () => {
  for (const image of [
    "https://example.invalid/secret.jpg",
    "file:///private/image.jpg",
    "data:image/svg+xml,<svg/>",
    "data:image/jpeg;base64,/9j/ mauvaise",
    "data:image/jpeg;base64,/9j/" + "A".repeat(MAX_GLASS_IMAGE_CHARS),
  ])
    assert.equal(cleanGlassImage(image), null);
  assert.equal(cleanGlassColor("url(https://example.invalid)", "#112233"), "#112233");
  const unsafe = cleanLook({
    glass_dark: {
      ...DEFAULT_GLASS_SCHEME("dark"),
      mode: "image",
      image: "https://example.invalid/a.jpg",
      color: "red; background:url(x)",
    },
  });
  assert.equal(unsafe.glass_dark.mode, "gradient");
  assert.equal(unsafe.glass_dark.image, null);
  assert.equal(glassStyleVariables(unsafe, "dark")["--glass-custom-image"], "none");
  await assert.rejects(
    prepareGlassWallpaper(new File(["<svg></svg>"], "fake.png", { type: "image/png" }), "#111111"),
    /match a supported/,
  );
  await assert.rejects(
    prepareGlassWallpaper(new File(["x"], "bad.svg", { type: "image/svg+xml" }), "#111111"),
    /Choose a JPEG/,
  );
});

test("a storage failure cannot falsely confirm a custom wallpaper saved", () => {
  setUi({ look: DEFAULT_LOOK });
  const previous = localStorage.setItem;
  localStorage.setItem = () => {
    throw new Error("quota exhausted");
  };
  try {
    const changed = cleanLook({
      ...DEFAULT_LOOK,
      glass_dark: { ...DEFAULT_GLASS_SCHEME("dark"), mode: "image", image: "data:image/jpeg;base64,/9j/AA==" },
    });
    assert.throws(() => setUi({ look: changed }, true), /Could not save the wallpaper/);
    assert.equal(useUi.getState().look.glass_dark.image, null);
  } finally {
    localStorage.setItem = previous;
  }
});
