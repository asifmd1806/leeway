//! What a project's page shows besides its chats and artifacts: the agents its chats can hand work to and the runs
//! they made, the skills and plugins its sessions get, the memory they read and write, and what a new chat's context
//! starts with (instruction files and model). Only projects on this computer are read.

use super::*;
use leeway_core::agents::{self, AgentDef};
use leeway_core::item::Item;

/// The most runs one agents list carries, newest first.
const MAX_RUNS: usize = 300;
/// The most characters of one step of a trace.
const STEP_CHARS: usize = 4_000;

/// The Media models card: `view`'s rows, whether the project's chats make media, and whether it is a Studio project
/// (whose chats always do).
#[cfg(feature = "studio")]
fn media_page(p: &Project, mut view: Value) -> Value {
    view["generation"] = json!(p.makes_media());
    view["studio"] = json!(p.workbench.as_deref() == Some("studio"));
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
        if action == "usage" {
            let days = args.get("days").and_then(Value::as_u64).map(|n| n.clamp(1, 366) as u32);
            let mine: Vec<_> = Session::list(&Session::root())
                .into_iter()
                .map(|(_, m)| m)
                .filter(|m| m.project.as_ref() == Some(&p.id))
                .collect();
            let today = leeway_core::meter::today();
            return Ok(json!(super::usage::usage(&mine, days, &today, &schedule_names())));
        }
        let dir =
            p.workdir.local_path().map(Path::to_path_buf).ok_or("this project's folder is on another computer")?;
        match action {
            "agents" => self.page_agents(&p, &dir),
            "run" => page_run(&p, &s("chat")?, &s("run")?),
            "save_agent" => self.save_agent(&p, &dir, &args),
            "improve" => self.improve_text(&p, &dir, &s("agent")?),
            "skills" => self.page_skills(&p, &dir),
            "plugins" => {
                let store = leeway_market::Store::default();
                // What its sessions get: the plugins on for every session and the project's own (as
                // Store::for_session picks them), each marked with where it comes from.
                let rows: Vec<Value> = store
                    .installed()
                    .map_err(|e| format!("{e:#}"))?
                    .into_iter()
                    .filter(|r| (r.enabled && !r.project_only) || p.plugins.contains(&r.id))
                    .map(|r| {
                        let own = p.plugins.contains(&r.id);
                        let mut v = json!(r);
                        v["project"] = json!(own);
                        v
                    })
                    .collect();
                Ok(json!({"plugins": rows, "workbench": p.workbench}))
            }
            "memory" => {
                let cfg = self.project_config(&p, &dir)?;
                let folder = cfg.memory_folder();
                Ok(json!({
                    "enabled": cfg.memory,
                    "dir": folder,
                    "files": folder.as_deref().map(leeway_core::activity::memory_files).unwrap_or_default(),
                }))
            }
            "memory_read" => {
                let folder = self.project_config(&p, &dir)?.memory_folder().ok_or("memory is off for this project")?;
                Ok(json!(leeway_core::activity::read_memory_file(&folder, &s("path")?)?))
            }
            "memory_save" => {
                let folder = self.project_config(&p, &dir)?.memory_folder().ok_or("memory is off for this project")?;
                let rel = s("path")?;
                new_memory_file(&folder, &rel)?;
                leeway_core::activity::write_memory_file(&folder, &rel, &s("text")?)?;
                Ok(json!(leeway_core::activity::memory_files(&folder)))
            }
            "context" => self.page_context(&p, &dir),
            "save_instructions" => self.save_instructions(&p, &dir, &s("path")?, &s("text")?),
            #[cfg(feature = "studio")]
            "media" => {
                // The project's own media models, picked from the providers in Settings > Providers, and whether its
                // chats make media (a Studio project's always do).
                let (cfg, probe) = self.probe_config()?;
                let listed = self.added_providers(&cfg, &probe);
                Ok(media_page(&p, leeway_workbench_studio::media::project_view(&cfg, &p.media, &listed)))
            }
            #[cfg(feature = "studio")]
            "media_generation" => {
                let on = args.get("on").and_then(Value::as_bool).ok_or("media_generation needs on")?;
                let changed = self.with_projects(|all| all.set_generation(&p.id, on))?;
                let (cfg, probe) = self.probe_config()?;
                let listed = self.added_providers(&cfg, &probe);
                Ok(media_page(&changed, leeway_workbench_studio::media::project_view(&cfg, &changed.media, &listed)))
            }
            #[cfg(feature = "studio")]
            "media_pick" => {
                let (what, value) =
                    (s("slot")?, args.get("value").and_then(Value::as_str).unwrap_or("").trim().to_string());
                let (provider, model) = value.split_once('/').unwrap_or((value.as_str(), ""));
                let (cfg, probe) = self.probe_config()?;
                leeway_workbench_studio::media::check_pick(&cfg, &what, provider)?;
                let changed = self.with_projects(|all| all.set_media(&p.id, &what, provider, model))?;
                let listed = self.added_providers(&cfg, &probe);
                Ok(media_page(&changed, leeway_workbench_studio::media::project_view(&cfg, &changed.media, &listed)))
            }
            other => Err(format!("unknown project page action {other}")),
        }
    }

    /// The config a new chat in the project starts with.
    fn project_config(&self, p: &Project, dir: &Path) -> Res<Config> {
        let s = DesktopSettings::load(&home());
        let mut config = self.new_config(&s, dir).map_err(err)?;
        config.source_dirs = p.source_dirs();
        p.apply(&mut config);
        catalog().settle(&mut config, p.workbench.as_deref());
        if let Some(m) = p.model.as_deref() {
            self.use_project_model(&mut config, dir, m);
        }
        Ok(config)
    }

    fn page_agents(&self, p: &Project, dir: &Path) -> Res<Value> {
        let cfg = self.project_config(p, dir)?;
        let defs = agents::load(dir, cfg.load_project_files);
        let runs = runs_in(&Session::root(), &p.id);
        Ok(json!({
            "agents": defs,
            "runs": runs,
            "subagents": cfg.subagents,
            "folder": agents::project_dir(dir),
        }))
    }

    /// Create an agent in the project's `.leeway/agents`, or change one the project's chats can use.
    fn save_agent(&self, p: &Project, dir: &Path, args: &Value) -> Res<Value> {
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
    fn improve_text(&self, p: &Project, dir: &Path, name: &str) -> Res<Value> {
        let cfg = self.project_config(p, dir)?;
        let def = agents::load(dir, cfg.load_project_files)
            .into_iter()
            .find(|a| a.name == name)
            .ok_or_else(|| format!("no agent {name}"))?;
        let root = Session::root();
        let runs: Vec<Run> =
            runs_in(&root, &p.id).into_iter().filter(|r| r.agent.as_deref() == Some(name)).take(10).collect();
        if runs.is_empty() {
            return Err(format!("{name} has no runs in this project yet."));
        }
        Ok(json!({"text": improve_message(&def, &root, &runs)}))
    }

    fn page_skills(&self, p: &Project, dir: &Path) -> Res<Value> {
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
    fn page_context(&self, p: &Project, dir: &Path) -> Res<Value> {
        let cfg = self.project_config(p, dir)?;
        let s = DesktopSettings::load(&home());
        let base = self.new_config(&s, dir).map_err(err)?;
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
            "project_model": p.model,
            "settings_model": format!("{}/{}", base.provider, base.model),
            "models": self.configured_models(dir),
            "activity": activity,
            "agents_md": file_facts(&agents_md),
            "claude_md": claude_md,
            "memory_md": memory_md.as_deref().map(file_facts),
        }))
    }

    /// Save one of the instruction files a new chat in the project is sent, or create the working folder's
    /// `AGENTS.md`. Nothing else may be written.
    fn save_instructions(&self, p: &Project, dir: &Path, path: &str, text: &str) -> Res<Value> {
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

/// Make the empty file `rel` in the memory folder when it isn't there yet, so a new memory file can be saved. The
/// path must stay inside the folder: plain names only, no `..` or absolute paths.
fn new_memory_file(folder: &Path, rel: &str) -> Res<()> {
    let inner = Path::new(rel);
    if rel.is_empty() || !inner.components().all(|c| matches!(c, std::path::Component::Normal(_))) {
        return Err(format!("{rel:?} is not a file in the memory folder"));
    }
    let full = folder.join(inner);
    if full.symlink_metadata().is_ok() {
        return Ok(());
    }
    let parent = full.parent().ok_or_else(|| format!("{rel:?} is not a file in the memory folder"))?;
    std::fs::create_dir_all(parent).map_err(|e| format!("{rel}: {e}"))?;
    let root = folder.canonicalize().map_err(|e| format!("{}: {e}", folder.display()))?;
    if !parent.canonicalize().is_ok_and(|p| p.starts_with(&root)) {
        return Err(format!("{rel:?} is not a file in the memory folder"));
    }
    std::fs::write(&full, "").map_err(|e| format!("{rel}: {e}"))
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

fn runs_in(root: &Path, project: &str) -> Vec<Run> {
    let mut out = vec![];
    for (s, m) in Session::list(root) {
        if m.project.as_deref() != Some(project) {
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
fn page_run(p: &Project, chat: &str, run: &str) -> Res<Value> {
    let plain = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if !plain(chat) || !plain(run) {
        return Err("no such run".into());
    }
    let parent = Session::open(&Session::root().join(chat)).map_err(|_| "no such chat".to_string())?;
    if parent.load_meta().map_err(err)?.project.as_deref() != Some(p.id.as_str()) {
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
                steps.push(json!({"kind": "call", "name": name, "text": cut(&arguments)}));
            }
            Item::ToolResult { call_id, output } => {
                steps.push(json!({"kind": "result", "name": names.get(&call_id), "text": cut(&output)}));
            }
            Item::Note { text } => steps.push(json!({"kind": "note", "text": cut(&text)})),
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
    let mut text = format!(
        "Improve the instructions of the {} agent from how it did in its recent runs.\n\n\
         Its file: {}\n\nRuns to read (each folder is a session; read its task.md and transcript.json):\n",
        def.name,
        def.path.display()
    );
    for r in runs {
        text.push_str(&format!("- {} ({})\n", root.join(&r.chat).join("subagents").join(&r.run).display(), r.status));
    }
    text.push_str(
        "\nFind where it went wrong or wasted steps, change the instructions in its file to prevent that, keep what \
         worked, and keep the front matter as it is. Then say what you changed and why, run by run.",
    );
    text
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

        let runs = runs_in(&root, "p-1");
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
