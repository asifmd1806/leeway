//! A bot's tasks, as the window lists them: the threads of the bot's chat (the ones its chat started, its routine
//! runs, and work other bots asked for), and the tasks the person adds themselves. A task the person adds is a thread
//! of the bot's chat like any other, run as the bot, that starts with the person's words; its report goes to the chat.
//! The bot's suggestions are the routines its chat suggested (its `suggest_routine` calls).

use super::*;
use leeway_core::thread;

/// Ordinary bot work has a distinct lifecycle from hidden channel conversations. A reservation
/// reuses its durable ID; a direct task allocates a new one. The caller is responsible for target
/// authorization, adoption, origin, cleanup policy, and dispatch (which can be ambiguous).
pub(super) enum TaskIdentity<'a> {
    New,
    Reserved(&'a str),
}

pub(super) fn prepare_local_task(
    registry: &BaseRegistry, project: &Project, root: &Path, identity: TaskIdentity<'_>,
) -> Res<Session> {
    let (mut config, dir) = crate::scheduler::project_config(registry, Some(project), project.model.as_deref()).map_err(err)?;
    config.threads = false;
    config.workdir = Some(dir.clone());
    match identity {
        TaskIdentity::New => Session::create_with(root, &dir, &config, true),
        TaskIdentity::Reserved(id) => Session::create_as(root, id, &dir, &config, true),
    }.map_err(err)
}

impl Backend {
    /// Add a task to the bot whose chat is `chat`: a new thread of the chat that starts on `text` at once. Returns the
    /// thread's id.
    pub fn add_task(&self, chat: &str, text: &str) -> Res<String> {
        let text = text.trim();
        if text.is_empty() {
            return Err("the task is empty".into());
        }
        if let Some(key) = self.session_on_host(chat) {
            let v = self.host_call(&key, "add_task", json!({"chat": chat, "text": text}))?;
            let sid = v.as_str().ok_or("the host gave no task")?.to_string();
            self.on_host.note_session(&sid, &key);
            return Ok(sid);
        }
        let root = Session::root();
        let session = Session::find_exact(&root, chat.trim()).ok_or_else(|| format!("no chat {chat:?}"))?;
        let meta = session.load_meta().map_err(err)?;
        if meta.thread_of.is_some() {
            return Err("tasks are added to a bot's chat, not to one of its tasks".into());
        }
        let store = Projects::load(&project::default_path()).map_err(err)?;
        let p = meta
            .project
            .as_deref()
            .and_then(|id| store.find(id).ok())
            .filter(|p| p.is_bot())
            .ok_or("only a bot's chat takes tasks")?
            .clone();
        let task = prepare_local_task(&self.registry, &p, &root, TaskIdentity::New)?;
        let folder = task.dir.clone();
        let title = leeway_core::title::fallback(text);
        let made = thread::adopt(&session.dir, &meta, &task, &title, TitleSource::Task)
            .and_then(|_| Ok(task.load_meta()?.session_id));
        let sid = match made {
            Ok(sid) => sid,
            Err(e) => {
                let _ = std::fs::remove_dir_all(&folder);
                return Err(format!("{e:#}"));
            }
        };
        if !self.pool.deliver(&sid, Cmd::Send(text.to_string())).map_err(err)? {
            return Err("The task was made but is open somewhere else, so it couldn't start.".into());
        }
        Ok(sid)
    }

    /// Mark the task `id` (a thread of a chat) complete, or open it again. It opens again by itself when it next runs.
    pub fn complete_task(&self, id: &str, complete: bool) -> Res<()> {
        if let Some(key) = self.session_on_host(id) {
            return on_host::typed(self.host_call(&key, "complete_task", json!({"id": id, "complete": complete})));
        }
        let task = Session::find_exact(&Session::root(), id.trim()).ok_or_else(|| format!("no task {id:?}"))?;
        let meta = task.load_meta().map_err(err)?;
        if meta.thread_of.is_none() {
            return Err("only a task can be marked complete".into());
        }
        if complete && !task.is_running() && !thread::is_complete(&task, &meta) {
            // A TaskCompleted hook can keep the task open.
            let (config, workdir) = crate::worker::resume_config(&task).map_err(err)?;
            if let Some(h) = crate::app_hooks::AppHooks::new(&self.registry, &config, &workdir, Some(task.clone())) {
                let (source, fields) = thread::hook_fields(&task, &meta);
                let r = h.fire("TaskCompleted", &source, &fields);
                if let Some(why) = r.block.or(r.stop_turn) {
                    return Err(format!("A TaskCompleted hook kept the task open: {why}"));
                }
            }
        }
        thread::set_complete(&task, complete).map_err(err)
    }

    /// The routines the bot whose chat is `chat` suggested there, newest first, each once. The window leaves out the
    /// ones the person added or dismissed.
    pub fn chat_suggestions(&self, chat: &str) -> Res<Vec<Value>> {
        if let Some(key) = self.session_on_host(chat) {
            return on_host::typed(self.host_call(&key, "chat_suggestions", json!({"chat": chat})));
        }
        let session = Session::find_exact(&Session::root(), chat.trim()).ok_or_else(|| format!("no chat {chat:?}"))?;
        let items = session.items().map_err(err)?;
        Ok(crate::routines::suggested(&items))
    }
}
