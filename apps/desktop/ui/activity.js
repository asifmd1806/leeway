// The activity panel on the right of a session: the session's id, project and folders, the instruction files sent
// (AGENTS.md), the memory files the session created or changed, and how the context is spent. The backend works the
// report out (leeway_core::activity) when a session opens and after every turn, undo and compaction, and sends it as
// an `activity` event; the panel also asks for it with `session_activity` when it opens. Whether the panel is shown
// is a choice of this window, kept in localStorage. Loaded after app.js, whose helpers it uses ($, el, call, invoke,
// toast, svgIcon, copyText, state).
"use strict";

const act = {
  data: null,      // the latest report of the open session
  open: false,
  openParts: new Set(["session", "instructions", "memory", "context"]), // sections shown expanded
};

const ACT_KEY = "leeway-activity";

// The categories, darkest first, as the bar draws them.
const SHADES = {
  system_prompt: 1, system_tools: 0.82, mcp_tools: 0.66, mcp_instructions: 0.54,
  memory_files: 0.42, skills: 0.32, environment: 0.22, messages: 0.6,
};

function tokens(n) {
  if (n == null) return "–";
  if (n < 1000) return String(n);
  if (n < 10000) return `${(n / 1000).toFixed(1)}k`;
  if (n < 1e6) return `${Math.round(n / 1000)}k`;
  return `${(n / 1e6).toFixed(2)}M`;
}

// A share of the window: whole percents from 10% up, one decimal below that, and "<0.1%" for a sliver.
function pct(n, of) {
  if (!of) return "";
  const p = (100 * n) / of;
  if (!n) return "0%";
  if (p < 0.1) return "<0.1%";
  return p < 10 ? `${p.toFixed(1)}%` : `${Math.round(p)}%`;
}

// A path that drops its start, not its end, when it doesn't fit: the box runs right to left and the <bdi> keeps the
// path itself left to right, so the slashes stay where they belong.
function pathText(tag, cls, path) {
  const box = el(tag, cls);
  box.appendChild(el("bdi", null, path));
  box.title = path;
  return box;
}
const baseName = (p) => String(p).split(/[\\/]/).filter(Boolean).pop() || p;

function setActivityOpen(open, keep = true) {
  act.open = open;
  document.body.classList.toggle("activity-open", open);
  const b = $("activity-toggle");
  if (b) {
    b.setAttribute("aria-expanded", String(open));
    b.classList.toggle("active", open);
    b.title = `${open ? "Hide" : "Show"} the activity panel (Ctrl+Alt+B)`;
  }
  if (keep) localStorage.setItem(ACT_KEY, open ? "open" : "closed");
  if (open) refreshActivity();
  if (typeof workbenchesShown === "function") workbenchesShown();
}

function toggleActivity() {
  setActivityOpen(!act.open);
}

async function refreshActivity() {
  if (!state.worker) return renderActivity();
  try {
    const a = await invoke("session_activity");
    if (a) act.data = a;
  } catch (_) {
    // no session is open
  }
  renderActivity();
}

// app.js calls these.
function activityOpened() {
  act.data = null;
  renderActivity();
  refreshActivity();
}

function activityUpdate(a) {
  act.data = a;
  if (act.open) renderActivity();
}

// ---- drawing -------------------------------------------------------------------------------------------------------

function section(key, title, count, build) {
  const d = el("details", "act-sec");
  d.open = act.openParts.has(key);
  d.addEventListener("toggle", () => (d.open ? act.openParts.add(key) : act.openParts.delete(key)));
  const s = el("summary");
  s.appendChild(svgIcon("chevron"));
  s.appendChild(el("span", "act-sec-title", title));
  if (count != null) s.appendChild(el("span", "act-count", count));
  d.appendChild(s);
  const body = el("div", "act-sec-body");
  build(body);
  d.appendChild(body);
  return d;
}

function row(name, detail, right, tag) {
  const r = el("div", "act-row");
  const left = el("div", "act-row-text");
  const top = el("div", "act-row-name");
  top.appendChild(el("span", "act-name", name));
  if (tag) top.appendChild(el("span", "tag", tag));
  left.appendChild(top);
  if (detail) {
    left.appendChild(detail.path ? pathText("div", "act-detail act-tail", detail.path) : el("div", "act-detail", detail));
  }
  r.appendChild(left);
  if (right != null) r.appendChild(el("span", "act-num", right));
  return r;
}

function empty(text) {
  return el("p", "act-empty", text);
}

function buildInstructions(body, a) {
  if (!a.instructions.length) {
    body.appendChild(empty("No AGENTS.md was sent. One in the working folder, a source folder or ~/.leeway gives the agent standing instructions."));
    return;
  }
  for (const f of a.instructions) {
    const d = el("details", "act-file");
    const s = el("summary");
    s.appendChild(row(baseName(f.path), { path: f.path }, `${tokens(f.tokens)} tokens`, f.kind === "user" ? "yours" : "project"));
    d.appendChild(s);
    const pre = el("pre", "act-pre", f.text);
    d.appendChild(pre);
    body.appendChild(d);
  }
}

const ACTIONS = { created: "new", updated: "changed", deleted: "removed" };

function buildMemory(body, a) {
  const m = a.memory;
  if (!m.enabled) {
    body.appendChild(empty('Memory is off. Remove "memory": false from config.json to turn it on.'));
    return;
  }
  if (m.changes.length) {
    for (const c of m.changes) {
      const size = c.tokens == null ? null : `${tokens(c.tokens)} tokens`;
      body.appendChild(row(c.path, `turn ${c.turn}`, size, ACTIONS[c.action] || c.action));
    }
  } else {
    body.appendChild(empty(a.session_id ? "The agent hasn't created or changed a memory file in this session." : "Memory files the agent creates or changes in this session appear here."));
  }
  const foot = el("p", "act-foot");
  foot.appendChild(document.createTextNode("Kept in "));
  foot.appendChild(el("code", null, m.dir || "~/.leeway/memory"));
  foot.appendChild(document.createTextNode(m.index ? `. Its MEMORY.md (${tokens(m.index.tokens)} tokens) was read at the start.` : ". A MEMORY.md there is read at the start of each session."));
  body.appendChild(foot);
}

// A labelled value with a copy button: a path (cut from the start when it doesn't fit) or an id.
function pathRow(label, path, what = "path") {
  const r = el("div", "act-path");
  r.appendChild(el("span", "caption", label));
  const line = el("div", "act-path-line");
  line.appendChild(what === "path" ? pathText("code", null, path) : el("code", "act-id", path));
  const copy = el("button", "ghost icon act-copy");
  copy.type = "button";
  copy.title = `Copy the ${what}`;
  copy.setAttribute("aria-label", `Copy the ${what}`);
  copy.appendChild(svgIcon("copy"));
  copy.addEventListener("click", async () => {
    await copyText(path);
    toast("Copied.", 1200);
  });
  line.appendChild(copy);
  r.appendChild(line);
  return r;
}

function textRow(label, text) {
  const r = el("div", "act-path");
  r.appendChild(el("span", "caption", label));
  r.appendChild(el("div", "act-value", text));
  return r;
}

function when(seconds) {
  const d = new Date(seconds * 1000);
  return d.toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" });
}

// The session itself: its id, project, folders, and when it started.
function buildSession(body, a) {
  const s = a.session || {};
  if (s.id) body.appendChild(pathRow("Session ID", s.id, "id"));
  else body.appendChild(textRow("Session ID", "Given with the first message"));
  if (s.project) body.appendChild(textRow("Project", s.project.name || s.project.id));
  body.appendChild(pathRow("Working folder", a.workdir));
  for (const d of a.source_dirs) body.appendChild(pathRow("Source folder", d));
  if (s.created) body.appendChild(textRow("Started", when(s.created)));
  if (s.forked_from) body.appendChild(pathRow("Forked from", s.forked_from, "id"));
  if (s.dir) body.appendChild(pathRow("Session folder", s.dir));
}

function list(title, items, describe) {
  const d = el("details", "act-list");
  const s = el("summary");
  s.appendChild(svgIcon("chevron"));
  s.appendChild(el("span", null, title));
  const total = items.reduce((n, i) => n + i.tokens, 0);
  s.appendChild(el("span", "act-num", items.length ? `${items.length} · ${tokens(total)}` : "none"));
  d.appendChild(s);
  const inner = el("div", "act-list-body");
  if (!items.length) inner.appendChild(empty(describe));
  for (const i of [...items].sort((x, y) => y.tokens - x.tokens)) inner.appendChild(row(i.name, i.detail && /[\\/]/.test(i.detail) ? { path: i.detail } : i.detail, tokens(i.tokens)));
  d.appendChild(inner);
  return d;
}

function buildContext(body, a) {
  const c = a.context;
  const window = c.window;
  const head = el("div", "act-ctx-head");
  head.appendChild(el("strong", null, tokens(c.used)));
  head.appendChild(el("span", null, window ? ` of ${tokens(window)} tokens (${pct(c.used, window)})` : " tokens"));
  body.appendChild(head);

  // The bar: each category, then the compaction buffer, then free space. Without a window it shows the shares.
  const bar = el("div", "act-bar");
  bar.setAttribute("role", "img");
  const whole = window || c.used || 1;
  const parts = [];
  for (const k of c.categories) {
    if (!k.tokens) continue;
    const seg = el("span", "seg");
    seg.style.flexGrow = String(k.tokens / whole);
    seg.style.opacity = String(SHADES[k.key] ?? 0.5);
    if (k.key === "messages") seg.classList.add("striped");
    seg.title = `${k.label}: ${tokens(k.tokens)}`;
    bar.appendChild(seg);
    parts.push(`${k.label} ${tokens(k.tokens)}`);
  }
  if (window && c.autocompact_buffer) {
    const seg = el("span", "seg buffer");
    seg.style.flexGrow = String(c.autocompact_buffer / whole);
    seg.title = `Auto-compact buffer: ${tokens(c.autocompact_buffer)}`;
    bar.appendChild(seg);
  }
  if (window && c.free) {
    const seg = el("span", "seg free");
    seg.style.flexGrow = String(c.free / whole);
    seg.title = `Free: ${tokens(c.free)}`;
    bar.appendChild(seg);
  }
  bar.setAttribute("aria-label", parts.join(", "));
  body.appendChild(bar);

  const legend = el("div", "act-legend");
  for (const k of c.categories) {
    const r = el("div", "act-leg");
    const sw = el("span", "sw");
    sw.style.opacity = String(SHADES[k.key] ?? 0.5);
    if (k.key === "messages") sw.classList.add("striped");
    r.appendChild(sw);
    r.appendChild(el("span", "act-leg-label", k.label));
    r.appendChild(el("span", "act-num", tokens(k.tokens)));
    r.appendChild(el("span", "act-pct", pct(k.tokens, window || c.used)));
    if (!k.tokens) r.classList.add("zero");
    legend.appendChild(r);
  }
  if (window) {
    if (c.compaction) {
      const r = el("div", "act-leg");
      r.appendChild(el("span", "sw buffer"));
      r.appendChild(el("span", "act-leg-label", "Auto-compact buffer"));
      r.appendChild(el("span", "act-num", tokens(c.autocompact_buffer || 0)));
      r.appendChild(el("span", "act-pct", pct(c.autocompact_buffer || 0, window)));
      legend.appendChild(r);
    }
    const r = el("div", "act-leg");
    r.appendChild(el("span", "sw free"));
    r.appendChild(el("span", "act-leg-label", "Free space"));
    r.appendChild(el("span", "act-num", tokens(c.free)));
    r.appendChild(el("span", "act-pct", pct(c.free, window)));
    legend.appendChild(r);
  }
  body.appendChild(legend);

  const notes = [];
  if (!window) notes.push('Set "context_window" in config.json to see free space.');
  else if (!c.compaction) notes.push("Automatic compaction is off, so no buffer is kept.");
  if (c.last_request != null) notes.push(`The last request was ${tokens(c.last_request)} tokens, as the provider counted it.`);
  for (const n of notes) body.appendChild(el("p", "act-foot", n));

  const lists = el("div", "act-lists");
  lists.appendChild(list("MCP tools", c.mcp_tools, "No MCP tools are offered as tools."));
  lists.appendChild(list("Memory files", c.memory_files, "No AGENTS.md or MEMORY.md was sent."));
  lists.appendChild(list("Skills", c.skills, "No skills were listed."));
  lists.appendChild(list("System tools", c.system_tools, "No tools."));
  lists.appendChild(list("Custom agents", c.custom_agents, "Leeway has no custom agents yet."));
  body.appendChild(lists);
  body.appendChild(el("p", "act-foot", "Sizes are estimates, at about four characters a token."));
}

function renderActivity() {
  const host = $("act-body");
  if (!host) return;
  const a = act.data;
  if (!a) {
    host.replaceChildren(empty(state.worker ? "Loading…" : "Open a session to see its instructions, memory and context."));
    return;
  }
  const scroll = host.scrollTop;
  const out = [];
  if (a.note) out.push(el("p", "act-note", a.note));
  if (!a.session_id) out.push(el("p", "act-note", "Nothing has been sent yet: this is what the first message will hold."));
  out.push(section("session", "Session", null, (b) => buildSession(b, a)));
  out.push(section("instructions", "Instructions", a.instructions.length || null, (b) => buildInstructions(b, a)));
  out.push(section("memory", "Memory", a.memory.changes.length || null, (b) => buildMemory(b, a)));
  out.push(section("context", "Context", null, (b) => buildContext(b, a)));
  host.replaceChildren(...out);
  host.scrollTop = scroll;
}

function initActivity() {
  $("activity-toggle").addEventListener("click", toggleActivity);
  $("activity-close").addEventListener("click", () => setActivityOpen(false));
  document.addEventListener("keydown", (e) => {
    if ((e.ctrlKey || e.metaKey) && e.altKey && !e.shiftKey && e.code === "KeyB") {
      e.preventDefault();
      toggleActivity();
    }
  });
  setActivityOpen(localStorage.getItem(ACT_KEY) === "open", false);
}
