// Leeway's extension: lets Leeway's agent browse in this Chrome, in tabs of its own, with this Chrome's sign-ins.
//
// The Leeway program, started by Chrome as the native messaging host `dev.leeway.chrome`, carries the Chrome
// DevTools Protocol between Leeway and this worker. Each Leeway (the desktop app, a `leeway` in a terminal) is a
// client of its own. This worker answers the browser-wide commands Leeway sends (open a tab, close one, read its
// title) itself, and hands each tab's commands to the tab through chrome.debugger, so Leeway's browser tools work
// here as they do in the Chrome Leeway starts. Leeway only ever sees the tabs it opened, and the tabs those open.

const HOST = "dev.leeway.chrome";
const GROUP = "Leeway";
const RECONNECT_MS = 5000;

let port = null;
// Each Leeway connected: its id -> the tabs it opened.
const clients = new Map();
// Each tab Leeway works in: tab id -> { client, target, session, url }.
const tabs = new Map();
// Every session Leeway may send to: the tab's own ("tab-<id>"), and those of the frames and workers inside it.
const sessions = new Map();
// Downloads a Leeway tab started: those its page announced, waiting for Chrome's download to begin, and those under
// way, by Chrome's download id.
const expected = [];
const downloads = new Map();
let polling = null;

function browserName() {
  const m = /(?:Chrome|Chromium)\/([\d.]+)/.exec(navigator.userAgent || "");
  return m ? `Chrome/${m[1]}` : "Chrome";
}

function send(client, message) {
  if (port && clients.has(client)) port.postMessage({ c: client, m: message });
}

function setStatus() {
  const title = !port ? "Leeway: not connected" : clients.size ? "Leeway: in use" : "Leeway: ready";
  chrome.action.setTitle({ title }).catch(() => {});
}

function connect() {
  if (port) return;
  try {
    port = chrome.runtime.connectNative(HOST);
  } catch (e) {
    port = null;
    return;
  }
  port.onMessage.addListener(onHost);
  port.onDisconnect.addListener(() => {
    port = null;
    for (const c of [...clients.keys()]) drop(c);
    setStatus();
    setTimeout(connect, RECONNECT_MS);
  });
  port.postMessage({ hello: { browser: browserName(), version: chrome.runtime.getManifest().version } });
  setStatus();
}

function onHost(msg) {
  if (!msg || typeof msg.c !== "number") return;
  if (msg.open) {
    clients.set(msg.c, new Set());
    setStatus();
  } else if (msg.close) {
    drop(msg.c);
  } else if (msg.m) {
    handle(msg.c, msg.m);
  }
}

// A Leeway went away: its tabs stay open in Chrome, and Chrome stops being driven in them.
function drop(client) {
  const mine = clients.get(client);
  clients.delete(client);
  for (const tabId of mine || []) {
    forget(tabId);
    chrome.debugger.detach({ tabId }).catch(() => {});
  }
  for (const [id, d] of downloads) if (d.client === client) downloads.delete(id);
  setStatus();
}

function forget(tabId) {
  const t = tabs.get(tabId);
  if (!t) return null;
  tabs.delete(tabId);
  for (const [s, v] of sessions) if (v.tabId === tabId) sessions.delete(s);
  const mine = clients.get(t.client);
  if (mine) mine.delete(tabId);
  return t;
}

async function handle(client, m) {
  const { id, method, params = {}, sessionId } = m;
  try {
    const result = sessionId ? await forward(client, sessionId, method, params) : await browserCommand(client, method, params);
    send(client, { id, result: result || {} });
  } catch (e) {
    send(client, { id, error: { message: String((e && e.message) || e) } });
  }
}

// A command for a tab, or for a frame or worker inside it, goes to that tab through chrome.debugger.
function forward(client, sessionId, method, params) {
  const s = sessions.get(sessionId);
  const t = s && tabs.get(s.tabId);
  if (!t || t.client !== client) return Promise.reject(new Error("That tab is closed."));
  const target = s.child ? { tabId: s.tabId, sessionId: s.child } : { tabId: s.tabId };
  return chrome.debugger.sendCommand(target, method, params);
}

function mine(client, targetId) {
  for (const [tabId, t] of tabs) if (t.client === client && t.target === targetId) return tabId;
  return null;
}

async function info(tabId) {
  const t = tabs.get(tabId);
  const tab = await chrome.tabs.get(tabId);
  return { targetId: t.target, type: "page", title: tab.title || "", url: tab.url || tab.pendingUrl || "about:blank", attached: true, canAccessOpener: false, browserContextId: "default" };
}

// The commands that are for the browser as a whole, answered here.
async function browserCommand(client, method, params) {
  switch (method) {
    case "Browser.getVersion":
      return { protocolVersion: "1.3", product: browserName(), revision: "", userAgent: navigator.userAgent || "", jsVersion: "" };
    case "Browser.setDownloadBehavior":
    case "Target.setDiscoverTargets":
    case "Target.setAutoAttach":
      return {};
    case "Browser.close":
      // Leeway is done with this Chrome: it lets go of its tabs. The person's Chrome stays open.
      for (const tabId of [...(clients.get(client) || [])]) {
        forget(tabId);
        await chrome.debugger.detach({ tabId }).catch(() => {});
      }
      return {};
    case "Browser.cancelDownload": {
      for (const [id, d] of downloads) {
        if (d.client === client && d.guid === params.guid) await chrome.downloads.cancel(id).catch(() => {});
      }
      return {};
    }
    case "Target.getTargets": {
      const infos = [];
      for (const [tabId, t] of tabs) if (t.client === client) infos.push(await info(tabId).catch(() => null));
      return { targetInfos: infos.filter(Boolean) };
    }
    case "Target.createTarget":
      return { targetId: await open(client, params.url || "about:blank") };
    case "Target.attachToTarget": {
      const tabId = mine(client, params.targetId);
      if (tabId === null) throw new Error("Leeway can only use the tabs it opened.");
      return { sessionId: tabs.get(tabId).session };
    }
    case "Target.detachFromTarget": {
      const s = sessions.get(params.sessionId);
      if (s && s.child && tabs.get(s.tabId)?.client === client) {
        sessions.delete(params.sessionId);
        await chrome.debugger.sendCommand({ tabId: s.tabId }, "Target.detachFromTarget", { sessionId: s.child }).catch(() => {});
      }
      return {};
    }
    case "Target.closeTarget": {
      const tabId = mine(client, params.targetId);
      if (tabId === null) return { success: false };
      await chrome.tabs.remove(tabId).catch(() => {});
      return { success: true };
    }
    case "Target.getTargetInfo": {
      const tabId = mine(client, params.targetId);
      if (tabId === null) throw new Error("No such tab.");
      return { targetInfo: await info(tabId) };
    }
    case "Target.activateTarget": {
      const tabId = mine(client, params.targetId);
      if (tabId === null) throw new Error("No such tab.");
      const tab = await chrome.tabs.update(tabId, { active: true });
      if (tab && tab.windowId !== undefined) await chrome.windows.update(tab.windowId, { focused: true }).catch(() => {});
      return {};
    }
    default:
      throw new Error(`${method} isn't available in your Chrome.`);
  }
}

// Open a tab for Leeway in the window last used, in the window's Leeway group, and start driving it.
async function open(client, url) {
  const win = await chrome.windows.getLastFocused({ windowTypes: ["normal"] }).catch(() => null);
  let tab;
  if (win && win.id !== undefined) {
    tab = await chrome.tabs.create({ windowId: win.id, url: "about:blank", active: true });
  } else {
    const w = await chrome.windows.create({ url: "about:blank", focused: true });
    tab = w.tabs[0];
  }
  await group(tab);
  const target = await attach(client, tab.id, null);
  if (url !== "about:blank") await chrome.debugger.sendCommand({ tabId: tab.id }, "Page.navigate", { url });
  return target;
}

async function group(tab) {
  try {
    const [g] = await chrome.tabGroups.query({ windowId: tab.windowId, title: GROUP });
    if (g) {
      await chrome.tabs.group({ groupId: g.id, tabIds: [tab.id] });
    } else {
      const id = await chrome.tabs.group({ createProperties: { windowId: tab.windowId }, tabIds: [tab.id] });
      await chrome.tabGroups.update(id, { title: GROUP, color: "blue" });
    }
  } catch (e) {
    // A window that takes no groups (a popup): the tab works without one.
  }
}

// Start driving a tab for `client` and tell Leeway it's there, as Chrome tells of a page it attached.
async function attach(client, tabId, opener) {
  await chrome.debugger.attach({ tabId }, "1.3");
  if (!clients.has(client)) {
    await chrome.debugger.detach({ tabId }).catch(() => {});
    throw new Error("Leeway disconnected.");
  }
  const targets = await chrome.debugger.getTargets();
  const found = targets.find((x) => x.tabId === tabId && x.type === "page");
  const target = found ? found.id : `tab-${tabId}`;
  const session = `tab-${tabId}`;
  tabs.set(tabId, { client, target, session, url: "" });
  sessions.set(session, { tabId });
  clients.get(client).add(tabId);
  const targetInfo = await info(tabId);
  tabs.get(tabId).url = targetInfo.url;
  if (opener !== null && tabs.has(opener)) targetInfo.openerId = tabs.get(opener).target;
  send(client, { method: "Target.attachedToTarget", params: { sessionId: session, targetInfo, waitingForDebugger: false } });
  setStatus();
  return target;
}

function onEvent(source, method, params) {
  const t = tabs.get(source.tabId);
  if (!t) return;
  if (method === "Target.attachedToTarget" && params && params.sessionId) {
    sessions.set(params.sessionId, { tabId: source.tabId, child: params.sessionId });
  } else if (method === "Target.detachedFromTarget" && params && params.sessionId) {
    sessions.delete(params.sessionId);
  } else if (method === "Page.downloadWillBegin") {
    announce(t, source.tabId, params);
  }
  send(t.client, { method, params, sessionId: source.sessionId || t.session });
}

function gone(tabId) {
  const t = forget(tabId);
  if (t) {
    send(t.client, { method: "Target.targetDestroyed", params: { targetId: t.target } });
    setStatus();
  }
}

// ---- downloads ----------------------------------------------------------------------------------------------------
//
// The page announces a download (Page.downloadWillBegin), then Chrome starts it in its own downloads (chrome.downloads),
// with no word of which tab it came from: the two are matched by address. Leeway hears of it as it would from the
// Chrome it starts (Browser.downloadWillBegin, Browser.downloadProgress), with the file's place when it's done.

function announce(t, tabId, p) {
  const now = Date.now();
  while (expected.length && now - expected[0].at > 60000) expected.shift();
  expected.push({ guid: p.guid, url: p.url, client: t.client, at: now });
  send(t.client, { method: "Browser.downloadWillBegin", params: { guid: p.guid, url: p.url, suggestedFilename: p.suggestedFilename || "", frameId: p.frameId || t.target } });
}

function claim(item) {
  const urls = [item.url, item.finalUrl].filter(Boolean);
  const i = expected.findIndex((e) => urls.includes(e.url));
  if (i >= 0) {
    const e = expected.splice(i, 1)[0];
    return { client: e.client, guid: e.guid };
  }
  // No announcement came: a download whose address, or the page it came from, is a Leeway tab's.
  for (const [, t] of tabs) {
    if (t.url && (urls.includes(t.url) || item.referrer === t.url)) {
      const guid = `download-${item.id}`;
      const name = (item.filename || item.url || "").split(/[\\/]/).pop() || "";
      send(t.client, { method: "Browser.downloadWillBegin", params: { guid, url: item.url, suggestedFilename: name, frameId: t.target } });
      return { client: t.client, guid };
    }
  }
  return null;
}

async function report(id) {
  const d = downloads.get(id);
  if (!d) return;
  const [item] = await chrome.downloads.search({ id });
  if (!item) return;
  const state = item.state === "complete" ? "completed" : item.state === "interrupted" ? "canceled" : "inProgress";
  const params = { guid: d.guid, state, receivedBytes: item.bytesReceived || 0, totalBytes: item.totalBytes > 0 ? item.totalBytes : 0 };
  if (state === "completed") params.filePath = item.filename;
  if (state !== "inProgress") downloads.delete(id);
  send(d.client, { method: "Browser.downloadProgress", params });
  if (!downloads.size && polling) {
    clearInterval(polling);
    polling = null;
  }
}

function onDownload(item) {
  const d = claim(item);
  if (!d) return;
  downloads.set(item.id, d);
  if (!polling) polling = setInterval(() => downloads.forEach((_, id) => report(id)), 1000);
  report(item.id);
}

// ---- wiring --------------------------------------------------------------------------------------------------------

chrome.debugger.onEvent.addListener(onEvent);
chrome.debugger.onDetach.addListener((source) => gone(source.tabId));
chrome.tabs.onRemoved.addListener((tabId) => gone(tabId));
chrome.tabs.onUpdated.addListener((tabId, change, tab) => {
  const t = tabs.get(tabId);
  if (!t || (change.title === undefined && change.url === undefined)) return;
  if (tab.url) t.url = tab.url;
  send(t.client, { method: "Target.targetInfoChanged", params: { targetInfo: { targetId: t.target, type: "page", title: tab.title || "", url: tab.url || "", attached: true } } });
});
// A page Leeway drives opened another (a link to a new window, window.open): Leeway drives that one too.
chrome.tabs.onCreated.addListener(async (tab) => {
  const opener = tab.openerTabId;
  const t = opener !== undefined && tabs.get(opener);
  if (!t || tabs.has(tab.id)) return;
  for (let i = 0; i < 3; i++) {
    try {
      await attach(t.client, tab.id, opener);
      return;
    } catch (e) {
      await new Promise((r) => setTimeout(r, 200));
    }
  }
});
chrome.downloads.onCreated.addListener(onDownload);
chrome.downloads.onChanged.addListener((delta) => {
  if (delta.state && downloads.has(delta.id)) report(delta.id);
});
chrome.runtime.onStartup.addListener(connect);
chrome.runtime.onInstalled.addListener(connect);
chrome.alarms.create("leeway-connect", { periodInMinutes: 1 });
chrome.alarms.onAlarm.addListener(connect);
connect();
