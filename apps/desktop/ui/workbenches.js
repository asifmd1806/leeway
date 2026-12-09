// Workbenches in the window: Settings > Workbenches installs and removes them, the project dialog picks which ones a
// project's sessions get, and the side panel on the right gets a tab for each workbench the open session uses, next
// to Activity. A tab shows the workbench's starter prompts and its panels. A panel is a command in the workbench
// folder that prints JSON (leeway_core::workbench); the window draws it with one of three views it already has:
// `list`, `markdown` and `structure`. Workbench code never runs in the window. Loaded after app.js and activity.js,
// whose helpers it uses ($, el, call, invoke, toast, svgIcon, copyText, renderMarkdown, fitInput, state, act,
// setActivityOpen, ask).
"use strict";

const wb = {
  session: [],      // the open session's workbenches (their info: title, starters, panels)
  opened: null,     // the open session as new_session or resume_session returned it
  tab: "activity",  // the side panel's tab: "activity" or a workbench's name
  panel: {},        // workbench name -> the panel shown in its tab
  data: {},         // "workbench/panel" -> the panel's last output
  errors: {},       // "workbench/panel" -> why it could not be shown
  loading: {},      // "workbench/panel" -> a run is under way
  gen: 0,           // bumped when the session changes, so late answers are dropped
  timer: null,
  catalog: null,    // Settings' list
  picked: {},       // "workbench/panel" -> the structure shown
  open: new Set(),  // list rows shown expanded, by "workbench/panel/title"
};

const WB_TAB_KEY = "leeway-side-tab";
const WB_SHOW_KEY = "leeway-workbench-show";

const panelKey = (w, p) => `${w}/${p}`;
const wbInfo = (name) => wb.session.find((w) => w.name === name);

// ---- the side panel's tabs -----------------------------------------------------------------------------------------

function renderSideTabs() {
  const nav = $("side-tabs");
  if (!nav) return;
  const tabs = [{ name: "activity", title: "Activity" }, ...wb.session.map((w) => ({ name: w.name, title: w.title }))];
  if (!tabs.some((t) => t.name === wb.tab)) wb.tab = "activity";
  nav.replaceChildren(
    ...tabs.map((t) => {
      const b = el("button", `side-tab${t.name === wb.tab ? " active" : ""}`, t.title);
      b.type = "button";
      b.setAttribute("role", "tab");
      b.setAttribute("aria-selected", String(t.name === wb.tab));
      b.dataset.side = t.name;
      b.addEventListener("click", () => showSideTab(t.name));
      return b;
    }),
  );
  $("act-body").classList.toggle("hidden", wb.tab !== "activity");
  $("wb-body").classList.toggle("hidden", wb.tab === "activity");
}

function showSideTab(name, keep = true) {
  wb.tab = name;
  if (keep) localStorage.setItem(WB_TAB_KEY, name);
  renderSideTabs();
  if (name === "activity") {
    refreshActivity();
  } else {
    renderWorkbench();
    refreshPanel();
  }
  schedulePoll();
}

// app.js calls this when a session opens.
async function workbenchesOpened(o) {
  wb.gen++;
  wb.opened = o;
  wb.session = [];
  wb.data = {};
  wb.errors = {};
  wb.loading = {};
  wb.picked = {};
  const gen = wb.gen;
  if ((o.workbenches || []).length) {
    try {
      const list = await invoke("session_workbenches");
      if (gen !== wb.gen) return;
      wb.session = list || [];
    } catch (_) {
      wb.session = [];
    }
  }
  const wanted = localStorage.getItem(WB_SHOW_KEY);
  const saved = localStorage.getItem(WB_TAB_KEY);
  if (wanted && wbInfo(wanted)) {
    // Just installed from Settings: show it.
    localStorage.removeItem(WB_SHOW_KEY);
    wb.tab = wanted;
    if (!act.open) setActivityOpen(true);
  } else if (saved && (saved === "activity" || wbInfo(saved))) {
    wb.tab = saved;
  }
  renderSideTabs();
  if (wb.tab !== "activity") {
    renderWorkbench();
    refreshPanel();
  }
  schedulePoll();
}

// app.js calls this when the session goes busy ("busy") or idle ("idle"), and when a tool finishes ("tool_end").
function workbenchesActivity(kind) {
  if (!act.open || wb.tab === "activity") return;
  if (kind === "tool_end" || kind === "idle") refreshPanel();
  schedulePoll();
}

// ---- running panels ------------------------------------------------------------------------------------------------

function currentPanel() {
  const w = wbInfo(wb.tab);
  if (!w || !w.panels.length) return null;
  const id = wb.panel[w.name] && w.panels.some((p) => p.id === wb.panel[w.name]) ? wb.panel[w.name] : w.panels[0].id;
  return { w, p: w.panels.find((p) => p.id === id) };
}

async function refreshPanel() {
  const cur = currentPanel();
  if (!cur || !act.open) return;
  const key = panelKey(cur.w.name, cur.p.id);
  if (wb.loading[key]) return;
  wb.loading[key] = true;
  const gen = wb.gen;
  try {
    const data = await invoke("workbench_panel", { workbench: cur.w.name, panel: cur.p.id });
    if (gen !== wb.gen) return;
    wb.data[key] = data;
    delete wb.errors[key];
  } catch (e) {
    if (gen !== wb.gen) return;
    wb.errors[key] = String(e);
  } finally {
    if (gen === wb.gen) delete wb.loading[key];
  }
  const now = currentPanel();
  if (now && panelKey(now.w.name, now.p.id) === key) renderPanel();
}

// A panel with poll_s is run again every few seconds while the agent works, so a job queue moves as jobs do.
function schedulePoll() {
  clearInterval(wb.timer);
  wb.timer = null;
  const cur = currentPanel();
  if (!cur || !act.open || !state.busy || !cur.p.poll_s) return;
  wb.timer = setInterval(() => {
    if (!state.busy || !act.open) return schedulePoll();
    refreshPanel();
  }, Math.max(1, cur.p.poll_s) * 1000);
}

// ---- a workbench's tab ---------------------------------------------------------------------------------------------

function fillInput(text) {
  const input = $("input");
  if (!input || input.disabled) return;
  input.value = text;
  if (typeof clearSuggestion === "function") clearSuggestion();
  if (typeof fitInput === "function") fitInput();
  input.focus();
  input.setSelectionRange(input.value.length, input.value.length);
}

function renderWorkbench() {
  const host = $("wb-body");
  const w = wbInfo(wb.tab);
  if (!host || !w) return;
  const out = [];
  if (w.summary) out.push(el("p", "wb-summary", w.summary));
  if (w.starters?.length) {
    const box = el("div", "wb-starters");
    for (const s of w.starters) {
      const b = el("button", "wb-starter", s);
      b.type = "button";
      b.title = "Put this in the message box";
      b.addEventListener("click", () => fillInput(s));
      box.appendChild(b);
    }
    out.push(box);
  }
  const missing = (w.requires || []).filter((r) => !r.found).map((r) => r.program);
  if (missing.length) out.push(el("p", "act-note", `This workbench needs ${missing.join(", ")}, which is not on this computer's PATH, so its tools and panels may fail.`));
  if (w.panels.length) {
    const cur = currentPanel();
    const bar = el("div", "wb-panel-bar");
    const seg = el("div", "wb-seg");
    for (const p of w.panels) {
      const b = el("button", `wb-seg-btn${p.id === cur.p.id ? " active" : ""}`, p.title);
      b.type = "button";
      b.addEventListener("click", () => {
        wb.panel[w.name] = p.id;
        renderWorkbench();
        refreshPanel();
        schedulePoll();
      });
      seg.appendChild(b);
    }
    bar.appendChild(seg);
    const again = el("button", "icon ghost wb-refresh");
    again.type = "button";
    again.title = "Refresh";
    again.setAttribute("aria-label", "Refresh the panel");
    again.appendChild(svgIcon("undo"));
    again.addEventListener("click", refreshPanel);
    bar.appendChild(again);
    out.push(bar);
    out.push(el("div", "wb-panel"));
  }
  host.replaceChildren(...out);
  renderPanel();
}

function renderPanel() {
  const host = document.querySelector("#wb-body .wb-panel");
  const cur = currentPanel();
  if (!host || !cur) return;
  const key = panelKey(cur.w.name, cur.p.id);
  const data = wb.data[key];
  if (wb.errors[key]) {
    host.replaceChildren(el("p", "error wb-error", wb.errors[key]));
    return;
  }
  if (!data) {
    host.replaceChildren(el("p", "act-empty", "Loading…"));
    return;
  }
  const scroll = $("wb-body").scrollTop;
  const view = cur.p.view;
  if (view === "structure") drawStructurePanel(host, data, key);
  else if (view === "markdown") host.replaceChildren(renderMarkdownPanel(data));
  else host.replaceChildren(...renderList(data, key));
  $("wb-body").scrollTop = scroll;
}

// ---- view: list ----------------------------------------------------------------------------------------------------

function diffPre(text) {
  const pre = el("pre", "act-pre wb-diff");
  for (const line of String(text).split("\n")) {
    const cls = line.startsWith("@@") ? "hunk" : line.startsWith("+") ? "add" : line.startsWith("-") ? "del" : null;
    const span = el("span", cls, line);
    pre.append(span);
  }
  return pre;
}

function statusDot(status) {
  const s = ["ok", "fail", "running"].includes(status) ? status : null;
  const d = el("span", `wb-dot${s ? ` ${s}` : ""}`);
  if (s) d.title = { ok: "Done", fail: "Failed", running: "Running" }[s];
  return d;
}

function renderList(data, key) {
  const out = [];
  if (data.note) out.push(el("p", "wb-note", String(data.note)));
  const items = Array.isArray(data.items) ? data.items : [];
  if (!items.length) out.push(el("p", "act-empty", String(data.empty || "Nothing to show yet.")));
  for (const it of items) {
    const head = el("div", "wb-item-head");
    if (it.status) head.appendChild(statusDot(it.status));
    const text = el("div", "act-row-text");
    const top = el("div", "act-row-name");
    top.appendChild(el("span", "act-name", String(it.title ?? "")));
    if (it.badge) top.appendChild(el("span", "tag", String(it.badge)));
    text.appendChild(top);
    if (it.detail) text.appendChild(el("div", "wb-detail", String(it.detail)));
    head.appendChild(text);
    if (it.path) {
      const b = el("button", "icon ghost act-copy");
      b.type = "button";
      b.title = `Copy the path: ${it.path}`;
      b.setAttribute("aria-label", "Copy the path");
      b.appendChild(svgIcon("copy"));
      b.addEventListener("click", (e) => {
        e.preventDefault();
        e.stopPropagation();
        copyText(String(it.path));
        toast("Copied the path.");
      });
      head.appendChild(b);
    }
    if (it.body) {
      const id = `${key}/${it.title}`;
      const d = el("details", "wb-item");
      d.open = wb.open.has(id);
      d.addEventListener("toggle", () => (d.open ? wb.open.add(id) : wb.open.delete(id)));
      const s = el("summary");
      s.appendChild(head);
      d.appendChild(s);
      d.appendChild(it.format === "diff" ? diffPre(it.body) : el("pre", "act-pre", String(it.body)));
      out.push(d);
    } else {
      const d = el("div", "wb-item");
      d.appendChild(head);
      out.push(d);
    }
  }
  const actions = Array.isArray(data.actions) ? data.actions : [];
  if (actions.length) {
    const box = el("div", "wb-actions");
    for (const a of actions) {
      if (!a || !a.label || !a.prompt) continue;
      const b = el("button", null, String(a.label));
      b.type = "button";
      b.title = "Put this in the message box";
      b.addEventListener("click", () => fillInput(String(a.prompt)));
      box.appendChild(b);
    }
    out.push(box);
  }
  return out;
}

// ---- view: markdown ------------------------------------------------------------------------------------------------

function renderMarkdownPanel(data) {
  const box = el("div", "prose wb-markdown");
  const text = typeof data === "string" ? data : data.markdown;
  if (!text) box.appendChild(el("p", "act-empty", String(data.empty || "Nothing to show yet.")));
  else box.appendChild(renderMarkdown(String(text)));
  return box;
}

// ---- view: structure -----------------------------------------------------------------------------------------------
// Alpha-carbon traces drawn on a canvas: drag to turn, scroll or pinch to zoom, double-click to reset. Predicted
// structures are coloured by pLDDT in the bands AlphaFold DB uses; experimental ones in grey by depth. Each
// structure is [[chain, residue number, residue name, x, y, z, pLDDT or B-factor], ...].

const PLDDT_BANDS = [
  { min: 90, color: "#0053d6", label: "Very high (≥ 90)" },
  { min: 70, color: "#65cbf3", label: "Confident (70–90)" },
  { min: 50, color: "#ffdb13", label: "Low (50–70)" },
  { min: -Infinity, color: "#ff7d45", label: "Very low (< 50)" },
];
const plddtColor = (b) => PLDDT_BANDS.find((x) => b >= x.min).color;

function drawStructurePanel(host, data, key) {
  const list = Array.isArray(data.structures) ? data.structures.filter((s) => Array.isArray(s.atoms) && s.atoms.length) : [];
  if (!list.length) {
    host.replaceChildren(el("p", "act-empty", String(data.empty || "No structures yet.")));
    return;
  }
  const name = list.some((s) => s.name === wb.picked[key]) ? wb.picked[key] : list[0].name;
  const s = list.find((x) => x.name === name);
  const out = [];
  if (list.length > 1) {
    const sel = el("select", "wb-pick");
    sel.setAttribute("aria-label", "Structure");
    for (const x of list) sel.appendChild(new Option(x.title && x.title !== x.name ? `${x.title} (${x.name})` : x.name, x.name));
    sel.value = name;
    sel.addEventListener("change", () => {
      wb.picked[key] = sel.value;
      renderPanel();
    });
    out.push(sel);
  } else {
    out.push(el("div", "wb-struct-title", s.title || s.name));
  }
  const view = el("div", "wb-viewer");
  const canvas = el("canvas");
  canvas.setAttribute("role", "img");
  canvas.setAttribute("aria-label", `${s.title || s.name}: alpha-carbon trace`);
  const tip = el("div", "wb-tip hidden");
  view.append(canvas, tip);
  out.push(view);
  out.push(el("p", "wb-hint", "Drag to turn, scroll to zoom, double-click to reset."));
  if (s.confidence === "plddt") {
    const legend = el("div", "wb-legend");
    for (const b of PLDDT_BANDS) {
      const item = el("span", "wb-legend-item");
      const sw = el("span", "wb-swatch");
      sw.style.background = b.color;
      item.append(sw, b.label);
      legend.appendChild(item);
    }
    out.push(legend);
  }
  out.push(structureFacts(s));
  host.replaceChildren(...out);
  drawStructure(canvas, tip, s);
}

function structureFacts(s) {
  const f = el("div", "wb-facts");
  const sum = s.summary || {};
  const fact = (label, value) => {
    if (value == null || value === "") return;
    f.append(el("span", "wb-fact-label", label), el("span", "wb-fact-value", String(value)));
  };
  fact("Source", s.source);
  fact("Residues", sum.residues);
  fact("Chains", (sum.chains || []).join(", "));
  if (sum.mean_plddt != null) fact("Mean pLDDT", `${sum.mean_plddt} (${Math.round(100 * (sum.share_below_70 || 0))}% below 70)`);
  if (sum.low_confidence) fact("Low confidence", sum.low_confidence.length ? sum.low_confidence.join(", ") : "none");
  if (sum.radius_of_gyration != null) fact("Radius of gyration", `${sum.radius_of_gyration} Å`);
  const box = el("div");
  box.appendChild(f);
  if (s.path) {
    const line = el("div", "act-path-line");
    const code = el("code");
    code.appendChild(el("bdi", null, s.path));
    code.title = s.path;
    const b = el("button", "icon ghost act-copy");
    b.type = "button";
    b.title = "Copy the path";
    b.setAttribute("aria-label", "Copy the path");
    b.appendChild(svgIcon("copy"));
    b.addEventListener("click", () => {
      copyText(s.path);
      toast("Copied the path.");
    });
    line.append(code, b);
    box.appendChild(line);
  }
  return box;
}

function drawStructure(canvas, tip, s) {
  const atoms = s.atoms.map((a) => ({ chain: a[0], resi: a[1], resn: a[2], x: a[3], y: a[4], z: a[5], b: a[6] }));
  const n = atoms.length;
  const cx = atoms.reduce((t, a) => t + a.x, 0) / n;
  const cy = atoms.reduce((t, a) => t + a.y, 0) / n;
  const cz = atoms.reduce((t, a) => t + a.z, 0) / n;
  for (const a of atoms) {
    a.x -= cx;
    a.y -= cy;
    a.z -= cz;
  }
  // Fit the bulk of the structure, not a stray tail: the distance that 95% of residues are within.
  const dists = atoms.map((a) => Math.hypot(a.x, a.y, a.z)).sort((p, q) => p - q);
  const radius = Math.max(1, dists[Math.min(n - 1, Math.floor(0.95 * n))]);
  // Bonds between neighbouring residues of a chain; a gap in the model breaks the trace.
  const bonds = [];
  for (let i = 1; i < n; i++) {
    const p = atoms[i - 1];
    const q = atoms[i];
    if (p.chain === q.chain && Math.hypot(p.x - q.x, p.y - q.y, p.z - q.z) < 4.6) bonds.push([i - 1, i]);
  }
  const chains = [...new Set(atoms.map((a) => a.chain))];
  const plddt = s.confidence === "plddt";
  const view = { yaw: 0.6, pitch: -0.35, zoom: 1 };
  let shown = []; // projected atoms, for hovering

  function colours() {
    const css = getComputedStyle(document.documentElement);
    return { text: css.getPropertyValue("--text").trim() || "#111", bg: css.getPropertyValue("--bg").trim() || "#fff" };
  }

  function draw() {
    const dpr = window.devicePixelRatio || 1;
    const w = canvas.clientWidth || 280;
    const h = canvas.clientHeight || 280;
    if (canvas.width !== Math.round(w * dpr) || canvas.height !== Math.round(h * dpr)) {
      canvas.width = Math.round(w * dpr);
      canvas.height = Math.round(h * dpr);
    }
    const g = canvas.getContext("2d");
    g.setTransform(dpr, 0, 0, dpr, 0, 0);
    g.clearRect(0, 0, w, h);
    const { text } = colours();
    const cyaw = Math.cos(view.yaw), syaw = Math.sin(view.yaw);
    const cp = Math.cos(view.pitch), sp = Math.sin(view.pitch);
    const scale = (0.46 * Math.min(w, h) * view.zoom) / radius;
    shown = atoms.map((a, i) => {
      const x1 = a.x * cyaw + a.z * syaw;
      const z1 = -a.x * syaw + a.z * cyaw;
      const y2 = a.y * cp - z1 * sp;
      const z2 = a.y * sp + z1 * cp;
      return { i, sx: w / 2 + x1 * scale, sy: h / 2 - y2 * scale, z: z2 };
    });
    const segs = bonds.map(([i, j]) => ({ i, j, z: (shown[i].z + shown[j].z) / 2 }));
    segs.sort((p, q) => p.z - q.z);
    g.lineCap = "round";
    for (const seg of segs) {
      const a = shown[seg.i];
      const b = shown[seg.j];
      const depth = (seg.z / radius + 1) / 2; // 0 far .. 1 near
      g.globalAlpha = 0.35 + 0.65 * Math.max(0, Math.min(1, depth));
      g.lineWidth = Math.max(1.2, (1.4 + 2.2 * depth) * Math.min(1.6, Math.sqrt(view.zoom)));
      if (plddt) {
        g.strokeStyle = plddtColor(Math.min(atoms[seg.i].b, atoms[seg.j].b));
      } else {
        // Chains in steps of grey; the theme's text colour for the first.
        const k = chains.indexOf(atoms[seg.i].chain);
        g.strokeStyle = text;
        g.globalAlpha *= 1 - 0.45 * ((k % 3) / 2);
      }
      g.beginPath();
      g.moveTo(a.sx, a.sy);
      g.lineTo(b.sx, b.sy);
      g.stroke();
    }
    g.globalAlpha = 1;
    // A lone residue (or a structure with no bonds) still shows as dots.
    if (!bonds.length) {
      g.fillStyle = text;
      for (const a of shown) {
        g.beginPath();
        g.arc(a.sx, a.sy, 2, 0, 2 * Math.PI);
        g.fill();
      }
    }
  }

  let drag = null;
  canvas.addEventListener("pointerdown", (e) => {
    drag = { x: e.clientX, y: e.clientY, yaw: view.yaw, pitch: view.pitch };
    canvas.setPointerCapture(e.pointerId);
    tip.classList.add("hidden");
  });
  canvas.addEventListener("pointermove", (e) => {
    if (drag) {
      view.yaw = drag.yaw + (e.clientX - drag.x) * 0.01;
      view.pitch = Math.max(-1.55, Math.min(1.55, drag.pitch + (e.clientY - drag.y) * 0.01));
      draw();
      return;
    }
    const r = canvas.getBoundingClientRect();
    const mx = e.clientX - r.left;
    const my = e.clientY - r.top;
    let best = null;
    for (const p of shown) {
      const d = Math.hypot(p.sx - mx, p.sy - my);
      if (d < 7 && (!best || p.z > best.z)) best = p;
    }
    if (!best) return tip.classList.add("hidden");
    const a = atoms[best.i];
    tip.textContent = `${a.chain}:${a.resn} ${a.resi}  ·  ${plddt ? "pLDDT" : "B"} ${a.b}`;
    tip.style.left = `${Math.min(best.sx + 10, r.width - 140)}px`;
    tip.style.top = `${Math.max(best.sy - 26, 2)}px`;
    tip.classList.remove("hidden");
  });
  const end = () => (drag = null);
  canvas.addEventListener("pointerup", end);
  canvas.addEventListener("pointercancel", end);
  canvas.addEventListener("pointerleave", () => tip.classList.add("hidden"));
  canvas.addEventListener(
    "wheel",
    (e) => {
      e.preventDefault();
      view.zoom = Math.max(0.3, Math.min(8, view.zoom * Math.exp(-e.deltaY * 0.0015)));
      draw();
    },
    { passive: false },
  );
  canvas.addEventListener("dblclick", () => {
    Object.assign(view, { yaw: 0.6, pitch: -0.35, zoom: 1 });
    draw();
  });
  if (typeof ResizeObserver === "function") new ResizeObserver(draw).observe(canvas);
  draw();
}

// ---- Settings > Workbenches ----------------------------------------------------------------------------------------

async function refreshWorkbenchCatalog() {
  try {
    wb.catalog = await invoke("list_workbenches");
  } catch (e) {
    wb.catalog = { dir: "", workbenches: [], errors: [String(e)] };
  }
  renderWorkbenchCatalog();
}

function renderWorkbenchCatalog() {
  const host = $("wb-list");
  if (!host || !wb.catalog) return;
  const c = wb.catalog;
  $("wb-dir").textContent = c.dir ? `Installed in ${c.dir}` : "";
  const errs = $("wb-errors");
  errs.textContent = (c.errors || []).join("\n");
  errs.classList.toggle("hidden", !(c.errors || []).length);
  if (!c.workbenches.length) {
    host.replaceChildren(el("p", "act-empty", "No workbenches."));
    return;
  }
  host.replaceChildren(...c.workbenches.map(workbenchCard));
}

function workbenchCard(r) {
  const card = el("div", `wb-card${r.installed ? " installed" : ""}`);
  const head = el("div", "wb-card-head");
  const name = el("div", "wb-card-name");
  name.appendChild(el("strong", null, r.title || r.name));
  if (r.version) name.appendChild(el("span", "help", `v${r.version}`));
  if (r.installed) name.appendChild(el("span", "tag", r.update ? "Update available" : "Installed"));
  head.appendChild(name);
  const buttons = el("div", "wb-card-buttons");
  const button = (label, cls, fn) => {
    const b = el("button", cls, label);
    b.type = "button";
    b.addEventListener("click", async () => {
      buttons.querySelectorAll("button").forEach((x) => (x.disabled = true));
      try {
        await fn();
      } finally {
        await refreshWorkbenchCatalog();
      }
    });
    buttons.appendChild(b);
  };
  if (!r.installed) button("Install", "primary", () => installWorkbench({ name: r.name }, r.title || r.name));
  if (r.installed && r.update && r.bundled) button("Update", null, () => installWorkbench({ name: r.name, replace: true }, r.title || r.name, true));
  if (r.installed) button("Uninstall", "danger", () => uninstallWorkbench(r));
  head.appendChild(buttons);
  card.appendChild(head);
  if (r.summary || r.description) card.appendChild(el("p", "wb-card-summary", r.summary || r.description));
  const facts = el("div", "wb-facts");
  const fact = (label, value) => {
    if (!value) return;
    facts.append(el("span", "wb-fact-label", label), el("span", "wb-fact-value", value));
  };
  fact("Tools", (r.tools || []).join(", "));
  fact("Skills", (r.skills || []).join(", "));
  fact("Panels", (r.panels || []).map((p) => p.title).join(", "));
  fact("MCP servers", (r.mcp_servers || []).join(", "));
  fact("Needs", (r.requires || []).map((q) => `${q.program}${q.found ? "" : " (not found)"}`).join(", "));
  fact("Reaches", (r.network || []).join(", "));
  card.appendChild(facts);
  return card;
}

async function installWorkbench(args, label, update = false) {
  try {
    const info = await invoke("install_workbench", args);
    afterInstall(info, update);
  } catch (e) {
    const msg = String(e);
    if (!args.replace && /already installed/.test(msg) && (await ask(`Replace ${label}?`, `${msg}. Install this copy over it?`, "Replace"))) {
      return installWorkbench({ ...args, replace: true }, label, true);
    }
    toast(msg, 8000);
  }
}

// New sessions get it; an empty session (nothing sent yet) is started again so it shows straight away.
async function afterInstall(info, update) {
  localStorage.setItem(WB_SHOW_KEY, info.name);
  const o = wb.opened;
  if (o && state.worker && !state.sessionId && !state.busy) {
    try {
      const again = await invoke("new_session", { workdir: o.workdir, project: o.project || null });
      showOpened(again);
      toast(`${update ? "Updated" : "Installed"} ${info.title}. It is on the right of this session.`);
      return;
    } catch (_) {
      // keep the open session
    }
  }
  toast(`${update ? "Updated" : "Installed"} ${info.title}. New sessions show it on the right.`, 6000);
}

async function uninstallWorkbench(r) {
  const label = r.title || r.name;
  const ok = await ask(`Uninstall ${label}?`, `New sessions go without its tools, skills and panels. ${r.bundled ? "It ships with Leeway, so it can be installed again here." : "Its folder is deleted."}`, "Uninstall");
  if (!ok) return;
  try {
    await invoke("uninstall_workbench", { name: r.name });
    toast(`Uninstalled ${label}.`);
  } catch (e) {
    toast(String(e), 8000);
  }
}

async function installWorkbenchFolder() {
  const dir = await call("pick_folder", { title: "A workbench folder (with a plugin.json)" }).catch(() => null);
  if (!dir) return;
  await installWorkbench({ path: dir }, dir);
  await refreshWorkbenchCatalog();
}

// ---- the project dialog ---------------------------------------------------------------------------------------------
// "Every installed workbench" (the project keeps no list) or the ticked ones.

async function fillProjectWorkbenches(p) {
  const all = $("pj-wb-all");
  const box = $("pj-wb-list");
  if (!all || !box) return;
  const chosen = p && Array.isArray(p.workbenches) ? p.workbenches : null;
  all.checked = !chosen;
  box.replaceChildren(el("p", "help", "Loading…"));
  let rows = [];
  try {
    rows = (await invoke("list_workbenches")).workbenches.filter((r) => r.installed);
  } catch (_) {}
  box.replaceChildren();
  if (!rows.length) {
    box.appendChild(el("p", "help", "None installed yet. Settings > Workbenches installs them."));
  }
  const names = new Set(rows.map((r) => r.name));
  for (const r of rows) box.appendChild(projectWorkbenchBox(r.name, r.title || r.name, chosen ? chosen.includes(r.name) : true));
  // One the project names that is no longer installed stays ticked, so saving keeps it.
  for (const n of chosen || []) if (!names.has(n)) box.appendChild(projectWorkbenchBox(n, `${n} (not installed)`, true));
  syncProjectWorkbenches();
}

function projectWorkbenchBox(name, title, checked) {
  const l = el("label", "check");
  const cb = el("input");
  cb.type = "checkbox";
  cb.value = name;
  cb.checked = checked;
  l.append(cb, ` ${title}`);
  return l;
}

function syncProjectWorkbenches() {
  const all = $("pj-wb-all").checked;
  $("pj-wb-list").querySelectorAll("input").forEach((i) => {
    i.disabled = all;
    if (all) i.checked = true;
  });
  $("pj-wb-list").classList.toggle("muted", all);
}

// null: every installed workbench; otherwise the ticked names.
function readProjectWorkbenches() {
  if ($("pj-wb-all").checked) return null;
  return [...$("pj-wb-list").querySelectorAll("input:checked")].map((i) => i.value);
}

// ---- start ---------------------------------------------------------------------------------------------------------

// app.js calls this once the window is set up.
function initWorkbenches() {
  $("wb-install-folder")?.addEventListener("click", installWorkbenchFolder);
  $("pj-wb-all")?.addEventListener("change", syncProjectWorkbenches);
  renderSideTabs();
}

// activity.js calls this when the side panel opens: a workbench tab runs its panel again.
function workbenchesShown() {
  if (wb.tab !== "activity") refreshPanel();
  schedulePoll();
}
