// What you can do with a reply, and the bookmarks page. Under the last reply of each finished turn there is a row of
// actions: copy (as Markdown, as plain text, or with the message it answers), the hook stats of the turn, fork the
// session there, and bookmark it. Bookmarks open from the rail. Loaded after app.js and projects.js, whose helpers it
// uses ($, el, call, invoke, toast, ago, svgIcon, copyText, renderMarkdown, state, view, resume, showOpened,
// openMenu, closeMenu, proj, showPage, showChatView, backToChat, pageHead, projectName, plural, ask).
"use strict";

const marks = {
  byReply: new Map(), // "session id:reply key" -> bookmark id
  rows: [],           // list_bookmarks rows, newest first
  loaded: false,
};

// The key of a reply's text, the same as leeway_core::hooks::reply_key: FNV-1a over its UTF-16 code units.
function replyKey(text) {
  let h = 0x811c9dc5;
  for (let i = 0; i < text.length; i++) {
    h ^= text.charCodeAt(i);
    h = Math.imul(h, 0x01000193) >>> 0;
  }
  return h.toString(16).padStart(8, "0");
}

const markId = (sessionId, key) => marks.byReply.get(`${sessionId}:${key}`);

async function loadBookmarks() {
  try {
    marks.rows = await invoke("list_bookmarks");
  } catch (_) {
    return;
  }
  marks.loaded = true;
  marks.byReply = new Map(marks.rows.map((b) => [`${b.session_id}:${b.reply_key}`, b.id]));
}

// ---- copying -------------------------------------------------------------------------------------------------------

// Markdown as plain text: the words and the code, without the marks around them.
function markdownToText(md) {
  const out = [];
  let fence = null;
  for (const line of md.replace(/\r\n?/g, "\n").split("\n")) {
    const f = line.match(/^\s*(```|~~~)/);
    if (f) {
      fence = fence ? null : f[1];
      continue;
    }
    if (fence) {
      out.push(line);
      continue;
    }
    if (/^\s*([-*_])(\s*\1){2,}\s*$/.test(line)) continue; // a rule
    if (/^\s*\|?\s*:?-{3,}:?\s*(\|\s*:?-{3,}:?\s*)*\|?\s*$/.test(line)) continue; // a table's header line
    let t = line
      .replace(/^(\s*)#{1,6}\s+/, "$1")
      .replace(/^(\s*)>\s?/, "$1")
      .replace(/^(\s*)[-*+]\s+\[( |x|X)\]\s+/, "$1- ")
      .replace(/^(\s*)[*+]\s+/, "$1- ")
      .replace(/!\[([^\]]*)\]\([^)]*\)/g, "$1")
      .replace(/\[([^\]]+)\]\(([^)\s]+)[^)]*\)/g, (_, label, href) => (label === href ? href : `${label} (${href})`))
      .replace(/`([^`]+)`/g, "$1")
      .replace(/(\*\*|__)(?=\S)([\s\S]*?\S)\1/g, "$2")
      .replace(/(^|[^\w*])\*(?=\S)([^*\n]*?\S)\*(?!\w)/g, "$1$2")
      .replace(/(^|[^\w])_(?=\S)([^_\n]*?\S)_(?![\w])/g, "$1$2")
      .replace(/~~(?=\S)([\s\S]*?\S)~~/g, "$1");
    if (/^\s*\|.*\|\s*$/.test(t)) t = t.trim().slice(1, -1).split("|").map((c) => c.trim()).join("\t");
    out.push(t);
  }
  return out.join("\n").replace(/\n{3,}/g, "\n\n").trim();
}

function copyActions(node) {
  const text = node._text;
  const done = (what) => toast(what, 2000);
  return [
    { label: "Copy as Markdown", icon: "markdown", run: () => copyText(text).then(() => done("Copied the reply as Markdown.")) },
    { label: "Copy as plain text", icon: "text", run: () => copyText(markdownToText(text)).then(() => done("Copied the reply as plain text.")) },
    {
      label: "Copy message and reply",
      icon: "chat",
      disabled: !node._message,
      run: () => copyText(`You:\n${node._message}\n\nAgent:\n${text}`).then(() => done("Copied your message and the reply.")),
    },
  ];
}

// ---- hook stats ----------------------------------------------------------------------------------------------------

const EVENT_NAMES = {
  on_session_start: "session start",
  pre_tool: "before a tool",
  post_tool: "after a tool",
  post_turn: "after a model call",
};

function ms(v) {
  if (v >= 1000) return `${(v / 1000).toFixed(v >= 10000 ? 0 : 1)} s`;
  if (v >= 10) return `${Math.round(v)} ms`;
  return `${v.toFixed(1)} ms`;
}

async function toggleHookStats(node, button) {
  const open = node.querySelector(":scope > .hook-stats");
  if (open) {
    open.remove();
    button.classList.remove("on");
    button.setAttribute("aria-expanded", "false");
    return;
  }
  const box = el("div", "hook-stats");
  box.appendChild(el("p", "help", "Loading hook stats…"));
  node.appendChild(box);
  button.classList.add("on");
  button.setAttribute("aria-expanded", "true");
  let r;
  try {
    r = await call("hook_stats", { session_id: state.sessionId, reply_key: replyKey(node._text) });
  } catch (_) {
    box.remove();
    button.classList.remove("on");
    return;
  }
  box.replaceChildren();
  const head = el("div", "hs-head");
  head.appendChild(el("span", "hs-title", "Hooks in this turn"));
  if (r.recorded) head.appendChild(el("span", "help", ago(r.recorded)));
  box.appendChild(head);
  if (!r.found) {
    box.appendChild(el("p", "help", "No hook stats were kept for this reply. Leeway keeps them for turns from this version on."));
    return;
  }
  if (!r.rows.length) {
    box.appendChild(el("p", "help", "No hooks ran in this turn."));
    return;
  }
  const table = el("table", "hs-table");
  const tr = el("tr");
  for (const h of ["Hook", "When", "Runs", "Time", "Longest", "Blocked"]) tr.appendChild(el("th", null, h));
  table.appendChild(el("thead")).appendChild(tr);
  const body = el("tbody");
  let total = 0;
  for (const row of r.rows) {
    total += row.total_ms;
    const line = el("tr");
    line.append(
      el("td", "hs-hook", row.hook),
      el("td", null, EVENT_NAMES[row.event] || row.event),
      el("td", "num", String(row.runs)),
      el("td", "num", ms(row.total_ms)),
      el("td", "num", ms(row.max_ms)),
      el("td", "num", row.blocked ? String(row.blocked) : "–"),
    );
    body.appendChild(line);
  }
  table.appendChild(body);
  box.appendChild(table);
  const runs = r.rows.reduce((n, row) => n + row.runs, 0);
  box.appendChild(el("p", "help", `${plural(runs, "run", "runs")}, ${ms(total)} in all.`));
}

// ---- fork and bookmark ---------------------------------------------------------------------------------------------

async function forkAt(node) {
  if (state.busy) return toast("Wait for the turn to finish, or press Stop, then fork.");
  const o = await call("fork_session", { session_id: state.sessionId, turn: node._turn, reply_key: replyKey(node._text) });
  $("workdir").value = o.workdir;
  showOpened(o);
  toast("Forked into a new session that ends at that reply. The original is unchanged.", 5000);
}

async function toggleBookmark(node, button) {
  const key = replyKey(node._text);
  const id = markId(state.sessionId, key);
  if (id) {
    await call("remove_bookmark", { id });
    toast("Bookmark removed.", 2000);
  } else {
    await call("add_bookmark", { session_id: state.sessionId, turn: node._turn, text: node._text, message: node._message || "" });
    toast("Bookmarked. Open your bookmarks from the rail.", 3000);
  }
  await loadBookmarks();
  syncBookmarkButton(node, button);
  if (proj.page?.kind === "bookmarks") renderPage();
}

function syncBookmarkButton(node, button) {
  const on = !!markId(state.sessionId, replyKey(node._text));
  button.replaceChildren(svgIcon(on ? "bookmark-on" : "bookmark"));
  button.title = on ? "Remove the bookmark" : "Bookmark this reply";
  button.setAttribute("aria-label", button.title);
  button.setAttribute("aria-pressed", String(on));
}

// ---- the row of actions --------------------------------------------------------------------------------------------

function actionButton(icon, title, run) {
  const b = el("button", "ghost icon ra-btn");
  b.type = "button";
  b.appendChild(svgIcon(icon));
  b.title = title;
  b.setAttribute("aria-label", title);
  b.addEventListener("click", (e) => {
    e.stopPropagation();
    run(b);
  });
  return b;
}

function replyActions(node) {
  const row = el("div", "reply-actions");
  row.setAttribute("role", "toolbar");
  row.setAttribute("aria-label", "Reply actions");
  const copy = actionButton("copy", "Copy the reply (Markdown)", () =>
    copyText(node._text).then(() => toast("Copied the reply as Markdown.", 2000)),
  );
  const more = actionButton("chevron", "More ways to copy", (b) => {
    if (proj.menuFor === b) return closeMenu();
    openMenu(b, copyActions(node));
  });
  more.classList.add("ra-caret");
  more.setAttribute("aria-haspopup", "menu");
  const stats = actionButton("gauge", "Hook stats for this turn", (b) => toggleHookStats(node, b));
  stats.setAttribute("aria-expanded", "false");
  const fork = actionButton("fork", "Fork the session from here", () => forkAt(node));
  const mark = actionButton("bookmark", "Bookmark this reply", (b) => toggleBookmark(node, b));
  mark.classList.add("ra-mark");
  syncBookmarkButton(node, mark);
  const group = el("span", "ra-copy");
  group.append(copy, more);
  row.append(group, stats, fork, mark);
  return row;
}

// Put the row under the last reply of each finished turn (the running turn's reply gets it when the turn ends), and
// note on each reply which turn it ends and the message it answers.
function markReplies() {
  if (!state.sessionId) return;
  const turns = []; // { message, last }
  for (const it of view.items) {
    if (it.kind === "user") turns.push({ message: it.node.querySelector(".body")?.textContent || "", last: null });
    else if (it.kind === "assistant" && it.node._text && it.node._text.trim() && turns.length) turns[turns.length - 1].last = it.node;
  }
  const keep = new Set();
  turns.forEach((t, i) => {
    if (!t.last || (state.busy && i === turns.length - 1)) return;
    t.last._turn = i;
    t.last._message = t.message;
    keep.add(t.last);
  });
  for (const row of $("chat").querySelectorAll(".msg.assistant > .reply-actions")) {
    if (!keep.has(row.parentNode)) row.parentNode.querySelector(":scope > .hook-stats")?.remove(), row.remove();
  }
  for (const node of keep) {
    if (!node.querySelector(":scope > .reply-actions")) node.appendChild(replyActions(node));
    else syncBookmarkButton(node, node.querySelector(".ra-mark"));
  }
}

// ---- the bookmarks page --------------------------------------------------------------------------------------------

function railBookmarks() {
  if (proj.page?.kind === "bookmarks" && state.worker) return showChatView();
  showPage({ kind: "bookmarks" });
}

// The page in the main column; projects.js calls this from renderPage. Keeps the search box while the list changes.
function renderBookmarks(root) {
  if (!$("bm-list")) {
    root.replaceChildren(bookmarksPage());
    loadBookmarks().then(fillBookmarks);
  }
  fillBookmarks();
}

function bookmarksPage() {
  const wrap = el("div", "page-wrap");
  const back = backToChat();
  if (back) wrap.appendChild(back);
  wrap.appendChild(pageHead("Bookmarks", el("p", "help", ""), []));
  const tools = el("div", "page-tools");
  const search = el("label", "search");
  const input = el("input");
  input.id = "bm-search";
  input.type = "search";
  input.placeholder = "Search bookmarks";
  input.spellcheck = false;
  input.setAttribute("aria-label", "Search bookmarks");
  input.addEventListener("input", fillBookmarks);
  input.addEventListener("keydown", (e) => {
    if (e.key === "Escape" && input.value) {
      e.preventDefault();
      input.value = "";
      fillBookmarks();
    }
  });
  search.append(svgIcon("search"), input);
  tools.appendChild(search);
  wrap.appendChild(tools);
  const list = el("div", "bm-list");
  list.id = "bm-list";
  wrap.appendChild(list);
  return wrap;
}

function fillBookmarks() {
  const list = $("bm-list");
  if (!list) return;
  const count = document.querySelector("#page .page-title .help");
  if (count) count.textContent = marks.loaded ? `${plural(marks.rows.length, "saved reply", "saved replies")}` : "";
  const q = ($("bm-search")?.value || "").trim().toLowerCase();
  const rows = marks.rows.filter(
    (b) => !q || [b.text, b.message, b.title, b.project && projectName(b.project)].some((s) => (s || "").toLowerCase().includes(q)),
  );
  list.replaceChildren();
  if (!marks.loaded) return;
  if (!rows.length) {
    list.appendChild(
      el("p", "side-empty", marks.rows.length ? "No bookmarks match." : "No bookmarks yet. Bookmark a reply with the bookmark button under it."),
    );
    return;
  }
  for (const b of rows) list.appendChild(bookmarkCard(b));
}

function bookmarkCard(b) {
  const card = el("article", "bm-card");
  const top = el("div", "bm-top");
  const where = el("div", "bm-where");
  where.appendChild(el("span", "bm-title", b.exists ? b.title || b.session_id : "A removed session"));
  const meta = [b.project ? projectName(b.project) : null, `saved ${ago(b.created)}`].filter(Boolean).join("  ·  ");
  where.appendChild(el("span", "bm-meta", meta));
  top.appendChild(where);
  const open = el("button", "ghost bm-open");
  open.append(svgIcon("chevron"), el("span", null, "Open"));
  open.disabled = !b.exists;
  open.title = b.exists ? "Open the session at this reply" : "The session was removed";
  open.addEventListener("click", () => openBookmark(b));
  const copy = el("button", "ghost icon");
  copy.appendChild(svgIcon("copy"));
  copy.title = "Copy the reply";
  copy.setAttribute("aria-label", "Copy the reply");
  copy.addEventListener("click", () => copyText(b.text).then(() => toast("Copied the reply as Markdown.", 2000)));
  const remove = el("button", "ghost icon");
  remove.appendChild(svgIcon("trash"));
  remove.title = "Remove the bookmark";
  remove.setAttribute("aria-label", "Remove the bookmark");
  remove.addEventListener("click", async () => {
    await call("remove_bookmark", { id: b.id });
    await loadBookmarks();
    fillBookmarks();
    markReplies();
  });
  top.append(open, copy, remove);
  card.appendChild(top);
  if (b.message) card.appendChild(el("p", "bm-message", b.message));
  const body = el("div", "bm-reply body");
  body.appendChild(renderMarkdown(b.text));
  card.appendChild(body);
  // Long replies are cut to a few lines until opened.
  requestAnimationFrame(() => {
    if (body.scrollHeight <= body.clientHeight + 4) return;
    card.classList.add("long");
    const more = el("button", "ghost bm-more", "Show all");
    more.addEventListener("click", () => {
      more.textContent = card.classList.toggle("open") ? "Show less" : "Show all";
    });
    card.appendChild(more);
  });
  return card;
}

// Open the bookmark's session and bring its reply into view.
async function openBookmark(b) {
  if (state.sessionId === b.session_id && state.worker) showChatView();
  else {
    try {
      await resume(b.session_id);
    } catch (_) {
      return;
    }
  }
  const replies = view.items.filter((it) => it.kind === "assistant" && it.node._text && replyKey(it.node._text) === b.reply_key);
  const hit = replies.find((it) => it.node._turn === b.turn) || replies[replies.length - 1];
  if (!hit) return toast("That reply is no longer in the session: it was undone, or compaction folded it into a summary.", 6000);
  hit.node.scrollIntoView({ block: "center" });
  hit.node.classList.remove("flash");
  void hit.node.offsetWidth; // restart the animation
  hit.node.classList.add("flash");
  setTimeout(() => hit.node.classList.remove("flash"), 1800);
}

function initReplies() {
  $("rail-bookmarks").addEventListener("click", railBookmarks);
  loadBookmarks().then(markReplies);
}
