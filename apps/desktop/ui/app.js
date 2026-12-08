// Leeway desktop window. Plain JavaScript, no build step: it talks to the Rust side through Tauri's global API.
"use strict";

const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

const $ = (id) => document.getElementById(id);
const el = (tag, cls, text) => {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  if (text !== undefined) e.textContent = text;
  return e;
};

const state = {
  info: null,
  worker: 0,        // id of the open session's thread; events from older ones are ignored
  sessionId: null,
  busy: false,
  openTool: null,   // the tool card waiting for its result
  thinking: null,
  approvalCard: null,
};

// ---- small helpers -------------------------------------------------------------------------------------------------

function toast(text, ms = 4000) {
  const t = $("toast");
  t.textContent = text;
  t.classList.remove("hidden");
  clearTimeout(toast.timer);
  toast.timer = setTimeout(() => t.classList.add("hidden"), ms);
}

async function call(cmd, args) {
  try {
    return await invoke(cmd, args);
  } catch (e) {
    toast(String(e), 6000);
    throw e;
  }
}

function scrollDown() {
  const c = $("chat");
  c.scrollTop = c.scrollHeight;
}

function nearBottom() {
  const c = $("chat");
  return c.scrollHeight - c.scrollTop - c.clientHeight < 80;
}

function ago(ts) {
  const s = Date.now() / 1000 - ts;
  if (s < 60) return "just now";
  if (s < 3600) return `${Math.floor(s / 60)} min ago`;
  if (s < 86400) return `${Math.floor(s / 3600)} h ago`;
  return new Date(ts * 1000).toLocaleDateString();
}

// Text with ``` fences shown as code blocks. Built with DOM nodes only, so nothing the model writes becomes markup.
function richText(text) {
  const frag = document.createDocumentFragment();
  const parts = String(text).split(/```[^\n]*\n?/);
  parts.forEach((p, i) => {
    if (!p) return;
    if (i % 2 === 1) frag.appendChild(el("pre", null, p.replace(/\n$/, "")));
    else frag.appendChild(document.createTextNode(p));
  });
  return frag;
}

// ---- chat rendering ------------------------------------------------------------------------------------------------

function addMessage(kind, text, who) {
  const stick = nearBottom();
  const m = el("div", `msg ${kind}`);
  if (who) m.appendChild(el("div", "who", who));
  const body = el("div", "body");
  if (kind === "assistant" || kind === "user") body.appendChild(richText(text));
  else body.textContent = text;
  m.appendChild(body);
  $("chat").appendChild(m);
  if (stick) scrollDown();
  return m;
}

function describeArgs(name, args) {
  if (args && typeof args === "object") {
    if (typeof args.description === "string" && args.description) return args.description;
    if (typeof args.command === "string") return args.command;
    const s = JSON.stringify(args);
    return s === "{}" ? name : s;
  }
  return String(args ?? name);
}

function addTool(name, args, output, ok) {
  const stick = nearBottom();
  const wrap = el("div", "msg");
  const d = el("details", "tool");
  const sum = el("summary");
  sum.appendChild(el("span", "name", name));
  sum.appendChild(el("span", "what", describeArgs(name, args)));
  const st = el("span", "state", output === undefined ? "running" : "");
  sum.appendChild(st);
  d.appendChild(sum);
  if (args && typeof args === "object" && typeof args.command === "string") {
    d.appendChild(el("pre", null, "$ " + args.command));
  }
  const out = el("pre", output === undefined ? "hidden" : "", output ?? "");
  d.appendChild(out);
  wrap.appendChild(d);
  $("chat").appendChild(wrap);
  const card = { wrap, details: d, state: st, out };
  if (output !== undefined) finishTool(card, ok ?? true, output);
  if (stick) scrollDown();
  return card;
}

function finishTool(card, ok, output) {
  card.out.textContent = output || "(no output)";
  card.out.classList.remove("hidden");
  const lines = (output || "").split("\n").length;
  card.state.textContent = ok ? `${lines} line${lines === 1 ? "" : "s"}` : "failed";
  card.state.classList.toggle("fail", !ok);
}

function showThinking(turn) {
  hideThinking();
  state.thinking = el("div", "msg thinking", `Turn ${turn}: waiting for the model`);
  $("chat").appendChild(state.thinking);
  if (nearBottom()) scrollDown();
}

function hideThinking() {
  if (state.thinking) state.thinking.remove();
  state.thinking = null;
}

function renderHistory(entries) {
  $("chat").replaceChildren();
  for (const e of entries) {
    if (e.kind === "user") addMessage("user", e.text, "You");
    else if (e.kind === "assistant") addMessage("assistant", e.text, "Agent");
    else if (e.kind === "note") addMessage("note", e.text);
    else if (e.kind === "tool") addTool(e.name, e.args, e.output ?? "(no result)", true);
  }
  scrollDown();
}

// ---- busy state ----------------------------------------------------------------------------------------------------

function setBusy(b) {
  state.busy = b;
  $("send").disabled = b || !state.worker;
  $("input").disabled = !state.worker;
  $("stop").classList.toggle("hidden", !b);
  $("new-session").disabled = false;
  if (!b) hideThinking();
}

// ---- events from the session thread --------------------------------------------------------------------------------

function onEvent(ev) {
  if (ev.worker !== state.worker) return;
  switch (ev.kind) {
    case "model_call":
      showThinking(ev.turn);
      break;
    case "assistant":
      hideThinking();
      addMessage("assistant", ev.text, "Agent");
      break;
    case "tool_start":
      hideThinking();
      state.openTool = addTool(ev.name, ev.args);
      break;
    case "tool_end":
      if (state.openTool) finishTool(state.openTool, ev.ok, ev.output);
      else addTool(ev.name, {}, ev.output, ev.ok);
      state.openTool = null;
      break;
    case "approval":
      hideThinking();
      showApproval(ev);
      break;
    case "approval_done":
      if (state.approvalCard) state.approvalCard.remove();
      state.approvalCard = null;
      if (state.openTool) state.openTool.details.open = false;
      break;
    case "note":
      addMessage("note", ev.text);
      break;
    case "retry":
      addMessage("note", `Retry ${ev.attempt} in ${ev.wait_s.toFixed(1)}s: ${ev.reason}`);
      break;
    case "transcript_edit":
      addMessage("note", `The agent edited its own context: ${ev.before} → ${ev.after} items.`);
      break;
    case "meter":
      $("meter").textContent = ev.line.replace(/^\[harness\] /, "");
      break;
    case "session":
      state.sessionId = ev.id;
      $("title").textContent = ev.title || ev.id;
      $("subtitle").textContent = `${ev.id}  ·  ${$("subtitle").dataset.workdir || ""}`;
      refreshSessions();
      break;
    case "turn_end":
      setBusy(false);
      $("meter").textContent = ev.meter.replace(/^\[harness\] /, "");
      if (!ev.ok) {
        const what = ev.status === "interrupted" ? "Stopped." : `${ev.status}: ${ev.summary}`;
        addMessage(ev.status === "interrupted" ? "note" : "error", what);
      }
      refreshSessions();
      break;
    case "error":
      setBusy(false);
      addMessage("error", ev.message);
      break;
  }
}

function showApproval(ev) {
  // The tool's card is already up (the loop announces a call before hooks see it): the approval row goes under it.
  const card = state.openTool || (state.openTool = addTool(ev.tool, ev.args));
  card.details.open = true;
  card.state.textContent = "waiting for you";
  const row = el("div", "approval");
  row.appendChild(el("span", null, "Run this?"));
  row.appendChild(el("span", "spacer"));
  const deny = el("button", "danger", "Decline");
  const allow = el("button", "primary", "Allow");
  const answer = async (yes) => {
    allow.disabled = deny.disabled = true;
    card.state.textContent = yes ? "running" : "declined";
    row.remove();
    await call("answer_approval", { worker: state.worker, allow: yes });
  };
  deny.addEventListener("click", () => answer(false));
  allow.addEventListener("click", () => answer(true));
  row.append(deny, allow);
  card.details.appendChild(row);
  state.approvalCard = row;
  allow.focus();
  scrollDown();
}

// ---- sessions ------------------------------------------------------------------------------------------------------

async function refreshSessions() {
  const all = $("all-sessions").checked;
  const workdir = $("workdir").value.trim();
  const rows = await invoke("list_sessions", { workdir: all || !workdir ? null : workdir, limit: 200 }).catch(() => []);
  const list = $("session-list");
  list.replaceChildren();
  if (!rows.length) {
    list.appendChild(el("li", "muted", all ? "No sessions yet." : "No sessions in this folder."));
    return;
  }
  for (const r of rows) {
    const li = el("li");
    if (r.id === state.sessionId) li.classList.add("active");
    li.appendChild(el("span", "t", r.title || r.id));
    const cost = r.cost == null ? "" : ` · $${r.cost.toFixed(2)}`;
    const where = all ? ` · ${r.cwd}` : "";
    li.appendChild(el("span", "m", `${ago(r.updated)} · ${r.turns} turns${cost} · ${r.status}${where}`));
    li.title = `${r.id}\n${r.cwd}`;
    li.addEventListener("click", () => resume(r.id));
    list.appendChild(li);
  }
}

function showOpened(o) {
  state.worker = o.worker;
  state.sessionId = o.session_id;
  state.openTool = null;
  state.approvalCard = null;
  $("title").textContent = o.title || (o.session_id ? o.session_id : "New session");
  $("subtitle").dataset.workdir = o.workdir;
  $("subtitle").textContent = o.session_id ? `${o.session_id}  ·  ${o.workdir}` : o.workdir;
  const badge = $("model-badge");
  badge.textContent = `${o.model} · ${o.provider}`;
  badge.classList.remove("hidden");
  $("meter").textContent = (o.meter || "").replace(/^\[harness\] /, "");
  renderHistory(o.history || []);
  if (!o.session_id) {
    addMessage("note", "New session. The agent works in this folder with bash, under your user. The session is saved when you send the first message.");
  }
  setBusy(false);
  $("input").focus();
  refreshSessions();
}

async function newSession() {
  const workdir = $("workdir").value.trim();
  if (!workdir) {
    toast("Choose a working folder first.");
    return;
  }
  showOpened(await call("new_session", { workdir }));
}

async function resume(id) {
  const o = await call("resume_session", { id });
  $("workdir").value = o.workdir;
  showOpened(o);
}

async function send() {
  const text = $("input").value.trim();
  if (!text || state.busy || !state.worker) return;
  addMessage("user", text, "You");
  $("input").value = "";
  setBusy(true);
  showThinking("…");
  try {
    await invoke("send_message", { text });
  } catch (e) {
    setBusy(false);
    addMessage("error", String(e));
  }
}

// ---- settings ------------------------------------------------------------------------------------------------------

function providerInfo(name) {
  return (state.info?.providers || []).find((p) => p.name === name);
}

function keyEnvFor(provider) {
  const custom = $("s-key-env").value.trim();
  if (custom) return custom;
  return providerInfo(provider)?.key_env || (provider === "anthropic" ? "ANTHROPIC_API_KEY" : "OPENAI_API_KEY");
}

function updateKeyStatus() {
  const env = keyEnvFor($("s-provider").value);
  const st = state.info?.keys?.[env] || "missing";
  const words = { saved: "saved in the app", environment: "from the environment", missing: "not set" };
  $("s-key-status").textContent = `(${env}: ${words[st] || st})`;
  $("s-clear-key").disabled = st !== "saved";
  const p = providerInfo($("s-provider").value);
  $("s-model").placeholder = p?.default_model ? `default: ${p.default_model}` : "model name";
}

function fillSettings() {
  const info = state.info;
  const s = info.settings;
  const eff = info.effective;
  $("config-path").textContent = `${info.home}/config.json`;
  const sel = $("s-provider");
  sel.replaceChildren();
  for (const p of info.providers) sel.appendChild(el("option", null, p.name));
  sel.value = s.provider || eff.provider;
  $("s-model").value = s.model || "";
  $("s-api-base").value = s.api_base || "";
  $("s-key-env").value = s.api_key_env || "";
  $("s-effort").value = s.reasoning_effort || "";
  $("s-max-cost").value = s.max_cost_usd ?? "";
  $("s-approve").checked = !!s.approve_tools;
  $("s-key").value = "";
  const fs = $("s-plugins");
  fs.querySelectorAll("label").forEach((l) => l.remove());
  for (const p of info.plugins) {
    const l = el("label");
    const cb = el("input");
    cb.type = "checkbox";
    cb.value = p.name;
    cb.checked = (s.plugins || []).includes(p.name);
    l.append(cb, el("strong", null, p.name), el("span", "muted small", p.description));
    fs.appendChild(l);
  }
  $("s-error").classList.add("hidden");
  updateKeyStatus();
}

function readSettings() {
  const cost = parseFloat($("s-max-cost").value);
  return {
    provider: $("s-provider").value || null,
    model: $("s-model").value.trim() || null,
    api_base: $("s-api-base").value.trim() || null,
    api_key_env: $("s-key-env").value.trim() || null,
    reasoning_effort: $("s-effort").value || null,
    max_cost_usd: Number.isFinite(cost) && cost > 0 ? cost : null,
    plugins: [...$("s-plugins").querySelectorAll("input:checked")].map((c) => c.value),
    approve_tools: $("s-approve").checked,
    last_workdir: state.info?.settings?.last_workdir ?? null,
  };
}

async function saveSettings(keys) {
  try {
    state.info = await invoke("save_settings", { settings: readSettings(), keys });
    $("settings").close();
    toast("Settings saved. New sessions use them.");
  } catch (e) {
    $("s-error").textContent = String(e);
    $("s-error").classList.remove("hidden");
  }
}

// ---- wiring --------------------------------------------------------------------------------------------------------

async function init() {
  await listen("leeway://event", (e) => onEvent(e.payload));
  state.info = await call("get_app_info");
  $("version").textContent = `v${state.info.version}`;
  if (state.info.settings.last_workdir) $("workdir").value = state.info.settings.last_workdir;
  refreshSessions();

  $("pick").addEventListener("click", async () => {
    const dir = await call("pick_folder", { start: $("workdir").value.trim() || null });
    if (dir) {
      $("workdir").value = dir;
      refreshSessions();
    }
  });
  $("workdir").addEventListener("change", refreshSessions);
  $("all-sessions").addEventListener("change", refreshSessions);
  $("new-session").addEventListener("click", newSession);
  $("composer").addEventListener("submit", (e) => {
    e.preventDefault();
    send();
  });
  $("input").addEventListener("keydown", (e) => {
    if (e.key === "Enter" && !e.shiftKey && !e.isComposing) {
      e.preventDefault();
      send();
    }
  });
  $("stop").addEventListener("click", () => call("interrupt"));

  $("open-settings").addEventListener("click", async () => {
    state.info = await call("get_app_info");
    fillSettings();
    $("settings").showModal();
  });
  $("s-provider").addEventListener("change", updateKeyStatus);
  $("s-key-env").addEventListener("input", updateKeyStatus);
  $("s-save").addEventListener("click", () => {
    const key = $("s-key").value.trim();
    saveSettings(key ? { [keyEnvFor($("s-provider").value)]: key } : {});
  });
  $("s-clear-key").addEventListener("click", () => saveSettings({ [keyEnvFor($("s-provider").value)]: "" }));

  const noKey = !state.info.providers.some((p) => p.key !== "missing");
  if (noKey) addMessage("note", "No API key found. Open Settings to choose a provider and add a key.");
}

init().catch((e) => toast(String(e), 8000));
