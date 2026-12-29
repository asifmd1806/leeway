import { test } from "node:test";
import assert from "node:assert/strict";
import { decodeStudioWav } from "../src/lib/studioAudio.ts";

// A synthetic PCM WAV, with both negative and positive samples and a zero crossing.
function toneWav() {
  const samples = [0, 1000, -1000, 3000, -3000, 0];
  const wav = Buffer.alloc(44 + samples.length * 2);
  wav.write("RIFF", 0);
  wav.writeUInt32LE(wav.length - 8, 4);
  wav.write("WAVEfmt ", 8);
  wav.writeUInt32LE(16, 16);
  wav.writeUInt16LE(1, 20);
  wav.writeUInt16LE(1, 22);
  wav.writeUInt32LE(48000, 24);
  wav.writeUInt32LE(96000, 28);
  wav.writeUInt16LE(2, 32);
  wav.writeUInt16LE(16, 34);
  wav.write("data", 36);
  wav.writeUInt32LE(samples.length * 2, 40);
  samples.forEach((sample, i) => wav.writeInt16LE(sample, 44 + i * 2));
  return wav;
}

test("Studio sends WAV bytes directly to Web Audio even when CSP blocks data URL fetch", async (t) => {
  const wav = toneWav();
  const fetch = t.mock.method(globalThis, "fetch", () => {
    throw new Error("CSP blocks data: connections");
  });
  const decoded = { duration: 0.01 };
  let passed;
  const ac = {
    async decodeAudioData(buffer) {
      assert.ok(buffer instanceof ArrayBuffer);
      passed = Buffer.from(buffer);
      return decoded;
    },
  };
  const result = await decodeStudioWav(ac, "data:audio/wav;base64," + wav.toString("base64"));
  assert.equal(result, decoded);
  assert.deepEqual(passed, wav);
  assert.ok(passed.subarray(44).some((b) => b !== 0));
  assert.equal(fetch.mock.callCount(), 0);
});

test("Studio rejects invalid responses and propagates real decoder failures", async () => {
  let calls = 0;
  const ac = {
    async decodeAudioData() {
      calls++;
      throw new Error("bad audio");
    },
  };
  for (const wav of ["https://example.test/audio.wav", "data:audio/wav;base64,", "data:audio/wav;base64,!"]) {
    await assert.rejects(decodeStudioWav(ac, wav));
  }
  assert.equal(calls, 0);
  await assert.rejects(decodeStudioWav(ac, "data:audio/wav;base64," + toneWav().toString("base64")), /bad audio/);
  assert.equal(calls, 1);
});
