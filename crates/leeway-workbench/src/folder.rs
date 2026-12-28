//! A workbench in a folder: a plugin folder (see [`leeway_core::manifest`]) whose `plugin.json` has a `workbench`
//! object. Its tools, skills, hooks and MCP servers are the plugin's; its panels are commands that print the JSON of
//! a view.
//!
//! ```json
//! {
//!   "name": "chem",
//!   "description": "Chemistry things",
//!   "tools": [{"name": "chem_go", "command": ["./tools/go.sh"]}],
//!   "workbench": {
//!     "title": "Chem",
//!     "summary": "Look at molecules beside the chat.",
//!     "version": "0.1.0",
//!     "requires": ["sh"],
//!     "network": [],
//!     "instructions": "INSTRUCTIONS.md",
//!     "layout": "tabs",
//!     "panels": [{"id": "notes", "title": "Notes", "view": "markdown", "command": ["./tools/notes.sh"], "poll_s": 3}]
//!   }
//! }
//! ```
//!
//! A panel's command runs in the session's working folder with `LEEWAY_SESSION` (the session's folder, when it has
//! one), `LEEWAY_WORKDIR` and `LEEWAY_PLUGIN_DIR` set, and prints one JSON object within [`PANEL_TIMEOUT_S`].

use crate::view::{View, ViewKind};
use crate::{About, Layout, Panel, PanelContext, Workbench};
use leeway_core::manifest::DirPlugin;
use leeway_core::plugin::{Plugin, Registry};
use leeway_core::Config;
use serde_json::{Map, Value};
use std::collections::BTreeSet;
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Seconds a panel command may run before it is stopped.
pub const PANEL_TIMEOUT_S: u64 = 30;

/// A folder workbench, read from its `plugin.json`.
#[derive(Clone, Debug)]
pub struct FolderWorkbench {
    pub plugin: DirPlugin,
    about: About,
    panels: Vec<(Panel, Value)>,
}

fn strings(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
        .unwrap_or_default()
}

impl FolderWorkbench {
    /// The workbench in a plugin folder, or None when its `plugin.json` has no `workbench` object.
    pub fn from_plugin(plugin: DirPlugin) -> anyhow::Result<Option<FolderWorkbench>> {
        let Some(w) = plugin.manifest.get("workbench").cloned() else { return Ok(None) };
        let at = format!("workbench {}", plugin.name);
        if !w.is_object() {
            anyhow::bail!("{at}: \"workbench\" must be an object");
        }
        let mut panels = vec![];
        let mut ids = BTreeSet::new();
        for (i, p) in w.get("panels").and_then(Value::as_array).into_iter().flatten().enumerate() {
            let id = p.get("id").and_then(Value::as_str).unwrap_or("");
            if !crate::valid_name(id) || !ids.insert(id.to_string()) {
                anyhow::bail!("{at}: panels[{i}] needs an \"id\" of letters, digits, _ or -, used once");
            }
            let name = p.get("view").and_then(Value::as_str).unwrap_or("list");
            let Some(view) = ViewKind::parse(name) else {
                let all: Vec<&str> = ViewKind::ALL.iter().map(|v| v.as_str()).collect();
                anyhow::bail!("{at}: panel {id}: view {name:?} is not one of {}", all.join(", "));
            };
            let command = p.get("command").cloned().unwrap_or(Value::Null);
            let ok = view.app_drawn()
                || match &command {
                    Value::String(s) => !s.trim().is_empty(),
                    Value::Array(a) => !a.is_empty() && a.iter().all(Value::is_string),
                    _ => false,
                };
            if !ok {
                anyhow::bail!("{at}: panel {id} needs a \"command\" (a list, or a shell string)");
            }
            let mut panel = Panel::new(id, p.get("title").and_then(Value::as_str).unwrap_or(id), view);
            if let Some(s) = p.get("poll_s").and_then(Value::as_f64) {
                panel = panel.poll(s);
            }
            panels.push((panel, command));
        }
        let layout = match w.get("layout").and_then(Value::as_str).unwrap_or("tabs") {
            "tabs" => Layout::Tabs,
            "stack" => Layout::Stack,
            other => anyhow::bail!("{at}: layout {other:?} is not one of tabs, stack"),
        };
        let about = About {
            name: plugin.name.clone(),
            title: w.get("title").and_then(Value::as_str).unwrap_or(&plugin.name).to_string(),
            description: plugin.description.clone(),
            summary: w.get("summary").and_then(Value::as_str).unwrap_or("").to_string(),
            version: w.get("version").and_then(Value::as_str).map(str::to_string),
            requires: strings(w.get("requires")),
            network: strings(w.get("network")),
            starters: strings(w.get("starters")),
            layout,
        };
        Ok(Some(FolderWorkbench { plugin, about, panels }))
    }

    /// Read the workbench in `dir`. A folder without a `workbench` object is an error.
    pub fn load(dir: &Path) -> anyhow::Result<FolderWorkbench> {
        let p = DirPlugin::load(dir)?;
        let name = p.name.clone();
        let w = FolderWorkbench::from_plugin(p)?.ok_or_else(|| {
            anyhow::anyhow!("{}: plugin {name} has no \"workbench\" object, so it is not a workbench", dir.display())
        })?;
        w.plugin.tools()?;
        Ok(w)
    }
}

impl Workbench for FolderWorkbench {
    fn about(&self) -> About {
        self.about.clone()
    }

    fn panels(&self) -> Vec<Panel> {
        self.panels.iter().map(|(p, _)| p.clone()).collect()
    }

    /// The plugin's tools, hooks, skills and instructions, from its own folder.
    fn register(&self, registry: &mut Registry, config: &Config, _dir: &Path) -> anyhow::Result<()> {
        Plugin::register(&self.plugin, registry, config)
    }

    fn mcp_servers(&self, _dir: &Path) -> Map<String, Value> {
        self.plugin.mcp_servers()
    }

    /// Run the panel's command and hand on the JSON it printed.
    fn panel(&self, id: &str, ctx: &PanelContext) -> Result<View, String> {
        let title = &self.about.title;
        let (panel, command) =
            self.panels.iter().find(|(p, _)| p.id == id).ok_or_else(|| format!("{title} has no panel {id:?}"))?;
        let mut cmd = match command {
            Value::Array(a) => {
                let parts: Vec<String> = a.iter().filter_map(Value::as_str).map(|s| self.plugin.local(s)).collect();
                let mut c = Command::new(leeway_core::util::program(&parts[0]));
                c.args(&parts[1..]);
                c
            }
            Value::String(s) if cfg!(windows) => {
                let mut c = Command::new("cmd");
                c.arg("/C").arg(self.plugin.local_shell(s));
                c
            }
            Value::String(s) => {
                let mut c = Command::new("sh");
                c.arg("-c").arg(self.plugin.local_shell(s));
                c
            }
            _ => return Err(format!("panel {id} has no command")),
        };
        cmd.current_dir(ctx.workdir)
            .env("LEEWAY_PLUGIN_DIR", &self.plugin.dir)
            .env("LEEWAY_WORKDIR", ctx.workdir)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        match ctx.session_dir {
            Some(d) => cmd.env("LEEWAY_SESSION", d),
            None => cmd.env_remove("LEEWAY_SESSION"),
        };
        let (code, out, err) = run_with_timeout(cmd, Duration::from_secs(PANEL_TIMEOUT_S))
            .map_err(|e| format!("{title} {}: could not start its command: {e}", panel.title))?;
        let Some(code) = code else {
            return Err(format!("{title} {}: stopped after {PANEL_TIMEOUT_S}s", panel.title));
        };
        if code != 0 {
            let why = String::from_utf8_lossy(&err);
            let why = why.trim();
            let why: String = why.chars().rev().take(600).collect::<Vec<_>>().into_iter().rev().collect();
            let why = if why.is_empty() { String::new() } else { format!(": {why}") };
            return Err(format!("{title} {}: its command exited with {code}{why}", panel.title));
        }
        serde_json::from_slice(&out)
            .map(View::Json)
            .map_err(|e| format!("{title} {}: its command did not print JSON: {e}", panel.title))
    }
}

/// Run `cmd`, reading its output as it comes, and kill it after `limit`. `Ok((None, ..))` when it was killed.
fn run_with_timeout(mut cmd: Command, limit: Duration) -> std::io::Result<(Option<i32>, Vec<u8>, Vec<u8>)> {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let mut child = cmd.spawn()?;
    let mut so = child.stdout.take();
    let mut se = child.stderr.take();
    let out = std::thread::spawn(move || {
        let mut v = vec![];
        if let Some(s) = so.as_mut() {
            let _ = s.take(16 << 20).read_to_end(&mut v);
        }
        v
    });
    let err = std::thread::spawn(move || {
        let mut v = vec![];
        if let Some(s) = se.as_mut() {
            let _ = s.take(1 << 20).read_to_end(&mut v);
        }
        v
    });
    let deadline = Instant::now() + limit;
    let code = loop {
        if let Some(s) = child.try_wait()? {
            break Some(s.code().unwrap_or(-1));
        }
        if Instant::now() >= deadline {
            leeway_core::bash::kill_group(child.id() as i32);
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    Ok((code, out.join().unwrap_or_default(), err.join().unwrap_or_default()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Installed;
    use serde_json::json;
    use std::path::PathBuf;
    use std::sync::Arc;

    fn write(dir: &Path, manifest: Value) {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join("plugin.json"), manifest.to_string()).unwrap();
    }

    fn installed(dir: &Path) -> Installed {
        Installed::new(Arc::new(FolderWorkbench::load(dir).unwrap()), PathBuf::from(dir), false)
    }

    #[test]
    fn plugin_tools_and_workbench_panels_use_the_same_name_syntax() {
        let dir = Path::new("fixture");
        for (name, valid) in [
            ("Foo_9-bar", true),
            ("9", true),
            (&"a".repeat(64), true),
            ("", false),
            (&"a".repeat(65), false),
            ("a.b", false),
            ("../a", false),
            ("a\\b", false),
            ("é", false),
            ("a b", false),
        ] {
            assert_eq!(crate::valid_name(name), valid, "{name:?}");
            assert_eq!(DirPlugin::from_value(dir, json!({"name": name})).is_ok(), valid, "{name:?}");
            let plugin = DirPlugin::from_value(
                dir,
                json!({"name": "fixture", "tools": [{"name": name, "command": "true"}]}),
            )
            .unwrap();
            assert_eq!(plugin.tools().is_ok(), valid, "{name:?}");
            let plugin = DirPlugin::from_value(
                dir,
                json!({"name": "fixture", "workbench": {"panels": [{"id": name, "view": "review"}]}}),
            )
            .unwrap();
            assert_eq!(FolderWorkbench::from_plugin(plugin).is_ok(), valid, "{name:?}");
        }
    }

    #[test]
    fn reads_the_workbench_object() {
        let tmp = tempfile::tempdir().unwrap();
        let d = tmp.path().join("chem");
        write(
            &d,
            json!({
                "description": "chemistry",
                "tools": [{"name": "t", "command": "true"}],
                "workbench": {
                    "title": "Chem", "requires": ["sh", "no-such-program-here"], "instructions": "I.md",
                    "starters": ["Hi"],
                    "panels": [
                        {"id": "a", "view": "markdown", "command": "echo '{\"markdown\": \"# hi\"}'", "poll_s": 0.1},
                        {"id": "r", "title": "Review", "view": "review"}
                    ]
                }
            }),
        );
        std::fs::write(d.join("I.md"), "Be careful.").unwrap();
        let w = installed(&d);
        let info = w.info();
        assert_eq!((w.name(), info.title.as_str(), info.summary.as_str()), ("chem", "Chem", "chemistry"));
        assert_eq!(info.instructions, Some(d.join("I.md").display().to_string()));
        assert_eq!(info.tools, ["t"]);
        assert_eq!(info.panels[0].poll_s, Some(1.0));
        assert_eq!(info.layout, Layout::Tabs);
        #[cfg(unix)]
        assert!(info.requires[0].found);
        assert!(!info.requires[1].found);
        #[cfg(unix)]
        assert_eq!(w.run_panel("a", tmp.path(), None).unwrap(), json!({"markdown": "# hi"}));
        assert!(w.run_panel("b", tmp.path(), None).unwrap_err().contains("no panel"));
        // The review view is the app's own: it needs no command, and there is none to run.
        assert_eq!((info.panels[1].id.as_str(), info.panels[1].view), ("r", ViewKind::Review));
        assert!(w.run_panel("r", tmp.path(), None).unwrap_err().contains("no command"));
    }

    #[test]
    fn bad_workbenches_are_errors() {
        let tmp = tempfile::tempdir().unwrap();
        let cases = [
            (json!({"name": "x"}), "not a workbench"),
            (json!({"workbench": {"panels": [{"id": "a", "view": "html", "command": "x"}]}}), "not one of"),
            (json!({"workbench": {"panels": [{"id": "a"}]}}), "needs a \"command\""),
            (
                json!({"workbench": {"panels": [{"id": "r", "view": "review"}, {"id": "a", "view": "list"}]}}),
                "panel a needs a \"command\"",
            ),
            (json!({"workbench": {"panels": [{"id": "f", "view": "files"}]}}), "not one of"),
            (json!({"workbench": {"panels": [{"id": "a", "command": "x"}, {"id": "a", "command": "y"}]}}), "used once"),
            (json!({"workbench": {"panels": [{"id": "../a", "command": "x"}]}}), "needs an \"id\""),
            (json!({"workbench": [], "tools": []}), "must be an object"),
            (json!({"workbench": {"layout": "grid"}}), "layout"),
        ];
        for (i, (m, want)) in cases.into_iter().enumerate() {
            let d = tmp.path().join(format!("w{i}"));
            write(&d, m);
            let e = FolderWorkbench::load(&d).unwrap_err().to_string();
            assert!(e.contains(want), "{e} should say {want}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn panels_get_the_session_and_fail_clearly() {
        let tmp = tempfile::tempdir().unwrap();
        let d = tmp.path().join("p");
        write(
            &d,
            json!({"workbench": {"panels": [
                {"id": "env", "command": ["sh", "-c", "printf '{\"s\":\"%s\",\"w\":\"%s\",\"here\":\"%s\"}' \"$LEEWAY_SESSION\" \"$LEEWAY_WORKDIR\" \"$(pwd)\""]},
                {"id": "local", "command": ["./show.sh"]},
                {"id": "bad", "command": "echo nope; echo broke >&2; exit 3"},
                {"id": "text", "command": "echo not json"}
            ]}}),
        );
        std::fs::write(d.join("show.sh"), "#!/bin/sh\necho '{\"dir\": \"'\"$LEEWAY_PLUGIN_DIR\"'\"}'\n").unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(d.join("show.sh"), std::fs::Permissions::from_mode(0o755)).unwrap();
        let w = installed(&d);
        let work = tmp.path().canonicalize().unwrap();
        let v = w.run_panel("env", &work, Some(Path::new("/s/1"))).unwrap();
        assert_eq!(v, json!({"s": "/s/1", "w": work.display().to_string(), "here": work.display().to_string()}));
        assert_eq!(w.run_panel("local", &work, None).unwrap()["dir"], json!(d.display().to_string()));
        let e = w.run_panel("bad", &work, None).unwrap_err();
        assert!(e.contains("exited with 3: broke"), "{e}");
        assert!(w.run_panel("text", &work, None).unwrap_err().contains("did not print JSON"));
    }
}
