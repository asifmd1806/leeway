import { test } from "node:test";
import assert from "node:assert/strict";
import { backend } from "./support/backend.mjs";
import {
  readSessionThreads,
  refreshSessionThreads,
  sessionThreadSnapshot,
  subscribeSessionThreads,
} from "../src/store/sessionThreads.ts";

const result = (...ids) => ({ threads: ids.map((id) => ({ id })) });
function defer() {
  let resolve, reject;
  const promise = new Promise((yes, no) => {
    resolve = yes;
    reject = no;
  });
  return { promise, resolve, reject };
}
const flush = async () => {
  for (let i = 0; i < 10; i++) await Promise.resolve();
};

test("three session views and a direct read share initial request, snapshot and subsequent polls", async (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  backend.reset();
  let value = result("oldest", "newest");
  backend.answer("session_threads", () => value);
  const seen = [[], [], []];
  const off = seen.map((updates) => subscribeSessionThreads("bot", () => updates.push(sessionThreadSnapshot("bot"))));
  assert.deepEqual(backend.sent("session_threads"), [{ id: "bot" }]);
  await readSessionThreads("bot");
  assert.equal(backend.sent("session_threads").length, 1);
  assert.equal(seen[0][0], seen[1][0]);
  assert.equal(seen[0][0], seen[2][0]);
  assert.deepEqual(seen[0][0].tasks, value.threads);
  value = result("updated");
  t.mock.timers.tick(3000);
  await flush();
  assert.equal(backend.sent("session_threads").length, 2);
  assert.deepEqual(seen[2].at(-1).tasks, value.threads);
  off[0]();
  t.mock.timers.tick(3000);
  await flush();
  assert.equal(seen[0].length, 2);
  assert.equal(seen[1].length, 3);
  off[1]();
  off[2]();
  t.mock.timers.tick(9000);
  await flush();
  assert.equal(backend.sent("session_threads").length, 3);
  assert.deepEqual(sessionThreadSnapshot("bot"), { tasks: [], loaded: false });
});

test("pending polls never overlap; refresh after a write queues just one fresh read", async (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  backend.reset();
  const requests = [];
  backend.answer("session_threads", () => {
    const r = defer();
    requests.push(r);
    return r.promise;
  });
  const off = subscribeSessionThreads("busy", () => {});
  t.mock.timers.tick(12000);
  assert.equal(requests.length, 1);
  const after = refreshSessionThreads("busy");
  assert.equal(after, refreshSessionThreads("busy"));
  requests[0].resolve(result("before"));
  await flush();
  assert.equal(requests.length, 2);
  requests[1].resolve(result("after"));
  await after;
  assert.deepEqual(sessionThreadSnapshot("busy").tasks, result("after").threads);
  off();
  t.mock.timers.tick(12000);
  await flush();
  assert.equal(requests.length, 2);
});

test("switching keys and unmounting cannot leak stale responses; failed polls keep last successful tasks", async (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  backend.reset();
  const old = defer();
  let fail = false;
  backend.answer("session_threads", ({ id }) =>
    id === "old" ? old.promise : fail ? Promise.reject(new Error("offline")) : result("new"),
  );
  const offOld = subscribeSessionThreads("old", () => assert.fail("unmounted old listener notified"));
  offOld();
  let updates = 0;
  const offNew = subscribeSessionThreads("new", () => updates++);
  await readSessionThreads("new");
  old.resolve(result("obsolete"));
  await flush();
  assert.equal(updates, 1);
  assert.deepEqual(sessionThreadSnapshot("new"), { tasks: result("new").threads, loaded: true });
  assert.deepEqual(sessionThreadSnapshot("old"), { tasks: [], loaded: false });
  assert.deepEqual(sessionThreadSnapshot(null), { tasks: [], loaded: true });
  fail = true;
  await refreshSessionThreads("new");
  assert.deepEqual(sessionThreadSnapshot("new"), { tasks: result("new").threads, loaded: true });
  offNew();
});

test("a remount while the first request is pending reuses it; a failed first read marks loaded", async () => {
  backend.reset();
  const pending = defer();
  backend.answer("session_threads", () => pending.promise);
  const off = subscribeSessionThreads("strict", () => {});
  off();
  const again = subscribeSessionThreads("strict", () => {});
  assert.equal(backend.sent("session_threads").length, 1);
  pending.reject(new Error("unavailable"));
  await readSessionThreads("strict");
  assert.deepEqual(sessionThreadSnapshot("strict"), { tasks: [], loaded: true });
  again();
});
