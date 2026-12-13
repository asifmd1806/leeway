//! How bots send each other work: `message_bot`, a tool of a bot's chat. The request becomes a thread of the other
//! bot's chat, run as that bot (its purpose, memory, folder, model and permission setting), with a note that another
//! bot asked for it. When the thread's turn ends, its reply goes back to the asking bot's chat as a report, which
//! wakes it, and the other bot's chat gets it as a note (see [`leeway_core::thread::report`]). A follow-up to the same
//! work goes to the same thread. Bots on another computer can't be sent work.

use crate::backend::BaseRegistry;
use leeway_core::bot::{Bot, MESSAGE_BOT};
use leeway_core::project::{self, Project, Projects};
use leeway_core::session::{Meta, Session};
use leeway_core::thread::{self, Asked, ThreadHost};
use leeway_core::title::TitleSource;
use leeway_core::tool::{Tool, ToolContext, ToolSpec};
use serde_json::{json, Value};
use std::path::Path;
use std::sync::Arc;

/// The tool, for a bot's chat (not its threads).
pub fn tool_for(config: &leeway_core::Config, registry: BaseRegistry, host: Arc<dyn ThreadHost>) -> Option<Arc<dyn Tool>> {
    let bot = config.project.clone().filter(|_| config.bot.is_some() && config.threads)?;
    Some(Arc::new(MessageBot { bot, registry, host }))
}

struct MessageBot {
    /// The asking bot's project id.
    bot: String,
    registry: BaseRegistry,
    host: Arc<dyn ThreadHost>,
}

fn arg<'a>(args: &'a Value, key: &str) -> &'a str {
    args.get(key).and_then(Value::as_str).unwrap_or("").trim()
}

/// A short title for a request: its first words.
fn topic(message: &str) -> String {
    let words: Vec<&str> = message.split_whitespace().take(6).collect();
    let mut t = words.join(" ");
    if message.split_whitespace().count() > 6 {
        t.push('…');
    }
    t
}

impl Tool for MessageBot {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: MESSAGE_BOT.into(),
            description: "Send another of the person's bots a request. It does the work as itself, with its own memory \
                and tools, in a thread of its chat, and its answer comes back here as a report; carry on meanwhile and \
                don't wait or poll. Write the request to stand alone: it hasn't seen this conversation. To follow up on \
                the same work, give the `thread` id this tool returned."
                .into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "bot": {"type": "string", "description": "The other bot's name."},
                    "message": {"type": "string", "description": "The request, written for someone who hasn't seen this conversation."},
                    "title": {"type": "string", "description": "A short name for the work, a few words (optional)."},
                    "thread": {"type": "string", "description": "For a follow-up: the thread id an earlier call returned."}
                },
                "required": ["bot", "message"]
            }),
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        self.send(args, ctx).map_err(|e| format!("{MESSAGE_BOT}: {e}"))
    }
}

impl MessageBot {
    fn send(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let message = arg(args, "message");
        if message.is_empty() {
            return Err("`message` is empty; nothing was sent".into());
        }
        let me = Session::open(ctx.session_dir).and_then(|s| s.load_meta()).map_err(|e| format!("could not read this chat: {e:#}"))?;
        if me.thread_of.is_some() {
            return Err("only a bot's chat sends other bots work, not its threads".into());
        }
        let store = Projects::load(&project::default_path()).map_err(|e| format!("{e:#}"))?;
        let asker = store.find(&self.bot).map_err(|e| format!("{e:#}"))?.clone();
        let to = target(&store, &asker, arg(args, "bot"))?;
        let chat = Bot::load(&to).ok().and_then(|b| b.chat);
        let root = ctx.session_dir.parent().map(Path::to_path_buf).unwrap_or_else(Session::root);
        let Some((chat_dir, chat)) = chat.and_then(|id| {
            let s = Session::find_exact(&root, &id)?;
            Some((s.dir.clone(), s.load_meta().ok()?))
        }) else {
            return Err(format!("{} hasn't started yet; ask the person to open its chat once", to.name));
        };
        let text = thread::bot_message(&asker.name, message);
        let follow = arg(args, "thread");
        if !follow.is_empty() {
            let s = Session::find_exact(&root, follow).ok_or_else(|| format!("no thread {follow:?}"))?;
            let m = s.load_meta().map_err(|e| format!("{e:#}"))?;
            let ours = m.asked_by.as_ref().is_some_and(|a| a.session == me.session_id) && m.thread_of.as_deref() == Some(chat.session_id.as_str());
            if !ours {
                return Err(format!("{follow} isn't work this bot asked {} for; leave `thread` out to send a new request", to.name));
            }
            self.host.send(&m.session_id, &text).map_err(|e| format!("couldn't send to {}: {e:#}", to.name))?;
            return Ok(format!("Sent to {} (thread {}). Its answer will arrive as a report.", to.name, m.session_id));
        }
        let title = match arg(args, "title") {
            "" => topic(message),
            t => leeway_core::title::tidy(t).unwrap_or_else(|| topic(message)),
        };
        let id = self.start(&root, &asker, &to, &chat_dir, &chat, &me, &title).map_err(|e| format!("couldn't reach {}: {e:#}", to.name))?;
        self.host.send(&id, &text).map_err(|e| format!("{}'s thread {id} was made but couldn't start: {e:#}", to.name))?;
        Ok(format!(
            "Sent to {} as thread {id}. It works on it in the background and its answer arrives here as a report; carry \
             on meanwhile. To follow up on the same work, call {MESSAGE_BOT} with thread \"{id}\".",
            to.name
        ))
    }

    /// Make the thread of `to`'s chat that does the request: its session, as `to`, with who asked. Returns its id.
    #[allow(clippy::too_many_arguments)]
    fn start(&self, root: &Path, asker: &Project, to: &Project, chat_dir: &Path, chat: &Meta, me: &Meta, title: &str) -> anyhow::Result<String> {
        let (mut config, dir) = crate::scheduler::project_config(&self.registry, Some(to), to.model.as_deref())?;
        config.threads = false;
        config.workdir = Some(dir.clone());
        let session = Session::create_with(root, &dir, &config, true)?;
        let folder = session.dir.clone();
        let made = (|| {
            let title = format!("{}: {title}", asker.name);
            let asked = Asked { session: me.session_id.clone(), from: asker.name.clone(), to: to.name.clone() };
            session.save_meta(&Meta { project: Some(to.id.clone()), asked_by: Some(asked), ..session.load_meta()? })?;
            thread::adopt(chat_dir, chat, &session, &title, TitleSource::Person)?;
            let prompt = std::fs::read_to_string(session.prompt_path()).unwrap_or_default();
            std::fs::write(session.prompt_path(), format!("{prompt}{}", thread::asked_note(&asker.name)))?;
            Ok(session.load_meta()?.session_id)
        })();
        if made.is_err() {
            let _ = std::fs::remove_dir_all(&folder);
        }
        made
    }
}

/// The bot `name` names, other than `asker`, on the same computer.
fn target(store: &Projects, asker: &Project, name: &str) -> Result<Project, String> {
    let others: Vec<&Project> = store.projects.iter().filter(|p| p.is_bot() && p.id != asker.id).collect();
    let wanted = name.trim().to_lowercase();
    let found = others.iter().find(|p| p.name.to_lowercase() == wanted || p.id == name.trim());
    let Some(p) = found else {
        let names: Vec<&str> = others.iter().map(|p| p.name.as_str()).collect();
        return Err(if names.is_empty() {
            "there are no other bots".into()
        } else {
            format!("no bot named {name:?}; the other bots are: {}", names.join(", "))
        });
    };
    if p.workdir.machine() != asker.workdir.machine() {
        return Err(format!("{} runs on another computer, so it can't be sent work from here; suggest the person ask it", p.name));
    }
    Ok((*p).clone())
}
