// Run with `npm test` (Node 22 strips the TypeScript types itself).
import { test } from "node:test";
import assert from "node:assert/strict";
import { replyTo } from "../src/lib/talkReply.ts";

const user = (text) => ({ kind: "user", text });
const said = (text) => ({ kind: "assistant", text });

test("no reply until the message is in the chat", () => {
  assert.equal(replyTo([user("hello"), said("Hi.")], "what time is it"), null);
  assert.equal(replyTo([user("what time is it")], "what time is it"), "");
});

test("an earlier turn's answer still coming isn't taken for this one", () => {
  const history = [user("tell me about Rome"), said("Rome was founded"), user("and Paris?"), said("Paris is"), said("the capital.")];
  assert.equal(replyTo(history, "and Paris?"), "Paris is\n\nthe capital.");
  assert.equal(replyTo(history, "tell me about Rome"), "Rome was founded");
});

test("a report that woke the bot ends the reply", () => {
  const history = [user("check the build"), said("On it."), { kind: "report", text: "done", thread: "t", state: "done", title: "x" }, said("The build passed.")];
  assert.equal(replyTo(history, "check the build"), "On it.");
});

test("a message joined into a running turn is found inside it", () => {
  const history = [user("first thing\n\nsecond thing"), { kind: "tool", name: "bash" }, said("Both done.")];
  assert.equal(replyTo(history, "second thing"), "Both done.");
});

test("the same words said again find the newest", () => {
  const history = [user("yes"), said("Booked."), user("yes"), said("Sent.")];
  assert.equal(replyTo(history, "yes"), "Sent.");
});
