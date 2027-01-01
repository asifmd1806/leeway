import test from "node:test";
import assert from "node:assert/strict";
import { standaloneChats } from "../src/lib/standaloneChats.ts";

test("global Chats excludes every workspace-owned row including pinned, missing and scheduled owners", () => {
  const rows = [
    { id: "regular" },
    { id: "independent-run", schedule: "personal" },
    { id: "pinned", pinned: true },
    { id: "bot-main", pinned: true },
    { id: "bot-child", project: "bot" },
    { id: "space", space: "space", pinned: true },
    { id: "legacy", project: "deleted-project" },
    { id: "robot-routine", schedule: "routine" },
    { id: "space-run", schedule: "space-schedule" },
  ];
  const schedules = [{ id: "personal" }, { id: "routine", bot: "bot" }, { id: "space-schedule", space: "space" }];
  assert.deepEqual(
    standaloneChats(rows, [{ chat: "bot-main" }], schedules).map((r) => r.id),
    ["regular", "independent-run", "pinned"],
  );
});
