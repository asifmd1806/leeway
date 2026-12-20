//! The backend's side of terminals for projects kept on an SSH host: they run in Leeway's daemon on the host (see
//! [`crate::hostd`]), so they keep running when this computer goes away, and the window's commands for them go there.
//! The window knows each by an id of this computer's (see [`crate::terminals::HostTerms`]).

use super::*;

/// How long a host may take to answer for a terminal before the window hears it failed.
const WAIT: Duration = Duration::from_secs(30);
/// How long listing a host's terminals may take: a slow host is left out of the list rather than holding it up.
const LIST_WAIT: Duration = Duration::from_secs(5);

impl Backend {
    /// Project `id`, when it is one whose working folder is on an SSH host.
    pub(super) fn project_on_host(&self, id: Option<&str>) -> Res<Option<Project>> {
        let Some(id) = id.map(str::trim).filter(|p| !p.is_empty()) else { return Ok(None) };
        let store = Projects::load(&project::default_path()).map_err(err)?;
        let p = store.find(id).map_err(err)?;
        Ok(p.workdir.machine().is_some().then(|| p.clone()))
    }

    /// Open a terminal in project `p`'s folder on its host; `args` are the window's size, scrollback and character
    /// set.
    pub(super) fn host_terminal_open(&self, p: &Project, mut args: Value) -> Res<TerminalInfo> {
        let key = p.workdir.machine().ok_or("the project is on this computer")?;
        let relay = self.relay_of(&key).map_err(|e| format!("{}: {e}", p.name))?;
        let theirs = on_host::their_project(&self.on_host, &key, &relay, p)?;
        args["project"] = theirs.into();
        let info: TerminalInfo = serde_json::from_value(relay.call("terminal_open", args, WAIT)?).map_err(err)?;
        let id = self.terminals.new_id();
        self.host_terms.add(id, &key, info.id);
        Ok(self.as_ours(id, info, p))
    }

    /// A host's terminal as the window lists it: the window's id, and the project's folder and host as this computer
    /// names them.
    fn as_ours(&self, id: u64, mut info: TerminalInfo, p: &Project) -> TerminalInfo {
        let place = p.workdir.place();
        info.id = id;
        info.folder = place.label();
        info.host = place.host.label();
        info.remote = true;
        info.project = Some(p.id.clone());
        info
    }

    /// Run `cmd` for the window's terminal `id` on its host, when it runs on one; None when it runs here.
    pub(super) fn host_terminal_call(&self, id: u64, cmd: &str, mut args: Value) -> Option<Res<Value>> {
        let (key, theirs) = self.host_terms.find(id)?;
        args["id"] = theirs.into();
        Some(self.relay_of(&key).and_then(|r| r.call(cmd, args, WAIT)))
    }

    /// The terminals of this computer's projects on the connected hosts, made the window's. A terminal the window
    /// didn't know yet (opened before the app last started, or by another computer) gets an id here; one a host no
    /// longer has is forgotten. Each host is asked at once; one that doesn't answer in time is left out.
    pub(super) fn host_terminals(&self) -> Vec<TerminalInfo> {
        let relays = self.hosts.relays();
        if relays.is_empty() {
            return Vec::new();
        }
        let store = Projects::load(&project::default_path()).unwrap_or_default();
        let answers: Vec<(String, Res<Vec<TerminalInfo>>)> = std::thread::scope(|s| {
            let asked: Vec<_> = relays
                .iter()
                .map(|(key, relay)| {
                    let key = key.clone();
                    s.spawn(move || {
                        // The host's projects named as this computer's, for a terminal opened before the app started.
                        self.learn_host_projects(&key);
                        let list = relay
                            .call("terminal_list", json!({}), LIST_WAIT)
                            .and_then(|v| serde_json::from_value::<Vec<TerminalInfo>>(v).map_err(err));
                        (key, list)
                    })
                })
                .collect();
            asked.into_iter().filter_map(|h| h.join().ok()).collect()
        });
        let mut out = Vec::new();
        for (key, list) in answers {
            let Ok(list) = list else { continue };
            self.host_terms.keep_only(&key, &list.iter().map(|t| t.id).collect::<Vec<_>>());
            for t in list {
                let Some(ours) = t.project.as_deref().and_then(|theirs| self.on_host.our_project(&key, theirs)) else {
                    continue;
                };
                let Some(p) = store.projects.iter().find(|p| p.id == ours) else { continue };
                let id = self.host_terms.ours(&key, t.id).unwrap_or_else(|| {
                    let id = self.terminals.new_id();
                    self.host_terms.add(id, &key, t.id);
                    id
                });
                out.push(self.as_ours(id, t, p));
            }
        }
        out
    }
}
