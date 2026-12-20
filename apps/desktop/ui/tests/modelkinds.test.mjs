// Run with `npm test` (Node 22 strips the TypeScript types itself).
import { test } from "node:test";
import assert from "node:assert/strict";
import { does, isChat, kindOf, outputRank } from "../src/components/settings/modelKinds.ts";

test("a model that says nothing about media is a chat model", () => {
  assert.equal(does({}), "Chat");
  assert.ok(isChat(undefined, undefined));
  assert.equal(kindOf(undefined, undefined), "chat");
});

test("a media model is named by what it takes in and makes", () => {
  assert.equal(does({ input: ["text", "image"], output: "image" }), "Text to image, Image to image");
  assert.equal(does({ input: ["audio"], output: "text" }), "Speech to text");
  assert.equal(kindOf(["audio"], "text"), "speech_to_text");
  assert.equal(kindOf(["image"], "video"), "image_to_video");
  assert.ok(!isChat(["audio"], "text"));
});

test("a chat model that watches video is still a chat model", () => {
  assert.equal(does({ input: ["video", "text"], output: "text" }), "Chat, Video to text");
  assert.equal(kindOf(["video", "text"], "text"), "chat");
  assert.ok(
    outputRank({ input: ["video", "text"], output: "text" }) < outputRank({ input: ["text"], output: "image" }),
  );
});
