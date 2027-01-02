import assert from "node:assert/strict";
import { test } from "node:test";
import { botRosterStatus } from "../src/lib/botRosterStatus.ts";

const bot = { id: "bot", chat: "main", paused: false, offline: false };
const row = (id, project, extra = {}) => ({ id, project, ...extra });
const wait = (session, extra = {}) => ({ session, ...extra });
const status = (b = bot, rows = [], running = [], waiting = [], schedules = [], busy = null, open = null) =>
  botRosterStatus(b, rows, running, waiting, schedules, busy, open);

test("no empty or unrelated activity is invented, and main chat and known tasks can work", () => {
  assert.equal(status(), null);
  assert.equal(status(bot, [row("other", "somebody", { running: true })], ["unknown"]), null);
  assert.equal(status(bot, [], ["main"]), "running");
  assert.equal(status(bot, [row("task", "bot")], ["task"]), "running");
  assert.equal(status(bot, [row("task", "bot", { running: true })]), "running");
  assert.equal(status(bot, [row("archived", "bot", { archived: true, running: true })]), null);
  assert.equal(status(bot, [], [], [], [], "main"), "running");
});
test("attention is attributable to the main chat, a known thread or routine; it outranks ongoing work", () => {
  assert.equal(status(bot, [], [], [wait("other")]), null);
  assert.equal(status(bot, [], ["main"], [wait("main")]), "waiting");
  assert.equal(status(bot, [], [], [wait("task", { thread_of: { id: "main" } })]), "waiting");
  assert.equal(status(bot, [row("task", "bot")], [], [wait("task")]), "waiting");
  const schedules = [{ id: "routine", bot: "bot", runs: [{ status: "running" }] }];
  assert.equal(status(bot, [], [], [wait("", { schedule_id: "routine" })], schedules), "waiting");
  assert.equal(status(bot, [], [], [], schedules), "running");
});
test("offline, paused routines, and unread main chat use their evidence, never obscure active work with paused", () => {
  assert.equal(status({ ...bot, offline: true }, [], ["main"], [wait("main")]), "offline");
  assert.equal(status({ ...bot, paused: true }), "paused");
  assert.equal(status({ ...bot, paused: true }, [], ["main"]), "running");
  assert.equal(status(bot, [row("main", "bot", { unseen: true })]), "unseen");
  assert.equal(status(bot, [row("main", "bot", { unseen: true })], [], [], [], null, "main"), null);
});
