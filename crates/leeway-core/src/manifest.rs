//! Plugins loaded at run time from folders, with no rebuild. A folder `~/.leeway/plugins/NAME/` with a
//! `plugin.json` is a plugin; it is used once enabled by name (`"plugins": ["NAME"]` in config.json, or
//! `--plugin NAME`). It can add command tools, skills, hooks and MCP servers:
//!
//! ```json
//! {
//!   "name": "tickets",
//!   "description": "Search and open tickets",
//!   "tools": [{
//!     "name": "ticket_search",
//!     "description": "Search tickets by text.",
//!     "parameters": {"type": "object", "properties": {"query": {"type": "string"}}, "required": ["query"]},
//!     "command": ["./search.sh"],
//!     "timeout_s": 60
//!   }],
//!   "skills": "skills",
//!   "hooks": {"post_turn": ["./notify.sh"]},
//!   "mcp_servers": {"tickets": {"command": "./server", "args": ["--stdio"]}}
//! }
//! ```
//!
//! A command tool gets the model's arguments as one JSON object on stdin (and in `LEEWAY_TOOL_ARGS`), runs in the
//! session's working directory with `LEEWAY_PLUGIN_DIR` set, and its stdout and stderr go back to the model. A
//! non-zero exit marks the call as failed. `command` is a list (program and arguments, run directly) or a string
//! (run by the shell). A path that starts with `./` means a file in the plugin's folder, in commands, hooks and
//! MCP servers alike. `skills` is a folder of skills in the plugin (default `skills`, when it exists), and
//! `instructions` a file sent to the model at the start of a session (as `<workbench_instructions>`).
//!
//! A plugin with a `workbench` object is a workbench, installed into `~/.leeway/workbenches/` rather than enabled by
//! name; see the `leeway-workbench` crate.
//!
//! When `load_project_files` is on, `.leeway/plugins/` in the repository is searched too, after the person's own
//! folder, so a project cannot replace a plugin the person installed. Plugins still run only when enabled by name.

use crate::config::Config;
use crate::hooks::CommandHooks;
use crate::plugin::{Plugin, Registry};
use crate::process::{capture, finite_stdin, supervise, Interruption, Retention};
use crate::skills::PluginSkillSource;
use crate::tool::{Tool, ToolContext, ToolSpec};
use crate::util::valid_extension_name;
use serde_json::{json, Map, Value};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// A plugin folder and its parsed `plugin.json`.
#[derive(Clone, Debug)]
pub struct DirPlugin {
    pub name: String,
    pub description: String,
    pub dir: PathBuf,
    pub manifest: Value,
}

/// Where plugin folders are looked for, in order: the person's own, then (when `project`) the repository's.
pub fn plugin_roots(cwd: &Path, project: bool) -> Vec<PathBuf> {
    let mut roots = vec![crate::config::home().join("plugins")];
    if project {
        let cwd = cwd.canonicalize().unwrap_or_else(|_| cwd.to_path_buf());
        let base = crate::skills::git_root(&cwd).unwrap_or(cwd);
        roots.push(base.join(".leeway").join("plugins"));
    }
    roots
}

impl DirPlugin {
    /// Read `dir/plugin.json`.
    pub fn load(dir: &Path) -> anyhow::Result<DirPlugin> {
        let path = dir.join("plugin.json");
        let text = std::fs::read_to_string(&path).map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))?;
        let manifest: Value =
            serde_json::from_str(&text).map_err(|e| anyhow::anyhow!("{}: not valid JSON: {e}", path.display()))?;
        DirPlugin::from_value(dir, manifest).map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))
    }

    /// A plugin in `dir` described by `manifest` (the contents of a `plugin.json`, or a marketplace entry that
    /// stands in for one).
    pub fn from_value(dir: &Path, manifest: Value) -> anyhow::Result<DirPlugin> {
        if !manifest.is_object() {
            anyhow::bail!("must be a JSON object");
        }
        let folder = dir.file_name().and_then(|n| n.to_str()).unwrap_or("").to_string();
        let name = manifest.get("name").and_then(Value::as_str).map(str::to_string).unwrap_or(folder);
        if !valid_extension_name(&name) {
            anyhow::bail!("plugin name {name:?} must be letters, digits, _ or -");
        }
        let description = manifest.get("description").and_then(Value::as_str).unwrap_or("").to_string();
        Ok(DirPlugin { name, description, dir: dir.to_path_buf(), manifest })
    }

    /// Every plugin folder found, the first of each name winning. Unreadable ones come back as errors.
    pub fn list(cwd: &Path, project: bool) -> Vec<Result<DirPlugin, String>> {
        let mut out: Vec<Result<DirPlugin, String>> = vec![];
        let mut seen = std::collections::BTreeSet::new();
        for root in plugin_roots(cwd, project) {
            let Ok(rd) = std::fs::read_dir(&root) else { continue };
            let mut dirs: Vec<PathBuf> =
                rd.filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.join("plugin.json").is_file()).collect();
            dirs.sort();
            for d in dirs {
                match DirPlugin::load(&d) {
                    Ok(p) => {
                        if seen.insert(p.name.clone()) {
                            out.push(Ok(p));
                        }
                    }
                    Err(e) => out.push(Err(e.to_string())),
                }
            }
        }
        out
    }

    /// The plugin enabled as `name`, if a folder has it.
    pub fn find(name: &str, cwd: &Path, project: bool) -> Option<anyhow::Result<DirPlugin>> {
        for root in plugin_roots(cwd, project) {
            let d = root.join(name);
            if d.join("plugin.json").is_file() {
                return Some(DirPlugin::load(&d));
            }
        }
        // A folder whose plugin.json gives another name.
        DirPlugin::list(cwd, project).into_iter().filter_map(Result::ok).find(|p| p.name == name).map(Ok)
    }

    /// `./x` means a file in this plugin's folder.
    pub fn local(&self, s: &str) -> String {
        match s.strip_prefix("./") {
            Some(rest) => self.dir.join(rest).display().to_string(),
            None => s.to_string(),
        }
    }

    /// The same, inside a shell command: the leading `./word` becomes the quoted full path.
    pub fn local_shell(&self, s: &str) -> String {
        let t = s.trim_start();
        match t.strip_prefix("./") {
            Some(rest) => {
                let (word, tail) = rest
                    .split_once(char::is_whitespace)
                    .map(|(w, t)| (w, format!(" {t}")))
                    .unwrap_or((rest, String::new()));
                let full = self.dir.join(word).display().to_string().replace('\'', "'\\''");
                format!("'{full}'{tail}")
            }
            None => s.to_string(),
        }
    }

    /// The plugin's MCP servers, with `./` paths made absolute. Names are kept as given.
    pub fn mcp_servers(&self) -> Map<String, Value> {
        let mut out = Map::new();
        for (name, v) in self.manifest.get("mcp_servers").and_then(Value::as_object).into_iter().flatten() {
            let mut v = v.clone();
            if let Some(c) = v.get("command").and_then(Value::as_str) {
                v["command"] = json!(self.local(c));
            }
            match v.get("cwd").and_then(Value::as_str) {
                Some(c) => v["cwd"] = json!(self.local(c)),
                None if v.get("command").is_some() => v["cwd"] = json!(self.dir.display().to_string()),
                None => {}
            }
            if let Some(args) = v.get("args").and_then(Value::as_array).cloned() {
                v["args"] = Value::Array(
                    args.iter().map(|a| a.as_str().map(|s| json!(self.local(s))).unwrap_or(a.clone())).collect(),
                );
            }
            out.insert(name.clone(), v);
        }
        out
    }

    fn hooks(&self) -> CommandHooks {
        let mut raw = self.manifest.get("hooks").cloned().unwrap_or(Value::Null);
        if let Some(events) = raw.as_object_mut() {
            for list in events.values_mut() {
                let fix = |item: &mut Value| match item {
                    Value::String(s) => *s = self.local_shell(s),
                    Value::Object(o) => {
                        if let Some(Value::String(s)) = o.get_mut("command") {
                            *s = self.local_shell(s);
                        }
                    }
                    _ => {}
                };
                match list {
                    Value::Array(a) => a.iter_mut().for_each(fix),
                    other => fix(other),
                }
            }
        }
        CommandHooks::from_setting(Some(&raw))
    }

    /// The plugin's command tools. A malformed entry is an error naming it.
    pub fn tools(&self) -> anyhow::Result<Vec<CommandTool>> {
        let mut out = vec![];
        let entries = match self.manifest.get("tools") {
            None => return Ok(out),
            Some(v) => v.as_array().ok_or_else(|| anyhow::anyhow!("plugin {}: tools must be an array", self.name))?,
        };
        for (i, t) in entries.iter().enumerate() {
            let at = format!("plugin {}: tools[{i}]", self.name);
            let name = t.get("name").and_then(Value::as_str).ok_or_else(|| anyhow::anyhow!("{at}: needs \"name\""))?;
            if !valid_extension_name(name) {
                anyhow::bail!("{at}: tool name {name:?} must be letters, digits, _ or -");
            }
            let command = match t.get("command") {
                Some(Value::String(s)) if !s.trim().is_empty() => Run::Shell(self.local_shell(s)),
                Some(Value::Array(a)) if !a.is_empty() => {
                    let parts: Option<Vec<String>> = a.iter().map(|x| x.as_str().map(|s| self.local(s))).collect();
                    let parts = parts.ok_or_else(|| anyhow::anyhow!("{at}: \"command\" must be strings"))?;
                    if parts[0].trim().is_empty() {
                        anyhow::bail!("{at}: \"command\" needs a program");
                    }
                    Run::Direct(parts)
                }
                _ => anyhow::bail!("{at}: needs \"command\" (a list, or a shell string)"),
            };
            let mut parameters =
                t.get("parameters").cloned().unwrap_or_else(|| json!({"type": "object", "properties": {}}));
            if !parameters.is_object() {
                anyhow::bail!("{at}: \"parameters\" must be a JSON object");
            }
            if parameters.get("type").is_none() {
                parameters["type"] = json!("object");
            }
            let spec = ToolSpec {
                name: name.to_string(),
                description: t.get("description").and_then(Value::as_str).unwrap_or(name).to_string(),
                parameters,
            };
            let timeout_s = t.get("timeout_s").and_then(Value::as_f64).unwrap_or(120.0).clamp(1.0, 86_400.0);
            out.push(CommandTool { spec, command, plugin_dir: self.dir.clone(), timeout_s });
        }
        Ok(out)
    }

    /// Resolve a manifest-owned resource without letting a relative path or link lead outside the plugin.
    /// This checks files read by the harness, not the arbitrary commands a trusted plugin may run.
    fn resource_path(&self, field: &str, value: &Value, directory: bool) -> anyhow::Result<PathBuf> {
        let rel = value
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| anyhow::anyhow!("plugin {}: {field} must name a relative path", self.name))?;
        let path = Path::new(rel);
        if path.components().any(|c| !matches!(c, std::path::Component::Normal(_) | std::path::Component::CurDir)) {
            anyhow::bail!("plugin {}: {field} must stay inside the plugin folder", self.name);
        }
        let candidate = self.dir.join(path);
        let root = self.dir.canonicalize()?;
        let real =
            candidate.canonicalize().map_err(|e| anyhow::anyhow!("plugin {}: {field} {rel:?}: {e}", self.name))?;
        if !real.starts_with(&root) {
            anyhow::bail!("plugin {}: {field} must stay inside the plugin folder", self.name);
        }
        if (directory && !real.is_dir()) || (!directory && !real.is_file()) {
            anyhow::bail!(
                "plugin {}: {field} {rel:?} must be a {}",
                self.name,
                if directory { "directory" } else { "file" }
            );
        }
        Ok(candidate)
    }

    fn checked_instructions(&self) -> anyhow::Result<Option<PathBuf>> {
        self.manifest
            .get("workbench")
            .and_then(|w| w.get("instructions"))
            .or_else(|| self.manifest.get("instructions"))
            // Preserve the previous precedence: an explicit workbench null opts out of instructions.
            .filter(|v| !v.is_null())
            .map(|v| self.resource_path("instructions", v, false))
            .transpose()
    }

    fn checked_skills(&self) -> anyhow::Result<Option<PluginSkillSource>> {
        let dir = if let Some(v) = self.manifest.get("skills").filter(|v| !v.is_null()) {
            self.resource_path("skills", v, true)?
        } else if self.dir.join("skills").is_dir() {
            // The conventional skills directory is optional, including when skills is explicitly null.
            self.resource_path("skills", &json!("skills"), true)?
        } else {
            return Ok(None);
        };
        PluginSkillSource::new(&self.dir, &dir).map(Some)
    }

    /// Preflight the manifest parts used by the registry without running plugin code.
    /// Marketplace bundles validate before replacing an installed copy and when loading it for a session.
    pub fn validate(&self) -> anyhow::Result<()> {
        self.tools()?;
        self.checked_instructions()?;
        self.checked_skills()?;
        Ok(())
    }

    /// The instructions file sent to the model at the start of a session.
    pub fn instructions_file(&self) -> Option<PathBuf> {
        self.checked_instructions().ok().flatten()
    }

    pub fn skills_dir(&self) -> Option<PathBuf> {
        self.skill_source().map(|s| s.dir().to_path_buf())
    }

    /// Use the contained source for both registry and marketplace reads, not an unconstrained directory scan.
    pub fn skill_source(&self) -> Option<PluginSkillSource> {
        self.checked_skills().ok().flatten()
    }
}

impl Plugin for DirPlugin {
    fn name(&self) -> &str {
        &self.name
    }

    fn description(&self) -> &str {
        &self.description
    }

    /// Adds the tools, hooks, skills and instructions. MCP servers are added by the front end that connects them (see
    /// [`DirPlugin::mcp_servers`]).
    fn register(&self, r: &mut Registry, _config: &Config) -> anyhow::Result<()> {
        for t in self.tools()? {
            r.add_tool(Arc::new(t));
        }
        let hooks = self.hooks();
        if !hooks.is_empty() {
            r.add_hook(Arc::new(hooks));
        }
        if let Some(source) = self.skill_source() {
            r.add_skill_source(Arc::new(source));
        }
        if let Some(f) = self.instructions_file() {
            r.add_instructions(&self.name, f);
        }
        Ok(())
    }
}

#[derive(Clone, Debug)]
enum Run {
    Direct(Vec<String>),
    Shell(String),
}

/// A tool that runs a program from a plugin folder.
#[derive(Clone, Debug)]
pub struct CommandTool {
    spec: ToolSpec,
    command: Run,
    plugin_dir: PathBuf,
    timeout_s: f64,
}

impl Tool for CommandTool {
    fn spec(&self) -> ToolSpec {
        self.spec.clone()
    }

    fn runs_commands(&self) -> bool {
        true
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let name = &self.spec.name;
        let input = if args.is_object() { args.to_string() } else { "{}".to_string() };
        let (program, cmd_args): (String, Vec<String>) = match &self.command {
            Run::Direct(parts) => (crate::util::program(&parts[0]), parts[1..].to_vec()),
            Run::Shell(s) if cfg!(windows) => ("cmd".into(), vec!["/C".into(), s.clone()]),
            Run::Shell(s) => ("sh".into(), vec!["-c".into(), s.clone()]),
        };
        let mut cmd = crate::sandbox::command(ctx, &program, &cmd_args);
        cmd.envs(crate::sandbox::env_vars(ctx));
        if let Some(parent) = ctx.output_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let out = File::options()
            .create(true)
            .truncate(true)
            .read(true)
            .write(true)
            .open(&ctx.output_path)
            .map_err(|e| format!("{name}: cannot open the output file: {e}"))?;
        // Read using an independent cursor; children may still append after exit.
        let mut reader =
            File::open(&ctx.output_path).map_err(|e| format!("{name}: cannot open the output file: {e}"))?;
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            cmd.process_group(0);
        }
        ctx.env.apply_to(&mut cmd);
        let deadline = Instant::now() + Duration::from_secs_f64(self.timeout_s);
        let stdin = finite_stdin(input.as_bytes()).map_err(|e| format!("{name}: cannot prepare command input: {e}"))?;
        if ctx.cancel.load(Ordering::SeqCst) {
            return Err("[interrupted by the user before this finished]".into());
        }
        if Instant::now() >= deadline {
            return Err(format!("{name}: timed out before the command could start"));
        }
        let mut child = cmd
            .current_dir(ctx.workdir)
            .env("LEEWAY_PLUGIN_DIR", &self.plugin_dir)
            .env("LEEWAY_SESSION", ctx.session_dir)
            .env("LEEWAY_TOOL_ARGS", &input)
            .stdin(stdin)
            .stdout(Stdio::from(out.try_clone().map_err(|e| e.to_string())?))
            .stderr(Stdio::from(out.try_clone().map_err(|e| e.to_string())?))
            .spawn()
            .map_err(|e| format!("{name}: could not start the command: {e}"))?;
        let completion = supervise(&mut child, deadline, &ctx.cancel)
            .map_err(|e| format!("{name}: waiting for the command failed: {e}"))?;
        if completion.interruption == Some(Interruption::Cancelled) {
            return Err("[interrupted by the user before this finished]".into());
        }
        let killed = completion.interruption == Some(Interruption::TimedOut);
        let raw = capture(&mut reader, Retention::Head(64 * 1024 * 1024)).map_err(|e| e.to_string())?;
        let text = String::from_utf8_lossy(&raw);
        let shown = crate::util::truncate_middle(text.trim_end(), ctx.config.tool_output_max_chars, None);
        let rc = completion.status.and_then(|s| s.code()).unwrap_or(-1);
        let what = format!("{program} {}", cmd_args.join(" "));
        if killed {
            let text = format!("{shown}\n[killed after {}s timeout]", self.timeout_s).trim_start().to_string();
            Err(crate::sandbox::with_notes(ctx, &what, text, true))
        } else if rc != 0 {
            Err(crate::sandbox::with_notes(ctx, &what, format!("{shown}\n[exit {rc}]").trim_start().to_string(), true))
        } else {
            Ok(crate::sandbox::with_notes(ctx, &what, shown, false))
        }
    }
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;

    fn write_plugin(root: &Path, name: &str, manifest: Value) -> PathBuf {
        let d = root.join(name);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("plugin.json"), manifest.to_string()).unwrap();
        d
    }

    #[test]
    fn loads_tools_hooks_skills_and_servers() {
        let tmp = tempfile::tempdir().unwrap();
        let d = write_plugin(
            tmp.path(),
            "tix",
            json!({
                "description": "tickets",
                "tools": [
                    {"name": "shout", "description": "Upper-case the text.", "command": "tr a-z A-Z",
                     "parameters": {"type": "object", "properties": {"text": {"type": "string"}}}},
                    {"name": "args", "command": ["./show.sh", "x"]},
                    {"name": "bad", "command": "exit 3"}
                ],
                "hooks": {"post_turn": ["./notify.sh --quiet"]},
                "mcp_servers": {"s": {"command": "./server", "args": ["./data", "--x"]}, "w": {"url": "http://h/mcp"}}
            }),
        );
        std::fs::write(d.join("show.sh"), "#!/bin/sh\necho \"$1 $LEEWAY_TOOL_ARGS in $(pwd)\"\n").unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(d.join("show.sh"), std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::create_dir_all(d.join("skills/hello")).unwrap();
        std::fs::write(d.join("skills/hello/SKILL.md"), "---\nname: hello\ndescription: Say hi.\n---\nHi.").unwrap();

        let p = DirPlugin::load(&d).unwrap();
        assert_eq!((p.name.as_str(), p.description.as_str()), ("tix", "tickets"));
        let mut r = Registry::new();
        let config = Config::default();
        r.install(&p, &config).unwrap();
        let names: Vec<String> = r.tools().iter().map(|t| t.spec().name).collect();
        assert_eq!(names, ["shout", "args", "bad"]);
        assert_eq!(r.skills(tmp.path()).iter().map(|s| s.name.clone()).collect::<Vec<_>>(), ["hello"]);
        assert_eq!(p.hooks().post_turn[0].command, format!("'{}/notify.sh' --quiet", d.display()));

        let servers = p.mcp_servers();
        assert_eq!(servers["s"]["command"], json!(d.join("server").display().to_string()));
        assert_eq!(servers["s"]["args"], json!([d.join("data").display().to_string(), "--x"]));
        assert_eq!(servers["s"]["cwd"], json!(d.display().to_string()));
        assert!(servers["w"].get("cwd").is_none());

        let work = tempfile::tempdir().unwrap();
        let ctx = ToolContext {
            workdir: work.path(),
            session_dir: work.path(),
            output_path: work.path().join("o.txt"),
            config: &config,
            cancel: Arc::new(AtomicBool::new(false)),
            env: Default::default(),
            budget: Default::default(),
            sandbox: None,
        };
        let tool = |n: &str| r.tools().iter().find(|t| t.spec().name == n).unwrap().clone();
        // stdin carries the arguments
        assert_eq!(tool("shout").call(&json!({"text": "hi"}), &ctx), Ok("{\"TEXT\":\"HI\"}".into()));
        let shown = tool("args").call(&json!({"a": 1}), &ctx).unwrap();
        let wd = work.path().canonicalize().unwrap();
        assert_eq!(shown, format!("x {{\"a\":1}} in {}", wd.display()));
        assert_eq!(tool("bad").call(&json!({}), &ctx), Err("[exit 3]".into()));
    }

    #[test]
    fn interrupt_and_timeout_stop_the_command() {
        let tmp = tempfile::tempdir().unwrap();
        let d = write_plugin(
            tmp.path(),
            "slow",
            json!({"tools": [{"name": "nap", "command": "sleep 30"}, {"name": "short", "command": "sleep 30", "timeout_s": 1}]}),
        );
        let p = DirPlugin::load(&d).unwrap();
        let tools = p.tools().unwrap();
        let config = Config::default();
        let cancel = Arc::new(AtomicBool::new(false));
        let ctx = ToolContext {
            workdir: tmp.path(),
            session_dir: tmp.path(),
            output_path: tmp.path().join("o.txt"),
            config: &config,
            cancel: cancel.clone(),
            env: Default::default(),
            budget: Default::default(),
            sandbox: None,
        };
        let t0 = Instant::now();
        assert_eq!(tools[1].call(&json!({}), &ctx), Err("[killed after 1s timeout]".into()));
        let c2 = cancel.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            c2.store(true, Ordering::SeqCst);
        });
        assert!(tools[0].call(&json!({}), &ctx).unwrap_err().contains("interrupted"));
        assert!(t0.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn command_timeout_and_cancel_do_not_wait_for_a_child_to_read_input() {
        let tmp = tempfile::tempdir().unwrap();
        let d = write_plugin(
            tmp.path(),
            "slow_input",
            json!({
                "tools": [
                    {"name": "short", "command": "sleep 6", "timeout_s": 1},
                    {"name": "nap", "command": "sleep 6"},
                    {"name": "count", "command": "wc -c"}
                ]
            }),
        );
        let tools = DirPlugin::load(&d).unwrap().tools().unwrap();
        let config = Config::default();
        let cancel = Arc::new(AtomicBool::new(false));
        let ctx = ToolContext {
            workdir: tmp.path(),
            session_dir: tmp.path(),
            output_path: tmp.path().join("o.txt"),
            config: &config,
            cancel: cancel.clone(),
            env: Default::default(),
            budget: Default::default(),
            sandbox: None,
        };
        // Exceeds the usual Unix pipe capacity, while remaining under Linux's
        // per-variable environment limit (the same JSON is also an env variable).
        let args = json!({"text": "x".repeat(96 * 1024)});
        let t0 = Instant::now();
        assert_eq!(tools[0].call(&args, &ctx), Err("[killed after 1s timeout]".into()));
        assert!(t0.elapsed() < Duration::from_secs(5));
        let c = cancel.clone();
        let interrupter = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            c.store(true, Ordering::SeqCst);
        });
        let t0 = Instant::now();
        assert_eq!(tools[1].call(&args, &ctx), Err("[interrupted by the user before this finished]".into()));
        interrupter.join().unwrap();
        assert!(t0.elapsed() < Duration::from_secs(5));
        cancel.store(false, Ordering::SeqCst);
        assert_eq!(tools[2].call(&args, &ctx).unwrap().trim(), args.to_string().len().to_string());
    }

    #[test]
    fn cancelled_manifest_command_does_not_start() {
        let tmp = tempfile::tempdir().unwrap();
        let d = write_plugin(tmp.path(), "cancelled", json!({"tools": [{"name": "mark", "command": "touch ran.txt"}]}));
        let tools = DirPlugin::load(&d).unwrap().tools().unwrap();
        let cfg = Config::default();
        let ctx = ToolContext {
            workdir: tmp.path(),
            session_dir: tmp.path(),
            output_path: tmp.path().join("o.txt"),
            config: &cfg,
            cancel: Arc::new(AtomicBool::new(true)),
            env: Default::default(),
            budget: Default::default(),
            sandbox: None,
        };
        assert_eq!(tools[0].call(&json!({}), &ctx), Err("[interrupted by the user before this finished]".into()));
        assert!(!tmp.path().join("ran.txt").exists());
    }

    #[test]
    fn bad_manifests_are_errors() {
        let tmp = tempfile::tempdir().unwrap();
        let d = write_plugin(tmp.path(), "x", json!({"tools": [{"name": "no command"}]}));
        assert!(DirPlugin::load(&d).unwrap().tools().unwrap_err().to_string().contains("tools[0]"));
        let d = write_plugin(tmp.path(), "y", json!({"name": "bad name!"}));
        assert!(DirPlugin::load(&d).is_err());
        std::fs::write(tmp.path().join("y/plugin.json"), "{").unwrap();
        assert!(DirPlugin::load(&tmp.path().join("y")).unwrap_err().to_string().contains("not valid JSON"));
    }

    #[test]
    fn preflight_rejects_bad_tool_shapes_without_running_commands() {
        let tmp = tempfile::tempdir().unwrap();
        for tools in [
            json!({"name": "tool"}),
            json!([{"name": "tool"}]),
            json!([{"name": "tool", "command": ["", "args"]}]),
            json!([{"name": "tool", "command": "echo hi", "parameters": []}]),
        ] {
            let d = write_plugin(tmp.path(), "invalid", json!({"tools": tools}));
            assert!(DirPlugin::load(&d).unwrap().validate().is_err());
        }
    }

    #[test]
    fn preflight_accepts_contained_resources_and_rejects_outside_paths() {
        let tmp = tempfile::tempdir().unwrap();
        let d = tmp.path().join("plugin");
        std::fs::create_dir_all(d.join("skills")).unwrap();
        std::fs::write(d.join("INSTRUCTIONS.md"), "Local instructions").unwrap();
        let make = |v| DirPlugin::from_value(&d, v).unwrap();
        let p = make(json!({"skills": "./skills", "instructions": "./INSTRUCTIONS.md"}));
        assert!(p.validate().is_ok());
        assert!(p.skills_dir().unwrap().ends_with("skills"));
        assert!(p.instructions_file().unwrap().ends_with("INSTRUCTIONS.md"));

        std::fs::create_dir_all(tmp.path().join("outside")).unwrap();
        std::fs::write(tmp.path().join("outside.md"), "Not plugin instructions").unwrap();
        for v in [
            json!({"skills": "../outside"}),
            json!({"skills": tmp.path().join("outside")}),
            json!({"instructions": "../outside.md"}),
            json!({"instructions": tmp.path().join("outside.md")}),
            json!({"workbench": {"instructions": "../outside.md"}}),
        ] {
            let p = make(v);
            assert!(p.validate().unwrap_err().to_string().contains("inside the plugin folder"));
            assert!(p.instructions_file().is_none());
        }
    }

    #[cfg(unix)]
    #[test]
    fn preflight_rejects_symlink_resources_leaving_the_plugin() {
        let tmp = tempfile::tempdir().unwrap();
        let d = tmp.path().join("plugin");
        let outside = tmp.path().join("outside");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("INSTRUCTIONS.md"), "Not plugin instructions").unwrap();
        std::os::unix::fs::symlink(&outside, d.join("skills")).unwrap();
        std::os::unix::fs::symlink(outside.join("INSTRUCTIONS.md"), d.join("INSTRUCTIONS.md")).unwrap();
        let p = DirPlugin::from_value(&d, json!({"instructions": "INSTRUCTIONS.md"})).unwrap();
        assert!(p.validate().is_err());
        assert!(p.skills_dir().is_none());
        assert!(p.instructions_file().is_none());
        let p = DirPlugin::from_value(&d, json!({})).unwrap();
        assert!(p.validate().is_err());
    }
    #[test]
    fn null_optional_resource_fields_keep_legacy_absence_semantics() {
        let tmp = tempfile::tempdir().unwrap();
        let d = tmp.path().join("plugin");
        std::fs::create_dir_all(&d).unwrap();
        let p = DirPlugin::from_value(&d, json!({"skills": null, "instructions": null})).unwrap();
        assert!(p.validate().is_ok());
        assert!(p.skills_dir().is_none());
        assert!(p.instructions_file().is_none());

        std::fs::create_dir_all(d.join("skills/hello")).unwrap();
        std::fs::write(d.join("skills/hello/SKILL.md"), "---\nname: hello\ndescription: Say hi.\n---\nHi.").unwrap();
        assert!(p.validate().is_ok());
        assert!(p.skills_dir().unwrap().ends_with("skills"));
        let mut r = Registry::new();
        r.install(&p, &Config::default()).unwrap();
        assert_eq!(r.skills(tmp.path()).iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["hello"]);

        let p = DirPlugin::from_value(&d, json!({"instructions": "../not-read", "workbench": {"instructions": null}}))
            .unwrap();
        assert!(p.validate().is_ok());
        assert!(p.instructions_file().is_none());
    }

    #[cfg(unix)]
    #[test]
    fn nested_plugin_skill_links_are_contained_at_preflight_and_read_time() {
        use std::os::unix::fs::symlink;
        let tmp = tempfile::tempdir().unwrap();
        let d = tmp.path().join("plugin");
        let outside = tmp.path().join("outside");
        std::fs::create_dir_all(d.join("skills/hello")).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        let file = d.join("skills/hello/SKILL.md");
        let external_file = outside.join("SKILL.md");
        std::fs::write(&external_file, "---\nname: external\n---\nMust not be read.").unwrap();
        std::fs::write(&file, "---\nname: hello\n---\nHello.").unwrap();
        let p = DirPlugin::from_value(&d, json!({})).unwrap();
        symlink(&outside, d.join("skills/linked")).unwrap();
        assert!(p.validate().unwrap_err().to_string().contains("inside the plugin folder"));
        assert!(p.skills_dir().is_none());
        std::fs::remove_file(d.join("skills/linked")).unwrap();

        std::fs::remove_file(&file).unwrap();
        symlink(&external_file, &file).unwrap();
        assert!(p.validate().unwrap_err().to_string().contains("inside the plugin folder"));
        std::fs::remove_file(&file).unwrap();

        // An internal link is safe; the stored path is the canonical file, not an unchecked alias.
        let local = d.join("local.md");
        std::fs::write(&local, "---\nname: hello\n---\nHello.").unwrap();
        symlink(&local, &file).unwrap();
        p.validate().unwrap();
        let mut r = Registry::new();
        r.install(&p, &Config::default()).unwrap();
        let found = r.skills(tmp.path());
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].path, local.canonicalize().unwrap());
        assert_eq!(found[0].name, "hello");

        // Changing a skill link after registration is caught by the live source, too.
        std::fs::remove_file(&file).unwrap();
        symlink(&external_file, &file).unwrap();
        assert!(r.skills(tmp.path()).is_empty());
    }
}
