import assert from "node:assert/strict";
import test from "node:test";
import { BOT_AVATARS } from "../src/lib/botAvatars.ts";
import { COORDINATOR_PURPOSE, identityForPortrait, portraitPersona } from "../src/lib/botPersonas.ts";

const portrait = (name) => ({ kind: "icon", name: `avatar-${name}` });
const blank = { name: "", purpose: "" };
const untouched = { name: false, purpose: false };

test("every approved character has distinct editable name and role suggestions, without tool authority", () => {
  assert.equal(BOT_AVATARS.length, 64);
  const identities = BOT_AVATARS.map((avatar) => {
    const identity = portraitPersona({ kind: "icon", name: avatar.id });
    assert.ok(identity, avatar.id);
    assert.equal(identity.name, avatar.label);
    assert.doesNotMatch(identity.purpose, /Flag work outside this focus/);
    assert.doesNotMatch(identity.purpose, /user's explicit direction/);
    return identity;
  });
  assert.equal(new Set(identities.map((identity) => identity.purpose)).size, 64);
  assert.match(portraitPersona(portrait("scientist")).purpose, /research questions/);
  assert.match(portraitPersona(portrait("echo")).purpose, /software/);
});

test("switching a portrait changes only untouched identity fields", () => {
  const engineer = identityForPortrait(blank, untouched, portrait("engineer"));
  assert.deepEqual(engineer, portraitPersona(portrait("engineer")));
  const artist = identityForPortrait(engineer, untouched, portrait("artist"));
  assert.deepEqual(artist, portraitPersona(portrait("artist")));
  const renamed = { ...artist, name: "Nimbus" };
  const scientist = identityForPortrait(renamed, { name: true, purpose: false }, portrait("scientist"));
  assert.equal(scientist.name, "Nimbus");
  assert.equal(scientist.purpose, portraitPersona(portrait("scientist")).purpose);
  const custom = { ...scientist, purpose: "My own role, not the suggested one." };
  assert.deepEqual(identityForPortrait(custom, { name: true, purpose: true }, portrait("chef")), custom);
  assert.deepEqual(
    identityForPortrait({ name: "", purpose: custom.purpose }, { name: true, purpose: true }, portrait("chef")),
    { name: "", purpose: custom.purpose },
  );
});

test("initials, simple icons, custom images and unknown portraits do not invent a role", () => {
  for (const picture of [
    { kind: "letter", tone: 0 },
    { kind: "icon", name: "search" },
    { kind: "icon", name: "avatar-not-a-bundled-role" },
    { kind: "image", data: "test" },
  ]) {
    assert.equal(portraitPersona(picture), undefined);
    assert.deepEqual(identityForPortrait(portraitPersona(portrait("engineer")), untouched, picture), blank);
    const custom = { name: "N", purpose: "Own role" };
    assert.deepEqual(identityForPortrait(custom, { name: true, purpose: true }, picture), custom);
  }
});

test("Coordinator is a distinct editable purpose, not a portrait or authority grant", () => {
  assert.ok(COORDINATOR_PURPOSE.length < 1000);
  assert.match(COORDINATOR_PURPOSE, /stated purposes and known capabilities/);
  assert.match(COORDINATOR_PURPOSE, /dependencies/);
  assert.match(COORDINATOR_PURPOSE, /verify and combine outcomes/);
  assert.doesNotMatch(COORDINATOR_PURPOSE, /always allow|bypass|primary bot|permission/i);
  const coordinator = { name: "Atlas", purpose: COORDINATOR_PURPOSE };
  assert.deepEqual(identityForPortrait(coordinator, { name: true, purpose: true }, portrait("chef")), coordinator);
  assert.notEqual(portraitPersona(portrait("atlas")).purpose, COORDINATOR_PURPOSE);
});
