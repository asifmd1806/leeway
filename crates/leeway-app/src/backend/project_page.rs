//! What a project's page shows besides its chats and artifacts: the agents its chats can hand work to and the runs
//! they made, the skills and plugins its sessions get, the memory they read and write, and what a new chat's context
//! starts with (instruction files and model). Only projects on this computer are read.

use super::*;
use leeway_core::agents::{self, AgentDef};
use leeway_core::config::WorkspaceOwner;
use leeway_core::item::Item;
use leeway_core::space::Space;

#[derive(Clone, Copy)]
enum PageScope<'a> {
    Project(&'a Project),
    Space(&'a Space),
}

impl<'a> PageScope<'a> {
    fn owner(self) -> WorkspaceOwner<'a> {
        match self {
            Self::Project(p) => WorkspaceOwner::Project(&p.id),
            Self::Space(s) => WorkspaceOwner::Space(&s.id),
        }
    }
    fn workdir(self) -> &'a Folder {
        match self {
            Self::Project(p) => &p.workdir,
            Self::Space(s) => &s.workdir,
        }
    }
    fn workbench(self) -> Option<&'a str> {
        match self {
            Self::Project(p) => p.workbench.as_deref(),
            Self::Space(s) => s.workbench.as_deref(),
        }
    }
    fn model(self) -> Option<&'a str> {
        match self {
            Self::Project(p) => p.model.as_deref(),
            Self::Space(s) => s.model.as_deref(),
        }
    }
    fn plugins(self) -> &'a [String] {
        match self {
            Self::Project(p) => &p.plugins,
            Self::Space(s) => &s.plugins,
        }
    }
    #[cfg(feature = "studio")]
    fn media(self) -> &'a serde_json::Map<String, Value> {
        match self {
            Self::Project(p) => &p.media,
            Self::Space(s) => &s.media,
        }
    }
    #[cfg(feature = "studio")]
    fn makes_media(self) -> bool {
        match self {
            Self::Project(p) => p.makes_media(),
            Self::Space(s) => s.makes_media(),
        }
    }
}

fn belongs(meta: &leeway_core::session::Meta, owner: WorkspaceOwner<'_>) -> bool {
    WorkspaceOwner::checked(meta.project.as_deref(), meta.space.as_deref()).ok() == Some(owner)
}

/// The most runs one agents list carries, newest first.
const MAX_RUNS: usize = 300;
/// The most characters of one step of a trace.
const STEP_CHARS: usize = 4_000;

/// The Media models card: `view`'s rows, whether the project's chats make media, and whether it is a Studio project
/// (whose chats always do).
#[cfg(feature = "studio")]
fn media_page(p: PageScope<'_>, mut view: Value) -> Value {
    view["generation"] = json!(p.makes_media());
    view["studio"] = json!(p.workbench() == Some("studio"));
    view
}

impl Backend {
    pub fn project_page(&self, action: &str, args: Value) -> Res<Value> {
        let s = |k: &str| -> Res<String> {
            args.get(k).and_then(Value::as_str).map(str::to_string).ok_or_else(|| format!("{action} needs {k}"))
        };
        let id = s("project")?;
        let p = Projects::load(&project::default_path()).map_err(err)?.find(&id).map_err(err)?.clone();
        // A project on a host keeps its memory there (a bot's Memory tab).
        // A project on a host keeps its sessions there too (the Usage tab).
        if matches!(action, "memory" | "memory_read" | "memory_save" | "usage") {
            if let Some(on) = self.on_its_host(&p) {
                let (key, theirs) = on?;
                let mut a = args.clone();
                a["project"] = json!(theirs);
                let mut out = self.host_call(&key, "project_page", json!({"action": action, "args": a}))?;
                // Its schedules are kept here, on the computer that runs them.
                if action == "usage" {
                    let names = schedule_names();
                    for row in out["schedules"].as_array_mut().into_iter().flatten() {
                        if let Some(n) = row["id"].as_str().and_then(|id| names.get(id)) {
                            row["name"] = json!(n);
                        }
                    }
                }
                return Ok(out);
            }
        }
        self.workspace_page(PageScope::Project(&p), action, args)
    }

    pub fn space_page(&self, action: &str, args: Value) -> Res<Value> {
        let id = args.get("space").and_then(Value::as_str).ok_or("space_page needs space")?;
        let _claim = if matches!(action, "media_generation" | "media_pick") {
            Some(self.space_resource_change(id)?)
        } else {
            Some(worker::space_claim(id, false).map_err(err)?)
        };
        let space = self.load_space(id)?;
        self.workspace_page(PageScope::Space(&space), action, args)
    }

    fn workspace_page(&self, p: PageScope<'_>, action: &str, args: Value) -> Res<Value> {
        let s = |k: &str| -> Res<String> {
            args.get(k).and_then(Value::as_str).map(str::to_string).ok_or_else(|| format!("{action} needs {k}"))
        };
        if action == "usage" {
            let days = args.get("days").and_then(Value::as_u64).map(|n| n.clamp(1, 366) as u32);
            let mine: Vec<_> =
                Session::list(&Session::root()).into_iter().map(|(_, m)| m).filter(|m| belongs(m, p.owner())).collect();
            let today = leeway_core::meter::today();
            return Ok(json!(super::usage::usage(&mine, days, &today, &schedule_names())));
        }
        let dir =
            p.workdir().local_path().map(Path::to_path_buf).ok_or("this project's folder is on another computer")?;
        match action {
            "agents" => self.page_agents(p, &dir),
            "run" => page_run(p, &s("chat")?, &s("run")?),
            "save_agent" => self.save_agent(p, &dir, &args),
            "improve" => self.improve_text(p, &dir, &s("agent")?),
            "skills" => self.page_skills(p, &dir),
            "plugins" => {
                let store = leeway_market::Store::default();
                // What its sessions get: the plugins on for every session and the project's own (as
                // Store::for_session picks them), each marked with where it comes from.
                let rows: Vec<Value> = store
                    .installed()
                    .map_err(|e| format!("{e:#}"))?
                    .into_iter()
                    .filter(|r| match p {
                        PageScope::Space(_) => r.enabled && r.error.is_none() && p.plugins().contains(&r.id),
                        PageScope::Project(_) => (r.enabled && !r.project_only) || p.plugins().contains(&r.id),
                    })
                    .map(|r| {
                        let own = p.plugins().contains(&r.id);
                        let mut v = json!(r);
                        v["project"] = json!(own);
                        v
                    })
                    .collect();
                Ok(json!({"plugins": rows, "workbench": p.workbench()}))
            }
            "memory" => {
                let cfg = self.project_config(p, &dir)?;
                let folder = cfg.memory_folder();
                Ok(json!({
                    "enabled": cfg.memory,
                    "dir": folder,
                    "files": folder.as_deref().map(leeway_core::activity::memory_files).unwrap_or_default(),
                }))
            }
            "memory_read" => {
                let folder = self.project_config(p, &dir)?.memory_folder().ok_or("memory is off for this project")?;
                Ok(json!(leeway_core::activity::read_memory_file(&folder, &s("path")?)?))
            }
            "memory_save" => {
                let folder = self.project_config(p, &dir)?.memory_folder().ok_or("memory is off for this project")?;
                let rel = s("path")?;
                leeway_core::activity::save_memory_file(&folder, &rel, &s("text")?, true)?;
                Ok(json!(leeway_core::activity::memory_files(&folder)))
            }
            "context" => self.page_context(p, &dir),
            "save_instructions" => self.save_instructions(p, &dir, &s("path")?, &s("text")?),
            #[cfg(feature = "studio")]
            "media" => {
                // The project's own media models, picked from the providers in Settings > Providers, and whether its
                // chats make media (a Studio project's always do).
                let (cfg, probe) = self.probe_config()?;
                let listed = self.added_providers(&cfg, &probe);
                Ok(media_page(p, leeway_workbench_studio::media::project_view(&cfg, p.media(), &listed)))
            }
            #[cfg(feature = "studio")]
            "media_generation" => {
                let on = args.get("on").and_then(Value::as_bool).ok_or("media_generation needs on")?;
                let (cfg, probe) = self.probe_config()?;
                let listed = self.added_providers(&cfg, &probe);
                match p {
                    PageScope::Project(p) => {
                        let changed = self.with_projects(|all| all.set_generation(&p.id, on))?;
                        Ok(media_page(
                            PageScope::Project(&changed),
                            leeway_workbench_studio::media::project_view(&cfg, &changed.media, &listed),
                        ))
                    }
                    PageScope::Space(s) => {
                        let changed = self.with_spaces(|all| all.set_generation(&s.id, on))?;
                        Ok(media_page(
                            PageScope::Space(&changed),
                            leeway_workbench_studio::media::project_view(&cfg, &changed.media, &listed),
                        ))
                    }
                }
            }
            #[cfg(feature = "studio")]
            "media_pick" => {
                let (what, value) =
                    (s("slot")?, args.get("value").and_then(Value::as_str).unwrap_or("").trim().to_string());
                let (provider, model) = value.split_once('/').unwrap_or((value.as_str(), ""));
                let (cfg, probe) = match p {
                    PageScope::Space(_) => {
                        let cfg = self.project_config(p, &dir)?;
                        let probe = (self.registry)(&cfg, &dir, Use::Probe).map_err(err)?;
                        (cfg, probe)
                    }
                    PageScope::Project(_) => self.probe_config()?,
                };
                leeway_workbench_studio::media::check_pick(&cfg, &what, provider)?;
                let listed = self.added_providers(&cfg, &probe);
                match p {
                    PageScope::Project(p) => {
                        let changed = self.with_projects(|all| all.set_media(&p.id, &what, provider, model))?;
                        Ok(media_page(
                            PageScope::Project(&changed),
                            leeway_workbench_studio::media::project_view(&cfg, &changed.media, &listed),
                        ))
                    }
                    PageScope::Space(s) => {
                        let changed = self.with_spaces(|all| all.set_media(&s.id, &what, provider, model))?;
                        Ok(media_page(
                            PageScope::Space(&changed),
                            leeway_workbench_studio::media::project_view(&cfg, &changed.media, &listed),
                        ))
                    }
                }
            }
            other => Err(format!("unknown project page action {other}")),
        }
    }

    /// The config a new chat in the project starts with.
    fn project_config(&self, p: PageScope<'_>, dir: &Path) -> Res<Config> {
        match p {
            PageScope::Project(p) => {
                self.new_project_config(&DesktopSettings::load(&home()), dir, Some(p)).map_err(err)
            }
            PageScope::Space(s) => self.new_space_config(&DesktopSettings::load(&home()), dir, s).map_err(err),
        }
    }

    fn page_agents(&self, p: PageScope<'_>, dir: &Path) -> Res<Value> {
        let cfg = self.project_config(p, dir)?;
        let defs = agents::load(dir, cfg.load_project_files);
        let runs = runs_in(&Session::root(), p.owner());
        Ok(json!({
            "agents": defs,
            "runs": runs,
            "subagents": cfg.subagents,
            "folder": agents::project_dir(dir),
        }))
    }

    /// Create an agent in the project's `.leeway/agents`, or change one the project's chats can use.
    fn save_agent(&self, p: PageScope<'_>, dir: &Path, args: &Value) -> Res<Value> {
        let get = |k: &str| args.get(k).and_then(Value::as_str).unwrap_or("").trim().to_string();
        let (name, description, instructions) = (get("name"), get("description"), get("instructions"));
        let model = Some(get("model")).filter(|t| !t.is_empty());
        let effort = Some(get("effort")).filter(|t| !t.is_empty());
        if !agents::valid_name(&name) {
            return Err("Use lowercase letters, digits and dashes for the name, starting with a letter.".into());
        }
        if instructions.is_empty() {
            return Err("Write the agent's instructions.".into());
        }
        let cfg = self.project_config(p, dir)?;
        let known = agents::load(dir, cfg.load_project_files);
        let path = match args.get("path").and_then(Value::as_str).filter(|p| !p.is_empty()) {
            Some(path) => {
                let def = known
                    .iter()
                    .find(|a| a.path == Path::new(path))
                    .ok_or_else(|| format!("{path} is not one of this project's agents"))?;
                if def.name != name && known.iter().any(|a| a.name == name) {
                    return Err(format!("There is already an agent named {name}."));
                }
                def.path.clone()
            }
            None => {
                if known.iter().any(|a| a.name == name) {
                    return Err(format!("There is already an agent named {name}."));
                }
                let folder = agents::project_dir(dir);
                std::fs::create_dir_all(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
                folder.join(format!("{name}.md"))
            }
        };
        std::fs::write(&path, agents::render(&name, &description, model.as_deref(), effort.as_deref(), &instructions))
            .map_err(|e| format!("{}: {e}", path.display()))?;
        let saved = agents::parse(&path, &std::fs::read_to_string(&path).map_err(err)?, "project");
        Ok(json!(saved))
    }

    /// The message for a new chat that improves an agent's instructions from its runs in this project: where the
    /// agent's file is and where each run's session is kept, for the model to read.
    fn improve_text(&self, p: PageScope<'_>, dir: &Path, name: &str) -> Res<Value> {
        let cfg = self.project_config(p, dir)?;
        let def = agents::load(dir, cfg.load_project_files)
            .into_iter()
            .find(|a| a.name == name)
            .ok_or_else(|| format!("no agent {name}"))?;
        let root = Session::root();
        let runs: Vec<Run> =
            runs_in(&root, p.owner()).into_iter().filter(|r| r.agent.as_deref() == Some(name)).take(10).collect();
        if runs.is_empty() {
            return Err(format!("{name} has no runs in this project yet."));
        }
        Ok(json!({"text": improve_message(&def, &root, &runs)}))
    }

    fn page_skills(&self, p: PageScope<'_>, dir: &Path) -> Res<Value> {
        let cfg = self.project_config(p, dir)?;
        let probe = (self.registry)(&cfg, dir, Use::Probe).map_err(err)?;
        let skills: Vec<Value> = probe
            .skills(dir)
            .iter()
            .map(|k| {
                let (kind, from) = skill_origin(&k.path, &home(), dir);
                // A plugin's commands and agents reach a chat as skills too; say which they were.
                let role = match k.path.parent().and_then(|d| d.file_name()).and_then(|n| n.to_str()) {
                    Some("commands") if kind == "plugin" => "command",
                    Some("agents") if kind == "plugin" => "agent",
                    _ => "skill",
                };
                json!({
                    "role": role,
                    "name": k.name,
                    "description": k.description,
                    "path": k.path.display().to_string(),
                    "model_invocation": k.model_invocation,
                    "kind": kind,
                    "from": from,
                })
            })
            .collect();
        Ok(json!({"skills": skills}))
    }

    /// What a new chat in the project starts with: its model, the models it could use instead, and the context it
    /// would send (instruction files, memory index, tools), as the activity panel reports it.
    fn page_context(&self, p: PageScope<'_>, dir: &Path) -> Res<Value> {
        let cfg = self.project_config(p, dir)?;
        let s = DesktopSettings::load(&home());
        let space = match p { PageScope::Space(s) => Some(s), _ => None };
        let base = session_config_scoped(&self.registry, &s, dir, space).map_err(err)?;
        let activity = self.preview_activity(&cfg, dir).unwrap_or(Value::Null);
        let agents_md = project_agents_md(dir);
        // Leeway reads AGENTS.md only; a CLAUDE.md beside it is often a link to it, and then it is the same file.
        let claude = agents_md.with_file_name("CLAUDE.md");
        let claude_md = match claude.symlink_metadata() {
            Err(_) => Value::Null,
            Ok(_) if same_file(&claude, &agents_md) => json!("link"),
            Ok(_) => json!("file"),
        };
        let memory_md = cfg.memory_folder().map(|f| f.join(leeway_core::memory::INDEX));
        Ok(json!({
            "model": format!("{}/{}", cfg.provider, cfg.model),
            "project_model": p.model(),
            "settings_model": format!("{}/{}", base.provider, base.model),
            "models": self.choices_checked(None, dir, space.map(|s| s.id.as_str()))?,
            "activity": activity,
            "agents_md": file_facts(&agents_md),
            "claude_md": claude_md,
            "memory_md": memory_md.as_deref().map(file_facts),
        }))
    }

    /// Save one of the instruction files a new chat in the project is sent, or create the working folder's
    /// `AGENTS.md`. Nothing else may be written.
    fn save_instructions(&self, p: PageScope<'_>, dir: &Path, path: &str, text: &str) -> Res<Value> {
        let cfg = self.project_config(p, dir)?;
        let activity = self.preview_activity(&cfg, dir).unwrap_or(Value::Null);
        let sent = activity["instructions"].as_array().into_iter().flatten().any(|f| f["path"].as_str() == Some(path));
        let own = Path::new(path) == dir.join("AGENTS.md") || Path::new(path) == project_agents_md(dir);
        if !sent && !own {
            return Err(format!("{path} is not one of this project's instruction files"));
        }
        if text.len() as u64 > leeway_core::activity::FULL_TEXT_BYTES {
            return Err(format!("the new text of {path} is too large to save here"));
        }
        std::fs::write(path, text).map_err(|e| format!("{path}: {e}"))?;
        self.page_context(p, dir)
    }
}

/// The project's own AGENTS.md: at the top of its repository, or in its working folder when that isn't in one.
fn project_agents_md(dir: &Path) -> PathBuf {
    let dir = dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf());
    leeway_core::skills::git_root(&dir).unwrap_or(dir).join("AGENTS.md")
}

fn same_file(a: &Path, b: &Path) -> bool {
    matches!((a.canonicalize(), b.canonicalize()), (Ok(x), Ok(y)) if x == y)
}

/// A text file as the Context section shows it: where it is, whether it is there, its text and its size in words and
/// (estimated) tokens.
fn file_facts(path: &Path) -> Value {
    let text = std::fs::read_to_string(path).ok();
    let t = text.as_deref().unwrap_or("");
    json!({
        "path": path,
        "exists": text.is_some(),
        "text": text.as_deref().filter(|t| t.len() as u64 <= leeway_core::activity::FULL_TEXT_BYTES),
        "words": t.split_whitespace().count(),
        "tokens": leeway_core::activity::estimate_tokens(t),
    })
}

/// One run of a subagent in a project's chat.
#[derive(Clone, Debug, Serialize)]
struct Run {
    /// The chat that started it, and its title.
    chat: String,
    chat_title: String,
    /// The run's own session id (a folder in the chat's `subagents/`).
    run: String,
    /// The agent it ran as; None: a subagent with no agent.
    agent: Option<String>,
    model: String,
    task: String,
    status: String,
    created: f64,
    cost: Option<f64>,
    calls: u64,
}

/// Every subagent run in the project's chats, newest first.
/// Every schedule's name by id.
fn schedule_names() -> BTreeMap<String, String> {
    Schedules::load(&sched::default_path())
        .map(|s| s.schedules.into_iter().map(|x| (x.id, x.name)).collect())
        .unwrap_or_default()
}

fn runs_in(root: &Path, owner: WorkspaceOwner<'_>) -> Vec<Run> {
    let mut out = vec![];
    for (s, m) in Session::list(root) {
        if !belongs(&m, owner) {
            continue;
        }
        let title = m.title.clone().filter(|t| !t.trim().is_empty()).unwrap_or_else(|| m.session_id.clone());
        for (sub, sm) in Session::list(&s.dir.join("subagents")) {
            let cfg: Value = std::fs::read_to_string(sub.config_path())
                .ok()
                .and_then(|t| serde_json::from_str(&t).ok())
                .unwrap_or_default();
            let task = std::fs::read_to_string(sub.task_path()).unwrap_or_default();
            out.push(Run {
                chat: m.session_id.clone(),
                chat_title: title.clone(),
                run: sm.session_id.clone(),
                agent: sm.agent.clone(),
                model: format!("{}/{}", cfg["provider"].as_str().unwrap_or(""), cfg["model"].as_str().unwrap_or("")),
                task: task.trim().chars().take(400).collect(),
                status: sm.status.clone(),
                created: sm.created,
                cost: sm.meter.cost_known.then_some(sm.meter.cost_usd),
                calls: sm.meter.turn,
            });
        }
    }
    out.sort_by(|a, b| b.created.total_cmp(&a.created));
    out.truncate(MAX_RUNS);
    out
}

/// One run's trace: its task, what the model wrote and each tool call with its result, for the agents tab.
fn page_run(p: PageScope<'_>, chat: &str, run: &str) -> Res<Value> {
    let plain = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if !plain(chat) || !plain(run) {
        return Err("no such run".into());
    }
    let parent = Session::open(&Session::root().join(chat)).map_err(|_| "no such chat".to_string())?;
    if !belongs(&parent.load_meta().map_err(err)?, p.owner()) {
        return Err("that chat is not in this project".into());
    }
    let s = Session::open(&parent.dir.join("subagents").join(run)).map_err(|_| "no such run".to_string())?;
    let meta = s.load_meta().map_err(err)?;
    let cut = |t: &str| -> String {
        let mut c: String = t.chars().take(STEP_CHARS).collect();
        if t.chars().count() > STEP_CHARS {
            c.push_str(" …");
        }
        c
    };
    let mut names: HashMap<String, String> = HashMap::new();
    let mut steps = vec![];
    for (i, item) in s.items().unwrap_or_default().into_iter().enumerate() {
        match item {
            // The first message holds the context block before the task; the task file has the task alone.
            Item::User { .. } if i == 0 => {}
            Item::User { .. } => {
                steps.push(json!({"kind": "user", "text": cut(&leeway_core::session::message_text(&item))}))
            }
            Item::Assistant { text } => steps.push(json!({"kind": "assistant", "text": cut(&text)})),
            Item::ToolCall { call_id, name, arguments } => {
                names.insert(call_id, name.clone());
                let args: Value = serde_json::from_str(&arguments).unwrap_or(Value::Null);
                let safe = crate::tool_view::args(&name, &args);
                steps.push(json!({"kind": "call", "name": name, "text": cut(&safe.to_string())}));
            }
            Item::ToolResult { call_id, output, outcome, duration_s } => {
                let safe = crate::tool_view::output(leeway_core::util::strip_output_header(&output));
                steps.push(json!({"kind": "result", "name": names.get(&call_id), "text": cut(&safe), "outcome": outcome.unwrap_or_default(), "duration_s": duration_s}));
            }
            Item::Note { text } => {
                steps.push(json!({"kind": "note", "text": cut(&leeway_log::redact::ui_text(&text))}))
            }
            Item::Reasoning { .. } => {}
        }
    }
    Ok(json!({
        "task": std::fs::read_to_string(s.task_path()).unwrap_or_default(),
        "agent": meta.agent,
        "status": meta.status,
        "summary": meta.finish_summary,
        "steps": steps,
        "path": s.dir,
    }))
}

fn improve_message(def: &AgentDef, root: &Path, runs: &[Run]) -> String {
    let runs: Vec<leeway_prompts::Value> = runs
        .iter()
        .map(|r| {
            let path = root.join(&r.chat).join("subagents").join(&r.run);
            leeway_prompts::context! { path => path.display().to_string(), status => &r.status }
        })
        .collect();
    leeway_prompts::render(
        "session/improve-agent.md.jinja",
        leeway_prompts::context! { agent => &def.name, file => def.path.display().to_string(), runs },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use leeway_core::session::Meta;

    #[test]
    fn runs_are_found_under_the_projects_chats() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("sessions");
        let cfg = Config::default();
        let chat = Session::create(&root, t.path(), &cfg).unwrap();
        let mut m = chat.load_meta().unwrap();
        m.project = Some("p-1".into());
        m.title = Some("Fix it".into());
        chat.save_meta(&m).unwrap();
        let other = Session::create(&root, t.path(), &cfg).unwrap();
        Session::create(&other.dir.join("subagents"), t.path(), &cfg).unwrap();
        let run = Session::create(&chat.dir.join("subagents"), t.path(), &cfg).unwrap();
        std::fs::write(run.task_path(), "Review it").unwrap();
        let rm = Meta { agent: Some("reviewer".into()), ..run.load_meta().unwrap() };
        run.save_meta(&rm).unwrap();

        let runs = runs_in(&root, WorkspaceOwner::Project("p-1"));
        assert_eq!(runs.len(), 1);
        assert_eq!(
            (runs[0].agent.as_deref(), runs[0].task.as_str(), runs[0].chat_title.as_str()),
            (Some("reviewer"), "Review it", "Fix it")
        );

        let def = AgentDef {
            name: "reviewer".into(),
            description: String::new(),
            model: None,
            effort: None,
            instructions: "x".into(),
            path: t.path().join("reviewer.md"),
            scope: "project",
        };
        let text = improve_message(&def, &root, &runs);
        assert!(text.contains(&run.dir.display().to_string()), "{text}");
        assert!(text.contains("reviewer.md"));
    }
}
