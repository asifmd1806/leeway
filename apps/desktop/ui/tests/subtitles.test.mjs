// Run with `npm test` (Node 22 strips the TypeScript types itself).
import { test } from "node:test";
import assert from "node:assert/strict";
import { isSubtitles, parseSubtitles } from "../src/lib/subtitles.ts";

test("srt cues", () => {
  const cues = parseSubtitles(
    "1\r\n00:00:01,000 --> 00:00:02,500\r\nHello\r\nthere\r\n\r\n2\r\n00:01:02,250 --> 00:01:03,000\r\n<i>Bye</i>\r\n",
  );
  assert.deepEqual(cues, [
    { start: 1_000_000, end: 2_500_000, text: "Hello\nthere" },
    { start: 62_250_000, end: 63_000_000, text: "Bye" },
  ]);
});

test("vtt cues skip the header and notes", () => {
  const cues = parseSubtitles(
    "WEBVTT\n\nNOTE made by hand\n\nintro\n00:05.5 --> 00:07.000 align:start\n<v Sam>Hi\n\n1:00:00.000 --> 1:00:01.000\nLate\n",
  );
  assert.deepEqual(cues, [
    { start: 5_500_000, end: 7_000_000, text: "Hi" },
    { start: 3_600_000_000, end: 3_601_000_000, text: "Late" },
  ]);
});

test("subtitle files by name", () => {
  assert.equal(isSubtitles("talk.SRT"), true);
  assert.equal(isSubtitles("talk.vtt"), true);
  assert.equal(isSubtitles("talk.txt"), false);
  assert.deepEqual(parseSubtitles("no times here"), []);
});
