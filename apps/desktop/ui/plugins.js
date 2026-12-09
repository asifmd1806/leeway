// Settings > Plugins: marketplaces, and plugins made for Claude Code, Codex, OpenCode or Leeway installed from them.
// Every action goes through one backend command, `plugin_market`. Installing copies files only; a plugin's hooks run
// only after the person reads them here and presses Allow hooks.

const pm = { data: null, browsing: null, listing: [] };

const pmCall = (action, args = {}) => invoke("plugin_market", { action, args });

async function refreshPlugins() {
  try {
    pm.data = await pmCall("list");
  } catch (e) {
    pm.data = { marketplaces: [], installed: [], error: String(e) };
  }
  if (pm.browsing && !pm.data.marketplaces.some((m) => m.name === pm.browsing)) pm.browsing = null;
  if (pm.browsing) {
    try {
      pm.listing = await pmCall("browse", { name: pm.browsing });
    } catch (e) {
      pm.listing = [];
      toast(String(e), 8000);
    }
  }
  renderPlugins();
}

// Run an action with the pane's buttons off, then show the result.
async function pmDo(fn, done) {
  const pane = $("pm-pane");
  pane?.querySelectorAll("button, input").forEach((b) => (b.disabled = true));
  try {
    const r = await fn();
    if (done) toast(typeof done === "function" ? done(r) : done, 7000);
  } catch (e) {
    toast(String(e), 9000);
  } finally {
    pane?.querySelectorAll("button, input").forEach((b) => (b.disabled = false));
    await refreshPlugins();
  }
}

function pmButton(label, cls, fn) {
  const b = el("button", cls, label);
  b.type = "button";
  b.addEventListener("click", fn);
  return b;
}

function renderPlugins() {
  const d = pm.data;
  if (!d) return;
  const err = $("pm-error");
  err.textContent = d.error || "";
  err.classList.toggle("hidden", !d.error);

  const markets = $("pm-markets");
  markets.replaceChildren(
    ...(d.marketplaces.length
      ? d.marketplaces.map(marketRow)
      : [el("p", "act-empty", "No marketplace yet. Add one by its GitHub owner/repo, git address, folder or marketplace.json address.")]),
  );

  const browse = $("pm-browse");
  browse.classList.toggle("hidden", !pm.browsing);
  if (pm.browsing) {
    browse.replaceChildren(el("h4", null, `In ${pm.browsing}`), ...pm.listing.map(listingRow));
  }

  const installed = $("pm-installed");
  installed.replaceChildren(
    ...(d.installed.length ? d.installed.map(installedCard) : [el("p", "act-empty", "No plugins installed from a marketplace.")]),
  );
}

function marketRow(m) {
  const row = el("div", "wb-card");
  const head = el("div", "wb-card-head");
  const name = el("div", "wb-card-name");
  name.append(el("strong", null, m.name), el("span", "help", `${m.plugins} plugins · ${m.installed} installed · ${m.source}`));
  head.appendChild(name);
  const buttons = el("div", "wb-card-buttons");
  buttons.append(
    pmButton(pm.browsing === m.name ? "Hide" : "Browse", null, async () => {
      pm.browsing = pm.browsing === m.name ? null : m.name;
      await refreshPlugins();
    }),
    pmButton("Update", null, () => pmDo(() => pmCall("update_marketplace", { name: m.name }), `Updated ${m.name}.`)),
    pmButton("Remove", "danger", async () => {
      const ok = await ask(`Remove ${m.name}?`, "Plugins installed from it stay installed, but can't be updated until it is added again.", "Remove");
      if (ok) pmDo(() => pmCall("remove_marketplace", { name: m.name }), `Removed ${m.name}.`);
    }),
  );
  head.appendChild(buttons);
  row.appendChild(head);
  if (m.description) row.appendChild(el("p", "wb-card-summary", m.description));
  if (m.error) row.appendChild(el("p", "error", m.error));
  return row;
}

function listingRow(l) {
  const row = el("div", "wb-card-head pm-listing");
  const name = el("div", "wb-card-name");
  name.appendChild(el("strong", null, l.name));
  if (l.version) name.appendChild(el("span", "help", `v${l.version}`));
  if (l.installed_version) name.appendChild(el("span", "tag", l.enabled ? "Installed" : "Installed, off"));
  const text = el("div", "pm-listing-text");
  text.appendChild(name);
  if (l.description) text.appendChild(el("span", "help", l.description));
  if (l.why_not) text.appendChild(el("span", "help", `Can't be installed: ${l.why_not}`));
  row.appendChild(text);
  if (l.installable && !l.installed_version) {
    row.appendChild(pmButton("Install", "primary", () => pmDo(() => pmCall("install", { spec: `${l.name}@${l.marketplace}` }), installedText)));
  }
  return row;
}

function installedText(r) {
  const hooks = r.hooks_waiting ? " Its hooks are off until you allow them below." : "";
  return `Installed ${r.id}. New sessions use it.${hooks}`;
}

function installedCard(r) {
  const s = r.summary || {};
  const card = el("div", `wb-card${r.enabled ? " installed" : ""}`);
  const head = el("div", "wb-card-head");
  const name = el("div", "wb-card-name");
  name.appendChild(el("strong", null, r.id));
  if (r.version) name.appendChild(el("span", "help", `v${r.version}`));
  name.appendChild(el("span", "tag", s.format_label || r.format));
  if (!r.enabled) name.appendChild(el("span", "tag", "Off"));
  head.appendChild(name);
  const buttons = el("div", "wb-card-buttons");
  buttons.append(
    pmButton(r.enabled ? "Turn off" : "Turn on", null, () => pmDo(() => pmCall("set_enabled", { id: r.id, enabled: !r.enabled }))),
    pmButton("Update", null, () => pmDo(() => pmCall("update", { id: r.id }), (x) => (x.changed ? `Updated ${x.id}.` : `${x.id} is up to date.`))),
    pmButton("Uninstall", "danger", async () => {
      const ok = await ask(`Uninstall ${r.id}?`, "Its files and the data it kept are deleted. New sessions go without it.", "Uninstall");
      if (ok) pmDo(() => pmCall("uninstall", { id: r.id }), `Uninstalled ${r.id}.`);
    }),
  );
  head.appendChild(buttons);
  card.appendChild(head);
  if (s.description) card.appendChild(el("p", "wb-card-summary", s.description));
  if (r.error) card.appendChild(el("p", "error", r.error));

  const facts = el("div", "wb-facts");
  const fact = (label, value) => {
    if (value) facts.append(el("span", "wb-fact-label", label), el("span", "wb-fact-value", value));
  };
  fact("Skills", (s.skills || []).join(", "));
  fact("Commands", (s.commands || []).map((c) => `/${c}`).join(", "));
  fact("Agents", (s.agents || []).join(", "));
  fact("Tools", (s.tools || []).join(", "));
  fact("MCP servers", (s.mcp_servers || []).join(", "));
  fact("Instructions", (s.instructions || []).length ? `${s.instructions.length} file(s)` : "");
  fact("Not used", (s.notes || []).map((n) => n.detail).join("; "));
  card.appendChild(facts);

  if (r.has_hooks) {
    const box = el("div", "pm-hooks");
    box.appendChild(
      el("p", "help", r.hooks_allowed ? "Its hooks run these commands on your computer:" : "Its hooks would run these commands on your computer. They are off until you allow them:"),
    );
    const pre = el("pre", "wb-note");
    pre.textContent = (s.hooks || []).join("\n");
    box.appendChild(pre);
    box.appendChild(
      r.hooks_allowed
        ? pmButton("Stop hooks", null, () => pmDo(() => pmCall("allow_hooks", { id: r.id, allowed: false }), "Its hooks are off."))
        : pmButton("Allow hooks", null, () => pmDo(() => pmCall("allow_hooks", { id: r.id, allowed: true }), "Allowed. New sessions run its hooks.")),
    );
    card.appendChild(box);
  }
  return card;
}

function initPlugins() {
  const add = async () => {
    const input = $("pm-source");
    const source = input.value.trim();
    if (!source) return;
    await pmDo(async () => {
      const m = await pmCall("add_marketplace", { source });
      input.value = "";
      pm.browsing = m.name;
      return m;
    }, (m) => `Added ${m.name} (${m.plugins} plugins).`);
  };
  $("pm-add")?.addEventListener("click", add);
  $("pm-source")?.addEventListener("keydown", (e) => {
    if (e.key === "Enter") {
      e.preventDefault();
      add();
    }
  });
  $("pm-install")?.addEventListener("click", async () => {
    const input = $("pm-direct");
    const spec = input.value.trim();
    if (!spec) return;
    await pmDo(async () => {
      const r = await pmCall("install", { spec });
      input.value = "";
      return r;
    }, installedText);
  });
}
