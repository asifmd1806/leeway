// Settings' own logic: the effort a model takes, and the spend and sandbox settings the form saves.
import assert from "node:assert/strict";
import { test } from "node:test";
import { effortName, effortOptions, fitEffort, isEffort, levelsOf } from "../src/components/settings/efforts.ts";
import {
  notificationChoices,
  presetFiles,
  presetNet,
  sandboxFrom,
  schema,
  spendFrom,
} from "../src/components/settings/form.ts";

test("a model is given the level it takes nearest to the one asked for, the higher on a tie", () => {
  assert.equal(fitEffort(["low", "medium", "high"], "medium"), "medium");
  assert.equal(fitEffort(["low", "high"], "max"), "high");
  assert.equal(fitEffort(["low", "high"], "minimal"), "low");
  assert.equal(fitEffort(["low", "high"], "medium"), "high");
  assert.equal(fitEffort(["low"], ""), "");
  assert.equal(fitEffort([], "high"), "");
});

test("a model's levels come from its provider's list, and nothing is known while it loads", () => {
  const list = { models: [{ id: "big", efforts: ["low", "max"] }, { id: "small" }] };
  assert.deepEqual(levelsOf(list, "big"), ["low", "max"]);
  assert.deepEqual(levelsOf(list, "small"), []);
  assert.deepEqual(levelsOf(list, "gone"), []);
  assert.equal(levelsOf(null, "big"), null);
});

test("effort levels have names, and the picker starts with the model's default", () => {
  assert.ok(isEffort("xhigh"));
  assert.ok(!isEffort("turbo"));
  assert.ok(!isEffort(3));
  assert.equal(effortName("xhigh"), "Extra high");
  assert.equal(effortName("turbo"), "turbo");
  assert.deepEqual(effortOptions(["low"]), [
    { value: "", label: "The model's default" },
    { value: "low", label: "Low" },
  ]);
});

test("spend limits are saved as numbers, with no limit for an empty or zero amount", () => {
  assert.deepEqual(spendFrom({ spend_on: true, spend_session: "2.50", spend_warn: "75", ctx_max: "200000" }), {
    enabled: true,
    session_usd: 2.5,
    warn_percent: 75,
    context_tokens: 200000,
  });
  assert.deepEqual(spendFrom({}), { enabled: false, session_usd: null, warn_percent: 80, context_tokens: null });
  assert.equal(spendFrom({ spend_session: "0" }).session_usd, null);
  assert.equal(spendFrom({ spend_session: "abc" }).session_usd, null);
});

test("the form takes a spend amount in dollars and an artifact size up to 10000 MB", () => {
  const amount = schema.shape.spend_session;
  assert.ok(amount.safeParse("").success);
  assert.ok(amount.safeParse("5").success);
  assert.ok(!amount.safeParse("-1").success);
  assert.ok(!amount.safeParse("five").success);
  const size = schema.shape.art_copy;
  assert.ok(size.safeParse("10000").success);
  assert.ok(!size.safeParse("10001").success);
  assert.ok(!size.safeParse("1.5").success);
});

test("a sandbox preset fills in its folders and network, and Custom keeps the person's own", () => {
  const info = {
    workspace: { write: ["/work"], deny_write: [], deny_read: ["~/.ssh"] },
    read_only: { write: [], deny_write: [], deny_read: ["~/.ssh"] },
  };
  assert.deepEqual(presetFiles(info, "workspace").write, ["/work"]);
  assert.deepEqual(presetFiles(info, "read-only").write, []);
  assert.equal(presetFiles(info, "custom"), null);
  assert.deepEqual(presetFiles(undefined, "workspace"), { deny_read: [], write: [], deny_write: [] });
  assert.equal(presetNet("workspace"), "all");
  assert.equal(presetNet("read-only"), "off");
  assert.equal(presetNet("custom"), null);
});

const sandboxForm = {
  sb_on: true,
  sb_preset: "custom",
  sb_write: "/work\n\n  /tmp/out  \n",
  sb_deny_write: "",
  sb_deny_read: "~/.ssh",
  sb_net: "allowlist",
  sb_sites: "github.com\ncrates.io",
  sb_escape: "never",
  sb_unavailable: "refuse",
  sb_was_set: false,
};

test("the sandbox policy saved is the form's, one folder or site to a line", () => {
  assert.deepEqual(sandboxFrom(sandboxForm), {
    enabled: true,
    preset: "custom",
    filesystem: { write: ["/work", "/tmp/out"], deny_write: [], deny_read: ["~/.ssh"] },
    network: { mode: "allowlist", allow: ["github.com", "crates.io"] },
    escape: "never",
    if_unavailable: "refuse",
  });
});

test("a sandbox that was never set and is still off isn't saved, and one turned off after is", () => {
  assert.equal(sandboxFrom({ ...sandboxForm, sb_on: false }), null);
  assert.equal(sandboxFrom({ ...sandboxForm, sb_on: false, sb_was_set: true }).enabled, false);
});

test("notifications use only two bot choices and never broaden urgent-only or muted preferences", () => {
  assert.deepEqual(notificationChoices({ a: "all", b: "urgent", c: "off", d: "unknown" }), {
    a: "all",
    b: "off",
    c: "off",
    d: "off",
  });
  assert.deepEqual(notificationChoices(), {});
  assert.ok(schema.shape.nt_bots.safeParse({ a: "all", b: "off" }).success);
  assert.ok(!schema.shape.nt_bots.safeParse({ a: "urgent" }).success);
  assert.equal(schema.shape.nt_digest, undefined);
  assert.equal(schema.shape.nt_hour, undefined);
});
