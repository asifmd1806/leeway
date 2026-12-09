// Projects and the sidebar. A project is a name, one working folder (where its sessions start) and any number of
// source folders (where its code lives); its sessions are listed under it as chats. The sidebar is a rail of icons
// with a panel beside it, closed when the window opens. Loaded after app.js, whose helpers it uses ($, el, call,
// invoke, toast, ago, svgIcon, state, showOpened, refreshSessions).
"use strict";

const proj = {
  list: [],             // list_projects rows, archived ones included
  chats: [],            // every session, archived ones included
  expanded: new Set(),  // projects opened in the sidebar
  panel: "projects",    // the sidebar panel last shown
  page: null,           // the page in the main column: {kind: "all"} or {kind: "project", id}; null for the chat
  filter: "active",     // All projects: active, pinned, archived or all
  showArchived: false,  // a project page: list its archived chats too
  editing: null,        // the project in the dialog (null: a new one)
  menuFor: null,        // the button whose menu is open
};

const SIDEBAR_RECENT = 8;  // projects shown in the sidebar besides the pinned ones
const SIDEBAR_CHATS = 5;   // chats shown under an opened project

const byId = (id) => proj.list.find((p) => p.id === id);
const folderLabel = (f) => (!f ? "" : f.kind === "ssh" ? `${f.host}:${f.path}` : f.path);
const plural = (n, one, many) => `${n} ${n === 1 ? one : many}`;

function projectName(id) {
  return byId(id)?.name || "a removed project";
}

function chatsOf(id, withArchived = false) {
  return proj.chats.filter((c) => c.project === id && (withArchived || !c.archived));
}

async function refreshProjects() {
  const [list, chats] = await Promise.all([
    invoke("list_projects").catch(() => proj.list),
    invoke("list_sessions", { include_archived: true, limit: 5000 }).catch(() => proj.chats),
  ]);
  proj.list = list;
  proj.chats = chats;
  renderProjectList();
  renderPage();
}

// ---- rail and panel ------------------------------------------------------------------------------------------------

function openSidebar(panel) {
  proj.panel = panel || proj.panel;
  document.body.classList.add("side-open");
  $("panel-projects").classList.toggle("hidden", proj.panel !== "projects");
  $("panel-chats").classList.toggle("hidden", proj.panel !== "chats");
  syncRail();
  if (proj.panel === "projects") renderProjectList();
}

function closeSidebar() {
  document.body.classList.remove("side-open");
  syncRail();
}

function toggleSidebar(panel) {
  const open = document.body.classList.contains("side-open");
  if (open && (!panel || panel === proj.panel)) closeSidebar();
  else openSidebar(panel);
}

function syncRail() {
  const open = document.body.classList.contains("side-open");
  const t = $("rail-toggle");
  t.setAttribute("aria-expanded", String(open));
  t.title = open ? "Hide the sidebar (Ctrl+B)" : "Show the sidebar (Ctrl+B)";
  t.setAttribute("aria-label", open ? "Hide the sidebar" : "Show the sidebar");
  for (const b of document.querySelectorAll(".rail-btn[data-panel]")) {
    b.classList.toggle("active", open && b.dataset.panel === proj.panel);
  }
  t.classList.toggle("active", open);
}

// ---- the sidebar's project list ------------------------------------------------------------------------------------

function matches(text, q) {
  return (text || "").toLowerCase().includes(q);
}

function renderProjectList() {
  const box = $("project-list");
  if (!box) return;
  const q = $("project-search").value.trim().toLowerCase();
  box.replaceChildren();

  if (q) {
    let found = 0;
    for (const p of proj.list) {
      const own = matches(p.name, q) || matches(folderLabel(p.workdir), q) || p.sources.some((f) => matches(folderLabel(f), q));
      const hits = chatsOf(p.id).filter((c) => matches(c.title || c.id, q));
      if (!own && !hits.length) continue;
      found++;
      box.appendChild(projectItem(p, own ? null : hits));
    }
    const loose = proj.chats.filter((c) => !c.archived && !byId(c.project) && matches(c.title || c.id, q));
    if (loose.length) {
      box.appendChild(el("div", "group-caption caption", "Other sessions"));
      const ul = el("ul", "pj-chats loose");
      for (const c of loose.slice(0, 20)) ul.appendChild(chatItem(c));
      box.appendChild(ul);
      found++;
    }
    if (!found) box.appendChild(el("p", "side-empty", "Nothing matches."));
    return;
  }

  const live = proj.list.filter((p) => !p.archived);
  if (!live.length) {
    const empty = el("div", "side-empty");
    empty.appendChild(el("p", null, proj.list.length ? "Every project is archived." : "No projects yet."));
    empty.appendChild(el("p", "help", "A project keeps a working folder, its source folders and its chats together."));
    box.appendChild(empty);
    return;
  }
  const pinned = live.filter((p) => p.pinned);
  const rest = live.filter((p) => !p.pinned);
  if (pinned.length) {
    box.appendChild(el("div", "group-caption caption", "Pinned"));
    for (const p of pinned) box.appendChild(projectItem(p));
  }
  if (rest.length) {
    if (pinned.length) box.appendChild(el("div", "group-caption caption", "Recent"));
    for (const p of rest.slice(0, SIDEBAR_RECENT)) box.appendChild(projectItem(p));
  }
}

// One project in the sidebar; `only` limits its chats to search hits (and opens it).
function projectItem(p, only = null) {
  const item = el("div", "pj");
  const current = proj.page?.kind === "project" ? proj.page.id : state.projectId;
  const open = only !== null || proj.expanded.has(p.id);

  const row = el("div", "pj-row");
  if (p.id === current) row.classList.add("active");
  const caret = el("button", "pj-caret icon ghost");
  caret.appendChild(svgIcon("chevron"));
  caret.setAttribute("aria-expanded", String(open));
  caret.setAttribute("aria-label", open ? `Hide ${p.name}'s chats` : `Show ${p.name}'s chats`);
  caret.addEventListener("click", () => {
    if (proj.expanded.has(p.id)) proj.expanded.delete(p.id);
    else proj.expanded.add(p.id);
    renderProjectList();
  });
  const name = el("button", "pj-name", p.name);
  name.title = `${p.name}\n${folderLabel(p.workdir)}`;
  name.addEventListener("click", () => {
    proj.expanded.add(p.id);
    showProject(p.id);
  });
  row.append(caret, name);
  if (p.archived) row.appendChild(el("span", "tag", "archived"));
  if (p.pinned) {
    const pin = svgIcon("pin");
    pin.classList.add("pin-mark");
    row.appendChild(pin);
  }
  row.appendChild(moreButton(p));
  item.appendChild(row);

  if (open) {
    const ul = el("ul", "pj-chats");
    const all = only || chatsOf(p.id);
    for (const c of all.slice(0, SIDEBAR_CHATS)) ul.appendChild(chatItem(c));
    if (all.length > SIDEBAR_CHATS) {
      const more = el("li", "chat-link", `Show all ${all.length}`);
      more.addEventListener("click", () => showProject(p.id));
      ul.appendChild(more);
    }
    if (!only) {
      const add = el("li", "chat-link");
      add.append(svgIcon("plus"), el("span", null, "New chat"));
      add.addEventListener("click", () => newChatIn(p.id));
      ul.appendChild(add);
    }
    item.appendChild(ul);
  }
  return item;
}

function chatItem(c) {
  const li = el("li", "chat-row");
  if (c.id === state.sessionId) li.classList.add("active");
  li.appendChild(el("span", "t", c.title || c.id));
  li.appendChild(el("span", "m", ago(c.updated)));
  li.title = `${c.title || c.id}\n${c.cwd}`;
  li.addEventListener("click", () => resume(c.id));
  return li;
}

function moreButton(p) {
  const b = el("button", "pj-more icon ghost");
  b.appendChild(svgIcon("more"));
  b.title = "More";
  b.setAttribute("aria-label", `More for ${p.name}`);
  b.setAttribute("aria-haspopup", "menu");
  b.addEventListener("click", (e) => {
    e.stopPropagation();
    if (proj.menuFor === b) return closeMenu();
    openMenu(b, projectActions(p));
  });
  return b;
}

// ---- menu ------------------------------------------------------------------------------------------------------------

function projectActions(p) {
  return [
    { label: "New chat", icon: "plus", run: () => newChatIn(p.id) },
    { label: "Edit", icon: "edit", run: () => openProjectDialog(p) },
    { label: p.pinned ? "Unpin" : "Pin", icon: "pin", run: () => updateProject(p, { pinned: !p.pinned }) },
    "-",
    { label: "Archive all chats", icon: "archive", disabled: !p.chats, run: () => archiveChats(p) },
    { label: p.archived ? "Restore project" : "Archive project", icon: "archive", run: () => setArchived(p, !p.archived) },
    { label: "Remove", icon: "trash", danger: true, run: () => removeProject(p) },
  ];
}

function openMenu(anchor, items) {
  const m = $("menu");
  m.replaceChildren();
  for (const it of items) {
    if (it === "-") {
      m.appendChild(el("div", "menu-sep"));
      continue;
    }
    const b = el("button", `menu-item${it.danger ? " danger" : ""}`);
    b.setAttribute("role", "menuitem");
    b.append(svgIcon(it.icon), el("span", null, it.label));
    b.disabled = !!it.disabled;
    b.addEventListener("click", () => {
      closeMenu();
      it.run();
    });
    m.appendChild(b);
  }
  m.classList.remove("hidden");
  const r = anchor.getBoundingClientRect();
  const w = m.offsetWidth;
  const h = m.offsetHeight;
  m.style.left = `${Math.max(8, Math.min(r.right - w, window.innerWidth - w - 8))}px`;
  m.style.top = `${r.bottom + h + 8 > window.innerHeight ? Math.max(8, r.top - h - 4) : r.bottom + 4}px`;
  proj.menuFor = anchor;
  anchor.setAttribute("aria-expanded", "true");
  m.querySelector("button:not(:disabled)")?.focus();
}

function closeMenu() {
  $("menu").classList.add("hidden");
  proj.menuFor?.setAttribute("aria-expanded", "false");
  proj.menuFor = null;
}

function menuKeys(e) {
  const items = [...$("menu").querySelectorAll("button:not(:disabled)")];
  const i = items.indexOf(document.activeElement);
  if (e.key === "ArrowDown" || e.key === "ArrowUp") {
    e.preventDefault();
    const n = items.length;
    items[(i + (e.key === "ArrowDown" ? 1 : n - 1) + n) % n]?.focus();
  } else if (e.key === "Escape") {
    e.preventDefault();
    const back = proj.menuFor;
    closeMenu();
    back?.focus();
  } else if (e.key === "Tab") {
    closeMenu();
  }
}

// ---- asking ------------------------------------------------------------------------------------------------------------

// A yes or no in a small dialog (the desktop app's webview has no window.confirm on every system).
function ask(title, text, ok) {
  const d = $("confirm-dlg");
  $("confirm-title").textContent = title;
  $("confirm-text").textContent = text;
  $("confirm-ok").textContent = ok;
  d.returnValue = "";
  d.showModal();
  return new Promise((res) => d.addEventListener("close", () => res(d.returnValue === "ok"), { once: true }));
}

// ---- actions -----------------------------------------------------------------------------------------------------------

async function newChatIn(id) {
  const o = await call("new_session", { project: id });
  $("workdir").value = o.workdir;
  proj.expanded.add(id);
  showOpened(o);
}

async function updateProject(p, edit) {
  await call("update_project", { id: p.id, edit });
  await refreshProjects();
}

async function setArchived(p, archived) {
  await updateProject(p, { archived });
  toast(archived ? `Archived ${p.name}. Find it under All projects.` : `${p.name} is back in the sidebar.`);
}

async function archiveChats(p) {
  const n = await call("archive_project_chats", { id: p.id });
  toast(n ? `Archived ${plural(n, "chat", "chats")} in ${p.name}.` : `${p.name} has no chats to archive.`);
  refreshSessions();
}

async function removeProject(p) {
  const kept = p.chats + p.archived_chats;
  const text = kept
    ? `The project leaves the list. Its ${plural(kept, "chat stays", "chats stay")} on this computer, as ${kept === 1 ? "a session" : "sessions"} without a project. No files are touched.`
    : "The project leaves the list. No files are touched.";
  if (!(await ask(`Remove ${p.name}?`, text, "Remove"))) return;
  await call("remove_project", { id: p.id });
  proj.expanded.delete(p.id);
  if (proj.page?.kind === "project" && proj.page.id === p.id) proj.page = { kind: "all" };
  toast(`Removed ${p.name}.`);
  refreshSessions();
}

function archiveButton(r) {
  const b = el("button", "icon ghost row-act");
  b.appendChild(svgIcon("archive"));
  const what = r.archived ? "Bring back" : "Archive";
  b.title = what;
  b.setAttribute("aria-label", `${what} ${r.title || r.id}`);
  b.addEventListener("click", async (e) => {
    e.stopPropagation();
    await call("archive_session", { id: r.id, archived: !r.archived });
    toast(r.archived ? "Brought the chat back." : "Archived the chat.");
    refreshSessions();
  });
  return b;
}

// The rail's New chat: in the project on screen or of the open session, else in the working folder.
async function railNew() {
  const id = proj.page?.kind === "project" ? proj.page.id : state.projectId;
  if (id && byId(id)) return newChatIn(id);
  if ($("workdir").value.trim()) return newSession();
  openSidebar("chats");
  toast("Choose a working folder, or open a project.");
  $("workdir").focus();
}

// ---- the project dialog --------------------------------------------------------------------------------------------

function sourceRow(value = "") {
  const row = el("div", "field-row source-row");
  const input = el("input");
  input.type = "text";
  input.spellcheck = false;
  input.placeholder = "/path/to/source/folder";
  input.value = value;
  input.setAttribute("aria-label", "Source folder");
  const pick = el("button", "icon");
  pick.type = "button";
  pick.title = "Choose a folder";
  pick.setAttribute("aria-label", "Choose a source folder");
  pick.appendChild(svgIcon("folder"));
  pick.addEventListener("click", async () => {
    const dir = await call("pick_folder", { start: input.value.trim() || $("pj-workdir").value.trim() || null, title: "Source folder" });
    if (dir) input.value = dir;
  });
  const remove = el("button", "icon ghost");
  remove.type = "button";
  remove.title = "Remove";
  remove.setAttribute("aria-label", "Remove this source folder");
  remove.appendChild(svgIcon("trash"));
  remove.addEventListener("click", () => row.remove());
  row.append(input, pick, remove);
  return row;
}

function openProjectDialog(p = null) {
  proj.editing = p ? p.id : null;
  $("pj-heading").textContent = p ? `Edit ${p.name}` : "New project";
  $("pj-save").textContent = p ? "Save" : "Create project";
  $("pj-name").value = p ? p.name : "";
  $("pj-workdir").value = p ? folderLabel(p.workdir) : $("workdir").value.trim() || state.info?.settings?.last_workdir || "";
  const box = $("pj-sources");
  box.replaceChildren();
  for (const f of p ? p.sources : []) box.appendChild(sourceRow(folderLabel(f)));
  $("pj-error").classList.add("hidden");
  $("project-dlg").showModal();
  $("pj-name").focus();
}

async function saveProject() {
  const local = (path) => ({ kind: "local", path });
  const name = $("pj-name").value;
  const workdir = $("pj-workdir").value.trim();
  const sources = [...$("pj-sources").querySelectorAll("input")].map((i) => i.value.trim()).filter(Boolean).map(local);
  const fail = (e) => {
    $("pj-error").textContent = String(e);
    $("pj-error").classList.remove("hidden");
  };
  if (!name.trim()) return fail("Give the project a name.");
  if (!workdir) return fail("Choose the working folder.");
  try {
    let row;
    if (proj.editing) {
      row = await invoke("update_project", { id: proj.editing, edit: { name, workdir: local(workdir), sources } });
    } else {
      row = await invoke("create_project", { name, workdir: local(workdir), sources });
    }
    $("project-dlg").close();
    proj.expanded.add(row.id);
    toast(proj.editing ? `Saved ${row.name}.` : `Created ${row.name}.`);
    await refreshProjects();
    showProject(row.id);
  } catch (e) {
    fail(e);
  }
}

// ---- pages in the main column --------------------------------------------------------------------------------------

function showChatView() {
  document.body.dataset.view = "chat";
  if (proj.page) {
    proj.page = null;
    renderProjectList();
  }
}

function showPage(page) {
  proj.page = page;
  document.body.dataset.view = "page";
  $("page").replaceChildren();
  renderPage();
  renderProjectList();
}

function showProject(id) {
  if (!proj.page || proj.page.kind !== "project" || proj.page.id !== id) proj.showArchived = false;
  showPage({ kind: "project", id });
}

function renderPage() {
  if (!proj.page) return;
  const root = $("page");
  if (proj.page.kind === "project") {
    const p = byId(proj.page.id);
    if (!p) {
      proj.page = { kind: "all" };
      root.replaceChildren();
      return renderPage();
    }
    root.replaceChildren(projectPage(p));
    return;
  }
  // All projects: keep the search box (and its focus) while the list changes.
  if (!$("ap-list")) root.replaceChildren(allProjectsPage());
  fillAllProjects();
}

function backToChat() {
  if (!state.worker) return null;
  const b = el("button", "ghost back");
  b.append(svgIcon("back"), el("span", null, "Back to the session"));
  b.addEventListener("click", showChatView);
  return b;
}

function pageHead(title, sub, actions) {
  const head = el("header", "page-head");
  const text = el("div", "page-title");
  text.appendChild(el("h1", null, title));
  if (sub) text.appendChild(sub);
  head.append(text, el("span", "spacer"), ...actions);
  return head;
}

function allProjectsPage() {
  const wrap = el("div", "page-wrap");
  const back = backToChat();
  if (back) wrap.appendChild(back);
  const add = el("button", "primary");
  add.append(svgIcon("plus"), el("span", null, "New project"));
  add.addEventListener("click", () => openProjectDialog());
  wrap.appendChild(pageHead("Projects", el("p", "help", ""), [add]));

  const tools = el("div", "page-tools");
  const search = el("label", "search");
  const input = el("input");
  input.id = "ap-search";
  input.type = "search";
  input.placeholder = "Search projects";
  input.spellcheck = false;
  input.setAttribute("aria-label", "Search projects");
  input.addEventListener("input", fillAllProjects);
  search.append(svgIcon("search"), input);
  const seg = el("div", "segmented");
  seg.setAttribute("role", "radiogroup");
  seg.setAttribute("aria-label", "Which projects");
  for (const [v, label] of [["active", "Active"], ["pinned", "Pinned"], ["archived", "Archived"], ["all", "All"]]) {
    const l = el("label");
    const r = el("input");
    r.type = "radio";
    r.name = "ap-filter";
    r.value = v;
    r.checked = proj.filter === v;
    r.addEventListener("change", () => {
      proj.filter = v;
      fillAllProjects();
    });
    l.append(r, el("span", null, label));
    seg.appendChild(l);
  }
  tools.append(search, seg);
  wrap.appendChild(tools);
  const list = el("div", "cards");
  list.id = "ap-list";
  wrap.appendChild(list);
  return wrap;
}

function fillAllProjects() {
  const list = $("ap-list");
  if (!list) return;
  const q = ($("ap-search")?.value || "").trim().toLowerCase();
  const keep = {
    active: (p) => !p.archived,
    pinned: (p) => p.pinned && !p.archived,
    archived: (p) => p.archived,
    all: () => true,
  }[proj.filter];
  const rows = proj.list
    .filter(keep)
    .filter((p) => !q || matches(p.name, q) || matches(folderLabel(p.workdir), q) || p.sources.some((f) => matches(folderLabel(f), q)));
  const count = document.querySelector("#page .page-title .help");
  if (count) count.textContent = `${plural(proj.list.length, "project", "projects")}, ${proj.list.filter((p) => p.archived).length} archived`;
  list.replaceChildren();
  if (!rows.length) {
    list.appendChild(el("p", "side-empty", proj.list.length ? "No projects match." : "No projects yet. Make one with New project."));
    return;
  }
  for (const p of rows) list.appendChild(projectCard(p));
}

function projectCard(p) {
  const card = el("div", "card");
  card.tabIndex = 0;
  card.setAttribute("role", "link");
  const open = () => showProject(p.id);
  card.addEventListener("click", open);
  card.addEventListener("keydown", (e) => {
    if (e.key === "Enter" && e.target === card) open();
  });
  const top = el("div", "card-top");
  top.appendChild(el("span", "card-name", p.name));
  if (p.pinned) {
    const pin = svgIcon("pin");
    pin.classList.add("pin-mark");
    top.appendChild(pin);
  }
  if (p.archived) top.appendChild(el("span", "tag", "archived"));
  top.appendChild(el("span", "spacer"));
  top.appendChild(moreButton(p));
  card.appendChild(top);
  const path = el("div", "card-path", folderLabel(p.workdir));
  path.title = folderLabel(p.workdir);
  card.appendChild(path);
  const bits = [plural(p.sources.length, "source folder", "source folders"), plural(p.chats, "chat", "chats")];
  if (p.archived_chats) bits.push(`${p.archived_chats} archived`);
  bits.push(`active ${ago(p.last_active)}`);
  card.appendChild(el("div", "card-meta", bits.join(" · ")));
  return card;
}

function projectPage(p) {
  const wrap = el("div", "page-wrap");
  const nav = el("div", "page-nav");
  const all = el("button", "ghost back");
  all.append(svgIcon("back"), el("span", null, "All projects"));
  all.addEventListener("click", () => showPage({ kind: "all" }));
  nav.appendChild(all);
  const back = backToChat();
  if (back) nav.appendChild(back);
  wrap.appendChild(nav);

  const marks = el("div", "page-marks");
  if (p.pinned) marks.appendChild(el("span", "tag", "pinned"));
  if (p.archived) marks.appendChild(el("span", "tag", "archived"));
  const chat = el("button", "primary");
  chat.append(svgIcon("plus"), el("span", null, "New chat"));
  chat.addEventListener("click", () => newChatIn(p.id));
  const edit = el("button");
  edit.append(svgIcon("edit"), el("span", null, "Edit"));
  edit.addEventListener("click", () => openProjectDialog(p));
  wrap.appendChild(pageHead(p.name, marks.childElementCount ? marks : null, [chat, edit, moreButton(p)]));

  const facts = el("section", "facts");
  const work = el("div", "fact");
  work.appendChild(el("span", "caption", "Working folder"));
  work.appendChild(el("code", "path", folderLabel(p.workdir)));
  work.appendChild(el("span", "help", "Sessions start here."));
  const src = el("div", "fact");
  src.appendChild(el("span", "caption", "Source folders"));
  if (p.sources.length) {
    const ul = el("ul", "paths");
    for (const f of p.sources) ul.appendChild(el("li", "path", folderLabel(f)));
    src.appendChild(ul);
  } else {
    src.appendChild(el("span", "help", "None yet. Edit the project to add the folders its code lives in."));
  }
  facts.append(work, src);
  wrap.appendChild(facts);

  const section = el("section", "page-chats");
  const head = el("div", "sessions-head");
  head.appendChild(el("span", "caption", "Chats"));
  const archived = chatsOf(p.id, true).filter((c) => c.archived);
  if (archived.length) {
    const t = el("label", "toggle");
    const box = el("input");
    box.type = "checkbox";
    box.checked = proj.showArchived;
    box.addEventListener("change", () => {
      proj.showArchived = box.checked;
      renderPage();
    });
    t.append(box, document.createTextNode(` Show archived (${archived.length})`));
    head.appendChild(t);
  }
  section.appendChild(head);
  const rows = chatsOf(p.id, proj.showArchived);
  const ul = el("ul", "chat-list");
  if (!rows.length) {
    ul.appendChild(el("li", "empty-row", archived.length ? "Every chat here is archived." : "No chats yet. Start one with New chat."));
  }
  for (const r of rows) {
    const li = el("li");
    if (r.archived) li.classList.add("archived");
    if (r.id === state.sessionId) li.classList.add("active");
    const text = el("div", "row-text");
    text.appendChild(el("span", "t", r.title || r.id));
    const cost = r.cost == null ? "" : ` · $${r.cost.toFixed(2)}`;
    text.appendChild(el("span", "m", `${ago(r.updated)} · ${plural(r.turns, "turn", "turns")}${cost} · ${r.archived ? "archived" : r.status}`));
    li.appendChild(text);
    li.appendChild(archiveButton(r));
    li.title = r.id;
    li.addEventListener("click", () => resume(r.id));
    ul.appendChild(li);
  }
  section.appendChild(ul);
  wrap.appendChild(section);
  return wrap;
}

// ---- wiring --------------------------------------------------------------------------------------------------------

function initProjects() {
  document.body.dataset.view = "chat";
  $("rail-toggle").addEventListener("click", () => toggleSidebar());
  $("rail-projects").addEventListener("click", () => toggleSidebar("projects"));
  $("rail-chats").addEventListener("click", () => toggleSidebar("chats"));
  $("rail-new").addEventListener("click", railNew);
  $("add-project").addEventListener("click", () => openProjectDialog());
  $("all-projects").addEventListener("click", () => showPage({ kind: "all" }));
  $("project-search").addEventListener("input", renderProjectList);
  $("project-search").addEventListener("keydown", (e) => {
    if (e.key === "Escape" && e.target.value) {
      e.preventDefault();
      e.target.value = "";
      renderProjectList();
    }
  });
  $("pj-pick").addEventListener("click", async () => {
    const dir = await call("pick_folder", { start: $("pj-workdir").value.trim() || null, title: "Working folder for the project" });
    if (dir) $("pj-workdir").value = dir;
  });
  $("pj-add-source").addEventListener("click", () => {
    const row = sourceRow();
    $("pj-sources").appendChild(row);
    row.querySelector("input").focus();
  });
  $("pj-save").addEventListener("click", saveProject);
  $("project-form").addEventListener("keydown", (e) => {
    if (e.key === "Enter" && e.target.tagName === "INPUT") {
      e.preventDefault();
      saveProject();
    }
  });
  $("menu").addEventListener("keydown", menuKeys);
  document.addEventListener("click", (e) => {
    if (proj.menuFor && !$("menu").contains(e.target) && !proj.menuFor.contains(e.target)) closeMenu();
  });
  window.addEventListener("resize", closeMenu);
  document.addEventListener("scroll", closeMenu, true);
  document.addEventListener("keydown", (e) => {
    if ((e.ctrlKey || e.metaKey) && !e.shiftKey && !e.altKey && e.key.toLowerCase() === "b" && !document.querySelector("dialog[open]")) {
      e.preventDefault();
      toggleSidebar();
    }
  });
  syncRail();
  refreshProjects();
}
