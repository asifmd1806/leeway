//! MCP servers: a project's servers, their status, and signing in to and out of them.

use super::*;

impl Backend {
    /// The `mcp_servers` entry of `name`, for project `project`'s sessions, or else for the folder of the last session.
    pub(super) fn mcp_entry(&self, name: &str, project: Option<&str>) -> Res<Value> {
        let (cfg, cwd) = self.mcp_config(project)?;
        mcp_servers(&cfg, &cwd).get(name).cloned().ok_or_else(|| format!("no MCP server {name:?}"))
    }

    /// The settings a new session of `project` (or, without one, in the last session's folder) would start with.
    pub(super) fn mcp_config(&self, project: Option<&str>) -> Res<(Config, PathBuf)> {
        let s = DesktopSettings::load(&home());
        let p = match project.filter(|p| !p.trim().is_empty()) {
            Some(id) => Some(Projects::load(&project::default_path()).map_err(err)?.find(id).map_err(err)?.clone()),
            None => None,
        };
        let cwd = p
            .as_ref()
            .and_then(|p| p.workdir.local_path().map(Path::to_path_buf))
            .or_else(|| s.last_workdir.clone())
            .unwrap_or_else(|| PathBuf::from("."));
        let mut cfg = self.new_config(&s, &cwd).map_err(err)?;
        if let Some(p) = &p {
            p.apply(&mut cfg);
            catalog().settle(&mut cfg, p.workbench.as_deref());
        }
        Ok((cfg, cwd))
    }

    /// A project's MCP servers, in its settings. `action` is one of `list {project}` (its own servers and those its
    /// sessions get elsewhere: config.json, plugins, its workbench, each with `from`), `add {project, name, entry}`,
    /// `remove {project, name}`, `retry {project, name}`, `login {project, name}` and `logout {project, name}`.
    pub fn project_mcp(&self, action: &str, args: Value) -> Res<Value> {
        let s = |k: &str| -> Res<String> {
            args.get(k)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(str::to_string)
                .ok_or_else(|| format!("{action} needs {k}"))
        };
        let pid = s("project")?;
        match action {
            "list" => {}
            "add" => {
                let entry = args.get("entry").cloned().ok_or("add needs entry")?;
                let name = s("name")?.replace(' ', "-");
                self.with_projects(|p| p.set_mcp_server(&pid, &name, entry).map(|_| ()))?;
            }
            "remove" => {
                let name = s("name")?;
                self.with_projects(|p| p.remove_mcp_server(&pid, &name).map(|_| ()))?;
            }
            "retry" => leeway_mcp::link::retry(&s("name")?)?,
            "login" => return serde_json::to_value(self.mcp_login_in(&s("name")?, Some(&pid))?).map_err(err),
            "logout" => {
                let name = s("name")?;
                let (url, settings) = leeway_mcp::auth::sign_in_target(&name, &self.mcp_entry(&name, Some(&pid))?)?;
                leeway_mcp::auth::logout(&url, &settings, &leeway_mcp::auth_path())?;
            }
            other => return Err(format!("unknown MCP action {other}")),
        }
        let (cfg, cwd) = self.mcp_config(Some(&pid))?;
        self.scoped_mcp_rows(&cfg, &cwd)
    }

    fn scoped_mcp_rows(&self, cfg: &Config, cwd: &Path) -> Res<Value> {
        let sources = mcp_sources(cfg, cwd);
        let map: serde_json::Map<String, Value> = sources.iter().map(|(k, v, _)| (k.clone(), v.clone())).collect();
        let infos = mcp_info(&map, self.mcp_signing_in.lock().map_err(err)?.as_deref());
        let rows: Vec<Value> = sources
            .into_iter()
            .filter_map(|(name, entry, from)| {
                let info = infos.iter().find(|i| i.name == name)?;
                let mut row = serde_json::to_value(info).ok()?;
                row["from"] = json!(from);
                row["enabled"] = json!(entry.get("enabled") != Some(&Value::Bool(false)));
                if from == "project" {
                    row["entry"] = entry;
                }
                Some(row)
            })
            .collect();
        Ok(json!(rows))
    }

    fn space_mcp_config(&self, id: &str) -> Res<(Config, PathBuf)> {
        let s = self.load_space(id)?;
        let cwd = s.workdir.local_path().ok_or("Space resources are on another computer")?.to_path_buf();
        let cfg = session_config_scoped(&self.registry, &DesktopSettings::load(&home()), &cwd, Some(&s)).map_err(err)?;
        Ok((cfg, cwd))
    }

    pub fn space_mcp(&self, action: &str, args: Value) -> Res<Value> {
        let required = |key: &str| {
            args.get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .ok_or_else(|| format!("{action} needs {key}"))
        };
        let id = required("space")?;
        let (cfg, cwd) = self.space_mcp_config(id)?;
        match action {
            "list" => {}
            "add" => {
                let _claim = self.space_resource_change(id)?;
                let name = required("name")?.replace(' ', "-");
                let entry = args.get("entry").cloned().ok_or("add needs entry")?;
                self.with_spaces(|all| all.set_mcp_server(id, &name, entry).map(|_| ()))?;
            }
            "remove" => {
                let _claim = self.space_resource_change(id)?;
                self.with_spaces(|all| {
                    all.remove_mcp_server(id, required("name").map_err(anyhow::Error::msg)?).map(|_| ())
                })?;
            }
            "retry" | "login" | "logout" => {
                let name = required("name")?;
                let entry = mcp_servers(&cfg, &cwd)
                    .get(name)
                    .cloned()
                    .ok_or_else(|| format!("no MCP server {name:?} in this Space"))?;
                match action {
                    "retry" => leeway_mcp::link::retry(name)?,
                    "login" => return serde_json::to_value(self.mcp_login_entry(name, &entry)?).map_err(err),
                    _ => {
                        let (url, settings) = leeway_mcp::auth::sign_in_target(name, &entry)?;
                        leeway_mcp::auth::logout(&url, &settings, &leeway_mcp::auth_path())?;
                    }
                }
            }
            other => return Err(format!("unknown MCP action {other}")),
        }
        let (cfg, cwd) = self.space_mcp_config(id)?;
        self.scoped_mcp_rows(&cfg, &cwd)
    }

    pub(super) fn mcp_status(&self) -> Res<Vec<McpServerInfo>> {
        Ok(self.app_info()?.mcp)
    }

    /// Sign in to the MCP server `name` in the browser. Returns the address to open, if the sign-in got that far; an
    /// `mcp_account` event says how it ended.
    pub fn mcp_login(&self, name: &str) -> Res<Option<String>> {
        self.mcp_login_in(name, None)
    }

    pub(super) fn mcp_login_in(&self, name: &str, project: Option<&str>) -> Res<Option<String>> {
        self.mcp_login_entry(name, &self.mcp_entry(name, project)?)
    }

    pub(super) fn mcp_login_entry(&self, name: &str, entry: &Value) -> Res<Option<String>> {
        let (url, settings) = leeway_mcp::auth::sign_in_target(name, entry)?;
        {
            let mut busy = self.mcp_signing_in.lock().map_err(err)?;
            if let Some(other) = busy.as_ref() {
                return Err(format!("a sign-in to {other} is already waiting in the browser"));
            }
            *busy = Some(name.to_string());
        }
        let (tx, rx) = std::sync::mpsc::channel::<String>();
        let busy = self.mcp_signing_in.clone();
        let sink = self.sink.clone();
        let name = name.to_string();
        std::thread::Builder::new()
            .name("leeway-mcp-login".into())
            .spawn(move || {
                let open = |u: &str| {
                    let _ = tx.send(u.to_string());
                    if !open_url(u) {
                        eprintln!("leeway: to sign in to {name}, open {u}");
                    }
                };
                let got = leeway_mcp::auth::login(
                    &name,
                    &url,
                    &settings,
                    &leeway_mcp::auth_path(),
                    &open,
                    Duration::from_secs(600),
                );
                if let Ok(mut b) = busy.lock() {
                    *b = None;
                }
                sink(match got {
                    Ok(_) => json!({"kind": "mcp_account", "server": name}),
                    Err(e) => json!({"kind": "mcp_account", "server": name, "error": e}),
                });
            })
            .map_err(err)?;
        match rx.recv_timeout(Duration::from_secs(20)) {
            Ok(u) => Ok(Some(u)),
            // The sign-in stopped before it had an address (discovery failed); the event says why.
            Err(_) => Ok(None),
        }
    }

    /// Try now to reach the MCP server `name` again, where an open session gave up on it.
    pub fn mcp_retry(&self, name: &str) -> Res<Vec<McpServerInfo>> {
        leeway_mcp::link::retry(name)?;
        self.mcp_status()
    }

    pub fn mcp_logout(&self, name: &str) -> Res<Vec<McpServerInfo>> {
        let (url, settings) = leeway_mcp::auth::sign_in_target(name, &self.mcp_entry(name, None)?)?;
        leeway_mcp::auth::logout(&url, &settings, &leeway_mcp::auth_path())?;
        self.mcp_status()
    }
}
