// Leeway's window, shared by the desktop app and the web app (`leeway serve`). Plain JavaScript, no build step. In
// the desktop app it talks to the Rust side through Tauri's global API; in a browser, through the local server, with
// the key from the address `leeway serve` printed.
"use strict";

const WEB = !window.__TAURI__;

// The web app's key: from the address (after #token=), then kept for this tab only and taken out of the address bar.
function webToken() {
  const m = /[#&]token=([0-9a-f]+)/.exec(location.hash);
  if (m) {
    sessionStorage.setItem("leeway-token", m[1]);
    history.replaceState(null, "", location.pathname);
  }
  return sessionStorage.getItem("leeway-token") || "";
}

const transport = WEB ? webTransport(webToken()) : {
  invoke: window.__TAURI__.core.invoke,
  listen: window.__TAURI__.event.listen,
};
const { invoke, listen } = transport;

function webTransport(token) {
  const headers = { "Content-Type": "application/json", "X-Leeway-Token": token };
  return {
    async invoke(cmd, args) {
      if (cmd === "pick_folder") {
        // A browser can't show this computer's folder picker for the server, so ask for the path.
        const p = prompt("Working folder (an absolute path on this computer):", args?.start || "");
        return p && p.trim() ? p.trim() : null;
      }
      const r = await fetch(`/api/${cmd}`, { method: "POST", headers, body: JSON.stringify(args ?? {}) });
      const v = await r.json().catch(() => ({ error: `${r.status} ${r.statusText}` }));
      if (!r.ok) throw v.error || `${r.status} ${r.statusText}`;
      return v;
    },
    // Server-sent events over a POST, so the key travels in a header and not in the address.
    async listen(_name, cb) {
      const run = async () => {
        for (;;) {
          try {
            const r = await fetch("/api/events", { method: "POST", headers });
            if (r.status === 401) {
              toast("This page needs the address leeway serve printed (it carries the key).", 15000);
              return;
            }
            const reader = r.body.getReader();
            const dec = new TextDecoder();
            let buf = "";
            for (;;) {
              const { value, done } = await reader.read();
              if (done) break;
              buf += dec.decode(value, { stream: true });
              let i;
              while ((i = buf.indexOf("\n\n")) >= 0) {
                const chunk = buf.slice(0, i);
                buf = buf.slice(i + 2);
                for (const line of chunk.split("\n")) {
                  if (line.startsWith("data: ")) cb({ payload: JSON.parse(line.slice(6)) });
                }
              }
            }
          } catch (_) {
            // the server went away; try again shortly
          }
          await new Promise((res) => setTimeout(res, 2000));
        }
      };
      run();
    },
  };
}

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
  live: null,       // the assistant message being streamed
  liveText: "",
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
  $("undo").disabled = b || !state.worker;
  $("compact").disabled = b || !state.worker;
  $("stop").classList.toggle("hidden", !b);
  $("new-session").disabled = false;
  if (!b) hideThinking();
}

// ---- events from the session thread --------------------------------------------------------------------------------

// Streamed text, shown as it arrives; the final `assistant` event replaces it with the whole reply.
function streamDelta(text) {
  hideThinking();
  if (!state.live) {
    state.live = addMessage("assistant", "", "Agent");
    state.live.classList.add("streaming");
    state.liveText = "";
  }
  const stick = nearBottom();
  state.liveText += text;
  state.live.querySelector(".body").textContent = state.liveText;
  if (stick) scrollDown();
}

function endStream() {
  if (state.live) state.live.classList.remove("streaming");
  state.live = null;
  state.liveText = "";
}

function onEvent(ev) {
  if (ev.kind === "account") {
    if (state.info) state.info.chatgpt = ev.account;
    if (ev.error) toast(`ChatGPT sign-in: ${ev.error}`, 8000);
    else toast(`Signed in to ChatGPT as ${ev.account.label}.`);
    if ($("settings").open) updateKeyStatus();
    return;
  }
  if (ev.kind === "mcp_account") {
    if (ev.error) toast(`Sign-in to ${ev.server}: ${ev.error}`, 8000);
    else toast(`Signed in to ${ev.server}. New sessions use it.`);
    refreshMcp();
    return;
  }
  if (ev.worker !== state.worker) return;
  switch (ev.kind) {
    case "model_call":
      endStream();
      showThinking(ev.turn);
      break;
    case "delta":
      if (ev.reasoning) {
        if (state.thinking) state.thinking.textContent = "Thinking…";
      } else streamDelta(ev.text);
      break;
    case "assistant":
      hideThinking();
      if (state.live) {
        const body = state.live.querySelector(".body");
        body.replaceChildren(richText(ev.text));
        endStream();
      } else addMessage("assistant", ev.text, "Agent");
      break;
    case "tool_start":
      hideThinking();
      endStream();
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
    case "history":
      endStream();
      renderHistory(ev.entries);
      $("meter").textContent = ev.meter.replace(/^\[harness\] /, "");
      break;
    case "idle":
      setBusy(false);
      if (ev.meter) $("meter").textContent = ev.meter.replace(/^\[harness\] /, "");
      refreshSessions();
      break;
    case "turn_end":
      endStream();
      setBusy(false);
      $("meter").textContent = ev.meter.replace(/^\[harness\] /, "");
      if (!ev.ok) {
        const what = ev.status === "interrupted" ? "Stopped." : `${ev.status}: ${ev.summary}`;
        addMessage(ev.status === "interrupted" ? "note" : "error", what);
      }
      refreshSessions();
      break;
    case "error":
      endStream();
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

async function runCommand(cmd) {
  if (state.busy || !state.worker) return;
  setBusy(true);
  try {
    await invoke(cmd);
  } catch (e) {
    setBusy(false);
    addMessage("error", String(e));
  }
}

async function send() {
  const text = $("input").value.trim();
  if (!text || state.busy || !state.worker) return;
  if (text === "/undo" || text === "/compact") {
    $("input").value = "";
    return runCommand(text.slice(1));
  }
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
  const p = providerInfo($("s-provider").value);
  const account = p?.auth === "account";
  $("s-account").classList.toggle("hidden", !account);
  $("s-key-row").classList.toggle("hidden", account);
  $("s-key-env").closest("label").classList.toggle("hidden", account);
  $("s-clear-key").classList.toggle("hidden", account);
  if (account) {
    const a = state.info?.chatgpt || {};
    $("s-account-status").textContent = a.signing_in
      ? "Waiting for you to finish signing in, in the browser…"
      : a.signed_in ? `Signed in to ChatGPT as ${a.label}. Sessions use your ChatGPT plan.` : "Not signed in. Sessions use your ChatGPT plan once you sign in.";
    $("s-signin").classList.toggle("hidden", !!a.signed_in);
    $("s-signin").disabled = !!a.signing_in;
    $("s-signout").classList.toggle("hidden", !a.signed_in);
  }
  const env = keyEnvFor($("s-provider").value);
  const st = state.info?.keys?.[env] || "missing";
  const words = { saved: "saved in the app", environment: "from the environment", missing: "not set" };
  const cloud = p?.auth === "cloud" ? ", or your cloud sign-in" : "";
  $("s-key-status").textContent = `(${env}: ${words[st] || st}${cloud})`;
  $("s-clear-key").disabled = st !== "saved";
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
  fillMcp();
}

// MCP servers that take a sign-in (remote servers without credentials of their own), each with Sign in or Sign out.
function fillMcp() {
  const fs = $("s-mcp");
  fs.querySelectorAll(".account").forEach((r) => r.remove());
  const servers = (state.info?.mcp || []).filter((m) => m.signs_in);
  fs.classList.toggle("hidden", servers.length === 0);
  for (const m of servers) {
    const row = el("div", "account");
    const status = m.signing_in ? "waiting for you to finish signing in, in the browser…" : m.signed_in ? "signed in" : "not signed in";
    row.append(el("strong", null, m.name), el("span", "muted small", status), el("span", "spacer"));
    const b = el("button", m.signed_in ? "danger" : "primary", m.signed_in ? "Sign out" : "Sign in");
    b.type = "button";
    b.disabled = !!m.signing_in;
    b.addEventListener("click", () => (m.signed_in ? mcpSignOut(m.name) : mcpSignIn(m.name)));
    row.append(b);
    fs.appendChild(row);
  }
}

async function refreshMcp() {
  try {
    state.info = await invoke("get_app_info");
    if ($("settings").open) fillMcp();
  } catch (_) {}
}

async function mcpSignIn(server) {
  try {
    const url = await invoke("mcp_login", { server });
    const m = (state.info?.mcp || []).find((x) => x.name === server);
    if (m && url) m.signing_in = true;
    fillMcp();
    if (url && WEB) toast("If no browser tab opened, check the terminal where leeway serve runs.", 8000);
  } catch (e) {
    toast(String(e), 8000);
  }
}

async function mcpSignOut(server) {
  try {
    const list = await invoke("mcp_logout", { server });
    if (state.info) state.info.mcp = list;
    fillMcp();
    toast(`Signed out of ${server}.`);
  } catch (e) {
    toast(String(e), 8000);
  }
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

async function signIn() {
  try {
    const url = await invoke("chatgpt_login");
    if (state.info) state.info.chatgpt = { ...(state.info.chatgpt || {}), signing_in: true };
    updateKeyStatus();
    if (url && WEB) toast("If no browser tab opened, check the terminal where leeway serve runs.", 8000);
  } catch (e) {
    toast(String(e), 8000);
  }
}

async function signOut() {
  try {
    const a = await invoke("chatgpt_logout");
    if (state.info) state.info.chatgpt = a;
    updateKeyStatus();
    toast("Signed out of ChatGPT.");
  } catch (e) {
    toast(String(e), 8000);
  }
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
  $("undo").addEventListener("click", () => runCommand("undo"));
  $("compact").addEventListener("click", () => runCommand("compact"));
  $("s-signin").addEventListener("click", signIn);
  $("s-signout").addEventListener("click", signOut);
  if (WEB) document.title = "Leeway (web)";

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

  const noKey = !state.info.chatgpt?.signed_in && !state.info.providers.some((p) => p.key !== "missing");
  if (noKey) addMessage("note", "No API key found. Open Settings to choose a provider and add a key, or sign in with ChatGPT.");
}

init().catch((e) => toast(String(e), 8000));
