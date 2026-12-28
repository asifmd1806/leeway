//! Reading a plugin folder into the parts a session uses.
//!
//! A plugin is a folder with a `plugin.json` at its root. Its keys are those of a plugin folder (see
//! [`leeway_core::manifest`]): `name`, `version`, `description`, `tools`, `skills`, `hooks`, `mcp_servers` and
//! `instructions`. Beside it Leeway reads:
//!
//! * `commands/*.md`: prompts the person runs as `/plugin:name arguments`. Each is a skill named `plugin:name`; the
//!   model reads the file and gets the arguments with it.
//! * `agents/*.md`: roles for a subagent. Each is a skill named `plugin:name`, which the model reads to take on the
//!   role when a task matches.
//! * `hooks/hooks.json`: event hooks (`{"hooks": {"PreToolUse": [...]}}`), run with the input, matchers and exit
//!   codes described in [`crate::hooks`]. Event names under `hooks` in `plugin.json` are read the same way, beside
//!   the older `pre_tool`, `post_tool`, `post_turn` and `on_session_start` keys. They run unless the person turns
//!   them off.
//!
//! A marketplace entry describes a plugin whose folder has no `plugin.json`. Hooks Leeway doesn't run, and names
//! that clash, are listed in [`Bundle::notes`].

use crate::hooks::{read_rules, HookRule, LEEWAY_HOOK_KEYS};
use crate::util::read_json;
use leeway_core::hooks::HookListing;
use leeway_core::manifest::DirPlugin;
use leeway_core::skills::front_matter;
use serde::Serialize;
use serde_json::Value;
use std::path::{Path, PathBuf};

/// What a skill file came from in its plugin.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Command,
    Agent,
}

/// A file the model is told about: a command or an agent.
#[derive(Clone, Debug, Serialize)]
pub struct SkillFile {
    /// The name within the plugin; Leeway lists it as `plugin:name`.
    pub name: String,
    pub kind: Kind,
    pub description: String,
    pub path: PathBuf,
    /// False when the file says `disable-model-invocation: true`: the person can run it, the model is not offered it.
    pub model_invocation: bool,
}

/// Something in the plugin that Leeway does not load, and why.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Note {
    pub part: String,
    pub detail: String,
}

/// A plugin folder, read.
#[derive(Clone, Debug)]
pub struct Bundle {
    pub name: String,
    pub version: Option<String>,
    pub description: String,
    pub dir: PathBuf,
    /// Its commands and agents.
    pub skills: Vec<SkillFile>,
    /// MCP servers in Leeway's `mcp_servers` form, before variables are filled in.
    pub mcp_servers: serde_json::Map<String, Value>,
    /// Its event hooks.
    pub hooks: Vec<HookRule>,
    /// Hooks in its files that Leeway doesn't run, each with why.
    pub skipped_hooks: Vec<HookListing>,
    pub notes: Vec<Note>,
    /// `plugin.json` (or the marketplace entry standing in for it): tools, older hook keys, skills, instructions.
    pub manifest: DirPlugin,
}

/// What a bundle offers, for listings and install reports.
#[derive(Clone, Debug, Serialize)]
pub struct Summary {
    pub name: String,
    pub version: Option<String>,
    pub description: String,
    pub skills: Vec<String>,
    pub commands: Vec<String>,
    pub agents: Vec<String>,
    pub mcp_servers: Vec<String>,
    /// Each hook: its event, matcher and command, so the person sees what runs.
    pub hooks: Vec<String>,
    pub tools: Vec<String>,
    pub instructions: Vec<String>,
    pub notes: Vec<Note>,
}

fn note(notes: &mut Vec<Note>, part: &str, detail: impl Into<String>) {
    let n = Note { part: part.to_string(), detail: detail.into() };
    if !notes.contains(&n) {
        notes.push(n);
    }
}

fn strings(v: &Value) -> Vec<String> {
    match v {
        Value::String(s) => vec![s.clone()],
        Value::Array(a) => a.iter().filter_map(Value::as_str).map(str::to_string).collect(),
        _ => vec![],
    }
}

impl Bundle {
    /// Read the plugin in `dir`. `entry` is its marketplace entry, when it came from one: its name wins, and when
    /// the folder has no `plugin.json` the entry describes the plugin.
    pub fn read(dir: &Path, entry: Option<&Value>) -> anyhow::Result<Bundle> {
        let file = dir.join("plugin.json");
        let manifest = if file.is_file() {
            DirPlugin::load(dir)?
        } else if let Some(e) = entry {
            DirPlugin::from_value(dir, e.clone())?
        } else {
            anyhow::bail!("{} is not a plugin: it has no plugin.json", dir.display())
        };
        // Do not accept a bundle whose manifest will fail registry registration.
        // Check manifest-owned paths before the summary or registry reads their files.
        manifest.validate()?;
        let entry_name = entry.and_then(|e| e.get("name")).and_then(Value::as_str);
        let version = manifest
            .manifest
            .get("version")
            .or_else(|| entry.and_then(|e| e.get("version")))
            .and_then(Value::as_str)
            .map(str::to_string);
        let mut b = Bundle {
            name: entry_name.unwrap_or(&manifest.name).to_string(),
            version,
            description: manifest.description.clone(),
            dir: dir.to_path_buf(),
            skills: vec![],
            mcp_servers: manifest.mcp_servers(),
            hooks: vec![],
            skipped_hooks: vec![],
            notes: vec![],
            manifest,
        };
        if b.description.is_empty() {
            b.description = entry.and_then(|e| e.get("description")).and_then(Value::as_str).unwrap_or("").to_string();
        }
        for (folder, kind) in [("commands", Kind::Command), ("agents", Kind::Agent)] {
            let d = b.dir.join(folder);
            if d.is_dir() {
                b.add_md_tree(&d, kind);
            }
        }
        let hooks_file = b.dir.join("hooks/hooks.json");
        if hooks_file.is_file() {
            b.add_hooks_file(&hooks_file);
        }
        if let Some(h) = b.manifest.manifest.get("hooks").and_then(Value::as_object) {
            let events: serde_json::Map<String, Value> = h
                .iter()
                .filter(|(k, _)| !LEEWAY_HOOK_KEYS.contains(&k.as_str()))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            if !events.is_empty() {
                b.add_hooks_value(&Value::Object(events));
            }
        }
        b.skills.sort_by(|a, c| (a.kind as u8, &a.name).cmp(&(c.kind as u8, &c.name)));
        // An agent with the name of a command gives way to the command.
        let mut seen = std::collections::BTreeSet::new();
        let mut kept = vec![];
        for s in std::mem::take(&mut b.skills) {
            if seen.insert(s.name.clone()) {
                kept.push(s);
            } else {
                note(
                    &mut b.notes,
                    "skills",
                    format!("{} {:?} has the name of a command; the command is kept", kind_word(s.kind), s.name),
                );
            }
        }
        b.skills = kept;
        Ok(b)
    }

    /// Markdown files under `p` (or `p` itself), as commands or agents.
    fn add_md_tree(&mut self, p: &Path, kind: Kind) {
        if p.is_file() {
            self.add_md(p, kind, None, None);
            return;
        }
        let mut files = vec![];
        collect_md(p, &mut files, 0);
        files.sort();
        for f in files {
            self.add_md(&f, kind, None, None);
        }
    }

    fn add_md(&mut self, file: &Path, kind: Kind, name: Option<&str>, description: Option<&str>) {
        if file.extension().and_then(|e| e.to_str()) != Some("md") {
            return;
        }
        let Ok(text) = std::fs::read_to_string(file) else { return };
        let meta = front_matter(&text.chars().take(8000).collect::<String>());
        let stem = file.file_stem().and_then(|s| s.to_str()).unwrap_or("").to_string();
        let name = name
            .map(str::to_string)
            .or_else(|| if kind == Kind::Agent { meta.get("name").filter(|s| !s.is_empty()).cloned() } else { None })
            .unwrap_or(stem);
        let mut desc = description.map(str::to_string).unwrap_or_else(|| description_of(&meta, &text));
        if let Some(hint) = meta.get("argument-hint").filter(|h| !h.is_empty()) {
            desc = format!("{desc} (arguments: {hint})");
        }
        if kind == Kind::Agent {
            desc = format!("A role to take on: {desc}");
        }
        let disabled = truthy(meta.get("disable-model-invocation"));
        self.skills.push(SkillFile {
            name,
            kind,
            description: desc,
            path: file.to_path_buf(),
            model_invocation: !disabled,
        });
    }

    fn add_hooks_file(&mut self, p: &Path) {
        match read_json(p) {
            Ok(v) => {
                let inner = v.get("hooks").cloned().unwrap_or(v);
                self.add_hooks_value(&inner);
            }
            Err(e) => note(&mut self.notes, "hooks", e.to_string()),
        }
    }

    /// `{Event: [{matcher, hooks: [{type, command, ...}]}]}`, with or without a `hooks` wrapper.
    fn add_hooks_value(&mut self, v: &Value) {
        let v = match v.get("hooks").and_then(Value::as_object) {
            Some(_)
                if v.as_object()
                    .is_some_and(|o| o.len() <= 2 && o.keys().all(|k| k == "hooks" || k == "description")) =>
            {
                &v["hooks"]
            }
            _ => v,
        };
        let r = read_rules(v);
        self.hooks.extend(r.rules);
        self.skipped_hooks.extend(r.skipped);
        for n in r.notes {
            note(&mut self.notes, "hooks", n);
        }
    }

    /// What the bundle offers.
    pub fn summary(&self) -> Summary {
        let names =
            |k: Kind| self.skills.iter().filter(|s| s.kind == k).map(|s| format!("{}:{}", self.name, s.name)).collect();
        let n = &self.manifest;
        let mut hooks: Vec<String> = vec![];
        for (event, list) in n.manifest.get("hooks").and_then(Value::as_object).into_iter().flatten() {
            if !LEEWAY_HOOK_KEYS.contains(&event.as_str()) {
                continue;
            }
            for c in strings(list).into_iter().chain(
                list.as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|o| o.get("command").and_then(Value::as_str).map(str::to_string)),
            ) {
                hooks.push(format!("{event}: {c}"));
            }
        }
        hooks.extend(self.hooks.iter().map(|h| {
            let m = h
                .matcher
                .as_deref()
                .filter(|m| !m.is_empty() && *m != "*")
                .map(|m| format!(" [{m}]"))
                .unwrap_or_default();
            format!("{}{m}: {}", h.event, h.handler.shown())
        }));
        let tools = n.tools().map(|t| t.iter().map(|t| leeway_core::Tool::spec(t).name).collect()).unwrap_or_default();
        let instructions = n.instructions_file().map(|f| vec![f.display().to_string()]).unwrap_or_default();
        let skills = match n.skills_dir() {
            Some(d) => {
                leeway_core::skills::SkillSource::skills(&leeway_core::skills::DirSkillSource { dirs: vec![d] }, &n.dir)
                    .into_iter()
                    .map(|s| s.name)
                    .collect()
            }
            None => vec![],
        };
        Summary {
            name: self.name.clone(),
            version: self.version.clone(),
            description: self.description.clone(),
            skills,
            commands: names(Kind::Command),
            agents: names(Kind::Agent),
            mcp_servers: self.mcp_servers.keys().cloned().collect(),
            hooks,
            tools,
            instructions,
            notes: self.notes.clone(),
        }
    }

    /// Whether the plugin has hooks that would run.
    pub fn has_hooks(&self) -> bool {
        let older = self
            .manifest
            .manifest
            .get("hooks")
            .and_then(Value::as_object)
            .is_some_and(|o| o.keys().any(|k| LEEWAY_HOOK_KEYS.contains(&k.as_str())));
        older || !self.hooks.is_empty()
    }
}

fn kind_word(k: Kind) -> &'static str {
    match k {
        Kind::Command => "command",
        Kind::Agent => "agent",
    }
}

fn truthy(v: Option<&String>) -> bool {
    v.is_some_and(|v| matches!(v.trim().to_lowercase().as_str(), "true" | "yes" | "1"))
}

fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The front matter's description, or else the first line of text after it.
fn description_of(meta: &std::collections::BTreeMap<String, String>, text: &str) -> String {
    let d = meta.get("description").map(|d| one_line(d)).filter(|d| !d.is_empty());
    let d = d.unwrap_or_else(|| {
        let body = if text.trim_start().starts_with("---") {
            text.trim_start().splitn(3, "---").nth(2).unwrap_or("")
        } else {
            text
        };
        body.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("").trim_start_matches('#').trim().to_string()
    });
    d.chars().take(500).collect()
}

fn collect_md(d: &Path, out: &mut Vec<PathBuf>, depth: usize) {
    if depth > 4 {
        return;
    }
    for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() {
            collect_md(&p, out, depth + 1);
        } else if p.extension().and_then(|x| x.to_str()) == Some("md") {
            out.push(p);
        }
    }
}
