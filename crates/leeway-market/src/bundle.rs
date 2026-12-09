//! Reading a plugin folder in any of the formats Leeway understands, and turning its parts into Leeway's own.
//!
//! | Format | Found by | Parts Leeway loads |
//! |---|---|---|
//! | Claude Code | `.claude-plugin/plugin.json`, or no manifest but `skills/`, `commands/`, `agents/`, `hooks/hooks.json` or `.mcp.json` | skills, commands, agents, hooks, MCP servers |
//! | Codex | `.codex-plugin/plugin.json` | skills, hooks, MCP servers (commands when listed) |
//! | Agent Plugins | a root `plugin.json` whose `$schema` is under `https://agent-plugins.org/` | skills, hooks, MCP servers (`mcp.json`) |
//! | Cursor | `.cursor-plugin/plugin.json` | read like Claude Code |
//! | OpenCode | `opencode.json`, `opencode.jsonc` or a `.opencode/` folder; or an npm package of an OpenCode plugin | skills, commands, agents, MCP servers, instructions |
//! | Leeway | a root `plugin.json` without that `$schema` | everything a Leeway plugin folder has (see [`leeway_core::manifest`]) |
//!
//! What maps to what:
//!
//! * Skills (`SKILL.md` folders) are Leeway skills, named `plugin:skill` as Claude Code names them.
//! * Commands (Markdown prompts the person runs as `/name`) become skills too, named `plugin:command`. Typing
//!   `/plugin:command arguments` in Leeway runs one, as in Claude Code; the model reads the file and gets the
//!   arguments with it.
//! * Agents (Markdown files that give a subagent its role) become skills named `plugin:agent`: Leeway's subagents
//!   take no role file, so the model reads the file and takes on the role itself when a task matches.
//! * Hooks in the Claude Code and Codex `hooks.json` form run with the same input, matchers and exit codes; see
//!   [`crate::hooks`]. They run only after the person allows them.
//! * MCP servers become entries of Leeway's `mcp_servers`.
//! * OpenCode's `instructions` files are sent at the start of a session.
//!
//! Everything else (LSP servers, output styles, themes, monitors, `bin/` programs, user settings, OpenCode's
//! JavaScript plugins and tools, Codex apps, hook events Leeway has no moment for) is listed in [`Bundle::notes`]
//! rather than failing the install.

use crate::hooks::{HookRule, Handler, SUPPORTED_EVENTS};
use crate::util::{inside, read_json, valid_name};
use leeway_core::manifest::DirPlugin;
use leeway_core::skills::front_matter;
use serde::Serialize;
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

/// Which harness a plugin folder was made for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Format {
    Claude,
    Codex,
    AgentPlugins,
    Cursor,
    Opencode,
    Leeway,
}

impl Format {
    pub fn as_str(self) -> &'static str {
        match self {
            Format::Claude => "claude-code",
            Format::Codex => "codex",
            Format::AgentPlugins => "agent-plugins",
            Format::Cursor => "cursor",
            Format::Opencode => "opencode",
            Format::Leeway => "leeway",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Format::Claude => "Claude Code",
            Format::Codex => "Codex",
            Format::AgentPlugins => "Agent Plugins",
            Format::Cursor => "Cursor",
            Format::Opencode => "OpenCode",
            Format::Leeway => "Leeway",
        }
    }
}

/// What a skill file came from in its plugin.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Skill,
    Command,
    Agent,
}

/// A file the model is told about: a skill, a command or an agent.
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
    pub format: Format,
    pub dir: PathBuf,
    pub skills: Vec<SkillFile>,
    /// MCP servers in Leeway's `mcp_servers` form, before variables are filled in.
    pub mcp_servers: Map<String, Value>,
    pub hooks: Vec<HookRule>,
    pub instructions: Vec<PathBuf>,
    pub notes: Vec<Note>,
    /// A Leeway plugin folder, loaded by Leeway's own loader.
    pub native: Option<DirPlugin>,
}

/// What a bundle offers, for listings and install reports.
#[derive(Clone, Debug, Serialize)]
pub struct Summary {
    pub name: String,
    pub version: Option<String>,
    pub description: String,
    pub format: &'static str,
    pub format_label: &'static str,
    pub skills: Vec<String>,
    pub commands: Vec<String>,
    pub agents: Vec<String>,
    pub mcp_servers: Vec<String>,
    /// Each hook: its event, matcher and command, so the person sees what would run before allowing it.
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

/// The plugin manifest paths, in the order they are tried.
const MANIFESTS: &[(&str, Format)] = &[
    (".claude-plugin/plugin.json", Format::Claude),
    (".codex-plugin/plugin.json", Format::Codex),
    (".cursor-plugin/plugin.json", Format::Cursor),
];

fn agent_plugins_schema(v: &Value) -> bool {
    v.get("$schema").and_then(Value::as_str).is_some_and(|s| s.starts_with("https://agent-plugins.org/"))
}

/// Which format the folder is in, and its manifest (when it has one).
pub fn detect(dir: &Path) -> anyhow::Result<(Format, Option<Value>)> {
    for (rel, f) in MANIFESTS {
        let p = dir.join(rel);
        if p.is_file() {
            return Ok((*f, Some(read_json(&p)?)));
        }
    }
    let root = dir.join("plugin.json");
    if root.is_file() {
        let v = read_json(&root)?;
        return Ok((if agent_plugins_schema(&v) { Format::AgentPlugins } else { Format::Leeway }, Some(v)));
    }
    if opencode_config(dir).is_some() || dir.join(".opencode").is_dir() || opencode_package(dir) {
        return Ok((Format::Opencode, None));
    }
    let claude_layout = ["skills", "commands", "agents"].iter().any(|d| dir.join(d).is_dir())
        || dir.join("hooks/hooks.json").is_file()
        || dir.join(".mcp.json").is_file();
    if claude_layout {
        return Ok((Format::Claude, None));
    }
    anyhow::bail!(
        "{} is not a plugin Leeway knows: no .claude-plugin/plugin.json, .codex-plugin/plugin.json, plugin.json, \
         opencode.json or .opencode folder, and no skills, commands or agents folder",
        dir.display()
    )
}

fn opencode_config(dir: &Path) -> Option<PathBuf> {
    for rel in ["opencode.jsonc", "opencode.json", ".opencode/opencode.jsonc", ".opencode/opencode.json"] {
        let p = dir.join(rel);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

/// An npm package written as an OpenCode plugin (it depends on OpenCode's plugin package).
fn opencode_package(dir: &Path) -> bool {
    let Ok(v) = read_json(&dir.join("package.json")) else { return false };
    ["dependencies", "peerDependencies", "devDependencies"].iter().any(|k| {
        v.get(*k).and_then(Value::as_object).is_some_and(|o| o.keys().any(|n| n == "@opencode-ai/plugin" || n == "@opencode/plugin"))
    })
}

impl Bundle {
    /// Read the plugin in `dir`. `entry` is its marketplace entry, when it came from one: its name wins, and when
    /// the folder has no manifest the entry is the manifest (as in Claude Code).
    pub fn read(dir: &Path, entry: Option<&Value>) -> anyhow::Result<Bundle> {
        let (format, manifest) = match detect(dir) {
            Ok(x) => x,
            Err(e) => match entry {
                // A marketplace entry with no manifest in the folder describes the plugin itself.
                Some(_) => (Format::Claude, None),
                None => return Err(e),
            },
        };
        let folder = dir.file_name().and_then(|n| n.to_str()).unwrap_or("plugin").to_string();
        let entry_name = entry.and_then(|e| e.get("name")).and_then(Value::as_str);
        if format == Format::Leeway {
            let native = DirPlugin::load(dir)?;
            let name = entry_name.unwrap_or(&native.name).to_string();
            let mut b = Bundle::empty(name, format, dir);
            b.description = native.description.clone();
            b.version = native.manifest.get("version").and_then(Value::as_str).map(str::to_string);
            b.mcp_servers = native.mcp_servers();
            b.native = Some(native);
            return Ok(b);
        }
        let manifest = merge_entry(manifest, entry);
        let get_str = |k: &str| manifest.get(k).and_then(Value::as_str).map(str::to_string);
        let name = entry_name.map(str::to_string).or_else(|| get_str("name")).unwrap_or(folder);
        if !valid_name(&name) {
            anyhow::bail!("plugin name {name:?} must be letters, digits, ., _ or -");
        }
        let mut b = Bundle::empty(name, format, dir);
        b.version = get_str("version").or_else(|| entry.and_then(|e| e.get("version")).and_then(Value::as_str).map(str::to_string));
        b.description = get_str("description")
            .or_else(|| manifest.pointer("/interface/shortDescription").and_then(Value::as_str).map(str::to_string))
            .unwrap_or_default();
        match format {
            Format::Opencode => b.read_opencode()?,
            _ => b.read_claude_like(&manifest)?,
        }
        b.skills.sort_by(|a, c| a.name.cmp(&c.name));
        // A command or agent with the same name as a skill gives way to the skill.
        let mut seen = std::collections::BTreeSet::new();
        let mut kept = vec![];
        for kind in [Kind::Skill, Kind::Command, Kind::Agent] {
            for s in b.skills.iter().filter(|s| s.kind == kind) {
                if seen.insert(s.name.clone()) {
                    kept.push(s.clone());
                } else {
                    note(&mut b.notes, "skills", format!("{} {:?} has the name of another skill, command or agent; the first is kept", kind_word(kind), s.name));
                }
            }
        }
        b.skills = kept;
        Ok(b)
    }

    fn empty(name: String, format: Format, dir: &Path) -> Bundle {
        Bundle {
            name,
            version: None,
            description: String::new(),
            format,
            dir: dir.to_path_buf(),
            skills: vec![],
            mcp_servers: Map::new(),
            hooks: vec![],
            instructions: vec![],
            notes: vec![],
            native: None,
        }
    }

    fn path(&mut self, part: &str, rel: &str) -> Option<PathBuf> {
        match inside(&self.dir, rel) {
            Some(p) if p.exists() => Some(p),
            Some(_) => {
                note(&mut self.notes, part, format!("{rel} does not exist in the plugin"));
                None
            }
            None => {
                note(&mut self.notes, part, format!("{rel} is outside the plugin folder, so it is not read"));
                None
            }
        }
    }

    /// Claude Code, Codex, Cursor and Agent Plugins folders: the same component fields, with different defaults.
    fn read_claude_like(&mut self, m: &Value) -> anyhow::Result<()> {
        // Skills: the default folder, plus any the manifest adds.
        let mut skill_dirs = vec![];
        if self.dir.join("skills").is_dir() {
            skill_dirs.push(self.dir.join("skills"));
        }
        for rel in m.get("skills").map(strings).unwrap_or_default() {
            if let Some(p) = self.path("skills", &rel) {
                if !skill_dirs.contains(&p) {
                    skill_dirs.push(p);
                }
            }
        }
        for d in skill_dirs {
            self.add_skill_dir(&d);
        }

        // Commands: the manifest's list replaces the default folder.
        match m.get("commands") {
            Some(Value::Object(map)) => {
                for (name, spec) in map {
                    let src = spec.get("source").and_then(Value::as_str).map(str::to_string);
                    match (src, spec.get("content").and_then(Value::as_str)) {
                        (Some(rel), _) => {
                            if let Some(p) = self.path("commands", &rel) {
                                self.add_md(&p, Kind::Command, Some(name), spec.get("description").and_then(Value::as_str));
                            }
                        }
                        (None, Some(content)) => {
                            let body = match spec.get("description").and_then(Value::as_str) {
                                Some(d) => format!("---\ndescription: {}\n---\n{content}", one_line(d)),
                                None => content.to_string(),
                            };
                            if let Some(p) = self.generated(&format!("commands/{name}.md"), &body) {
                                self.add_md(&p, Kind::Command, Some(name), None);
                            }
                        }
                        _ => note(&mut self.notes, "commands", format!("command {name:?} has neither a source nor content")),
                    }
                }
            }
            Some(v) => {
                for rel in strings(v) {
                    if let Some(p) = self.path("commands", &rel) {
                        self.add_md_tree(&p, Kind::Command);
                    }
                }
            }
            None => {
                let d = self.dir.join("commands");
                if d.is_dir() {
                    self.add_md_tree(&d, Kind::Command);
                }
            }
        }

        // Agents: the manifest's files replace the default folder.
        match m.get("agents") {
            Some(v) => {
                for rel in strings(v) {
                    if let Some(p) = self.path("agents", &rel) {
                        self.add_md_tree(&p, Kind::Agent);
                    }
                }
            }
            None => {
                let d = self.dir.join("agents");
                if d.is_dir() {
                    self.add_md_tree(&d, Kind::Agent);
                }
            }
        }

        // Hooks: the default file, merged with the manifest's.
        let default_hooks = self.dir.join("hooks/hooks.json");
        if default_hooks.is_file() {
            self.add_hooks_file(&default_hooks);
        }
        let mut hook_values = vec![];
        if let Some(h) = m.get("hooks") {
            match h {
                Value::Array(a) => hook_values.extend(a.iter().cloned()),
                other => hook_values.push(other.clone()),
            }
        }
        for h in hook_values {
            match h {
                Value::String(rel) => {
                    if let Some(p) = self.path("hooks", &rel) {
                        if p != default_hooks {
                            self.add_hooks_file(&p);
                        }
                    }
                }
                Value::Object(_) => self.add_hooks_value(&h),
                _ => {}
            }
        }

        // MCP servers: the default file, merged with the manifest's; a later name wins.
        for rel in [".mcp.json", "mcp.json"] {
            let p = self.dir.join(rel);
            if p.is_file() {
                self.add_mcp_file(&p);
                break;
            }
        }
        let mut mcp_values = vec![];
        if let Some(v) = m.get("mcpServers") {
            match v {
                Value::Array(a) => mcp_values.extend(a.iter().cloned()),
                other => mcp_values.push(other.clone()),
            }
        }
        for v in mcp_values {
            match v {
                Value::String(s) if s.starts_with("https://") || s.ends_with(".mcpb") || s.ends_with(".dxt") => {
                    note(&mut self.notes, "mcpServers", format!("{s}: MCP bundles (.mcpb, .dxt) are not supported"));
                }
                Value::String(rel) => {
                    if let Some(p) = self.path("mcpServers", &rel) {
                        self.add_mcp_file(&p);
                    }
                }
                Value::Object(o) => {
                    let servers = o.get("mcpServers").and_then(Value::as_object).cloned().unwrap_or(o);
                    self.add_mcp_servers(&servers);
                }
                _ => {}
            }
        }

        // Parts Leeway has no place for.
        let unsupported: &[(&str, &str, &str)] = &[
            ("lspServers", ".lsp.json", "language servers are not used by Leeway"),
            ("outputStyles", "output-styles", "output styles are not supported"),
            ("workflows", "workflows", "workflows are not supported"),
            ("apps", ".app.json", "Codex apps (ChatGPT connectors) are not supported"),
            ("monitors", "monitors", "monitors are not supported"),
            ("themes", "themes", "themes are not supported"),
        ];
        for (key, default, why) in unsupported {
            let in_manifest = m.get(*key).is_some() || m.pointer(&format!("/experimental/{key}")).is_some();
            if in_manifest || self.dir.join(default).exists() {
                note(&mut self.notes, key, *why);
            }
        }
        if self.dir.join("bin").is_dir() {
            note(&mut self.notes, "bin", "programs in bin/ are not put on the PATH; the model can run them by their full path");
        }
        if m.get("userConfig").and_then(Value::as_object).is_some_and(|o| !o.is_empty()) {
            note(&mut self.notes, "userConfig", "settings the plugin asks for at install are not asked; ${user_config.*} stays unfilled");
        }
        if m.get("dependencies").and_then(Value::as_array).is_some_and(|a| !a.is_empty()) {
            note(&mut self.notes, "dependencies", "plugins this one depends on are not installed with it; install them yourself");
        }
        if m.get("channels").and_then(Value::as_array).is_some_and(|a| !a.is_empty()) {
            note(&mut self.notes, "channels", "channels are not supported");
        }
        Ok(())
    }

    /// OpenCode: a config file and a `.opencode` folder (or the folder itself laid out like one).
    fn read_opencode(&mut self) -> anyhow::Result<()> {
        let config = match opencode_config(&self.dir) {
            Some(p) => read_json(&p)?,
            None => json!({}),
        };
        if self.description.is_empty() {
            if let Ok(pkg) = read_json(&self.dir.join("package.json")) {
                self.description = pkg.get("description").and_then(Value::as_str).unwrap_or("").to_string();
                if self.version.is_none() {
                    self.version = pkg.get("version").and_then(Value::as_str).map(str::to_string);
                }
            }
        }
        let base = if self.dir.join(".opencode").is_dir() { self.dir.join(".opencode") } else { self.dir.clone() };
        let sub = |names: &[&str]| names.iter().map(|n| base.join(n)).find(|p| p.is_dir());

        if let Some(d) = sub(&["skills", "skill"]) {
            self.add_skill_dir(&d);
        }
        for rel in config.get("skills").map(strings).unwrap_or_default() {
            if rel.starts_with("http://") || rel.starts_with("https://") {
                note(&mut self.notes, "skills", format!("{rel}: skills from a web address are not fetched"));
            } else if let Some(p) = self.path("skills", &rel) {
                self.add_skill_dir(&p);
            }
        }
        if let Some(d) = sub(&["commands", "command"]) {
            self.add_md_tree(&d, Kind::Command);
        }
        for key in ["command", "commands"] {
            for (name, spec) in config.get(key).and_then(Value::as_object).cloned().unwrap_or_default() {
                let Some(template) = spec.get("template").and_then(Value::as_str) else { continue };
                let mut body = String::from("---\n");
                if let Some(d) = spec.get("description").and_then(Value::as_str) {
                    body.push_str(&format!("description: {}\n", one_line(d)));
                }
                body.push_str("---\n");
                body.push_str(template);
                if let Some(p) = self.generated(&format!("commands/{name}.md"), &body) {
                    self.add_md(&p, Kind::Command, Some(&name), None);
                }
            }
        }
        for names in [&["agents", "agent"][..], &["modes", "mode"][..]] {
            if let Some(d) = sub(names) {
                self.add_md_tree(&d, Kind::Agent);
            }
        }
        for key in ["agent", "agents"] {
            for (name, spec) in config.get(key).and_then(Value::as_object).cloned().unwrap_or_default() {
                let prompt = spec.get("prompt").or_else(|| spec.get("system")).and_then(Value::as_str);
                let Some(prompt) = prompt else { continue };
                let prompt = match prompt.strip_prefix("{file:").and_then(|s| s.strip_suffix('}')) {
                    Some(rel) => match inside(&self.dir, rel).and_then(|p| std::fs::read_to_string(p).ok()) {
                        Some(t) => t,
                        None => continue,
                    },
                    None => prompt.to_string(),
                };
                let desc = spec.get("description").and_then(Value::as_str).unwrap_or("");
                let body = format!("---\nname: {name}\ndescription: {}\n---\n{prompt}", one_line(desc));
                if let Some(p) = self.generated(&format!("agents/{name}.md"), &body) {
                    self.add_md(&p, Kind::Agent, Some(&name), None);
                }
            }
        }

        // MCP servers: V1 `mcp: {name: {...}}`, V2 `mcp: {servers: {...}}`.
        let mcp = config.get("mcp").and_then(Value::as_object).cloned().unwrap_or_default();
        let servers = match mcp.get("servers").and_then(Value::as_object) {
            Some(s) => s.clone(),
            None => mcp,
        };
        for (name, spec) in servers {
            match opencode_mcp(&spec) {
                Ok(v) => {
                    self.mcp_servers.insert(name, v);
                }
                Err(why) => note(&mut self.notes, "mcp", format!("{name}: {why}")),
            }
        }

        for rel in config.get("instructions").map(strings).unwrap_or_default() {
            if rel.contains('*') || rel.starts_with("http") {
                note(&mut self.notes, "instructions", format!("{rel}: globs and web addresses are not read"));
            } else if let Some(p) = self.path("instructions", &rel) {
                if p.is_file() {
                    self.instructions.push(p);
                }
            }
        }

        // JavaScript and TypeScript: OpenCode runs these in its own runtime; Leeway does not.
        let mut code = vec![];
        for names in [&["plugins", "plugin"][..], &["tools", "tool"][..]] {
            if let Some(d) = sub(names) {
                for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
                    code.push(format!("{}/{}", d.file_name().and_then(|n| n.to_str()).unwrap_or(""), e.file_name().to_string_lossy()));
                }
            }
        }
        for key in ["plugin", "plugins"] {
            for p in config.get(key).map(|v| match v {
                Value::Array(a) => a.iter().filter_map(|x| x.as_str().or_else(|| x.get("package").and_then(Value::as_str))).map(str::to_string).collect(),
                other => strings(other),
            }).unwrap_or_default() {
                code.push(p);
            }
        }
        if opencode_package(&self.dir) {
            code.push(format!("the package {}", self.name));
        }
        if !code.is_empty() {
            code.sort();
            note(
                &mut self.notes,
                "plugins",
                format!(
                    "OpenCode JavaScript/TypeScript plugin code needs OpenCode's own runtime, which Leeway does not run: {}",
                    code.join(", ")
                ),
            );
        }
        if config.get("permission").or_else(|| config.get("permissions")).is_some() {
            note(&mut self.notes, "permissions", "OpenCode permission rules are not applied");
        }
        Ok(())
    }

    /// Write a file Leeway made from the plugin's settings (an inline command, say) under `.leeway-generated/`.
    fn generated(&mut self, rel: &str, body: &str) -> Option<PathBuf> {
        let safe: String = rel.chars().map(|c| if c.is_ascii_alphanumeric() || "/._-".contains(c) { c } else { '-' }).collect();
        let p = inside(&self.dir.join(".leeway-generated"), &safe)?;
        if std::fs::read_to_string(&p).ok().as_deref() != Some(body) {
            if let Some(parent) = p.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            if let Err(e) = std::fs::write(&p, body) {
                note(&mut self.notes, "files", format!("could not write {}: {e}", p.display()));
                return None;
            }
        }
        Some(p)
    }

    /// A folder that is a skill (has `SKILL.md`), or holds skill folders.
    fn add_skill_dir(&mut self, d: &Path) {
        if d.join("SKILL.md").is_file() {
            self.add_skill(&d.join("SKILL.md"));
            return;
        }
        let mut found: Vec<PathBuf> = std::fs::read_dir(d)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path().join("SKILL.md"))
            .filter(|p| p.is_file())
            .collect();
        found.sort();
        for f in found {
            self.add_skill(&f);
        }
    }

    fn add_skill(&mut self, file: &Path) {
        let Ok(text) = std::fs::read_to_string(file) else { return };
        let meta = front_matter(&text.chars().take(8000).collect::<String>());
        let dir_name = file.parent().and_then(|p| p.file_name()).map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
        let name = meta.get("name").filter(|s| !s.is_empty()).cloned().unwrap_or(dir_name);
        let disabled = truthy(meta.get("disable-model-invocation"));
        let description = description_of(&meta, &text);
        self.skills.push(SkillFile { name, kind: Kind::Skill, description, path: file.to_path_buf(), model_invocation: !disabled });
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
        self.skills.push(SkillFile { name, kind, description: desc, path: file.to_path_buf(), model_invocation: !disabled });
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
            Some(_) if v.as_object().is_some_and(|o| o.len() <= 2 && o.keys().all(|k| k == "hooks" || k == "description")) => &v["hooks"],
            _ => v,
        };
        let Some(events) = v.as_object() else { return };
        for (event, groups) in events {
            if event == "description" {
                continue;
            }
            let supported = SUPPORTED_EVENTS.contains(&event.as_str());
            for group in groups.as_array().into_iter().flatten() {
                let matcher = group.get("matcher").and_then(Value::as_str).map(str::to_string);
                for h in group.get("hooks").and_then(Value::as_array).into_iter().flatten() {
                    let ty = h.get("type").and_then(Value::as_str).unwrap_or("command");
                    let shown = h.get("command").and_then(Value::as_str).unwrap_or(ty);
                    if !supported {
                        note(&mut self.notes, "hooks", format!("{event} hook ({shown}) is not run: Leeway has no {event} moment"));
                        continue;
                    }
                    if ty != "command" {
                        note(&mut self.notes, "hooks", format!("{event} hook of type {ty} is not run: only command hooks are"));
                        continue;
                    }
                    let command = h.get("command").and_then(Value::as_str).unwrap_or("").trim().to_string();
                    if command.is_empty() {
                        continue;
                    }
                    let args = h.get("args").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect());
                    let timeout_s = h.get("timeout").and_then(Value::as_f64).unwrap_or(60.0).clamp(1.0, 600.0);
                    if h.get("async").and_then(Value::as_bool) == Some(true) {
                        note(&mut self.notes, "hooks", format!("{event} hook ({command}) asks to run in the background; Leeway waits for it"));
                    }
                    self.hooks.push(HookRule {
                        event: event.clone(),
                        matcher: matcher.clone(),
                        handler: Handler {
                            command,
                            args,
                            command_windows: h.get("commandWindows").and_then(Value::as_str).map(str::to_string),
                            timeout_s,
                        },
                    });
                }
            }
        }
    }

    fn add_mcp_file(&mut self, p: &Path) {
        match read_json(p) {
            Ok(v) => {
                let servers = v.get("mcpServers").and_then(Value::as_object).cloned().or_else(|| v.as_object().cloned()).unwrap_or_default();
                self.add_mcp_servers(&servers);
            }
            Err(e) => note(&mut self.notes, "mcpServers", e.to_string()),
        }
    }

    fn add_mcp_servers(&mut self, servers: &Map<String, Value>) {
        for (name, spec) in servers {
            match standard_mcp(spec) {
                Ok((v, warning)) => {
                    if let Some(w) = warning {
                        note(&mut self.notes, "mcpServers", format!("{name}: {w}"));
                    }
                    self.mcp_servers.insert(name.clone(), v);
                }
                Err(why) => note(&mut self.notes, "mcpServers", format!("{name}: {why}")),
            }
        }
    }

    /// What the bundle offers.
    pub fn summary(&self) -> Summary {
        let names = |k: Kind| self.skills.iter().filter(|s| s.kind == k).map(|s| format!("{}:{}", self.name, s.name)).collect();
        let (mut tools, mut instructions, mut skills) = (vec![], vec![], names(Kind::Skill));
        let mut hooks: Vec<String> = self
            .hooks
            .iter()
            .map(|h| {
                let m = h.matcher.as_deref().filter(|m| !m.is_empty() && *m != "*").map(|m| format!(" [{m}]")).unwrap_or_default();
                format!("{}{m}: {}", h.event, h.handler.shown())
            })
            .collect();
        if let Some(n) = &self.native {
            tools = n.tools().map(|t| t.iter().map(|t| leeway_core::Tool::spec(t).name).collect()).unwrap_or_default();
            for (event, list) in n.manifest.get("hooks").and_then(Value::as_object).into_iter().flatten() {
                for c in strings(list).into_iter().chain(list.as_array().into_iter().flatten().filter_map(|o| o.get("command").and_then(Value::as_str).map(str::to_string))) {
                    hooks.push(format!("{event}: {c}"));
                }
            }
            if let Some(f) = n.instructions_file() {
                instructions.push(f.display().to_string());
            }
            let src = leeway_core::skills::DirSkillSource { dirs: vec![n.dir.join(n.manifest.get("skills").and_then(Value::as_str).unwrap_or("skills").trim_start_matches("./"))] };
            skills = leeway_core::skills::SkillSource::skills(&src, &n.dir).into_iter().map(|s| s.name).collect();
        }
        instructions.extend(self.instructions.iter().map(|p| p.display().to_string()));
        Summary {
            name: self.name.clone(),
            version: self.version.clone(),
            description: self.description.clone(),
            format: self.format.as_str(),
            format_label: self.format.label(),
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

    /// Whether the plugin has hooks that would run, which the person must allow first.
    pub fn has_hooks(&self) -> bool {
        match &self.native {
            Some(n) => n.manifest.get("hooks").and_then(Value::as_object).is_some_and(|o| !o.is_empty()),
            None => !self.hooks.is_empty(),
        }
    }

    /// A fingerprint of the hooks: their commands, plus the contents of the plugin's files those commands name and
    /// of its `hooks/` and `scripts/` folders. An update that changes any of these asks again before hooks run.
    pub fn hooks_fingerprint(&self) -> String {
        if !self.has_hooks() {
            return String::new();
        }
        let rules = match &self.native {
            Some(n) => n.manifest.get("hooks").map(Value::to_string).unwrap_or_default(),
            None => self.hooks.iter().map(|h| format!("{}|{:?}|{}|{:?}", h.event, h.matcher, h.handler.command, h.handler.args)).collect::<Vec<_>>().join("\n"),
        };
        let mut files = vec![];
        for d in ["hooks", "scripts"] {
            collect_files(&self.dir.join(d), &mut files, 0);
        }
        // Words in the commands that name a file in the plugin: ./x, ${CLAUDE_PLUGIN_ROOT}/x and the like.
        let roots = ["${CLAUDE_PLUGIN_ROOT}/", "${PLUGIN_ROOT}/", "${LEEWAY_PLUGIN_DIR}/", "./"];
        for word in rules.split(|c: char| c.is_whitespace() || c == '"' || c == '\'' || c == ',' || c == '[' || c == ']') {
            for r in roots {
                if let Some(rel) = word.strip_prefix(r) {
                    if let Some(p) = inside(&self.dir, rel).filter(|p| p.is_file()) {
                        files.push(p);
                    }
                }
            }
        }
        files.sort();
        files.dedup();
        let mut all = rules.into_bytes();
        for f in files {
            all.extend_from_slice(f.strip_prefix(&self.dir).unwrap_or(&f).to_string_lossy().as_bytes());
            all.extend_from_slice(&std::fs::read(&f).unwrap_or_default());
        }
        crate::fetch::sha256_hex(&all)
    }
}

fn kind_word(k: Kind) -> &'static str {
    match k {
        Kind::Skill => "skill",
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

fn collect_files(d: &Path, out: &mut Vec<PathBuf>, depth: usize) {
    if depth > 6 || !d.is_dir() {
        return;
    }
    for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() {
            collect_files(&p, out, depth + 1);
        } else if p.is_file() {
            out.push(p);
        }
    }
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

/// A marketplace entry over the folder's own manifest. With no manifest, the entry is the manifest; with one, the
/// entry's component paths are added to the manifest's.
fn merge_entry(manifest: Option<Value>, entry: Option<&Value>) -> Value {
    let Some(entry) = entry else { return manifest.unwrap_or_else(|| json!({})) };
    let Some(mut m) = manifest else { return entry.clone() };
    for key in ["commands", "agents", "skills"] {
        let add = entry.get(key).map(strings).unwrap_or_default();
        if add.is_empty() {
            continue;
        }
        let mut all = m.get(key).map(strings).unwrap_or_default();
        all.extend(add);
        m[key] = json!(all);
    }
    for key in ["hooks", "mcpServers"] {
        if let Some(v) = entry.get(key) {
            let mut list = match m.get(key) {
                Some(Value::Array(a)) => a.clone(),
                Some(other) => vec![other.clone()],
                None => vec![],
            };
            list.push(v.clone());
            m[key] = Value::Array(list);
        }
    }
    m
}

/// A Claude Code or Codex MCP server, in Leeway's form. Returns a warning to show alongside it, if any.
pub fn standard_mcp(spec: &Value) -> Result<(Value, Option<String>), String> {
    let mut out = Map::new();
    let mut warning = None;
    let ty = spec.get("type").and_then(Value::as_str).unwrap_or("");
    if let Some(cmd) = spec.get("command").and_then(Value::as_str) {
        out.insert("command".into(), json!(cmd));
        if let Some(a) = spec.get("args") {
            out.insert("args".into(), a.clone());
        }
        let mut env = spec.get("env").and_then(Value::as_object).cloned().unwrap_or_default();
        // Codex: names of variables to pass through from the environment.
        for name in spec.get("env_vars").map(strings).unwrap_or_default() {
            env.entry(name.clone()).or_insert(json!(format!("${{{name}}}")));
        }
        if !env.is_empty() {
            out.insert("env".into(), Value::Object(env));
        }
        if let Some(c) = spec.get("cwd") {
            out.insert("cwd".into(), c.clone());
        }
    } else if let Some(url) = spec.get("url").and_then(Value::as_str) {
        match ty {
            "ws" => return Err("WebSocket MCP servers are not supported".into()),
            "sse" => warning = Some("an SSE server; Leeway speaks Streamable HTTP, which most SSE servers also answer".to_string()),
            _ => {}
        }
        out.insert("url".into(), json!(url));
        let headers = spec.get("headers").or_else(|| spec.get("http_headers"));
        let mut h = headers.and_then(Value::as_object).cloned().unwrap_or_default();
        for (k, var) in spec.get("env_http_headers").and_then(Value::as_object).into_iter().flatten() {
            if let Some(var) = var.as_str() {
                h.insert(k.clone(), json!(format!("${{{var}}}")));
            }
        }
        if !h.is_empty() {
            out.insert("headers".into(), Value::Object(h));
        }
        if let Some(b) = spec.get("bearer_token_env_var") {
            out.insert("bearer_token_env_var".into(), b.clone());
        }
        if spec.get("headersHelper").is_some() {
            warning = Some("its headersHelper program is not run".to_string());
        }
    } else {
        return Err("needs a command or a url".into());
    }
    if let Some(t) = spec.get("startup_timeout_sec").and_then(Value::as_f64) {
        out.insert("startup_timeout_s".into(), json!(t));
    }
    if let Some(t) = spec.get("tool_timeout_sec").and_then(Value::as_f64) {
        out.insert("tool_timeout_s".into(), json!(t));
    }
    if let Some(t) = spec.get("enabled_tools") {
        out.insert("tools".into(), t.clone());
    }
    if spec.get("enabled").and_then(Value::as_bool) == Some(false) || spec.get("disabled").and_then(Value::as_bool) == Some(true) {
        out.insert("enabled".into(), json!(false));
    }
    Ok((Value::Object(out), warning))
}

/// An OpenCode MCP server (`type` local with a `command` list, or remote with a `url`), in Leeway's form.
pub fn opencode_mcp(spec: &Value) -> Result<Value, String> {
    let mut out = Map::new();
    match spec.get("type").and_then(Value::as_str).unwrap_or(if spec.get("url").is_some() { "remote" } else { "local" }) {
        "local" => {
            let parts: Vec<String> = match spec.get("command") {
                Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).map(str::to_string).collect(),
                Some(Value::String(s)) => vec![s.clone()],
                _ => vec![],
            };
            let Some((cmd, args)) = parts.split_first() else { return Err("needs a command".into()) };
            out.insert("command".into(), json!(cmd));
            if !args.is_empty() {
                out.insert("args".into(), json!(args));
            }
            if let Some(e) = spec.get("environment").or_else(|| spec.get("env")) {
                out.insert("env".into(), e.clone());
            }
            if let Some(c) = spec.get("cwd") {
                out.insert("cwd".into(), c.clone());
            }
        }
        "remote" => {
            let Some(url) = spec.get("url").and_then(Value::as_str) else { return Err("needs a url".into()) };
            out.insert("url".into(), json!(url));
            if let Some(h) = spec.get("headers") {
                out.insert("headers".into(), h.clone());
            }
            match spec.get("oauth") {
                Some(Value::Bool(false)) => {
                    out.insert("auth".into(), json!("none"));
                }
                Some(Value::Object(o)) => {
                    let mut oauth = Map::new();
                    for (from, to) in [("client_id", "client_id"), ("clientId", "client_id"), ("client_secret", "client_secret"), ("clientSecret", "client_secret"), ("scope", "scope")] {
                        if let Some(v) = o.get(from) {
                            oauth.insert(to.into(), v.clone());
                        }
                    }
                    out.insert("oauth".into(), Value::Object(oauth));
                }
                _ => {}
            }
        }
        other => return Err(format!("type {other:?} is not local or remote")),
    }
    if spec.get("enabled").and_then(Value::as_bool) == Some(false) || spec.get("disabled").and_then(Value::as_bool) == Some(true) {
        out.insert("enabled".into(), json!(false));
    }
    if let Some(t) = spec.get("timeout") {
        match t {
            Value::Number(n) => {
                out.insert("startup_timeout_s".into(), json!(n.as_f64().unwrap_or(5000.0) / 1000.0));
            }
            Value::Object(o) => {
                if let Some(s) = o.get("startup").and_then(Value::as_f64) {
                    out.insert("startup_timeout_s".into(), json!(s / 1000.0));
                }
                if let Some(s) = o.get("execution").and_then(Value::as_f64) {
                    out.insert("tool_timeout_s".into(), json!(s / 1000.0));
                }
            }
            _ => {}
        }
    }
    Ok(Value::Object(out))
}
