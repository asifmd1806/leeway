import { test } from "node:test";
import assert from "node:assert/strict";
import { createUpdater, UPDATE_INTERVAL as hour } from "../src/store/update.ts";

const settle = () => new Promise((resolve) => setImmediate(resolve));
const deferred = () => {
  let resolve, reject;
  const promise = new Promise((ok, bad) => {
    resolve = ok;
    reject = bad;
  });
  return { promise, resolve, reject };
};
function fixture({ offered = true, persisted = new Set(), responses = [], installs = [] } = {}) {
  let now = 0,
    serial = 0,
    checks = 0,
    probes = 0;
  const timers = new Map(),
    wake = new Set(),
    progress = new Set(),
    notices = [],
    installed = [];
  const advance = async (ms) => {
    now += ms;
    for (const [id, t] of [...timers]) {
      if (t.at <= now && timers.delete(id)) t.fn();
    }
    await settle();
  };
  const { store, start } = createUpdater({
    offered: async () => {
      probes++;
      return offered;
    },
    check: async () => {
      checks++;
      const response = responses.shift();
      if (response instanceof Error) throw response;
      return response ?? { version: null };
    },
    install: async (version) => {
      installed.push(version);
      return installs.shift();
    },
    notify: (version) => notices.push(version),
    wasNotified: (version) => persisted.has(version),
    markNotified: (version) => persisted.add(version),
    now: () => now,
    later: (fn, ms) => {
      const id = ++serial;
      timers.set(id, { at: now + ms, fn });
      return id;
    },
    cancel: (id) => timers.delete(id),
    wake: (fn) => {
      wake.add(fn);
      return () => wake.delete(fn);
    },
    progress: async (fn) => {
      progress.add(fn);
      return () => progress.delete(fn);
    },
  });
  return {
    store,
    start,
    advance,
    notices,
    persisted,
    installed,
    responses,
    timers,
    probes: () => probes,
    checks: () => checks,
    wake: () => {
      for (const fn of wake) fn();
    },
    progress: (event) => {
      for (const fn of progress) fn(event);
    },
    listeners: () => wake.size + progress.size,
    jump: (ms) => {
      now += ms;
    },
  };
}
const version = (v) => ({ version: v, notes: "Actual fixture notes." });

test("startup, hourly checks and focus coalesce; each release is announced once across restarts", async () => {
  const a = fixture({ responses: [version("0.1.309"), version("0.1.309"), version("0.1.310"), version("0.1.309")] });
  const stop = a.start();
  await settle();
  assert.equal(a.checks(), 1);
  assert.deepEqual(a.notices, ["0.1.309"]);
  assert.equal(a.store.getState().available.notes, "Actual fixture notes.");
  assert.equal(a.installed.length, 0);
  a.wake();
  await settle();
  await a.advance(hour - 1);
  assert.equal(a.checks(), 1);
  await a.advance(1);
  assert.equal(a.checks(), 2);
  assert.equal(a.notices.length, 1);
  a.jump(hour + 500);
  a.wake();
  a.wake();
  await settle();
  assert.equal(a.checks(), 3);
  assert.deepEqual(a.notices, ["0.1.309", "0.1.310"]);
  await a.advance(hour);
  assert.equal(a.checks(), 4);
  assert.equal(a.notices.length, 2);
  stop();
  assert.equal(a.timers.size, 0);
  const b = fixture({ persisted: a.persisted, responses: [version("0.1.309")] });
  const stopB = b.start();
  await settle();
  assert.equal(b.checks(), 1);
  assert.deepEqual(b.notices, []);
  assert.equal(b.store.getState().available.version, "0.1.309");
  stopB();
});

test("source or Store-managed builds never check, announce or install", async () => {
  const a = fixture({ offered: false });
  const stop = a.start();
  await settle();
  a.wake();
  await a.advance(hour * 3);
  await a.store.getState().check();
  await a.store.getState().install();
  assert.equal(a.checks(), 0);
  assert.equal(a.installed.length, 0);
  assert.equal(a.notices.length, 0);
  stop();
  assert.equal(a.listeners(), 0);
});

test("StrictMode repeated mount and pending manual checks share one capability and request", async () => {
  const check = deferred();
  const a = fixture({ responses: [check.promise] });
  const first = a.start();
  first();
  const stop = a.start();
  await settle();
  assert.equal(a.probes(), 1);
  assert.equal(a.checks(), 1);
  const one = a.store.getState().check();
  const two = a.store.getState().check();
  assert.equal(one, two);
  a.jump(hour * 2);
  a.wake();
  await a.advance(0);
  assert.equal(a.checks(), 1);
  assert.equal(a.installed.length, 0);
  check.resolve(version("0.1.310"));
  await one;
  await settle();
  assert.deepEqual(a.notices, ["0.1.310"]);
  stop();
  assert.equal(a.listeners(), 0);
});

test("manual install is version-bound, pauses discovery and exposes progress and an explicit retry", async () => {
  const download = deferred(),
    retry = deferred();
  const a = fixture({ responses: [version("0.1.309")], installs: [download.promise, retry.promise] });
  const stop = a.start();
  await settle();
  const installing = a.store.getState().install();
  await a.store.getState().install();
  await a.store.getState().check();
  a.jump(hour * 3);
  a.wake();
  await a.advance(0);
  assert.deepEqual(a.installed, ["0.1.309"]);
  assert.equal(a.checks(), 1);
  assert.equal(a.store.getState().step.kind, "downloading");
  a.progress({ done: 5, total: 10 });
  assert.equal(a.store.getState().step.percent, 50);
  a.progress({ installing: true });
  assert.equal(a.store.getState().step.kind, "installing");
  a.progress({ done: 10, total: 10 });
  assert.equal(a.store.getState().step.kind, "installing");
  download.reject(new Error("fixture installer failed"));
  await installing;
  assert.deepEqual(a.store.getState().step, { kind: "failed", error: "fixture installer failed", during: "install" });
  assert.equal(a.store.getState().available.version, "0.1.309");
  a.wake();
  await settle();
  assert.equal(a.checks(), 1);
  const second = a.store.getState().install();
  assert.deepEqual(a.installed, ["0.1.309", "0.1.309"]);
  retry.resolve();
  await second;
  assert.equal(a.store.getState().step.during, "check");
  assert.equal(a.store.getState().available.version, "0.1.309");
  stop();
});

test("transient discovery failures never invent or dismiss a known offer; successful null clears it", async () => {
  const a = fixture({
    responses: [new Error("offline"), version("0.1.309"), new Error("offline again"), { version: null }],
  });
  const stop = a.start();
  await settle();
  assert.equal(a.store.getState().available, null);
  assert.equal(a.notices.length, 0);
  assert.equal(a.store.getState().step.during, "check");
  await a.advance(hour);
  assert.equal(a.notices.length, 1);
  await a.advance(hour);
  assert.equal(a.notices.length, 1);
  assert.equal(a.store.getState().available.version, "0.1.309");
  await a.store.getState().install();
  assert.equal(a.installed.length, 0);
  await a.store.getState().check();
  assert.equal(a.store.getState().available, null);
  assert.equal(a.store.getState().step.kind, "latest");
  stop();
});

test("disposed monitor ignores a late check and notification; a fresh mount can check again", async () => {
  const check = deferred();
  const a = fixture({ responses: [check.promise, { version: "0.1.310", notes: "" }] });
  const stop = a.start();
  await settle();
  assert.equal(a.checks(), 1);
  stop();
  check.resolve(version("0.1.309"));
  await settle();
  a.jump(hour * 2);
  a.wake();
  await a.advance(0);
  assert.equal(a.checks(), 1);
  assert.deepEqual(a.notices, []);
  assert.equal(a.store.getState().available, null);
  assert.equal(a.timers.size, 0);
  assert.equal(a.listeners(), 0);
  const resume = a.start();
  await settle();
  assert.equal(a.checks(), 2);
  assert.deepEqual(a.notices, ["0.1.310"]);
  assert.equal(a.store.getState().available.notes, null);
  resume();
});

test("malformed version metadata never masquerades as an update", async () => {
  const a = fixture({ responses: [{ version: " " }, { version: 42 }, { version: null }] });
  const stop = a.start();
  await settle();
  assert.equal(a.store.getState().available, null);
  assert.equal(a.store.getState().step.kind, "failed");
  await a.store.getState().check();
  assert.equal(a.store.getState().step.kind, "failed");
  assert.deepEqual(a.notices, []);
  await a.store.getState().check();
  assert.equal(a.store.getState().step.kind, "latest");
  stop();
});
