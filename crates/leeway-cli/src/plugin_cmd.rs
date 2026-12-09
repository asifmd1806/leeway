//! `leeway plugin`: marketplaces, and plugins made for Claude Code, Codex, OpenCode (or Leeway) installed from them.

use clap::Subcommand;
use leeway_market::store::{InstalledRow, Report};
use leeway_market::{Store, Summary};
use std::path::Path;

#[derive(Subcommand, Debug)]
pub enum PluginCmd {
    /// The installed plugins (the default).
    List,
    /// Marketplaces: add, remove, list or update them.
    Marketplace {
        #[command(subcommand)]
        action: Option<MarketCmd>,
    },
    /// The plugins a marketplace offers (every added marketplace when none is named).
    Browse { marketplace: Option<String> },
    /// Install a plugin: NAME@MARKETPLACE, a NAME one added marketplace offers, or a folder, a git address,
    /// OWNER/REPO or npm:PACKAGE. Nothing of the plugin runs; its hooks wait until you allow them.
    Install {
        spec: String,
        /// Let the plugin's hooks run from the start (they are shown first).
        #[arg(long)]
        allow_hooks: bool,
    },
    /// Remove an installed plugin and its data.
    Uninstall { plugin: String },
    /// Fetch the latest version of an installed plugin (every installed plugin when none is named).
    Update { plugin: Option<String> },
    /// Turn an installed plugin on for new sessions.
    Enable { plugin: String },
    /// Turn an installed plugin off for new sessions.
    Disable { plugin: String },
    /// Show a plugin's hooks, and allow them to run (--allow) or stop them (--deny).
    Hooks {
        plugin: String,
        #[arg(long, conflicts_with = "deny")]
        allow: bool,
        #[arg(long)]
        deny: bool,
    },
    /// What an installed plugin offers, and what of it Leeway does not use.
    Show { plugin: String },
}

#[derive(Subcommand, Debug)]
pub enum MarketCmd {
    /// The marketplaces added (the default).
    List,
    /// Add a marketplace: OWNER/REPO, a git address, a folder, a marketplace.json file or its https address.
    Add { source: String },
    /// Forget a marketplace. Plugins installed from it stay installed.
    Remove { name: String },
    /// Fetch the latest copy of a marketplace (every one when none is named).
    Update { name: Option<String> },
}

fn print_summary(s: &Summary, indent: &str) {
    let list = |label: &str, v: &[String]| {
        if !v.is_empty() {
            println!("{indent}{label}: {}", v.join(", "));
        }
    };
    list("skills", &s.skills);
    list("commands (as /name)", &s.commands);
    list("agents (as skills)", &s.agents);
    list("tools", &s.tools);
    list("MCP servers", &s.mcp_servers);
    list("instructions", &s.instructions);
    for h in &s.hooks {
        println!("{indent}hook: {h}");
    }
    for n in &s.notes {
        println!("{indent}not used ({}): {}", n.part, n.detail);
    }
}

fn print_report(r: &Report, verb: &str) {
    let v = r.version.as_deref().map(|v| format!(" {v}")).unwrap_or_default();
    println!("{verb} {}{v} ({}).", r.id, r.summary.format_label);
    print_summary(&r.summary, "  ");
    if r.hooks_waiting {
        println!("Its hooks are off until you allow them: leeway plugin hooks {} --allow", r.id);
    }
    if !r.enabled {
        println!("It is off; leeway plugin enable {} turns it on.", r.id);
    }
    println!("New sessions use it.");
}

fn row_line(r: &InstalledRow) {
    let state = if r.enabled { "on " } else { "off" };
    let hooks = match (r.has_hooks, r.hooks_allowed) {
        (true, true) => ", hooks allowed",
        (true, false) => ", hooks waiting",
        _ => "",
    };
    let v = r.version.as_deref().unwrap_or("");
    let desc = r.summary.as_ref().map(|s| s.description.as_str()).unwrap_or("");
    println!("  {state} {:<28} {v:<10} {desc}  ({}{hooks})", r.id, r.summary.as_ref().map(|s| s.format_label).unwrap_or(&r.format));
    if let Some(e) = &r.error {
        println!("      unreadable: {e}");
    }
}

pub fn list_installed(store: &Store) -> anyhow::Result<()> {
    let rows = store.installed()?;
    println!("Installed from marketplaces and folders ({}):", store.root.join("installed-plugins").display());
    if rows.is_empty() {
        println!("  none; leeway plugin marketplace add OWNER/REPO, then leeway plugin install NAME");
    }
    for r in &rows {
        row_line(r);
    }
    Ok(())
}

pub fn run(action: &PluginCmd, cwd: &Path) -> anyhow::Result<i32> {
    let store = Store::default();
    match action {
        PluginCmd::List => list_installed(&store)?,
        PluginCmd::Marketplace { action } => match action.as_ref().unwrap_or(&MarketCmd::List) {
            MarketCmd::List => {
                let rows = store.marketplaces()?;
                if rows.is_empty() {
                    println!("No marketplace is added; leeway plugin marketplace add OWNER/REPO adds one.");
                }
                for m in rows {
                    let fmt = m.format.unwrap_or("?");
                    println!("{:<24} {} plugins, {} installed  ({fmt}, {})", m.name, m.plugins, m.installed, m.source);
                    if !m.description.is_empty() {
                        println!("  {}", m.description);
                    }
                    if let Some(e) = m.error {
                        println!("  unreadable: {e}");
                    }
                }
            }
            MarketCmd::Add { source } => {
                let m = store.add_marketplace(source, cwd)?;
                println!("Added the {} marketplace ({} plugins). leeway plugin browse {} lists them.", m.name, m.plugins, m.name);
            }
            MarketCmd::Remove { name } => {
                let kept = store.remove_marketplace(name)?;
                println!("Removed the {name} marketplace.");
                if !kept.is_empty() {
                    println!("Still installed from it (they can't be updated now): {}", kept.join(", "));
                }
            }
            MarketCmd::Update { name } => {
                let names: Vec<String> = match name {
                    Some(n) => vec![n.clone()],
                    None => store.marketplaces()?.into_iter().map(|m| m.name).collect(),
                };
                let mut failed = 0;
                for n in names {
                    match store.update_marketplace(&n) {
                        Ok(m) => println!("{}: {} plugins", m.name, m.plugins),
                        Err(e) => {
                            failed += 1;
                            eprintln!("{n}: {e:#}");
                        }
                    }
                }
                return Ok(if failed > 0 { 1 } else { 0 });
            }
        },
        PluginCmd::Browse { marketplace } => {
            let names: Vec<String> = match marketplace {
                Some(n) => vec![n.clone()],
                None => store.marketplaces()?.into_iter().map(|m| m.name).collect(),
            };
            if names.is_empty() {
                println!("No marketplace is added; leeway plugin marketplace add OWNER/REPO adds one.");
            }
            for n in names {
                println!("{n}:");
                for l in store.browse(&n)? {
                    let mark = match (&l.installed_version, l.enabled) {
                        (Some(_), Some(true)) => "installed",
                        (Some(_), _) => "installed, off",
                        _ => "",
                    };
                    let v = l.version.as_deref().unwrap_or("");
                    println!("  {:<24} {v:<8} {:<10} {}", l.name, mark, l.description);
                    if let Some(why) = l.why_not {
                        println!("  {:<24} can't be installed: {why}", "");
                    }
                }
            }
        }
        PluginCmd::Install { spec, allow_hooks } => {
            let r = store.install(spec, cwd, *allow_hooks)?;
            print_report(&r, "Installed");
        }
        PluginCmd::Uninstall { plugin } => println!("Removed {}.", store.uninstall(plugin)?),
        PluginCmd::Update { plugin } => {
            let ids: Vec<String> = match plugin {
                Some(p) => vec![p.clone()],
                None => store.installed()?.into_iter().map(|r| r.id).collect(),
            };
            let mut failed = 0;
            for id in ids {
                match store.update(&id, cwd) {
                    Ok(r) if r.changed => print_report(&r, "Updated"),
                    Ok(r) => println!("{} is up to date.", r.id),
                    Err(e) => {
                        failed += 1;
                        eprintln!("{id}: {e:#}");
                    }
                }
            }
            return Ok(if failed > 0 { 1 } else { 0 });
        }
        PluginCmd::Enable { plugin } => println!("{} is on for new sessions.", store.set_enabled(plugin, true)?.id()),
        PluginCmd::Disable { plugin } => println!("{} is off for new sessions.", store.set_enabled(plugin, false)?.id()),
        PluginCmd::Hooks { plugin, allow, deny } => {
            let rec = store.find_installed(plugin)?;
            let row = store.installed()?.into_iter().find(|r| r.id == rec.id()).expect("installed");
            let hooks = row.summary.as_ref().map(|s| s.hooks.clone()).unwrap_or_default();
            if hooks.is_empty() {
                println!("{} has no hooks Leeway runs.", row.id);
                return Ok(0);
            }
            println!("{}'s hooks run these commands on your computer:", row.id);
            for h in &hooks {
                println!("  {h}");
            }
            if *allow {
                store.allow_hooks(plugin, true)?;
                println!("Allowed. New sessions run them; an update that changes them turns them off again.");
            } else if *deny {
                store.allow_hooks(plugin, false)?;
                println!("They are off.");
            } else if row.hooks_allowed {
                println!("They are allowed. --deny turns them off.");
            } else {
                println!("They are off. --allow lets them run.");
            }
        }
        PluginCmd::Show { plugin } => {
            let rec = store.find_installed(plugin)?;
            let row = store.installed()?.into_iter().find(|r| r.id == rec.id()).expect("installed");
            row_line(&row);
            println!("  from {}", row.source);
            println!("  in {}", row.dir);
            if let Some(s) = &row.summary {
                print_summary(s, "  ");
            }
        }
    }
    Ok(0)
}
