import { test } from "node:test";
import assert from "node:assert/strict";
import { agendaGroups, civilDate, relativeDue, upcomingDue } from "../src/lib/scheduleAgenda.ts";
import { describeWhen } from "../src/store/schedules.ts";

const at = (s) => new Date(s).getTime() / 1000;
const row = (id, due, fields = {}) => ({ id, name: id, next_run: due, paused: false, ended: false, ...fields });

test("agenda groups authoritative instants by computer timezone and Monday-based week", () => {
  const now = at("2026-12-28T20:30:00Z"); // Tuesday 02:00 in Kolkata, Monday in UTC.
  const rows = [
    row("later", at("2027-01-04T01:00:00Z")),
    row("tomorrow", at("2026-12-30T01:00:00Z")),
    row("today-late", at("2026-12-29T02:00:00Z")),
    row("today-first", at("2026-12-29T00:00:00Z")),
    row("week", at("2027-01-01T00:00:00Z")),
    row("overdue", at("2026-12-28T10:00:00Z")),
    row("paused", at("2026-12-29T03:00:00Z"), { paused: true }),
    row("ended", null, { ended: true }),
    row("bot-paused", at("2026-12-29T04:00:00Z"), { bot: "sleeping" }),
    row("no-next", null),
  ];
  assert.equal(civilDate(now, "Asia/Kolkata"), "2026-12-29");
  const groups = agendaGroups(rows, now, "Asia/Kolkata", new Set(["sleeping"]));
  assert.deepEqual(
    groups.map((g) => [g.key, g.schedules.map((s) => s.id)]),
    [
      ["today", ["overdue", "today-first", "today-late"]],
      ["tomorrow", ["tomorrow"]],
      ["week", ["week"]],
      ["later", ["later"]],
      ["inactive", ["bot-paused", "ended", "no-next", "paused"]],
    ],
  );
  assert.equal(rows[0].id, "later", "source list stays intact");
});

test("Sunday still shows Monday as Tomorrow rather than Later", () => {
  const now = at("2026-12-27T12:00:00Z");
  const rows = [row("Monday", at("2026-12-28T12:00:00Z")), row("Tuesday", at("2026-12-29T12:00:00Z"))];
  assert.deepEqual(
    agendaGroups(rows, now, "UTC", new Set()).map((g) => g.key),
    ["tomorrow", "later"],
  );
});

test("paused, ended, or missing due times never become future events and labels don't fabricate runs", () => {
  assert.equal(upcomingDue(row("bot", 500, { bot: "b" }), new Set(["b"])), null);
  assert.equal(upcomingDue(row("ended", 500, { ended: true }), new Set()), null);
  assert.equal(upcomingDue(row("none", null), new Set()), null);
  assert.equal(relativeDue(50, 120), "Overdue");
  assert.equal(relativeDue(220, 200), "Due now");
  assert.equal(relativeDue(6000, 2220), "In 1 h 3 min");
  assert.equal(relativeDue(29 * 3600, 0), "In 1 d 5 h");
  assert.match(describeWhen({ every: "monthly", days: [31], times: ["09:00"] }), /month's last day/);
});
