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
        self.hosts.relay(key).ok_or_else(|| format!("{key} isn't connected."))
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

    /// The host the open session runs on, when it runs on one, with its relay. The relay must reach the backend the
    /// session was opened in: the host's daemon keeps the session's worker when the connection drops and comes back,
    /// but a daemon that started again has lost it.
    pub(super) fn open_on_host(&self) -> Option<Res<(String, Arc<Relay>)>> {
        let (key, tag) = self.on_host.open()?;
        Some(match self.hosts.relay(&key) {
            Some(r) if r.tag() == tag => Ok((key, r)),
            Some(_) => Err(format!("The connection to {key} started again; open the session again to go on.")),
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

    /// The host session `id` runs on, for opening it: one noted already, or, when no session here has that id, the
    /// connected host that has it, noted from then on. The window opens ids it wasn't handed in this run: the tasks of
    /// a bot on a host, listed by the host, and tabs and links kept from before the app started again.
    pub(super) fn find_on_host(&self, id: &str) -> Option<String> {
        let id = id.trim();
        if let Some(key) = self.session_on_host(id) {
            return Some(key);
        }
        let root = Session::root();
        if id.is_empty() || Session::find_exact(&root, id).is_some() || Session::find(&root, id).is_ok() {
            return None;
        }
        // A conversation gone everywhere is read again every few seconds while its tab is open: ask the hosts now
        // and then, not each time.
        let relays = self.hosts.relays();
        if relays.is_empty() || self.on_host.missed_lately(id) {
            return None;
        }
        let found = relays
            .into_iter()
            .find(|(_, relay)| relay.call("session_threads", json!({ "id": id }), LIST_WAIT).is_ok())
            .map(|(key, _)| key);
        match &found {
            Some(key) => self.on_host.note_session(id, key),
            None => self.on_host.note_miss(id),
        }
        found
    }

    /// The session `id` on this computer, to open it; when there is none, an answer that says it is nowhere the app
    /// can reach (the CLI's "no session starts with" is about ids typed in part).
    pub(super) fn find_here(&self, id: &str) -> Res<Session> {
        Session::find(&Session::root(), id.trim()).map_err(|e| {
            if e.to_string().starts_with("no session starts with") {
                "This conversation isn't on this computer or on a connected one. It may have been deleted.".to_string()
            } else {
                err(e)
            }
        })
    }

    /// A host's answer to `session_threads`: the session's threads and the one that started it are the host's too.
    pub(super) fn note_threads(&self, key: &str, v: &Value) {
        let ids = v["threads"].as_array().into_iter().flatten().map(|t| &t["id"]).chain([&v["parent"]["id"]]);
        for id in ids.filter_map(Value::as_str) {
            self.on_host.note_session(id, key);
        }
    }

    /// What a host's relay is handed (see [`settings_for_host`]), with the keys this app holds.
    fn settings_for_host(&self) -> Res<Value> {
        settings_for_host(self.keys.lock().map_err(err)?.keys())
    }

    /// Hand the host's relay this computer's settings (see [`Self::settings_for_host`]), and bring its copies of the
    /// person's own skills in step (see [`crate::skill_copy`]).
    pub(super) fn push_settings(&self, relay: &Relay) -> Res<()> {
        relay.call("use_settings", self.settings_for_host()?, WAIT)?;
        for problem in crate::skill_copy::sync(relay) {
            tracing::warn!(target: "hosts", "{problem}");
        }
        Ok(())
    }

    /// Hand every connected host the settings again after they changed here, so its chats, running ones included,
    /// use them as chats here do. Each host is reached in the background, none waiting on another; one that doesn't
    /// answer gets them when a chat starts or opens there.
    pub(super) fn push_settings_everywhere(&self) {
        let relays = self.hosts.relays();
        if relays.is_empty() {
            return;
        }
        let Ok(args) = self.settings_for_host() else {
            return;
        };
        for (key, relay) in relays {
            let args = args.clone();
            let sink = self.sink.clone();
            std::thread::spawn(move || match relay.call("use_settings", args, WAIT) {
                Ok(_) => sink(json!({"kind": "session_models_changed"})),
                Err(e) => tracing::warn!(target: "hosts", "{key} didn't take the new settings: {e}"),
            });
        }
    }

    /// Bring the hosts' copies of this computer's projects in step with them (see [`sync_projects`]), in the
    /// background: only project `only`, or all of them. Done after a project's MCP servers or plugins change here.
    pub(super) fn sync_hosts_in_background(&self, only: Option<String>) {
        let markets = reachable_markets();
        for (key, projects) in self.connected_projects(only.as_deref()) {
            let Ok(relay) = self.relay_of(&key) else {
                continue;
            };
            let (on_host, markets) = (self.on_host.clone(), markets.clone());
            std::thread::spawn(move || {
                for problem in sync_projects(&on_host, &key, &relay, &projects, &markets) {
                    tracing::warn!(target: "hosts", "{key}: {problem}");
                }
            });
        }
    }

    /// Bring the host's copies of `projects` in step with them now, before a chat starts or opens there.
    fn sync_now(&self, key: &str, relay: &Relay, projects: &[Project]) {
        for problem in sync_projects(&self.on_host, key, relay, projects, &reachable_markets()) {
            tracing::warn!(target: "hosts", "{key}: {problem}");
        }
    }

    /// A folder on the host as the host names it: `~` becomes the home folder there.
    pub(super) fn host_path(relay: &Relay, path: &str) -> String {
        let home = relay.hello.get("home").and_then(Value::as_str).unwrap_or("");
        match path.strip_prefix('~') {
            Some(rest) if !home.is_empty() && (rest.is_empty() || rest.starts_with('/')) => {
                format!("{home}{rest}")
            }
            _ => path.to_string(),
        }
    }

    /// The host's own project for this computer's project `p` (see [`their_project`]).
    pub(super) fn their_project(&self, key: &str, relay: &Relay, p: &Project) -> Res<String> {
        their_project(&self.on_host, key, relay, p)
    }

    /// The window now shows a session that runs on host `key` (through `relay`): the session open here before ends
    /// or runs on in the background, as when another session opens.
    fn show_on_host(&self, key: &str, relay: &Arc<Relay>) {
        self.pool.hide();
        self.on_host.set_open(Some((key.to_string(), relay.tag())));
    }

    /// A new session in project `p`, whose working folder is on an SSH host: it starts on the host.
    pub(super) fn new_session_on_host(&self, p: &Project) -> Res<Opened> {
        let key = p.workdir.machine().ok_or("the project is on this computer")?;
        let relay = self.relay_of(&key).map_err(|e| format!("{}: {e}", p.name))?;
        self.push_settings(&relay)?;
        let theirs = self.their_project(&key, &relay, p)?;
        self.sync_now(&key, &relay, std::slice::from_ref(p));
        let mut v = relay.call("new_session", json!({"workdir": "", "project": theirs}), WAIT)?;
        self.on_host.localize(&key, &mut v);
        let opened: Opened = serde_json::from_value(v).map_err(err)?;
        self.show_on_host(&key, &relay);
        Ok(opened)
    }

    /// Open session `id`, which runs on host `key`.
    pub(super) fn resume_on_host(&self, key: &str, id: &str) -> Res<Opened> {
        let relay = self.relay_of(key)?;
        self.push_settings(&relay)?;
        let projects = self.connected_projects(None).remove(key).unwrap_or_default();
        self.sync_now(key, &relay, &projects);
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

    /// The Files view's `action` for a chat open on host `key` (see [`Backend::files`]): the host reads and writes its
    /// own folders. Its folders are named as the host's, so the view tags them with the host.
    /// A workbench command for a chat on a host, run there; None when it runs here. The open chat's workbenches, its
    /// panels and the Changes view with its review comments go to the host the open chat runs on (Git runs there, and
    /// the comments are kept in the host's repository). A Research or Security view of a project on a host reads the
    /// host's copy of the project; the paper library and the vulnerability database, one per computer, are the host's
    /// while the open chat runs there, as they are what the agent there reads and writes.
    pub(super) fn workbench_on_host(&self, cmd: &str, args: &Value) -> Option<Res<Value>> {
        let action = args.get("action").and_then(Value::as_str).unwrap_or("");
        // A Space action is resolved by its own selected machine; the open Bot's host
        // cannot override it, even when that Bot was the previous active session.
        if args.get("args").and_then(|a| a.get("space")).and_then(Value::as_str).is_some_and(|id| !id.trim().is_empty())
        {
            return None;
        }
        match cmd {
            "session_workbenches"
            | "workbench_panel"
            | "review"
            | "review_threads"
            | "review_add"
            | "review_reply"
            | "review_edit"
            | "review_delete"
            | "review_resolve"
            | "review_send" => self.open_host_call(cmd, args.clone()),
            "experiments" | "security" if !(cmd == "security" && action.starts_with("vuln")) => {
                let id = args.get("args")?.get("project")?.as_str()?.trim();
                let p = Projects::load(&project::default_path()).ok()?.get(id).cloned()?;
                let key = p.workdir.machine()?;
                Some(self.relay_of(&key).and_then(|relay| self.host_call_in(&key, &relay, &p, cmd, args)))
            }
            "library" | "security" => {
                let on = self.open_on_host()?;
                Some(on.and_then(|(key, relay)| {
                    let mine = args
                        .get("args")
                        .and_then(|a| a.get("project"))
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty());
                    match mine {
                        Some(id) => {
                            let p = Projects::load(&project::default_path())
                                .map_err(err)?
                                .get(id)
                                .cloned()
                                .ok_or("there's no such project")?;
                            if p.workdir.machine().as_deref() != Some(key.as_str()) {
                                return Err(format!("{} isn't on {key}", p.name));
                            }
                            self.host_call_in(&key, &relay, &p, cmd, args)
                        }
                        None => self.host_call(&key, cmd, args.clone()),
                    }
                }))
            }
            _ => None,
        }
    }

    /// A fork of a chat that runs on a host, made there from the host's transcript and opened there, as a fork here
    /// opens in place of the chat it came from; None when the chat runs here. The new chat is noted as the host's, so
    /// it lists and opens again like any other chat there. The host refuses it while a turn runs, as here.
    pub(super) fn fork_on_host(&self, cmd: &str, args: &Value) -> Option<Res<Opened>> {
        if !matches!(cmd, "fork_session" | "fork_copy" | "fork_before_message") {
            return None;
        }
        let id = args.get("session_id").and_then(Value::as_str)?;
        let key = self.session_on_host(id)?;
        Some((|| {
            let relay = self.relay_of(&key)?;
            self.push_settings(&relay)?;
            let mut v = relay.call(cmd, args.clone(), WAIT)?;
            self.on_host.localize(&key, &mut v);
            let opened: Opened = serde_json::from_value(v).map_err(err)?;
            self.show_on_host(&key, &relay);
            Ok(opened)
        })())
    }

    /// `cmd` with `args` (`{action, args}`) on host `key`, for project `p`: its `args.project` becomes the host's own
    /// id for the project.
    fn host_call_in(&self, key: &str, relay: &Relay, p: &Project, cmd: &str, args: &Value) -> Res<Value> {
        let theirs = self.their_project(key, relay, p)?;
        let mut args = args.clone();
        args["args"]["project"] = json!(theirs);
        self.host_call(key, cmd, args)
    }

    pub(super) fn files_on_host(&self, (key, relay): (String, Arc<Relay>), action: &str, args: Value) -> Res<Value> {
        let mut v = relay.call("files", json!({"action": action, "args": args}), WAIT)?;
        self.on_host.localize(&key, &mut v);
        let tag = |info: &mut Value| {
            if info.get("host").and_then(Value::as_str) == Some("local") {
                info["host"] = json!(format!("ssh {key}"));
            }
        };
        match action {
            "roots" => v.as_array_mut().into_iter().flatten().for_each(tag),
            "mention" => v["roots"].as_array_mut().into_iter().flatten().for_each(tag),
            _ => {}
        }
        Ok(v)
    }

    /// A picture, recording or video of a chat open on a host, for the Files view's previews and a reply's pictures
    /// (see [`Backend::serve_file`]): read from the host a range at a time.
    pub(super) fn serve_file_on_host(
        &self,
        on: Res<(String, Arc<Relay>)>,
        path: &str,
        range: Option<&str>,
    ) -> crate::media::Reply {
        let fail = |status: u16, text: &str| crate::media::Reply {
            status,
            headers: vec![("Content-Type", "text/plain; charset=utf-8".into())],
            body: text.as_bytes().to_vec(),
        };
        let (_, relay) = match on {
            Ok(on) => on,
            Err(e) => return fail(404, &e),
        };
        let Some(mime) = crate::media::file_type(path) else { return fail(415, "not a picture, recording or video") };
        crate::media::serve_read(mime, range, |from, length| {
            let got = relay.call(
                "files",
                json!({"action": "part", "args": {"path": path, "from": from, "length": length}}),
                WAIT,
            )?;
            super::studio::unpack(&got)
        })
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
        self.host_sessions_for_projects(q, None)
    }

    /// Explicit legacy Project rows still need their host counts; the default
    /// conversation roster never fetches those records as standalone chats.
    pub(super) fn host_sessions_for_projects(
        &self,
        q: &SessionQuery,
        requested: Option<&[Project]>,
    ) -> Vec<SessionRow> {
        if q.space.is_some() || q.workdir.as_ref().is_some_and(|w| !w.trim().is_empty()) {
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
                            if let Some(requested) = requested {
                                if !requested.iter().any(|r| r.id == p.id) { continue; }
                            } else if q.project.is_none() && !p.is_bot() { continue; }
                            let Ok(theirs) = self.their_project(&key, &relay, p) else { continue };
                            let args = json!({"project": theirs, "include_archived": q.include_archived, "include_threads": q.include_threads, "limit": q.limit});
                            let Ok(v) = self.host_call_with(&key, "list_sessions", args, LIST_WAIT) else { continue };
                            rows.extend(serde_json::from_value::<Vec<SessionRow>>(v).unwrap_or_default());
                        }
                        rows
                    })
                })
                .collect();
            jobs.into_iter().flat_map(|j| j.join().unwrap_or_default()).collect()
        })
    }

    /// The ids of sessions with a turn running on connected hosts.
    pub(super) fn host_running(&self) -> Vec<String> {
        let keys: Vec<String> = self.connected_projects(None).into_keys().collect();
        keys.iter()
            .filter_map(|k| self.host_call_with(k, "running_sessions", json!({}), LIST_WAIT).ok())
            .flat_map(|v| serde_json::from_value::<Vec<String>>(v).unwrap_or_default())
            .collect()
    }

    /// The projects on host `key`'s relay that are this computer's, noted, so the host's events and answers name
    /// this computer's projects (done when a host connects, before the window lists its sessions).
    pub fn learn_host_projects(&self, key: &str) {
        let Ok(relay) = self.relay_of(key) else {
            return;
        };
        for p in self.connected_projects(None).remove(key).unwrap_or_default() {
            let _ = self.their_project(key, &relay, &p);
        }
    }
}

/// The host's own project for this computer's project `p`, made there the first time: same name, working folder
/// and workbench, and the source folders on that host. Its MCP servers and plugins are kept in step by
/// [`sync_projects`].
pub(crate) fn their_project(on_host: &crate::onhost::OnHost, key: &str, relay: &Relay, p: &Project) -> Res<String> {
    if let Some(id) = on_host.their_project(&p.id) {
        return Ok(id);
    }
    let Folder::Ssh { path, .. } = &p.workdir else {
        return Err(format!("{} is on this computer", p.name));
    };
    let path = Backend::host_path(relay, path);
    let rows = relay.call("list_projects", json!({}), WAIT)?;
    // A bot's copy is a bot there, and a project's a project.
    let kind = if p.is_bot() { "bot" } else { "project" };
    let found = rows.as_array().into_iter().flatten().find(|r| {
        r["workdir"]["kind"] == "local"
            && r["workdir"]["path"].as_str() == Some(path.as_str())
            && r["archived"] != true
            && r["kind"].as_str().unwrap_or("project") == kind
    });
    let id = match found.and_then(|r| r["id"].as_str()) {
        Some(id) => id.to_string(),
        // A bot whose copy there is gone (removed there, or a host made new) gets a new one.
        None if p.is_bot() => {
            let b = leeway_core::bot::Bot::load(p).unwrap_or_default();
            let draft = json!({"name": p.name, "purpose": b.purpose, "picture": b.picture,
                "workdir": {"kind": "local", "path": path}, "workbench": p.workbench, "model": p.model});
            let made = relay.call("create_bot", draft, WAIT)?;
            made["id"].as_str().ok_or("the host made no bot")?.to_string()
        }
        None => {
            let sources: Vec<Value> = p
                .sources
                .iter()
                .filter_map(|f| match f {
                    Folder::Ssh { path, .. } if f.machine().as_deref() == Some(key) => {
                        Some(json!({"kind": "local", "path": Backend::host_path(relay, path)}))
                    }
                    _ => None,
                })
                .collect();
            let draft = json!({"name": p.name, "description": p.description, "workdir": {"kind": "local", "path": path}, "sources": sources, "workbench": p.workbench});
            let made = relay.call("create_project", draft, WAIT)?;
            made["id"].as_str().ok_or("the host made no project")?.to_string()
        }
    };
    on_host.note_project(&p.id, key, &id);
    Ok(id)
}

/// What a host's relay is handed: this computer's settings, model keys (`keys`), `config.json`, spend limits and
/// workbench settings, which it uses in memory for the sessions it runs (nothing is written there). Paths that only
/// mean something here are left out.
pub(crate) fn settings_for_host(keys: &BTreeMap<String, String>) -> Res<Value> {
    let mut settings = DesktopSettings::load(&home());
    // Where worktrees are kept is each computer's own.
    settings.session.worktrees = None;
    let mut config = read_home_config()?;
    config.remove("memory_dir");
    let mut keys = keys.clone();
    run_commands_for_host(&mut config, &mut keys);
    let limits = SpendBook::default_book().limits();
    let workbenches = leeway_workbench::all_settings();
    Ok(json!({"settings": settings, "config": config, "keys": keys, "limits": limits, "workbenches": workbenches}))
}

/// Run the providers' key and header commands (`api_key_command`, `headers_command`) here, where the person is to
/// approve a sign-in, and hand the host what they printed instead: the key as a saved key, header values as saved
/// keys that the provider's `headers` name. The host is handed them again, from a new run once they are older than the
/// provider's `key_command_ttl_s`, each time a chat starts or opens there. A command that fails here stays in the
/// config, so the host runs it and its error shows in the chat.
fn run_commands_for_host(config: &mut serde_json::Map<String, Value>, keys: &mut BTreeMap<String, String>) {
    use leeway_providers::helper;
    let Some(Value::Object(providers)) = config.get_mut("providers") else { return };
    for (name, entry) in providers.iter_mut() {
        let Some(e) = entry.as_object_mut() else { continue };
        let command = |e: &serde_json::Map<String, Value>, k: &str| {
            e.get(k).and_then(Value::as_str).map(str::trim).filter(|c| !c.is_empty()).map(str::to_string)
        };
        let ttl =
            e.get("key_command_ttl_s").and_then(Value::as_u64).map(Duration::from_secs).unwrap_or(helper::DEFAULT_TTL);
        if let Some(cmd) = command(e, "api_key_command") {
            match helper::output(&cmd, ttl) {
                Ok(key) => {
                    let var = format!("LEEWAY_{}_COMMAND_KEY", env_part(name));
                    keys.insert(var.clone(), key);
                    e.remove("api_key_command");
                    e.insert("api_key_env".into(), json!(var));
                }
                Err(err) => tracing::warn!(target: "hosts", "{name}: the key command failed here: {err}"),
            }
        }
        if let Some(cmd) = command(e, "headers_command") {
            match helper::output(&cmd, ttl).and_then(|t| helper::parse_headers(&t)) {
                Ok(list) => {
                    let mut headers = e.get("headers").and_then(Value::as_object).cloned().unwrap_or_default();
                    for (i, (h, v)) in list.into_iter().enumerate() {
                        let var = format!("LEEWAY_{}_COMMAND_HEADER_{i}", env_part(name));
                        keys.insert(var.clone(), v);
                        headers.retain(|k, _| !k.eq_ignore_ascii_case(&h));
                        headers.insert(h, json!(format!("${var}")));
                    }
                    e.insert("headers".into(), Value::Object(headers));
                    e.remove("headers_command");
                }
                Err(err) => tracing::warn!(target: "hosts", "{name}: the headers command failed here: {err}"),
            }
        }
    }
}

/// How often [`refresh_host_keys`] looks whether the providers' commands print something new.
const REFRESH_EVERY: Duration = Duration::from_secs(60);
/// How long it waits after a command failed before running it again, so a sign-in that wasn't approved doesn't ask
/// every minute.
const RETRY_AFTER_FAILURE: Duration = Duration::from_secs(600);

/// Keep connected hosts' copies of the keys that providers' commands print up to date, in the background: while a
/// host is connected and a provider has a key or headers command, its output is read every minute (a command runs
/// again only once its output is older than `key_command_ttl_s`), and when that gives a new key, every connected host
/// is handed the settings again, so its chats, running ones included, go on with the new key.
pub(super) fn refresh_host_keys(hosts: crate::remote::Hosts, keys: Arc<Mutex<crate::settings::KeyStore>>) {
    std::thread::spawn(move || {
        let mut last: Option<BTreeMap<String, String>> = None;
        loop {
            std::thread::sleep(REFRESH_EVERY);
            let relays = hosts.relays();
            if relays.is_empty() || !has_commands(&read_home_config().unwrap_or_default()) {
                continue;
            }
            let Ok(saved) = keys.lock().map(|k| k.keys().clone()) else { continue };
            let Ok(args) = settings_for_host(&saved) else { continue };
            let printed = command_keys(&args);
            // A command that failed is left in what the host is handed (see run_commands_for_host).
            let failed = providers_have_commands(&args["config"]["providers"]);
            // The first look only notes what the hosts were handed when their chats started or opened.
            if last.is_some() && last.as_ref() != Some(&printed) {
                for (key, relay) in relays {
                    if let Err(e) = relay.call("use_settings", args.clone(), WAIT) {
                        tracing::warn!(target: "hosts", "{key} didn't take the new keys: {e}");
                    }
                }
            }
            last = Some(printed);
            if failed {
                std::thread::sleep(RETRY_AFTER_FAILURE);
            }
        }
    });
}

/// Whether config.json's `providers` give any provider a key or headers command.
fn has_commands(config: &serde_json::Map<String, Value>) -> bool {
    config.get("providers").is_some_and(providers_have_commands)
}

fn providers_have_commands(providers: &Value) -> bool {
    providers.as_object().into_iter().flat_map(|m| m.values()).any(|e| {
        ["api_key_command", "headers_command"].iter().any(|k| e[*k].as_str().is_some_and(|c| !c.trim().is_empty()))
    })
}

/// The keys in what a host is handed that came from providers' commands.
fn command_keys(args: &Value) -> BTreeMap<String, String> {
    args["keys"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(k, _)| k.contains("_COMMAND_"))
        .map(|(k, v)| (k.clone(), v.as_str().unwrap_or_default().to_string()))
        .collect()
}

/// Install workbench `name`, one that ships with Leeway, on the host behind `relay` when it isn't installed there, so
/// that the host's chats in a project that uses it have its tools and skills.
pub(crate) fn ensure_workbench(relay: &Relay, name: &str) -> Res<()> {
    let list = relay.call("list_workbenches", json!({}), WAIT)?;
    let row = list["workbenches"].as_array().into_iter().flatten().find(|r| r["name"].as_str() == Some(name));
    match row {
        Some(r) if r["installed"] == true => Ok(()),
        Some(r) if r["bundled"] == true => relay.call("install_workbench", json!({"name": name}), WAIT).map(|_| ()),
        _ => Err(format!("the Leeway on that computer has no {name} workbench")),
    }
}

/// This computer's marketplaces that a host can fetch too (on GitHub, another git address or the web), by name, as
/// `add_marketplace` takes them.
pub(crate) fn reachable_markets() -> BTreeMap<String, String> {
    leeway_market::Store::default()
        .marketplaces()
        .unwrap_or_default()
        .into_iter()
        .filter(|m| matches!(m.source_kind, "github" | "git" | "url"))
        .map(|m| {
            let spec = m.source.strip_prefix("github:").unwrap_or(&m.source).to_string();
            (m.name, spec)
        })
        .collect()
}

/// Bring the host's copies of `projects` (this computer's projects on host `key`) in step with them: the same MCP
/// servers, and the same plugins, installed there for the project from the same marketplace, added there first when
/// it is missing. A plugin from a marketplace that is only on this computer can't be added there. Returns what
/// couldn't be done.
pub(crate) fn sync_projects(
    on_host: &crate::onhost::OnHost,
    key: &str,
    relay: &Relay,
    projects: &[Project],
    markets: &BTreeMap<String, String>,
) -> Vec<String> {
    let rows = match relay.call("list_projects", json!({}), WAIT) {
        Ok(v) => v,
        Err(e) => return vec![e],
    };
    let mut problems = Vec::new();
    for p in projects {
        let theirs = match their_project(on_host, key, relay, p) {
            Ok(id) => id,
            Err(e) => {
                problems.push(format!("{}: {e}", p.name));
                continue;
            }
        };
        if let Some(w) = p.workbench.as_deref().filter(|w| !w.is_empty()) {
            if let Err(e) = ensure_workbench(relay, w) {
                problems.push(format!("{}: workbench {w}: {e}", p.name));
            }
        }
        let row = rows.as_array().into_iter().flatten().find(|r| r["id"].as_str() == Some(theirs.as_str()));
        let none = serde_json::Map::new();
        let their_servers = row.and_then(|r| r["mcp_servers"].as_object()).unwrap_or(&none);
        let mut mcp = |action: &str, name: &str, entry: Option<&Value>| {
            let mut args = json!({"project": theirs, "name": name});
            if let Some(e) = entry {
                args["entry"] = e.clone();
            }
            if let Err(e) = relay.call("project_mcp", json!({"action": action, "args": args}), WAIT) {
                problems.push(format!("{}: MCP server {name}: {e}", p.name));
            }
        };
        for (name, entry) in &p.mcp_servers {
            if their_servers.get(name) != Some(entry) {
                mcp("add", name, Some(entry));
            }
        }
        for name in their_servers.keys() {
            if !p.mcp_servers.contains_key(name) {
                mcp("remove", name, None);
            }
        }
        let their_plugins: Vec<&str> =
            row.and_then(|r| r["plugins"].as_array()).into_iter().flatten().filter_map(Value::as_str).collect();
        let market =
            |action: &str, args: Value| relay.call("plugin_market", json!({"action": action, "args": args}), WAIT);
        for id in &p.plugins {
            if their_plugins.contains(&id.as_str()) {
                continue;
            }
            let install = || market("install", json!({"project": theirs, "spec": id}));
            let done = install().or_else(|e| {
                let source = id
                    .rsplit_once('@')
                    .and_then(|(_, m)| markets.get(m))
                    .ok_or_else(|| format!("{e}; its marketplace is only on this computer"))?;
                market("add_marketplace", json!({ "source": source }))?;
                install()
            });
            if let Err(e) = done {
                problems.push(format!("{}: plugin {id}: {e}", p.name));
            }
        }
        for id in their_plugins {
            if !p.plugins.iter().any(|x| x == id) {
                if let Err(e) = market("remove_from_project", json!({"project": theirs, "id": id})) {
                    problems.push(format!("{}: plugin {id}: {e}", p.name));
                }
            }
        }
    }
    problems
}

/// The relay side: `use_settings` hands a relay the settings, keys, `config.json` and spend limits of the app that
/// connected to it, which it keeps in memory for its sessions.
pub(crate) fn use_settings(backend: &Backend, args: &Value) -> Res<Value> {
    let settings: DesktopSettings =
        serde_json::from_value(args.get("settings").cloned().unwrap_or(Value::Null)).map_err(err)?;
    let mut settings = settings.normalized();
    let (revision, _policy_claim) = crate::session_permissions::relay_revision(&home(), &settings).map_err(err)?;
    settings.permission_revision = Some(revision);
    leeway_core::config::set_home_layer(args.get("config").cloned());
    if let Some(keys) = args.get("keys").and_then(Value::as_object) {
        for (name, key) in keys {
            leeway_providers::http::set_api_key(
                name,
                key.as_str().map(str::trim).filter(|k| !k.is_empty()).map(str::to_string),
            );
        }
    }
    let permission = settings.permission_mode().as_u8();
    backend.suggest.store(settings.session.suggestions, Ordering::SeqCst);
    backend.titles.store(settings.session.titles, Ordering::SeqCst);
    settings::hold(Some(settings));
    backend.approve.store(permission, Ordering::SeqCst);
    backend.pool.permissions_changed();
    // Workbench settings too, such as where Studio renders and how it hears and speaks. An older app sends none.
    if let Some(w) = args.get("workbenches").and_then(Value::as_object) {
        leeway_workbench::hold_settings(Some(w.clone()));
    }
    // An app from before limits were handed over sends none; the host's own then stay.
    if let Some(limits) = args.get("limits").filter(|l| !l.is_null()) {
        let limits: leeway_core::spend::Limits = serde_json::from_value(limits.clone()).map_err(err)?;
        leeway_core::spend::hold_limits(Some(limits));
    }
    Ok(json!(true))
}

/// A host's answer as the type this backend's own command returns.
/// Opening a session on host `key` failed: when it was for want of the host, say plainly that this is where the
/// session is and that the host isn't connected.
pub(super) fn not_reached(key: &str, e: String) -> String {
    if e == format!("{key} isn't connected.") {
        format!("This conversation is on {key}, which isn't connected. Connect to {key} to open it.")
    } else {
        e
    }
}

pub(super) fn typed<T: serde::de::DeserializeOwned>(r: Res<Value>) -> Res<T> {
    serde_json::from_value(r?).map_err(err)
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;

    #[test]
    fn hosts_get_what_the_commands_print_and_not_the_commands() {
        let mut config = json!({"providers": {
            "work-gateway": {"type": "openai-chat", "api_key_command": "printf host-key-3f9a",
                             "headers_command": "printf 'X-Team: search'", "headers": {"x-team": "old"}},
            "broken": {"type": "openai-chat", "api_key_command": "exit 4"}
        }})
        .as_object()
        .unwrap()
        .clone();
        let mut keys = BTreeMap::new();
        run_commands_for_host(&mut config, &mut keys);
        let gw = &config["providers"]["work-gateway"];
        assert!(gw.get("api_key_command").is_none() && gw.get("headers_command").is_none());
        assert_eq!(gw["api_key_env"], "LEEWAY_WORK_GATEWAY_COMMAND_KEY");
        assert_eq!(gw["headers"], json!({"X-Team": "$LEEWAY_WORK_GATEWAY_COMMAND_HEADER_0"}));
        // A command that failed stays, so the host runs it and shows why.
        assert_eq!(config["providers"]["broken"]["api_key_command"], "exit 4");
        assert!(providers_have_commands(&config["providers"]));
        let args = json!({"keys": keys});
        assert_eq!(
            command_keys(&args),
            BTreeMap::from([
                ("LEEWAY_WORK_GATEWAY_COMMAND_HEADER_0".to_string(), "search".to_string()),
                ("LEEWAY_WORK_GATEWAY_COMMAND_KEY".to_string(), "host-key-3f9a".to_string()),
            ])
        );
    }
}
