// Leeway's window, shared by the desktop app and the web app (`leeway serve`). Plain JavaScript, no build step. In
// the desktop app it talks to the Rust side through Tauri's global API; in a browser, through the local server, with
// the key from the address `leeway serve` printed.
"use strict";

const WEB = !window.__TAURI__;

const $ = (id) => document.getElementById(id);
const el = (tag, cls, text) => {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  if (text !== undefined) e.textContent = text;
  return e;
};

// ---- appearance ----------------------------------------------------------------------------------------------------
// Theme, fonts and sizes, saved with the settings (desktop.json) and applied through CSS variables. A copy is kept in
// localStorage so the window opens in the right look before the settings arrive.

const UI_SANS = 'system-ui, -apple-system, "Segoe UI", Roboto, Ubuntu, Cantarell, "Noto Sans", sans-serif';
const UI_SERIF = 'Charter, "Iowan Old Style", "Palatino Linotype", Georgia, "Times New Roman", serif';
const UI_MONO = 'ui-monospace, "SF Mono", Menlo, Consolas, "Cascadia Mono", "Liberation Mono", monospace';
const FONTS = {
  chat: [
    { id: "inter", label: "Inter", stack: `"Leeway Inter", ${UI_SANS}` },
    { id: "plex-sans", label: "IBM Plex Sans", stack: `"Leeway Plex Sans", ${UI_SANS}` },
    { id: "source-serif", label: "Source Serif", stack: `"Leeway Source Serif", ${UI_SERIF}` },
    { id: "system", label: "System sans-serif", stack: UI_SANS },
    { id: "system-serif", label: "System serif", stack: UI_SERIF },
  ],
  code: [
    { id: "jetbrains-mono", label: "JetBrains Mono", stack: `"Leeway JetBrains Mono", ${UI_MONO}` },
    { id: "plex-mono", label: "IBM Plex Mono", stack: `"Leeway Plex Mono", ${UI_MONO}` },
    { id: "system", label: "System monospace", stack: UI_MONO },
  ],
};
const SIZES = { chat: [13, 14, 15, 16, 17, 18, 20, 22], code: [11, 12, 13, 14, 15, 16, 18, 20] };
const DEFAULT_LOOK = {
  theme: "system", chat_font: "inter", chat_size: 15, code_font: "jetbrains-mono", code_size: 13,
  code_light: "mono", code_dark: "mono", line_spacing: "normal", reduce_motion: false, high_contrast: false,
};
// How code blocks are colored, chosen separately for the light and the dark theme (the palettes are in style.css).
const CODE_THEMES = [
  { id: "mono", label: "Monochrome" },
  { id: "quiet", label: "Quiet color" },
  { id: "vivid", label: "Vivid" },
  { id: "contrast", label: "High contrast" },
];
const LEADING = { compact: "1.5", normal: "1.7", relaxed: "1.9" };
// Session choices the window applies: the transcript view and the chat width (the others are the backend's).
const DEFAULT_SESSION = { transcript: "normal", width: "medium", suggestions: false, titles: true, archive_after_days: 0 };
const WIDTHS = { narrow: 40, medium: 48, wide: 64 };
const OTHER = "__other__";

// A font id, or the family name of an installed font (cleaned by the backend too).
function cleanFontName(v) {
  return String(v || "").replace(/[^\p{L}\p{N} ._-]/gu, "").replace(/\s+/g, " ").trim().slice(0, 64);
}

function fontStack(kind, value) {
  const known = FONTS[kind].find((f) => f.id === value);
  if (known) return known.stack;
  const name = cleanFontName(value);
  const fallback = kind === "code" ? UI_MONO : UI_SANS;
  return name ? `"${name}", ${fallback}` : fallback;
}

// ---- detail level ---------------------------------------------------------------------------------------------------
// How much of a session the chat shows, as in Claude Desktop's transcript view:
//   normal    the conversation, with each run of tool calls folded into one summary row you can open
//   thinking  the same, plus the model's reasoning where the provider shows it
//   verbose   every tool call opened with its arguments and output, the reasoning, retries, harness notes and the
//             status line after each model turn
// Everything the session produces is kept as an item; the level only decides which items are in the page and how tool
// calls are grouped, so switching levels re-lays the chat without asking the backend again.

const DETAILS = ["normal", "thinking", "verbose"];
const RANK = { normal: 0, thinking: 1, verbose: 2 };
const view = {
  detail: "normal",
  own: null,  // the view picked for the open session (its menu or Ctrl+O), or null to follow Settings > Session
  items: [],  // { kind, level, node, card? } in the order the session produced them
  tail: null, // the last item or tool group put in the page, so the next tool call can join its group
};

const shown = (level) => RANK[view.detail] >= RANK[level];

function setDetail(d) {
  const next = DETAILS.includes(d) ? d : "normal";
  if (next === view.detail && $("chat").dataset.detail === next) return;
  view.detail = next;
  $("chat").dataset.detail = next;
  layout();
}

// The "waiting for the model" line stays last; items go in above it.
function waitingLine() {
  return $("chat").querySelector(":scope > .thinking");
}

function place(item) {
  if (!shown(item.level)) return; // kept, and put in the page when the level allows
  const chat = $("chat");
  const at = waitingLine();
  if (item.kind === "tool" && view.detail !== "verbose") {
    let g = view.tail && view.tail.group ? view.tail : null;
    if (!g) {
      g = newGroup();
      chat.insertBefore(g.node, at);
      view.tail = g;
    }
    g.cards.push(item.card);
    g.body.appendChild(item.node);
    item.card.group = g;
    updateGroup(g);
  } else {
    if (item.card) item.card.group = null;
    chat.insertBefore(item.node, at);
    view.tail = item;
  }
}

function addItem(item) {
  view.items.push(item);
  place(item);
  return item;
}

function clearItems() {
  view.items = [];
  view.tail = null;
  $("chat").replaceChildren();
}

// Lay the chat out again for the current level, keeping each item's own state (opened cards, a pending approval).
function layout() {
  if (!view.items.length) return;
  const stick = nearBottom();
  const chat = $("chat");
  const at = waitingLine();
  chat.replaceChildren();
  view.tail = null;
  for (const it of view.items) {
    if (it.card) it.card.details.open = view.detail === "verbose" || !!it.card.waiting;
    place(it);
  }
  if (at) chat.appendChild(at);
  if (stick) scrollDown();
}

// A run of tool calls in Normal and Thinking: one row ("Ran 3 commands"), opened to show each call.
function newGroup() {
  const node = el("div", "msg steps");
  const head = el("button", "steps-head");
  head.type = "button";
  head.setAttribute("aria-expanded", "false");
  const chev = svgIcon("chevron");
  chev.setAttribute("class", "ic chev");
  const label = el("span", "label");
  const what = el("span", "what");
  const st = el("span", "state");
  head.append(chev, label, what, st);
  const body = el("div", "steps-body");
  node.append(head, body);
  head.addEventListener("click", () => {
    node.classList.toggle("open");
    head.setAttribute("aria-expanded", String(node.classList.contains("open")));
  });
  return { group: true, node, label, what, state: st, body, cards: [] };
}

function summarize(cards) {
  const counts = new Map();
  for (const c of cards) counts.set(c.name, (counts.get(c.name) || 0) + 1);
  const parts = [];
  for (const [name, n] of counts) {
    if (name === "bash") parts.push(n === 1 ? "ran a command" : `ran ${n} commands`);
    else parts.push(n === 1 ? `used ${name}` : `used ${name} ${n} times`);
  }
  const text = parts.join(", ");
  return text.charAt(0).toUpperCase() + text.slice(1);
}

function updateGroup(g) {
  if (!g) return;
  const live = g.cards.find((c) => !c.done);
  const failed = g.cards.filter((c) => c.done && !c.ok).length;
  const waiting = g.cards.some((c) => c.waiting);
  // Finished calls are counted; the one still going is named beside them.
  const done = g.cards.filter((c) => c.done);
  g.label.textContent = done.length ? summarize(done) : waiting ? "Asking to run" : "Running";
  g.what.textContent = live ? describeArgs(live.name, live.args) : "";
  g.state.textContent = waiting ? "waiting for you" : live ? "running" : failed ? `${failed} failed` : "";
  g.state.classList.toggle("running", !!live && !waiting);
  g.state.classList.toggle("fail", !live && failed > 0);
  g.node.classList.toggle("waiting", waiting);
}

const darkQuery = window.matchMedia ? window.matchMedia("(prefers-color-scheme: dark)") : null;
let currentLook = DEFAULT_LOOK;

function applyAppearance(look) {
  const a = { ...DEFAULT_LOOK, ...(look || {}) };
  currentLook = a;
  const root = document.documentElement;
  if (a.theme === "light" || a.theme === "dark") root.dataset.theme = a.theme;
  else delete root.dataset.theme;
  // The theme in use (System resolved), so the code palette for that theme applies.
  const scheme = a.theme === "light" || a.theme === "dark" ? a.theme : darkQuery?.matches ? "dark" : "light";
  root.dataset.scheme = scheme;
  root.dataset.code = scheme === "dark" ? a.code_dark : a.code_light;
  for (const sample of document.querySelectorAll(".code-sample")) {
    sample.dataset.code = sample.dataset.scheme === "dark" ? a.code_dark : a.code_light;
  }
  root.style.setProperty("--leading", LEADING[a.line_spacing] || LEADING.normal);
  root.classList.toggle("reduce-motion", !!a.reduce_motion);
  root.classList.toggle("high-contrast", !!a.high_contrast);
  root.style.setProperty("--font-chat", fontStack("chat", a.chat_font));
  root.style.setProperty("--font-code", fontStack("code", a.code_font));
  root.style.setProperty("--size-chat", `${a.chat_size}px`);
  root.style.setProperty("--size-code", `${a.code_size}px`);
  const t = $("theme-toggle");
  if (t) {
    const words = { system: "follow the system", light: "light", dark: "dark" };
    const icon = { system: "#i-contrast", light: "#i-sun", dark: "#i-moon" };
    t.title = `Theme: ${words[a.theme] || words.system} (click to change)`;
    t.querySelector("use").setAttribute("href", icon[a.theme] || icon.system);
  }
  try {
    localStorage.setItem("leeway-appearance", JSON.stringify(a));
  } catch (_) {
    // storage can be off; the settings still carry the look
  }
}

darkQuery?.addEventListener?.("change", () => applyAppearance(currentLook));

// The transcript view and how wide the chat runs.
function applySession(prefs) {
  const p = { ...DEFAULT_SESSION, ...(prefs || {}) };
  setDetail(view.own || p.transcript);
  document.documentElement.style.setProperty("--measure", String(WIDTHS[p.width] || WIDTHS.medium));
  try {
    localStorage.setItem("leeway-session", JSON.stringify({ transcript: p.transcript, width: p.width }));
  } catch (_) {}
}

try {
  applyAppearance(JSON.parse(localStorage.getItem("leeway-appearance") || "null"));
} catch (_) {
  applyAppearance(null);
}
try {
  applySession(JSON.parse(localStorage.getItem("leeway-session") || "null"));
} catch (_) {
  applySession(null);
}

// ---- transport -----------------------------------------------------------------------------------------------------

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
        const p = prompt(`${args?.title || "Working folder"} (an absolute path on this computer):`, args?.start || "");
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

const state = {
  info: null,
  worker: 0,        // id of the open session's thread; events from older ones are ignored
  sessionId: null,
  projectId: null,  // the project of the open session
  busy: false,
  models: [],       // what the message box's model picker offers
  switching: false, // a model switch is on its way to the session
  openTool: null,   // the tool card waiting for its result
  thinking: null,
  approvalCard: null,
  live: null,       // the assistant message being streamed
  liveText: "",
  liveFrame: 0,
  thought: null,    // the reasoning block being streamed
  thoughtText: "",
  thoughtFrame: 0,
  savedLook: null,  // the look to go back to when Settings is cancelled
  suggestion: null, // the suggested next message shown in the empty message box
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

function svgIcon(name) {
  const ns = "http://www.w3.org/2000/svg";
  const svg = document.createElementNS(ns, "svg");
  svg.setAttribute("class", "ic");
  const use = document.createElementNS(ns, "use");
  use.setAttribute("href", `#i-${name}`);
  svg.appendChild(use);
  return svg;
}

async function copyText(text) {
  try {
    await navigator.clipboard.writeText(text);
  } catch (_) {
    const t = el("textarea");
    t.value = text;
    t.style.position = "fixed";
    t.style.opacity = "0";
    document.body.appendChild(t);
    t.select();
    document.execCommand("copy");
    t.remove();
  }
}

// Small icon buttons beside a value: copy it, or show a folder in the file manager. Opening folders is the desktop
// app's: the web app's server may be on another computer, so there the path is copied instead.
const CAN_OPEN_FOLDERS = !WEB;

function iconButton(icon, label, onClick) {
  const b = el("button", "ghost icon act-btn");
  b.type = "button";
  b.title = label;
  b.setAttribute("aria-label", label);
  b.appendChild(svgIcon(icon));
  b.addEventListener("click", (e) => {
    // Inside a <summary>, a press shouldn't also fold the section.
    e.preventDefault();
    e.stopPropagation();
    onClick(b);
  });
  return b;
}

// Copies `text`; the icon turns into a tick for a moment to say it worked.
function copyButton(text, what = "path") {
  const label = `Copy the ${what}`;
  return iconButton("copy", label, async (b) => {
    await copyText(String(text));
    b.replaceChildren(svgIcon("check"));
    b.classList.add("done");
    b.title = "Copied";
    b.setAttribute("aria-label", "Copied");
    clearTimeout(b.timer);
    b.timer = setTimeout(() => {
      b.replaceChildren(svgIcon("copy"));
      b.classList.remove("done");
      b.title = label;
      b.setAttribute("aria-label", label);
    }, 1400);
  });
}

// Shows `dir` in the file manager (desktop app only; null in the web app). Only the open session's own folders open.
function openFolderButton(dir, label = "Open the folder") {
  if (!CAN_OPEN_FOLDERS || !dir) return null;
  return iconButton("open", label, async () => {
    try {
      await invoke("open_folder", { path: String(dir) });
    } catch (e) {
      toast(String(e), 6000);
    }
  });
}

// The folder a file is in: "/a/b/c.md" → "/a/b", "C:\a\c.md" → "C:\a", "C:\c.md" → "C:\".
function parentDir(path) {
  const s = String(path);
  const i = Math.max(s.lastIndexOf("/"), s.lastIndexOf("\\"));
  if (i < 0) return s;
  if (i === 0) return s.slice(0, 1);
  const dir = s.slice(0, i);
  return /^[A-Za-z]:$/.test(dir) ? `${dir}\\` : dir;
}

// ---- text rendering ------------------------------------------------------------------------------------------------
// Built with DOM nodes and textContent only, so nothing the model or a tool writes becomes markup.

// Monochrome highlighting: keywords bold, comments italic grey, strings and numbers a step lighter.
const KEYWORDS = new Set((
  "abstract and as async await break case catch class const continue def default defer del delete do elif else enum " +
  "except export extends false final finally fn for from func function go if impl import in instanceof interface is " +
  "lambda let loop match mod module mut new nil none None not null or package pass private protected pub public raise " +
  "ref return self Self static struct super switch then this throw throws trait true True False try type typeof unsafe " +
  "use var void where while with yield"
).split(" "));
const HASH_COMMENTS = new Set(["py", "python", "sh", "bash", "zsh", "fish", "shell", "console", "rb", "ruby", "yaml", "yml",
  "toml", "r", "perl", "pl", "make", "makefile", "dockerfile", "conf", "ini", "nix", "ps1", "powershell", "elixir", "ex", "exs"]);
const SLASH_COMMENTS = new Set(["js", "javascript", "mjs", "cjs", "ts", "typescript", "jsx", "tsx", "rs", "rust", "go", "c", "h",
  "cpp", "c++", "cc", "hpp", "java", "kt", "kotlin", "swift", "cs", "csharp", "scala", "dart", "php", "jsonc", "json5",
  "css", "scss", "less", "zig", "sol", "solidity", "groovy", "proto", "glsl", "wgsl"]);
const DASH_COMMENTS = new Set(["sql", "lua", "hs", "haskell", "elm"]);
const MARKUP = new Set(["html", "xml", "svg", "vue"]);
const DQ = String.raw`"(?:\\.|[^"\\\n])*"`;
const SQ = String.raw`'(?:\\.|[^'\\\n])*'`;
const BQ = String.raw`\x60(?:\\.|[^\x60\\])*\x60`;
const TRIPLE = String.raw`"""[\s\S]*?"""|'{3}[\s\S]*?'{3}`;
const NUMBER = String.raw`\b0x[0-9a-fA-F_]+\b|\b\d[\d_]*(?:\.\d+)?(?:[eE][+-]?\d+)?\b`;

function highlight(code, lang) {
  const frag = document.createDocumentFragment();
  const l = (lang || "").toLowerCase();
  if (l === "diff" || l === "patch") {
    code.split("\n").forEach((line, i) => {
      if (i) frag.append("\n");
      const cls = /^(\+\+\+|---)/.test(line) ? "tok-k" : line.startsWith("+") ? "tok-add"
        : line.startsWith("-") ? "tok-del" : line.startsWith("@@") ? "tok-hunk" : null;
      frag.append(cls ? el("span", cls, line) : line);
    });
    return frag;
  }
  const comments = [];
  if (HASH_COMMENTS.has(l)) comments.push(String.raw`#[^\n]*`);
  if (SLASH_COMMENTS.has(l)) comments.push(String.raw`\/\/[^\n]*`, String.raw`\/\*[\s\S]*?\*\/`);
  if (DASH_COMMENTS.has(l)) comments.push(String.raw`--[^\n]*`);
  if (MARKUP.has(l)) comments.push(String.raw`<!--[\s\S]*?-->`);
  if (!comments.length && l !== "json") {
    frag.append(code);
    return frag;
  }
  const python = l === "py" || l === "python";
  const strings = [python ? TRIPLE : null, DQ, SQ, python || l === "json" ? null : BQ].filter(Boolean).join("|");
  const re = new RegExp(`(${comments.join("|") || "(?!)"})|(${strings})|(${NUMBER})|([A-Za-z_]\\w*)`, "g");
  let last = 0;
  let m;
  while ((m = re.exec(code))) {
    if (m.index > last) frag.append(code.slice(last, m.index));
    if (m[1]) frag.append(el("span", "tok-c", m[1]));
    else if (m[2]) frag.append(el("span", "tok-s", m[2]));
    else if (m[3]) frag.append(el("span", "tok-n", m[3]));
    else if (m[4] && KEYWORDS.has(m[4])) frag.append(el("span", "tok-k", m[4]));
    else frag.append(m[0]);
    last = re.lastIndex;
  }
  if (last < code.length) frag.append(code.slice(last));
  return frag;
}

function codeBlock(code, lang) {
  const wrap = el("div", "code");
  const head = el("div", "code-head");
  head.appendChild(el("span", "lang", lang || "text"));
  const btn = el("button", "ghost");
  btn.type = "button";
  const label = el("span", null, "Copy");
  btn.append(svgIcon("copy"), label);
  btn.addEventListener("click", async () => {
    await copyText(code);
    label.textContent = "Copied";
    setTimeout(() => (label.textContent = "Copy"), 1500);
  });
  head.appendChild(btn);
  const pre = el("pre");
  const c = el("code");
  c.appendChild(highlight(code, lang));
  pre.appendChild(c);
  wrap.append(head, pre);
  return wrap;
}

// Links are shown, not followed: a click copies the address, so text from the model can't move the window.
function linkNode(text, href) {
  if (!/^(https?:|mailto:)/i.test(href)) return document.createTextNode(text);
  const a = el("a", "link", text);
  a.title = `${href}\n(click to copy the address)`;
  a.tabIndex = 0;
  a.addEventListener("click", async (e) => {
    e.preventDefault();
    await copyText(href);
    toast("Link address copied.");
  });
  return a;
}

const INLINE = new RegExp([
  String.raw`(\x60+)([^\x60]|[\s\S]*?[^\x60])\1(?!\x60)`,              // 1, 2: code
  String.raw`\*\*(?=\S)([\s\S]+?)\*\*`,                               // 3: bold
  String.raw`__(?=\S)([\s\S]+?)__(?!\w)`,                             // 4: bold
  String.raw`~~(?=\S)([\s\S]+?)~~`,                                   // 5: struck out
  String.raw`\[([^\]\n]+)\]\(([^)\s]+)(?:\s+"[^"]*")?\)`,             // 6, 7: link
  String.raw`\*(?=[^\s*])([^*\n]+?)\*(?![\w*])`,                      // 8: italic
  String.raw`_(?=[^\s_])([^_\n]+?)_(?![\w_])`,                        // 9: italic
  String.raw`(https?:\/\/[^\s<>()\[\]]+[^\s<>()\[\].,;:!?'"])`,       // 10: bare address
].join("|"), "g");

function inline(text) {
  const frag = document.createDocumentFragment();
  const re = new RegExp(INLINE.source, "g");
  const wrapIn = (tag, inner) => {
    const n = el(tag);
    n.appendChild(inline(inner));
    return n;
  };
  let last = 0;
  let m;
  while ((m = re.exec(text))) {
    // `_` and `*` inside a word (snake_case, 2*3) are not emphasis. (No lookbehind: older macOS WebKit lacks it.)
    const prev = text[m.index - 1] || "";
    if ((m[4] !== undefined || m[9] !== undefined) && /\w/.test(prev) || (m[8] !== undefined && /[\w*]/.test(prev))) {
      re.lastIndex = m.index + 1;
      continue;
    }
    if (m.index > last) frag.append(text.slice(last, m.index));
    if (m[1]) frag.append(el("code", null, /^ .+ $/.test(m[2]) ? m[2].slice(1, -1) : m[2]));
    else if (m[3] !== undefined) frag.append(wrapIn("strong", m[3]));
    else if (m[4] !== undefined) frag.append(wrapIn("strong", m[4]));
    else if (m[5] !== undefined) frag.append(wrapIn("del", m[5]));
    else if (m[6] !== undefined) frag.append(linkNode(m[6], m[7]));
    else if (m[8] !== undefined) frag.append(wrapIn("em", m[8]));
    else if (m[9] !== undefined) frag.append(wrapIn("em", m[9]));
    else if (m[10] !== undefined) frag.append(linkNode(m[10], m[10]));
    last = re.lastIndex;
  }
  if (last < text.length) frag.append(text.slice(last));
  return frag;
}

const FENCE = /^ {0,3}(`{3,}|~{3,})\s*([^\s`]*)/;
const HEADING = /^ {0,3}(#{1,6})\s+(.*?)(?:\s+#+)?\s*$/;
const RULE = /^ {0,3}([-*_])(?:\s*\1){2,}\s*$/;
const QUOTE = /^ {0,3}>/;
const ITEM = /^(\s*)([-*+]|\d{1,9}[.)])\s+(.*)$/;
const TABLE_SEP = /^\s*\|?\s*:?-{2,}:?\s*(\|\s*:?-{2,}:?\s*)*\|?\s*$/;
const blank = (l) => l === undefined || /^\s*$/.test(l);
const leading = (l) => /^\s*/.exec(l)[0].length;

function startsBlock(line, next) {
  return FENCE.test(line) || HEADING.test(line) || RULE.test(line) || QUOTE.test(line) || ITEM.test(line) ||
    (line.includes("|") && next !== undefined && TABLE_SEP.test(next));
}

function cells(row) {
  const out = [""];
  const s = row.trim().replace(/^\|/, "").replace(/\|$/, "");
  for (let i = 0; i < s.length; i++) {
    if (s[i] === "\\" && s[i + 1] === "|") out[out.length - 1] += s[++i];
    else if (s[i] === "|") out.push("");
    else out[out.length - 1] += s[i];
  }
  return out.map((c) => c.trim());
}

function parseList(lines, i) {
  const first = ITEM.exec(lines[i]);
  const indent = first[1].length;
  const ordered = /\d/.test(first[2]);
  const list = el(ordered ? "ol" : "ul");
  if (ordered && parseInt(first[2], 10) !== 1) list.start = parseInt(first[2], 10);
  while (i < lines.length) {
    const m = ITEM.exec(lines[i]);
    if (!m || m[1].length !== indent) break;
    const inner = m[1].length + m[2].length + 1;
    const body = [m[3]];
    i++;
    while (i < lines.length) {
      const line = lines[i];
      if (blank(line)) {
        // A blank line ends the item unless what follows is indented under it.
        let j = i;
        while (j < lines.length && blank(lines[j])) j++;
        if (j < lines.length && leading(lines[j]) >= inner) {
          body.push("");
          i++;
          continue;
        }
        break;
      }
      const lead = leading(line);
      if (lead >= inner || (lead > indent && ITEM.test(line))) {
        body.push(line.slice(Math.min(lead, inner)));
        i++;
      } else if (!startsBlock(line, lines[i + 1])) {
        body.push(line.trim()); // the item's text, carried on without indent
        i++;
      } else break;
    }
    const li = el("li");
    li.appendChild(renderMarkdown(body.join("\n")));
    // A tight item (no blank line in it) shows its text without paragraph spacing.
    if (!body.includes("") && li.firstChild?.tagName === "P") li.firstChild.replaceWith(...li.firstChild.childNodes);
    list.appendChild(li);
    // Blank lines between items of the same list.
    let j = i;
    while (j < lines.length && blank(lines[j])) j++;
    const nextItem = ITEM.exec(lines[j] || "");
    if (j > i && nextItem && nextItem[1].length === indent) i = j;
  }
  return [list, i];
}

function renderMarkdown(src) {
  const frag = document.createDocumentFragment();
  const lines = String(src).replace(/\r\n?/g, "\n").split("\n");
  let i = 0;
  while (i < lines.length) {
    const line = lines[i];
    let m;
    if (blank(line)) {
      i++;
    } else if ((m = FENCE.exec(line))) {
      const fence = m[1];
      const close = new RegExp(`^ {0,3}\\${fence[0]}{${fence.length},}\\s*$`);
      const body = [];
      i++;
      while (i < lines.length && !close.test(lines[i])) body.push(lines[i++]);
      i++;
      frag.appendChild(codeBlock(body.join("\n"), m[2]));
    } else if ((m = HEADING.exec(line))) {
      const h = el(`h${m[1].length}`);
      h.appendChild(inline(m[2]));
      frag.appendChild(h);
      i++;
    } else if (RULE.test(line)) {
      frag.appendChild(el("hr"));
      i++;
    } else if (QUOTE.test(line)) {
      const inner = [];
      while (i < lines.length && !blank(lines[i]) && (QUOTE.test(lines[i]) || !startsBlock(lines[i], lines[i + 1]))) {
        inner.push(lines[i++].replace(/^ {0,3}> ?/, ""));
      }
      const q = el("blockquote");
      q.appendChild(renderMarkdown(inner.join("\n")));
      frag.appendChild(q);
    } else if (ITEM.test(line)) {
      const [list, next] = parseList(lines, i);
      frag.appendChild(list);
      i = next;
    } else if (line.includes("|") && TABLE_SEP.test(lines[i + 1] || "")) {
      frag.appendChild(table(lines, i));
      i += 2;
      while (i < lines.length && !blank(lines[i]) && lines[i].includes("|")) i++;
    } else {
      const p = el("p");
      let first = true;
      while (i < lines.length && !blank(lines[i]) && (first || !startsBlock(lines[i], lines[i + 1]))) {
        if (!first) p.appendChild(el("br"));
        p.appendChild(inline(lines[i].trim()));
        first = false;
        i++;
      }
      frag.appendChild(p);
    }
  }
  return frag;
}

function table(lines, i) {
  const align = cells(lines[i + 1]).map((c) => (c.endsWith(":") ? (c.startsWith(":") ? "center" : "right") : ""));
  const row = (text, tag) => {
    const tr = el("tr");
    cells(text).forEach((c, k) => {
      const td = el(tag);
      if (align[k]) td.style.textAlign = align[k];
      td.appendChild(inline(c));
      tr.appendChild(td);
    });
    return tr;
  };
  const thead = el("thead");
  thead.appendChild(row(lines[i], "th"));
  const tbody = el("tbody");
  for (let j = i + 2; j < lines.length && !blank(lines[j]) && lines[j].includes("|"); j++) tbody.appendChild(row(lines[j], "td"));
  const t = el("table");
  t.append(thead, tbody);
  const wrap = el("div", "table-wrap");
  wrap.appendChild(t);
  return wrap;
}

// What you typed: kept as written, with ``` fences shown as code blocks.
function plainText(text) {
  const frag = document.createDocumentFragment();
  const re = /```([^\n`]*)\n([\s\S]*?)(?:\n```|$)/g;
  let last = 0;
  let m;
  while ((m = re.exec(text))) {
    if (m.index > last) frag.append(text.slice(last, m.index).replace(/\n$/, ""));
    frag.appendChild(codeBlock(m[2], m[1].trim()));
    last = re.lastIndex;
    if (text[last] === "\n") last++;
  }
  if (last < text.length) frag.append(text.slice(last));
  return frag;
}

// ---- chat rendering ------------------------------------------------------------------------------------------------

// `level`: the lowest detail level that shows the message (see setDetail).
function addMessage(kind, text, who, level = "normal") {
  const stick = nearBottom();
  const m = el("div", `msg ${kind}`);
  if (who) m.appendChild(el("div", "who", who));
  const body = el("div", "body");
  if (kind === "assistant") body.appendChild(renderMarkdown(text));
  else if (kind === "user") body.appendChild(plainText(text));
  else body.textContent = text;
  m.appendChild(body);
  if (kind === "assistant") m._text = text; // the reply as the model wrote it, for the reply actions (replies.js)
  addItem({ kind, level, node: m });
  if (stick) scrollDown();
  return m;
}

// The model's reasoning, shown from the Thinking level on. Folds like a tool card; open while it streams.
function addReasoning(text, live) {
  const stick = nearBottom();
  const m = el("div", "msg reasoning");
  const d = el("details");
  d.open = true;
  const sum = el("summary");
  const chev = svgIcon("chevron");
  chev.setAttribute("class", "ic chev");
  const label = el("span", "label", live ? "Thinking" : "Thought");
  sum.append(chev, label);
  const body = el("div", "body");
  body.appendChild(renderMarkdown(text));
  d.append(sum, body);
  m.appendChild(d);
  if (live) m.classList.add("streaming");
  addItem({ kind: "reasoning", level: "thinking", node: m });
  if (stick) scrollDown();
  return { node: m, body, label };
}

// Anything but `command` and `description` is shown as JSON in the Verbose view.
function extraArgs(args) {
  if (!args || typeof args !== "object") return "";
  const rest = Object.keys(args).filter((k) => k !== "command" && k !== "description");
  return rest.length ? JSON.stringify(args, null, 2) : "";
}

function describeArgs(name, args) {
  if (args && typeof args === "object") {
    if (typeof args.description === "string" && args.description) return args.description;
    if (typeof args.command === "string") return args.command;
    const s = JSON.stringify(args);
    return s === "{}" ? "" : s;
  }
  return String(args ?? "");
}

function addTool(name, args, output, ok) {
  const stick = nearBottom();
  const wrap = el("div", "msg");
  const d = el("details", "tool");
  d.open = view.detail === "verbose";
  const sum = el("summary");
  const chev = svgIcon("chevron");
  chev.setAttribute("class", "ic chev");
  sum.appendChild(chev);
  sum.appendChild(el("span", "name", name));
  sum.appendChild(el("span", "what", describeArgs(name, args)));
  const st = el("span", output === undefined ? "state running" : "state", output === undefined ? "running" : "");
  sum.appendChild(st);
  d.appendChild(sum);
  if (args && typeof args === "object" && typeof args.command === "string") {
    d.appendChild(el("pre", "cmd", "$ " + args.command));
  }
  const extra = extraArgs(args);
  if (extra) d.appendChild(el("pre", "args", extra));
  const out = el("pre", output === undefined ? "hidden" : "", output ?? "");
  d.appendChild(out);
  wrap.appendChild(d);
  const card = { wrap, details: d, state: st, out, name, args, done: false, ok: true, waiting: false, group: null };
  addItem({ kind: "tool", level: "normal", node: wrap, card });
  if (output !== undefined) finishTool(card, ok ?? true, output);
  if (stick) scrollDown();
  return card;
}

function finishTool(card, ok, output) {
  card.out.textContent = output || "(no output)";
  card.out.classList.remove("hidden");
  const lines = (output || "").split("\n").length;
  card.state.textContent = ok ? `${lines} line${lines === 1 ? "" : "s"}` : "failed";
  card.state.classList.remove("running");
  card.state.classList.toggle("fail", !ok);
  card.details.classList.toggle("failed", !ok);
  card.done = true;
  card.ok = ok;
  card.waiting = false;
  updateGroup(card.group);
}

function showThinking(turn) {
  hideThinking();
  state.thinking = el("div", "msg thinking", turn === "…" ? "Waiting for the model" : `Turn ${turn}, waiting for the model`);
  $("chat").appendChild(state.thinking); // stays last: items go in above it
  if (nearBottom()) scrollDown();
}

function hideThinking() {
  if (state.thinking) state.thinking.remove();
  state.thinking = null;
}

function renderHistory(entries) {
  clearItems();
  for (const e of entries) {
    if (e.kind === "user") addMessage("user", e.text, "You");
    else if (e.kind === "assistant") addMessage("assistant", e.text, "Agent");
    else if (e.kind === "thinking") addReasoning(e.text, false);
    else if (e.kind === "note") addMessage("note", e.text, null, e.verbose ? "verbose" : "normal");
    else if (e.kind === "status") addMessage("status", meterText(e.text), null, "verbose");
    else if (e.kind === "tool") addTool(e.name, e.args, e.output ?? "(no result)", true);
  }
  if (typeof markReplies === "function") markReplies();
  scrollDown();
}

// ---- busy state ----------------------------------------------------------------------------------------------------

function setBusy(b) {
  state.busy = b;
  $("send").disabled = b || !state.worker;
  $("input").disabled = !state.worker;
  $("undo").disabled = b || !state.worker;
  $("compact").disabled = b || !state.worker;
  $("model-pick").disabled = b || !state.worker || state.switching;
  $("stop").classList.toggle("hidden", !b);
  $("send").classList.toggle("hidden", b);
  $("new-session").disabled = false;
  if (!b) hideThinking();
  if (typeof workbenchesActivity === "function") workbenchesActivity(b ? "busy" : "idle");
}

// ---- events from the session thread --------------------------------------------------------------------------------

// Streamed text, shown as it arrives (re-rendered once per frame); the final `assistant` event replaces it.
function streamDelta(text) {
  hideThinking();
  endThought();
  if (!state.live) {
    state.live = addMessage("assistant", "", "Agent");
    state.live.classList.add("streaming");
    state.liveText = "";
  }
  state.liveText += text;
  if (!state.liveFrame) {
    state.liveFrame = requestAnimationFrame(() => {
      state.liveFrame = 0;
      if (!state.live) return;
      const stick = nearBottom();
      state.live.querySelector(".body").replaceChildren(renderMarkdown(state.liveText));
      if (stick) scrollDown();
    });
  }
}

function endStream() {
  if (state.liveFrame) cancelAnimationFrame(state.liveFrame);
  state.liveFrame = 0;
  if (state.live) state.live.classList.remove("streaming");
  state.live = null;
  state.liveText = "";
  endThought();
}

// Reasoning text, streamed into its own block the same way.
function streamThought(text) {
  if (!state.thought) {
    state.thought = addReasoning("", true);
    state.thoughtText = "";
  }
  state.thoughtText += text;
  if (!state.thoughtFrame) {
    state.thoughtFrame = requestAnimationFrame(() => {
      state.thoughtFrame = 0;
      if (!state.thought) return;
      const stick = nearBottom();
      state.thought.body.replaceChildren(renderMarkdown(state.thoughtText));
      if (stick) scrollDown();
    });
  }
}

function endThought() {
  if (state.thoughtFrame) cancelAnimationFrame(state.thoughtFrame);
  state.thoughtFrame = 0;
  const t = state.thought;
  state.thought = null;
  if (!t) return;
  const text = state.thoughtText.trim();
  state.thoughtText = "";
  if (!text) {
    // nothing readable came (only a marker): drop the empty block
    view.items = view.items.filter((i) => i.node !== t.node);
    t.node.remove();
    return;
  }
  t.node.classList.remove("streaming");
  t.label.textContent = "Thought";
  t.body.replaceChildren(renderMarkdown(text));
}

const meterText = (line) => (line || "").replace(/^\[harness\] /, "");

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
        if (state.thinking) state.thinking.textContent = "Thinking";
        streamThought(ev.text);
      } else streamDelta(ev.text);
      break;
    case "assistant":
      hideThinking();
      endThought();
      if (state.live) {
        const stick = nearBottom();
        const live = state.live;
        endStream();
        live._text = ev.text;
        live.querySelector(".body").replaceChildren(renderMarkdown(ev.text));
        if (stick) scrollDown();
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
      workbenchesActivity("tool_end");
      break;
    case "approval":
      hideThinking();
      showApproval(ev);
      break;
    case "approval_done":
      if (state.approvalCard) state.approvalCard.remove();
      state.approvalCard = null;
      if (state.openTool) {
        state.openTool.waiting = false;
        state.openTool.details.open = view.detail === "verbose";
        updateGroup(state.openTool.group);
      }
      break;
    case "note":
      addMessage("note", ev.text, null, ev.verbose ? "verbose" : "normal");
      break;
    case "retry":
      if (state.thinking) state.thinking.textContent = `Retrying in ${ev.wait_s.toFixed(0)}s`;
      addMessage("note", `Retry ${ev.attempt} in ${ev.wait_s.toFixed(1)}s: ${ev.reason}`, null, "verbose");
      break;
    case "transcript_edit":
      addMessage("note", `The agent edited its own context: ${ev.before} → ${ev.after} items.`);
      break;
    case "meter":
      addMessage("status", meterText(ev.line), null, "verbose");
      break;
    case "session":
      state.sessionId = ev.id;
      setTitle(ev.title || ev.id);
      // A view picked before the first message is kept now that the session exists.
      if (view.own) invoke("set_session_view", { id: ev.id, view: view.own }).catch(() => {});
      refreshSessions();
      break;
    case "title":
      if (ev.id === state.sessionId && !state.renaming) setTitle(ev.title);
      refreshSessions();
      break;
    case "history":
      endStream();
      renderHistory(ev.entries);
      break;
    case "activity":
      activityUpdate(ev.activity);
      break;
    case "model":
      showModel(ev.provider, ev.model);
      break;
    case "idle":
      setBusy(false);
      refreshSessions();
      break;
    case "suggestion":
      showSuggestion(ev.text);
      break;
    case "turn_end":
      endStream();
      setBusy(false);
      if (!ev.ok) {
        const what = ev.status === "interrupted" ? "Stopped." : `${ev.status}: ${ev.summary}`;
        addMessage(ev.status === "interrupted" ? "note" : "error", what);
      }
      markReplies();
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
  card.waiting = true;
  card.details.open = true;
  card.state.textContent = "waiting for you";
  card.state.classList.remove("running");
  updateGroup(card.group);
  const row = el("div", "approval");
  row.appendChild(el("span", "q", "Run this?"));
  row.appendChild(el("span", "spacer"));
  const deny = el("button", null, "Decline");
  const allow = el("button", "primary", "Allow");
  const answer = async (yes) => {
    allow.disabled = deny.disabled = true;
    card.state.textContent = yes ? "running" : "declined";
    card.state.classList.toggle("running", yes);
    card.waiting = false;
    updateGroup(card.group);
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
  const archived = $("archived-sessions").checked;
  const workdir = $("workdir").value.trim();
  const query = { workdir: all || !workdir ? null : workdir, include_archived: archived, limit: 200 };
  let rows = await invoke("list_sessions", query).catch(() => []);
  if (archived) rows = rows.filter((r) => r.archived);
  const list = $("session-list");
  list.replaceChildren();
  if (!rows.length) {
    const none = archived ? "No archived sessions." : all ? "No sessions yet." : "No sessions in this folder.";
    list.appendChild(el("li", "empty-row", none));
  }
  for (const r of rows) {
    const li = el("li");
    if (r.id === state.sessionId) {
      li.classList.add("active");
      state.pinned = !!r.pinned;
      state.archived = !!r.archived;
      if (!state.renaming) setTitle(r.title || r.id);
    }
    const t = el("span", "t", r.title || r.id);
    if (r.pinned) {
      const pin = svgIcon("pin");
      pin.classList.add("pin");
      pin.setAttribute("aria-label", "Pinned");
      t.prepend(pin);
    }
    li.appendChild(t);
    const cost = r.cost == null ? "" : ` · $${r.cost.toFixed(2)}`;
    const where = all ? ` · ${r.cwd}` : "";
    const project = r.project ? projectName(r.project) : "";
    li.appendChild(el("span", "m", `${project ? `${project} · ` : ""}${ago(r.updated)} · ${r.turns} turns${cost} · ${r.status}${where}`));
    li.title = `${r.id}\n${r.cwd}`;
    li.addEventListener("click", () => resume(r.id));
    li.appendChild(archiveButton(r));
    list.appendChild(li);
  }
  refreshProjects();
}

function showOpened(o) {
  showChatView();
  clearSuggestion();
  state.worker = o.worker;
  state.sessionId = o.session_id;
  state.projectId = o.project || null;
  state.openTool = null;
  state.approvalCard = null;
  state.pinned = !!o.pinned;
  state.archived = !!o.archived;
  finishRename(false);
  view.own = o.view || null;
  applySession(state.info?.settings?.session);
  setTitle(o.title || (o.session_id ? o.session_id : "New session"));
  $("head-menu").classList.remove("hidden");
  // The folder, session id and the rest live in the activity panel; the model is picked in the message box.
  $("subtitle").classList.add("hidden");
  state.models = o.models || [];
  showModel(o.provider, o.model);
  renderHistory(o.history || []);
  if (!o.session_id) {
    const where = o.project ? `in ${projectName(o.project)}'s working folder` : "in this folder";
    addMessage("note", `New session. The agent works ${where} with bash, under your user. The session is saved when you send the first message.`);
  }
  setBusy(false);
  $("input").focus();
  refreshSessions();
  activityOpened();
  workbenchesOpened(o);
}

// ---- model picker ---------------------------------------------------------------------------------------------------
// Just before Send: the model this session's next message goes to. The list comes with the opened session (its own
// model, the one Settings picks for new sessions, config.json's `models`, and each ready provider's default), grouped
// by provider. A pick takes effect from the next model call and is kept with the session.

function showModel(provider, model) {
  const value = `${provider}/${model}`;
  if (!(state.models || []).some((m) => m.value === value)) state.models = [{ value, provider, model }, ...(state.models || [])];
  const pick = $("model-pick");
  pick.replaceChildren();
  const groups = new Map();
  for (const m of state.models) {
    if (!groups.has(m.provider)) groups.set(m.provider, []);
    groups.get(m.provider).push(m);
  }
  for (const [name, models] of groups) {
    const g = document.createElement("optgroup");
    g.label = name;
    for (const m of models) {
      const o = document.createElement("option");
      o.value = m.value;
      o.textContent = m.model;
      g.appendChild(o);
    }
    pick.appendChild(g);
  }
  pick.value = value;
  pick.dataset.current = value;
  pick.title = `${model} · ${provider}`;
  pick.closest(".model-pick").classList.remove("hidden");
  state.switching = false;
  pick.disabled = state.busy || !state.worker;
}

async function pickModel() {
  const pick = $("model-pick");
  const value = pick.value;
  if (!value || value === pick.dataset.current) return;
  state.switching = true;
  pick.disabled = true;
  try {
    await invoke("set_model", { model: value });
  } catch (e) {
    state.switching = false;
    pick.value = pick.dataset.current;
    pick.disabled = state.busy || !state.worker;
    addMessage("error", String(e));
  }
}

// ---- session header -------------------------------------------------------------------------------------------------
// The open session's title (the first line of the first message until the model names it, or the person's own) and
// the ⋯ menu beside it: rename, pin, this session's transcript view, archive and delete.

function setTitle(text) {
  const t = $("title");
  t.textContent = text;
  t.title = text;
  $("title-pin").classList.toggle("hidden", !state.pinned);
}

const cap = (w) => w[0].toUpperCase() + w.slice(1);

function sessionActions() {
  const saved = !!state.sessionId;
  const def = { ...DEFAULT_SESSION, ...(state.info?.settings?.session || {}) }.transcript;
  const views = DETAILS.map((d) => ({
    label: d === def ? `${cap(d)} (default)` : cap(d),
    checked: view.detail === d,
    run: () => chooseSessionView(d),
  }));
  return [
    { label: "Rename", icon: "edit", disabled: !saved, run: startRename },
    { label: state.pinned ? "Unpin" : "Pin", icon: "pin", disabled: !saved, run: togglePin },
    "-",
    { heading: "Transcript view" },
    ...views,
    "-",
    { label: state.archived ? "Bring back" : "Archive", icon: "archive", disabled: !saved, run: toggleArchive },
    { label: "Delete…", icon: "trash", danger: true, disabled: !saved, run: deleteOpenSession },
  ];
}

function toggleSessionMenu() {
  const b = $("head-menu");
  if (proj.menuFor === b) return closeMenu();
  openMenu(b, sessionActions());
}

function startRename() {
  if (!state.sessionId) return;
  const input = $("title-edit");
  state.renaming = true;
  input.value = $("title").textContent;
  $("title").classList.add("hidden");
  input.classList.remove("hidden");
  input.focus();
  input.select();
}

async function finishRename(save) {
  if (!state.renaming) return;
  state.renaming = false;
  const input = $("title-edit");
  input.classList.add("hidden");
  $("title").classList.remove("hidden");
  const text = input.value.trim();
  if (!save || !text || text === $("title").textContent || !state.sessionId) return;
  try {
    setTitle(await call("rename_session", { id: state.sessionId, title: text }));
    refreshSessions();
  } catch (_) {
    // call() showed the error
  }
}

async function togglePin() {
  const pinned = !state.pinned;
  await call("pin_session", { id: state.sessionId, pinned });
  state.pinned = pinned;
  setTitle($("title").textContent);
  toast(pinned ? "Pinned. The chat stays at the top of the sessions list." : "Unpinned the chat.");
  refreshSessions();
}

async function toggleArchive() {
  const archived = !state.archived;
  await call("archive_session", { id: state.sessionId, archived });
  state.archived = archived;
  toast(archived ? "Archived the chat. It stays open here; find it again under Archived in the sidebar." : "Brought the chat back.");
  refreshSessions();
}

async function deleteOpenSession() {
  const title = $("title").textContent;
  const text = "The chat, its transcript and its undo history are deleted from this computer for good. Files the agent changed in the working folder stay as they are.";
  if (!(await ask(`Delete “${title}”?`, text, "Delete"))) return;
  await call("delete_session", { id: state.sessionId });
  const project = state.projectId;
  state.sessionId = null;
  toast(`Deleted “${title}”.`);
  // Carry on in a new chat in the same place, as after closing a tab.
  if (project && typeof byId === "function" && byId(project)) await newChatIn(project);
  else if ($("workdir").value.trim()) await newSession();
  else refreshSessions();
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

function fitInput() {
  const t = $("input");
  t.style.height = "auto";
  t.style.height = `${Math.min(t.scrollHeight, window.innerHeight * 0.4)}px`;
}

// ---- prompt suggestions ----------------------------------------------------------------------------------------------
// With Settings > Session > Prompt suggestions on, the backend sends a likely next message after each turn. It shows
// in the empty message box as its placeholder; Tab takes it, typing anything else ignores it.

const PLACEHOLDER = "Message the agent";

function showSuggestion(text) {
  const input = $("input");
  if (state.busy || !state.worker || input.value.trim() || !text) return;
  state.suggestion = text;
  input.placeholder = `${text}   (Tab to use)`;
  input.classList.add("suggesting");
}

function clearSuggestion() {
  state.suggestion = null;
  $("input").placeholder = PLACEHOLDER;
  $("input").classList.remove("suggesting");
}

function takeSuggestion() {
  const input = $("input");
  if (!state.suggestion || input.value) return false;
  input.value = state.suggestion;
  clearSuggestion();
  fitInput();
  input.setSelectionRange(input.value.length, input.value.length);
  return true;
}

async function send() {
  const text = $("input").value.trim();
  if (!text || state.busy || !state.worker) return;
  clearSuggestion();
  $("input").value = "";
  fitInput();
  if (text === "/undo" || text === "/compact") return runCommand(text.slice(1));
  addMessage("user", text, "You");
  scrollDown();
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

function showPane(name) {
  document.querySelectorAll("#settings .tab").forEach((t) => t.classList.toggle("active", t.dataset.pane === name));
  document.querySelectorAll("#settings .pane").forEach((p) => p.classList.toggle("hidden", p.dataset.pane !== name));
  if (name === "workbenches") refreshWorkbenchCatalog();
}

// One font picker: the window's own fonts, then "Other installed font…" with a name field.
function fillFontPicker(kind, value, size) {
  const sel = $(`a-${kind}-font`);
  sel.replaceChildren();
  for (const f of FONTS[kind]) sel.appendChild(new Option(f.label, f.id));
  sel.appendChild(new Option("Other installed font…", OTHER));
  const custom = $(`a-${kind}-custom`);
  const known = FONTS[kind].some((f) => f.id === value);
  sel.value = known ? value : OTHER;
  custom.value = known ? "" : value;
  custom.classList.toggle("hidden", known);
  const sizes = $(`a-${kind}-size`);
  sizes.replaceChildren();
  for (const n of SIZES[kind]) sizes.appendChild(new Option(`${n} px`, String(n)));
  if (!SIZES[kind].includes(size)) sizes.appendChild(new Option(`${size} px`, String(size)));
  sizes.value = String(size);
}

const checkRadio = (name, value) => document.querySelectorAll(`input[name="${name}"]`).forEach((r) => (r.checked = r.value === value));
const radioValue = (name, fallback) => document.querySelector(`input[name="${name}"]:checked`)?.value || fallback;

function fillAppearance(look) {
  const a = { ...DEFAULT_LOOK, ...(look || {}) };
  checkRadio("a-theme", a.theme);
  checkRadio("a-leading", a.line_spacing);
  fillFontPicker("chat", a.chat_font, a.chat_size);
  fillFontPicker("code", a.code_font, a.code_size);
  for (const scheme of ["light", "dark"]) {
    const sel = $(`a-code-${scheme}`);
    sel.replaceChildren(...CODE_THEMES.map((t) => new Option(t.label, t.id)));
    sel.value = a[`code_${scheme}`];
  }
  $("a-contrast").checked = !!a.high_contrast;
  $("a-motion").checked = !!a.reduce_motion;
}

function fillSession(prefs, approve) {
  const p = { ...DEFAULT_SESSION, ...(prefs || {}) };
  checkRadio("s-detail", p.transcript);
  checkRadio("s-width", p.width);
  checkRadio("s-perm", approve ? "ask" : "auto");
  $("s-suggest").checked = !!p.suggestions;
  $("s-titles").checked = p.titles !== false;
  $("s-archive").value = String(p.archive_after_days || 0);
}

function readSession() {
  return {
    transcript: radioValue("s-detail", DEFAULT_SESSION.transcript),
    width: radioValue("s-width", DEFAULT_SESSION.width),
    suggestions: $("s-suggest").checked,
    titles: $("s-titles").checked,
    archive_after_days: parseInt($("s-archive").value, 10) || 0,
  };
}

function readAppearance() {
  const font = (kind) => {
    const v = $(`a-${kind}-font`).value;
    return v === OTHER ? cleanFontName($(`a-${kind}-custom`).value) || DEFAULT_LOOK[`${kind}_font`] : v;
  };
  return {
    theme: document.querySelector('input[name="a-theme"]:checked')?.value || "system",
    chat_font: font("chat"),
    chat_size: parseInt($("a-chat-size").value, 10) || DEFAULT_LOOK.chat_size,
    code_font: font("code"),
    code_size: parseInt($("a-code-size").value, 10) || DEFAULT_LOOK.code_size,
    code_light: $("a-code-light").value || DEFAULT_LOOK.code_light,
    code_dark: $("a-code-dark").value || DEFAULT_LOOK.code_dark,
    line_spacing: radioValue("a-leading", DEFAULT_LOOK.line_spacing),
    reduce_motion: $("a-motion").checked,
    high_contrast: $("a-contrast").checked,
  };
}

function previewAppearance() {
  for (const kind of ["chat", "code"]) {
    const other = $(`a-${kind}-font`).value === OTHER;
    $(`a-${kind}-custom`).classList.toggle("hidden", !other);
  }
  applyAppearance(readAppearance());
}

// The transcript view and width show straight away behind the dialog, like the look does.
function previewSession() {
  applySession(readSession());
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
  $("s-key").value = "";
  const fs = $("s-plugins");
  fs.querySelectorAll("label").forEach((l) => l.remove());
  for (const p of info.plugins) {
    const l = el("label");
    const cb = el("input");
    cb.type = "checkbox";
    cb.value = p.name;
    cb.checked = (s.plugins || []).includes(p.name);
    l.append(cb, el("strong", null, p.name), el("span", "help", p.description));
    fs.appendChild(l);
  }
  fillAppearance(s.appearance);
  fillSession(s.session, s.approve_tools);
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
    row.append(el("strong", null, m.name), el("span", "help", status), el("span", "spacer"));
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

// Starts from the saved settings, so fields this window doesn't show are kept.
function readSettings() {
  const cost = parseFloat($("s-max-cost").value);
  return {
    ...(state.info?.settings || {}),
    provider: $("s-provider").value || null,
    model: $("s-model").value.trim() || null,
    api_base: $("s-api-base").value.trim() || null,
    api_key_env: $("s-key-env").value.trim() || null,
    reasoning_effort: $("s-effort").value || null,
    max_cost_usd: Number.isFinite(cost) && cost > 0 ? cost : null,
    plugins: [...$("s-plugins").querySelectorAll("input:checked")].map((c) => c.value),
    approve_tools: radioValue("s-perm", "auto") === "ask",
    appearance: readAppearance(),
    session: readSession(),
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
    state.savedLook = state.info.settings.appearance;
    applyAppearance(state.savedLook);
    applySession(state.info.settings.session);
    if (!state.info.settings.session?.suggestions) clearSuggestion();
    $("settings").close();
    refreshSessions(); // archiving may have taken some off the list
    toast("Settings saved. New sessions use them.");
  } catch (e) {
    $("s-error").textContent = String(e);
    $("s-error").classList.remove("hidden");
  }
}

async function openSettings(pane) {
  state.info = await call("get_app_info");
  state.savedLook = state.info.settings.appearance;
  fillSettings();
  showPane(pane || "model");
  $("settings").showModal();
  $("settings-form").focus(); // not the close button, which would show a focus ring on open
}

// The sidebar button: System, Light, Dark in turn, saved straight away.
async function cycleTheme() {
  if (!state.info) return;
  const order = ["system", "light", "dark"];
  const look = { ...DEFAULT_LOOK, ...(state.info.settings.appearance || {}) };
  look.theme = order[(order.indexOf(look.theme) + 1) % order.length];
  applyAppearance(look);
  try {
    state.info = await invoke("save_settings", { settings: { ...state.info.settings, appearance: look }, keys: {} });
  } catch (e) {
    toast(`Couldn't save the theme: ${e}`, 6000);
  }
}

// Ctrl+O and the session menu: a transcript view for the open session, kept for it. With no session open, Ctrl+O
// changes the default (Settings > Session) instead.
async function chooseSessionView(d) {
  view.own = d;
  setDetail(d);
  toast(`Transcript view for this session: ${d[0].toUpperCase()}${d.slice(1)}`, 1600);
  if (!state.sessionId) return; // kept once the session is saved (see the "session" event)
  try {
    await invoke("set_session_view", { id: state.sessionId, view: d });
  } catch (e) {
    toast(`Couldn't keep the transcript view: ${e}`, 6000);
  }
}

async function chooseDetail(d) {
  if (state.worker) return chooseSessionView(d);
  const session = { ...DEFAULT_SESSION, ...(state.info?.settings?.session || {}), transcript: d };
  applySession(session);
  toast(`Transcript view: ${d[0].toUpperCase()}${d.slice(1)}`, 1600);
  if (!state.info) return;
  try {
    state.info = await invoke("save_settings", { settings: { ...state.info.settings, session }, keys: {} });
  } catch (e) {
    toast(`Couldn't save the transcript view: ${e}`, 6000);
  }
}

function cycleDetail() {
  chooseDetail(DETAILS[(DETAILS.indexOf(view.detail) + 1) % DETAILS.length]);
}

// ---- wiring --------------------------------------------------------------------------------------------------------

async function init() {
  // projects.js and activity.js load after this file; wait for it, in case the backend answers first.
  if (document.readyState === "loading") await new Promise((r) => document.addEventListener("DOMContentLoaded", r, { once: true }));
  await listen("leeway://event", (e) => onEvent(e.payload));
  state.info = await call("get_app_info");
  applyAppearance(state.info.settings.appearance);
  applySession(state.info.settings.session);
  $("version").textContent = `v${state.info.version}`;
  if (state.info.settings.last_workdir) $("workdir").value = state.info.settings.last_workdir;
  refreshSessions();

  $("head-menu").addEventListener("click", toggleSessionMenu);
  $("title").addEventListener("dblclick", startRename);
  $("model-pick").addEventListener("change", pickModel);
  $("title-edit").addEventListener("keydown", (e) => {
    if (e.key === "Enter") {
      e.preventDefault();
      finishRename(true);
    } else if (e.key === "Escape") {
      e.preventDefault();
      finishRename(false);
    }
  });
  $("title-edit").addEventListener("blur", () => finishRename(true));

  $("pick").addEventListener("click", async () => {
    const dir = await call("pick_folder", { start: $("workdir").value.trim() || null });
    if (dir) {
      $("workdir").value = dir;
      refreshSessions();
    }
  });
  $("workdir").addEventListener("change", refreshSessions);
  $("all-sessions").addEventListener("change", refreshSessions);
  $("archived-sessions").addEventListener("change", refreshSessions);
  $("new-session").addEventListener("click", newSession);
  $("composer").addEventListener("submit", (e) => {
    e.preventDefault();
    send();
  });
  $("input").addEventListener("input", () => {
    if ($("input").value) clearSuggestion();
    fitInput();
  });
  $("input").addEventListener("keydown", (e) => {
    if (e.key === "Tab" && !e.shiftKey && takeSuggestion()) {
      e.preventDefault();
      return;
    }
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
  $("theme-toggle").addEventListener("click", cycleTheme);
  if (WEB) document.title = "Leeway (web)";

  $("open-settings").addEventListener("click", () => openSettings());
  document.addEventListener("keydown", (e) => {
    if ((e.ctrlKey || e.metaKey) && e.key === "," && !$("settings").open) {
      e.preventDefault();
      openSettings();
    }
    // Ctrl+O (Cmd+O on a Mac) goes Normal, Thinking, Verbose in turn, as in Claude Desktop.
    if ((e.ctrlKey || e.metaKey) && !e.shiftKey && !e.altKey && e.key.toLowerCase() === "o" && !$("settings").open) {
      e.preventDefault();
      cycleDetail();
    }
  });
  document.querySelectorAll("#settings .tab").forEach((t) => t.addEventListener("click", () => showPane(t.dataset.pane)));
  document.querySelectorAll('input[name="a-theme"], input[name="a-leading"]').forEach((r) => r.addEventListener("change", previewAppearance));
  for (const id of ["a-chat-font", "a-chat-size", "a-code-font", "a-code-size", "a-code-light", "a-code-dark", "a-contrast", "a-motion"]) {
    $(id).addEventListener("change", previewAppearance);
  }
  document.querySelectorAll('input[name="s-detail"], input[name="s-width"]').forEach((r) => r.addEventListener("change", previewSession));
  for (const id of ["a-chat-custom", "a-code-custom"]) $(id).addEventListener("input", previewAppearance);
  // Closing without saving puts the saved look back.
  $("settings").addEventListener("close", () => {
    applyAppearance(state.info?.settings?.appearance ?? state.savedLook);
    applySession(state.info?.settings?.session);
  });
  $("s-provider").addEventListener("change", updateKeyStatus);
  $("s-key-env").addEventListener("input", updateKeyStatus);
  $("s-save").addEventListener("click", () => {
    const key = $("s-key").value.trim();
    saveSettings(key ? { [keyEnvFor($("s-provider").value)]: key } : {});
  });
  $("s-clear-key").addEventListener("click", () => saveSettings({ [keyEnvFor($("s-provider").value)]: "" }));

  initProjects();
  initActivity();
  initWorkbenches();
  initReplies();

  const noKey = !state.info.chatgpt?.signed_in && !state.info.providers.some((p) => p.key !== "missing");
  if (noKey) addMessage("note", "No API key found. Open Settings to choose a provider and add a key, or sign in with ChatGPT.");
}

init().catch((e) => toast(String(e), 8000));
