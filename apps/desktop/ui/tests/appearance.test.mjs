import { test } from "node:test";
import assert from "node:assert/strict";
import { appearanceStyle, applyAppearance, cleanLook, DEFAULT_LOOK } from "../src/lib/appearance.ts";
import { lookFrom } from "../src/components/settings/form.ts";
import { setUi, useUi } from "../src/store/ui.ts";

test("old and unknown settings default to the existing Classic theme", () => {
  assert.equal(cleanLook({}).style, "classic");
  assert.equal(
    cleanLook({ style: "bad", glass_background: "url(https://example.invalid)" }).glass_background,
    "sunset",
  );
  assert.deepEqual(appearanceStyle(DEFAULT_LOOK, false), {
    "data-appearance": "classic",
    "data-background": "theme",
  });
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
