import { test } from "node:test";
import assert from "node:assert/strict";
import {
  guideProgress,
  hasExistingGuideSettings,
  guideStep,
  initialGuide,
  shouldOfferGuide,
  TEAM_TEMPLATES,
} from "../src/lib/onboarding.ts";
import {
  finishGuide,
  guideWasKept,
  hideGuide,
  moveGuide,
  openGuide,
  suspendGuide,
  useOnboarding,
} from "../src/store/onboarding.ts";
import { backend } from "./support/backend.mjs";

test("first-run offer requires confirmed empty inventory and no previous settings", () => {
  const fresh = {
    kept: false,
    existingSettings: false,
    hasProvider: false,
    projects: 0,
    spaces: 0,
    sessions: 0,
    bots: 0,
  };
  assert.equal(shouldOfferGuide(fresh), true);
  for (const key of ["kept", "existingSettings", "hasProvider"]) {
    assert.equal(shouldOfferGuide({ ...fresh, [key]: true }), false);
  }
  for (const key of ["projects", "spaces", "sessions", "bots"]) {
    assert.equal(shouldOfferGuide({ ...fresh, [key]: 1 }), false);
    assert.equal(shouldOfferGuide({ ...fresh, [key]: undefined }), false);
  }
});

test("the backend must explicitly confirm an untouched installation before auto-offering setup", () => {
  assert.equal(hasExistingGuideSettings({ settings_configured: false }, false), false);
  assert.equal(hasExistingGuideSettings({ settings_configured: true }, false), true);
  assert.equal(hasExistingGuideSettings({ settings_configured: false }, true), true);
  assert.equal(hasExistingGuideSettings({}, false), true, "older backend is unknown, not fresh");
});

test("guide progress is bounded; invalid saved data is ignored", () => {
  assert.deepEqual(guideProgress(initialGuide), initialGuide);
  assert.equal(guideProgress({ step: 5, status: "started" }), undefined);
  assert.equal(guideProgress({ step: 2, status: "made-up" }), undefined);
  assert.equal(guideStep(0, -1).step, 0);
  assert.equal(guideStep(4, 1).step, 4);
});

test("closing and resuming retains progress; finishing dismisses the optional offer", () => {
  localStorage.clear();
  useOnboarding.setState({ open: false, progress: initialGuide, waiting: null });
  backend.reset();
  openGuide();
  assert.equal(guideWasKept(), true);
  moveGuide(1);
  suspendGuide("settings");
  assert.equal(useOnboarding.getState().open, false);
  assert.equal(useOnboarding.getState().waiting, "settings");
  openGuide();
  assert.equal(useOnboarding.getState().progress.step, 1);
  hideGuide();
  openGuide();
  assert.equal(useOnboarding.getState().progress.step, 1);
  finishGuide();
  assert.equal(useOnboarding.getState().progress.status, "finished");
  assert.equal(useOnboarding.getState().open, false);
  openGuide();
  assert.equal(useOnboarding.getState().progress.step, 0);
  assert.equal(backend.calls.length, 0);
});

test("bot role suggestions do not grant permissions or write to backend", () => {
  backend.reset();
  assert.deepEqual(
    TEAM_TEMPLATES.map((t) => t.id),
    ["engineering", "sales", "support"],
  );
  assert.equal(new Set(TEAM_TEMPLATES.map((t) => t.name)).size, TEAM_TEMPLATES.length);
  for (const t of TEAM_TEMPLATES) {
    assert.ok(t.description.length <= 500);
    assert.ok(t.roles.every(([role, purpose]) => role && purpose));
  }
  assert.equal(backend.calls.length, 0);
});
