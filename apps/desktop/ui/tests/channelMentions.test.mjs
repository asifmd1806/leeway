import { test } from "node:test";
import assert from "node:assert/strict";
import {
  editMentions,
  emptyMentionDraft,
  mentionQuery,
  mentionRecipients,
  selectMention,
} from "../src/lib/channelMentions.ts";

test("typed or pasted @names never authorize a bot; autocomplete selection does", () => {
  const raw = { ...emptyMentionDraft, text: "Please @Scout" };
  assert.deepEqual(mentionRecipients(raw).targets, []);
  assert.deepEqual(mentionQuery(raw, raw.text.length), { start: 7, query: "scout" });
  const selected = selectMention(raw, 7, raw.text.length, "Scout", ["scout-id"], false);
  assert.equal(selected.text, "Please @Scout ");
  assert.deepEqual(mentionRecipients(selected), { targets: ["scout-id"], channel: false, required: false });
});

test("editing or deleting selected mention removes its authority, even when raw name is repeated", () => {
  const original = selectMention({ ...emptyMentionDraft, text: "@" }, 0, 1, "Scout", ["s"], false);
  const append = editMentions(original, "@Scout @Scout", { start: 7, end: 7 }, 13);
  assert.deepEqual(mentionRecipients(append).targets, ["s"]);
  const remove = editMentions(append, "@Scout", { start: 0, end: 7 }, 0);
  assert.deepEqual(mentionRecipients(remove).targets, []);
  const edit = editMentions(original, "@ScXut ", { start: 3, end: 4 }, 4);
  assert.deepEqual(mentionRecipients(edit).targets, []);
  const adjacent = editMentions(original, "@ScoutX ", { start: 6, end: 6 }, 7);
  assert.deepEqual(mentionRecipients(adjacent).targets, []);
});

test("ordinary surrounding edits keep selected identities and channel snapshot deduplicates overlaps", () => {
  const first = selectMention({ ...emptyMentionDraft, text: "@" }, 0, 1, "Scout", ["s"], false);
  const typing = editMentions(first, "@Scout @", { start: 7, end: 7 }, 8);
  const channel = selectMention(typing, 7, 8, "channel", ["s", "b"], true);
  assert.deepEqual(mentionRecipients({ ...channel, required: true }), {
    targets: ["b", "s"],
    channel: true,
    required: true,
  });
  const prefix = editMentions(channel, "Hi " + channel.text, { start: 0, end: 0 }, 3);
  assert.deepEqual(mentionRecipients(prefix).targets, ["b", "s"]);
  const del = editMentions(channel, "@Scout ", { start: 7, end: channel.text.length }, 7);
  assert.deepEqual(mentionRecipients(del), { targets: ["s"], channel: false, required: false });
});
