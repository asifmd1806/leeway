//! The backend's side of sessions that run on an SSH host (see [`crate::onhost`]): a project whose working folder is
//! on a host starts and opens its sessions there, through the host's relay, and the window's commands for such a
//! session go to the relay too. The host's sessions are listed only while it is connected.

use super::*;
use crate::remote::Relay;

/// How long a command for a host may take before the window hears it failed.
const WAIT: Duration = Duration::from_secs(60);
/// How long listing a host's sessions may take: a slow host is left out of the list rather than holding it up.
const LIST_WAIT: Duration = Duration::from_secs(5);

impl Backend {
    /// The relay of host `key`, or why there is none.
    pub(super) fn relay_of(&self, key: &str) -> Res<Arc<Relay>> {
        self.hosts
            .relay(key)
            .ok_or_else(|| format!("{key} isn't connected."))
    }

    /// Run `cmd` on host `key` and make the answer the window's.
    pub(super) fn host_call(&self, key: &str, cmd: &str, args: Value) -> Res<Value> {
        self.host_call_with(key, cmd, args, WAIT)
    }

    fn host_call_with(&self, key: &str, cmd: &str, args: Value, wait: Duration) -> Res<Value> {
        let relay = self.relay_of(key)?;
        let mut v = relay.call(cmd, args, wait)?;
        self.on_host.localize(key, &mut v);
        Ok(v)
    }

    /// The host the open session runs on, when it runs on one, with its relay. The relay must be the one the session
    /// was opened through: a relay that started again has lost the session's worker.
    pub(super) fn open_on_host(&self) -> Option<Res<(String, Arc<Relay>)>> {
        let (key, tag) = self.on_host.open()?;
        Some(match self.hosts.relay(&key) {
            Some(r) if r.serial == tag => Ok((key, r)),
            Some(_) => Err(format!(
                "The connection to {key} started again; open the session again to go on."
            )),
            None => Err(format!("{key} isn't connected.")),
        })
    }

    /// Run `cmd` for the open session, on its host, when it runs on one; None when it runs here.
    pub(super) fn open_host_call(&self, cmd: &str, args: Value) -> Option<Res<Value>> {
        Some(self.open_on_host()?.and_then(|(key, relay)| {
            let mut v = relay.call(cmd, args, WAIT)?;
            self.on_host.localize(&key, &mut v);
            Ok(v)
        }))
    }

    /// The host session `id` runs on, when it is a host's.
    pub(super) fn session_on_host(&self, id: &str) -> Option<String> {
        self.on_host.session_host(id.trim())
    }

    /// Hand the host's relay this computer's settings, model keys and `config.json`, which it uses in memory for the
    /// sessions it runs (nothing is written there). Paths that only mean something here are left out.
    fn push_settings(&self, relay: &Relay) -> Res<()> {
        let settings = DesktopSettings::load(&home());
        let mut config = read_home_config()?;
        config.remove("memory_dir");
        let keys = self.keys.lock().map_err(err)?.keys().clone();
        relay.call(
            "use_settings",
            json!({"settings": settings, "config": config, "keys": keys}),
            WAIT,
        )?;
        Ok(())
    }

    /// A folder on the host as the host names it: `~` becomes the home folder there.
    fn host_path(relay: &Relay, path: &str) -> String {
        let home = relay
            .hello
            .get("home")
            .and_then(Value::as_str)
            .unwrap_or("");
        match path.strip_prefix('~') {
            Some(rest) if !home.is_empty() && (rest.is_empty() || rest.starts_with('/')) => {
                format!("{home}{rest}")
            }
            _ => path.to_string(),
        }
    }

    /// The host's own project for this computer's project `p`, made there the first time: same name, working folder
    /// and workbench, and the source folders on that host.
    fn their_project(&self, key: &str, relay: &Relay, p: &Project) -> Res<String> {
        if let Some(id) = self.on_host.their_project(&p.id) {
            return Ok(id);
        }
        let Folder::Ssh { path, .. } = &p.workdir else {
            return Err(format!("{} is on this computer", p.name));
        };
        let path = Self::host_path(relay, path);
        let rows = relay.call("list_projects", json!({}), WAIT)?;
        let found = rows.as_array().into_iter().flatten().find(|r| {
            r["workdir"]["kind"] == "local"
                && r["workdir"]["path"].as_str() == Some(path.as_str())
                && r["archived"] != true
        });
        let id = match found.and_then(|r| r["id"].as_str()) {
            Some(id) => id.to_string(),
            None => {
                let sources: Vec<Value> = p
                    .sources
                    .iter()
                    .filter_map(|f| match f {
                        Folder::Ssh { path, .. } if f.machine().as_deref() == Some(key) => {
                            Some(json!({"kind": "local", "path": Self::host_path(relay, path)}))
                        }
                        _ => None,
                    })
                    .collect();
                let draft = json!({"name": p.name, "workdir": {"kind": "local", "path": path}, "sources": sources, "workbench": p.workbench});
                let made = relay.call("create_project", draft, WAIT)?;
                made["id"]
                    .as_str()
                    .ok_or("the host made no project")?
                    .to_string()
            }
        };
        self.on_host.note_project(&p.id, key, &id);
        Ok(id)
    }

    /// The window now shows a session that runs on host `key` (through `relay`): the session open here before ends
    /// or runs on in the background, as when another session opens.
    fn show_on_host(&self, key: &str, relay: &Arc<Relay>) {
        self.pool.hide();
        self.on_host.set_open(Some((key.to_string(), relay.serial)));
    }

    /// A new session in project `p`, whose working folder is on an SSH host: it starts on the host.
    pub(super) fn new_session_on_host(&self, p: &Project) -> Res<Opened> {
        let key = p
            .workdir
            .machine()
            .ok_or("the project is on this computer")?;
        let relay = self
            .relay_of(&key)
            .map_err(|e| format!("{}: {e}", p.name))?;
        self.push_settings(&relay)?;
        let theirs = self.their_project(&key, &relay, p)?;
        let mut v = relay.call(
            "new_session",
            json!({"workdir": "", "project": theirs}),
            WAIT,
        )?;
        self.on_host.localize(&key, &mut v);
        let opened: Opened = serde_json::from_value(v).map_err(err)?;
        self.show_on_host(&key, &relay);
        Ok(opened)
    }

    /// Open session `id`, which runs on host `key`.
    pub(super) fn resume_on_host(&self, key: &str, id: &str) -> Res<Opened> {
        let relay = self.relay_of(key)?;
        self.push_settings(&relay)?;
        let mut v = relay.call("resume_session", json!({ "id": id }), WAIT)?;
        self.on_host.localize(key, &mut v);
        let opened: Opened = serde_json::from_value(v).map_err(err)?;
        self.show_on_host(key, &relay);
        Ok(opened)
    }

    /// The window opened a session that runs here.
    pub(super) fn shown_here(&self) {
        self.on_host.set_open(None);
    }

    /// The projects here whose working folder is on a host that is connected now, by host.
    fn connected_projects(&self, only: Option<&str>) -> BTreeMap<String, Vec<Project>> {
        let store = Projects::load(&project::default_path()).unwrap_or_default();
        let mut out: BTreeMap<String, Vec<Project>> = BTreeMap::new();
        for p in store.projects {
            if only.is_some_and(|o| o != p.id) {
                continue;
            }
            if let Some(key) = p.workdir.machine() {
                if self.hosts.relay(&key).is_some() {
                    out.entry(key).or_default().push(p);
                }
            }
        }
        out
    }

    /// The sessions of projects on connected hosts, as `q` asks, made the window's. Each host is asked at once; one
    /// that doesn't answer in time is left out. Only sessions in one of this computer's projects are listed.
    pub(super) fn host_sessions(&self, q: &SessionQuery) -> Vec<SessionRow> {
        if q.workdir.as_ref().is_some_and(|w| !w.trim().is_empty()) {
            return Vec::new();
        }
        let hosts = self.connected_projects(q.project.as_deref());
        std::thread::scope(|s| {
            let jobs: Vec<_> = hosts
                .into_iter()
                .map(|(key, projects)| {
                    s.spawn(move || {
                        let Ok(relay) = self.relay_of(&key) else { return Vec::new() };
                        let mut rows = Vec::new();
                        for p in &projects {
                            let Ok(theirs) = self.their_project(&key, &relay, p) else { continue };
                            let args = json!({"project": theirs, "include_archived": q.include_archived, "include_threads": q.include_threads, "limit": q.limit});
                            let Ok(v) = self.host_call_with(&key, "list_sessions", args, LIST_WAIT) else { continue };
                            rows.extend(serde_json::from_value::<Vec<SessionRow>>(v).unwrap_or_default());
                        }
                        rows
                    })
                })
                .collect();
            jobs.into_iter()
                .flat_map(|j| j.join().unwrap_or_default())
                .collect()
        })
    }

    /// The ids of sessions with a turn running on connected hosts.
    pub(super) fn host_running(&self) -> Vec<String> {
        let keys: Vec<String> = self.connected_projects(None).into_keys().collect();
        keys.iter()
            .filter_map(|k| {
                self.host_call_with(k, "running_sessions", json!({}), LIST_WAIT)
                    .ok()
            })
            .flat_map(|v| serde_json::from_value::<Vec<String>>(v).unwrap_or_default())
            .collect()
    }

    /// The projects on host `key`'s relay that are this computer's, noted, so the host's events and answers name
    /// this computer's projects (done when a host connects, before the window lists its sessions).
    pub fn learn_host_projects(&self, key: &str) {
        let Ok(relay) = self.relay_of(key) else {
            return;
        };
        for p in self
            .connected_projects(None)
            .remove(key)
            .unwrap_or_default()
        {
            let _ = self.their_project(key, &relay, &p);
        }
    }
}

/// The relay side: `use_settings` hands a relay the settings, keys and `config.json` of the app that connected to it,
/// which it keeps in memory for its sessions.
pub(crate) fn use_settings(backend: &Backend, args: &Value) -> Res<Value> {
    let settings: DesktopSettings =
        serde_json::from_value(args.get("settings").cloned().unwrap_or(Value::Null))
            .map_err(err)?;
    let settings = settings.normalized();
    leeway_core::config::set_home_layer(args.get("config").cloned());
    if let Some(keys) = args.get("keys").and_then(Value::as_object) {
        for (name, key) in keys {
            leeway_providers::http::set_api_key(
                name,
                key.as_str()
                    .map(str::trim)
                    .filter(|k| !k.is_empty())
                    .map(str::to_string),
            );
        }
    }
    backend
        .approve
        .store(settings.permission_mode().as_u8(), Ordering::SeqCst);
    backend
        .suggest
        .store(settings.session.suggestions, Ordering::SeqCst);
    backend
        .titles
        .store(settings.session.titles, Ordering::SeqCst);
    settings::hold(Some(settings));
    Ok(json!(true))
}

/// A host's answer as the type this backend's own command returns.
pub(super) fn typed<T: serde::de::DeserializeOwned>(r: Res<Value>) -> Res<T> {
    serde_json::from_value(r?).map_err(err)
}
