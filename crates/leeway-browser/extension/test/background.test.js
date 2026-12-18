// The extension's worker against a pretend Chrome: run with `node --test crates/leeway-browser/extension/test`.

const test = require("node:test");
const assert = require("node:assert");
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");

const SOURCE = fs.readFileSync(path.join(__dirname, "..", "background.js"), "utf8");

function pretendChrome() {
  const listeners = {};
  const on = (name) => ({ addListener: (f) => (listeners[name] = listeners[name] || []).push(f) });
  const fire = (name, ...args) => (listeners[name] || []).forEach((f) => f(...args));
  const posted = [];
  const port = {};
  const state = { tabs: new Map(), next: 10, sent: [], attached: new Set(), downloads: new Map(), grouped: [] };
  const chrome = {
    runtime: {
      connectNative: () => ({
        postMessage: (m) => posted.push(JSON.parse(JSON.stringify(m))),
        onMessage: { addListener: (f) => (port.message = f) },
        onDisconnect: { addListener: (f) => (port.disconnect = f) },
      }),
      getManifest: () => ({ version: "0.1.0" }),
      onStartup: on("startup"),
      onInstalled: on("installed"),
    },
    action: { setTitle: async () => {} },
    alarms: { create() {}, onAlarm: on("alarm") },
    windows: { getLastFocused: async () => ({ id: 1 }), create: async () => ({ tabs: [] }), update: async () => ({}) },
    tabs: {
      create: async ({ windowId, url }) => {
        const tab = { id: state.next++, windowId, url, title: "" };
        state.tabs.set(tab.id, tab);
        return tab;
      },
      get: async (id) => {
        if (!state.tabs.has(id)) throw new Error("No tab");
        return state.tabs.get(id);
      },
      remove: async (id) => {
        state.tabs.delete(id);
        fire("tabs.onRemoved", id);
      },
      update: async (id) => state.tabs.get(id),
      group: async ({ tabIds }) => {
        state.grouped.push(...tabIds);
        return 5;
      },
      onRemoved: on("tabs.onRemoved"),
      onUpdated: on("tabs.onUpdated"),
      onCreated: on("tabs.onCreated"),
    },
    tabGroups: { query: async () => [], update: async () => ({}) },
    debugger: {
      attach: async ({ tabId }) => {
        state.attached.add(tabId);
      },
      detach: async ({ tabId }) => {
        state.attached.delete(tabId);
      },
      getTargets: async () => [...state.tabs.values()].map((t) => ({ id: `T${t.id}`, tabId: t.id, type: "page" })),
      sendCommand: async (target, method, params) => {
        state.sent.push(JSON.parse(JSON.stringify({ target, method, params })));
        return { done: method };
      },
      onEvent: on("debugger.onEvent"),
      onDetach: on("debugger.onDetach"),
    },
    downloads: {
      search: async ({ id }) => [state.downloads.get(id)].filter(Boolean),
      cancel: async () => {},
      onCreated: on("downloads.onCreated"),
      onChanged: on("downloads.onChanged"),
    },
  };
  const context = vm.createContext({
    chrome,
    navigator: { userAgent: "Mozilla/5.0 (X11; Linux x86_64) Chrome/137.0.7151.55 Safari/537.36" },
    setTimeout,
    clearTimeout,
    setInterval,
    clearInterval,
    console,
  });
  vm.runInContext(SOURCE, context);
  const timers = [];
  return {
    chrome,
    fire,
    posted,
    state,
    host: (m) => port.message(m),
    // Messages for Leeway `c` (what it would read), and the answer to command `id`.
    to: (c) => posted.filter((p) => p.c === c).map((p) => p.m),
    timers,
  };
}

async function until(what) {
  for (let i = 0; i < 200; i++) {
    const v = what();
    if (v) return v;
    await new Promise((r) => setTimeout(r, 5));
  }
  throw new Error("timed out");
}

let next = 0;
async function call(f, c, method, params = {}, sessionId) {
  const id = ++next;
  f.host({ c, m: { id, method, params, sessionId } });
  return until(() => f.to(c).find((m) => m.id === id));
}

test("says hello with this Chrome's version", () => {
  const f = pretendChrome();
  assert.deepStrictEqual(f.posted[0], { hello: { browser: "Chrome/137.0.7151.55", version: "0.1.0" } });
});

test("opens a tab of Leeway's own, in its group, and hands its commands to it", async () => {
  const f = pretendChrome();
  f.host({ c: 1, open: true });
  const created = await call(f, 1, "Target.createTarget", { url: "about:blank" });
  assert.deepStrictEqual(created.result, { targetId: "T10" });
  const msgs = f.to(1);
  const attached = msgs.findIndex((m) => m.method === "Target.attachedToTarget");
  assert.ok(attached >= 0 && attached < msgs.indexOf(created), "Leeway hears of the tab before the answer");
  assert.strictEqual(msgs[attached].params.sessionId, "tab-10");
  assert.strictEqual(msgs[attached].params.targetInfo.targetId, "T10");
  assert.ok(f.state.attached.has(10));
  assert.deepStrictEqual(f.state.grouped, [10]);

  const nav = await call(f, 1, "Page.navigate", { url: "https://example.com" }, "tab-10");
  assert.deepStrictEqual(nav.result, { done: "Page.navigate" });
  assert.deepStrictEqual(f.state.sent.at(-1).target, { tabId: 10 });

  // A frame inside the tab: its events and commands go by its own session.
  f.fire("debugger.onEvent", { tabId: 10 }, "Target.attachedToTarget", { sessionId: "F1", targetInfo: { type: "iframe" } });
  assert.strictEqual(f.to(1).at(-1).sessionId, "tab-10");
  await call(f, 1, "Fetch.enable", {}, "F1");
  assert.deepStrictEqual(f.state.sent.at(-1).target, { tabId: 10, sessionId: "F1" });
  f.fire("debugger.onEvent", { tabId: 10, sessionId: "F1" }, "Fetch.requestPaused", { requestId: "r1" });
  assert.strictEqual(f.to(1).at(-1).sessionId, "F1");

  // Title and address changes reach Leeway.
  f.fire("tabs.onUpdated", 10, { title: "Example" }, { title: "Example", url: "https://example.com/" });
  assert.deepStrictEqual(f.to(1).at(-1), { method: "Target.targetInfoChanged", params: { targetInfo: { targetId: "T10", type: "page", title: "Example", url: "https://example.com/", attached: true } } });
});

test("keeps each Leeway to the tabs it opened, and never shows it the person's", async () => {
  const f = pretendChrome();
  f.host({ c: 1, open: true });
  f.host({ c: 2, open: true });
  f.state.tabs.set(3, { id: 3, url: "https://mail.example.com", title: "Mail" });
  await call(f, 1, "Target.createTarget");
  assert.match((await call(f, 2, "Runtime.evaluate", { expression: "1" }, "tab-10")).error.message, /closed/);
  assert.match((await call(f, 2, "Target.attachToTarget", { targetId: "T10" })).error.message, /only use the tabs it opened/);
  assert.match((await call(f, 1, "Target.attachToTarget", { targetId: "T3" })).error.message, /only use the tabs it opened/);
  assert.deepStrictEqual((await call(f, 2, "Target.getTargets")).result, { targetInfos: [] });
  assert.strictEqual((await call(f, 1, "Target.getTargets")).result.targetInfos.length, 1);
  assert.match((await call(f, 1, "Browser.crash")).error.message, /isn't available/);
});

test("drives the tabs its tabs open, and says when one closes", async () => {
  const f = pretendChrome();
  f.host({ c: 1, open: true });
  await call(f, 1, "Target.createTarget");
  f.state.tabs.set(11, { id: 11, url: "about:blank", title: "" });
  f.fire("tabs.onCreated", { id: 11, openerTabId: 10 });
  const popup = await until(() => f.to(1).find((m) => m.method === "Target.attachedToTarget" && m.params.sessionId === "tab-11"));
  assert.strictEqual(popup.params.targetInfo.openerId, "T10");
  // A tab the person opens is left alone.
  f.state.tabs.set(12, { id: 12, url: "about:blank", title: "" });
  f.fire("tabs.onCreated", { id: 12 });
  await new Promise((r) => setTimeout(r, 20));
  assert.ok(!f.state.attached.has(12));

  assert.deepStrictEqual((await call(f, 1, "Target.closeTarget", { targetId: "T11" })).result, { success: true });
  assert.ok(f.to(1).some((m) => m.method === "Target.targetDestroyed" && m.params.targetId === "T11"));
  // The person pressed Cancel on Chrome's bar: Leeway hears the tab is gone.
  f.fire("debugger.onDetach", { tabId: 10 }, "canceled_by_user");
  assert.ok(f.to(1).some((m) => m.method === "Target.targetDestroyed" && m.params.targetId === "T10"));
});

test("a Leeway that goes away lets go of its tabs and leaves them open", async () => {
  const f = pretendChrome();
  f.host({ c: 1, open: true });
  await call(f, 1, "Target.createTarget");
  f.host({ c: 1, close: true });
  await until(() => !f.state.attached.has(10));
  assert.ok(f.state.tabs.has(10));
  const before = f.posted.length;
  f.fire("debugger.onEvent", { tabId: 10 }, "Page.loadEventFired", {});
  assert.strictEqual(f.posted.length, before);
});

test("tells Leeway of a download its tab started, and where Chrome saved it", async () => {
  const f = pretendChrome();
  f.host({ c: 1, open: true });
  await call(f, 1, "Target.createTarget");
  f.fire("debugger.onEvent", { tabId: 10 }, "Page.downloadWillBegin", { guid: "g1", url: "https://example.com/a.pdf", suggestedFilename: "a.pdf", frameId: "T10" });
  assert.deepStrictEqual(f.to(1).find((m) => m.method === "Browser.downloadWillBegin"), { method: "Browser.downloadWillBegin", params: { guid: "g1", url: "https://example.com/a.pdf", suggestedFilename: "a.pdf", frameId: "T10" } });
  f.state.downloads.set(7, { id: 7, url: "https://example.com/a.pdf", state: "complete", bytesReceived: 5, totalBytes: 5, filename: "/home/me/Downloads/a.pdf" });
  f.fire("downloads.onCreated", { id: 7, url: "https://example.com/a.pdf" });
  const done = await until(() => f.to(1).find((m) => m.method === "Browser.downloadProgress"));
  assert.deepStrictEqual(done.params, { guid: "g1", state: "completed", receivedBytes: 5, totalBytes: 5, filePath: "/home/me/Downloads/a.pdf" });
  // The person's own downloads aren't Leeway's business.
  const before = f.posted.length;
  f.fire("downloads.onCreated", { id: 8, url: "https://other.example/b.zip" });
  await new Promise((r) => setTimeout(r, 20));
  assert.strictEqual(f.posted.length, before);
});
