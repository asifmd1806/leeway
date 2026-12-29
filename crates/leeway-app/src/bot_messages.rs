//! How bots send each other work: `message_bot`, a tool of a bot's chat. The request becomes a thread of the other
//! bot's chat, run as that bot (its purpose, memory, folder, model and permission setting), with a note that another
//! bot asked for it. When the thread's turn ends, its reply goes back to the asking bot's chat as a report, which
//! wakes it, and the other bot's chat gets it as a note (see [`leeway_core::thread::report`]). A follow-up to the same
//! work goes to the same thread.
//!
//! A bot on another computer (an SSH host, or the person's computer for a bot on a host) is sent work through the app
//! on the person's computer (see [`leeway_core::bot_mail`] and [`crate::bot_post`]): the request becomes a thread of
//! that bot's chat there in the same way ([`take_request`]), and its reply comes back as a report. The asking bot
//! knows the work by a ticket, which a follow-up gives as `thread`.

use crate::backend::BaseRegistry;
use leeway_core::bot::{Bot, MESSAGE_BOT};
use leeway_core::bot_mail::{self, Letter, Request, Route};
use leeway_core::project::{self, Project, Projects};
use leeway_core::session::{Meta, Session};
use leeway_core::thread::{self, Asked, ThreadHost};
use leeway_core::title::TitleSource;
use leeway_core::tool::{Tool, ToolContext, ToolSpec};
use serde_json::{json, Value};
use std::path::Path;
use std::sync::Arc;

/// The tool, for a bot's chat (not its threads).
pub fn tool_for(
    config: &leeway_core::Config,
    registry: BaseRegistry,
    host: Arc<dyn ThreadHost>,
) -> Option<Arc<dyn Tool>> {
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
    /// Only the session's own bookkeeping in Leeway: nothing of the person's can be lost (see [`Tool::harmless`]).
    fn harmless(&self, _args: &Value) -> bool {
        true
    }

    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: MESSAGE_BOT.into(),
            description: leeway_prompts::render("tools/message_bot.md.jinja", ()),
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
        let me = Session::open(ctx.session_dir)
            .and_then(|s| s.load_meta())
            .map_err(|e| format!("could not read this chat: {e:#}"))?;
        if me.thread_of.is_some() {
            return Err("only a bot's chat sends other bots work, not its threads".into());
        }
        let store = Projects::load(&project::default_path()).map_err(|e| format!("{e:#}"))?;
        let asker = store.find(&self.bot).map_err(|e| format!("{e:#}"))?.clone();
        let title = arg(args, "title");
        let to = match target(&store, &asker, arg(args, "bot"))? {
            Target::Here(p) => *p,
            Target::Away(name) => return send_away(&asker, &me, &name, message, title, arg(args, "thread")),
        };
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
            let ours = m.asked_by.as_ref().is_some_and(|a| a.session == me.session_id)
                && m.thread_of.as_deref() == Some(chat.session_id.as_str());
            if !ours {
                return Err(format!(
                    "{follow} isn't work this bot asked {} for; leave `thread` out to send a new request",
                    to.name
                ));
            }
            self.host.send(&m.session_id, &text).map_err(|e| format!("couldn't send to {}: {e:#}", to.name))?;
            return Ok(format!("Sent to {} (thread {}). Its answer will arrive as a report.", to.name, m.session_id));
        }
        let asked =
            Asked { session: me.session_id.clone(), from: asker.name.clone(), to: to.name.clone(), ..Asked::default() };
        let id = start(&self.registry, &root, &to, &chat_dir, &chat, asked, &work_title(title, message), None)
            .map_err(|e| format!("couldn't reach {}: {e:#}", to.name))?;
        self.host
            .send(&id, &text)
            .map_err(|e| format!("{}'s thread {id} was made but couldn't start: {e:#}", to.name))?;
        Ok(format!(
            "Sent to {} as thread {id}. It works on it in the background and its answer arrives here as a report; carry \
             on meanwhile. To follow up on the same work, call {MESSAGE_BOT} with thread \"{id}\".",
            to.name
        ))
    }
}

/// The title of a request's thread: the one the asking bot gave, or the request's first words.
pub(crate) fn work_title(title: &str, message: &str) -> String {
    match title.trim() {
        "" => topic(message),
        t => leeway_core::title::tidy(t).unwrap_or_else(|| topic(message)),
    }
}

/// Make the thread of `to`'s chat that does a request: its session, as `to`, with who asked, and the id `id` when
/// the asking bot's computer chose it. Returns its id.
#[allow(clippy::too_many_arguments)]
fn start(
    registry: &BaseRegistry,
    root: &Path,
    to: &Project,
    chat_dir: &Path,
    chat: &Meta,
    asked: Asked,
    title: &str,
    id: Option<&str>,
) -> anyhow::Result<String> {
    let (mut config, dir) = crate::scheduler::project_config(registry, Some(to), to.model.as_deref())?;
    config.threads = false;
    config.workdir = Some(dir.clone());
    let session = match id {
        Some(id) => Session::create_as(root, id, &dir, &config, true)?,
        None => Session::create_with(root, &dir, &config, true)?,
    };
    let folder = session.dir.clone();
    let made = (|| {
        let title = format!("{}: {title}", asked.from);
        let asked_from = asked.from.clone();
        session.save_meta(&Meta { project: Some(to.id.clone()), asked_by: Some(asked), ..session.load_meta()? })?;
        thread::adopt(chat_dir, chat, &session, &title, TitleSource::Person)?;
        let prompt = std::fs::read_to_string(session.prompt_path()).unwrap_or_default();
        let prompt = leeway_core::system_prompt::SystemPrompt {
            base_prompt: Some(&prompt),
            asked_source: Some(&asked_from),
            ..Default::default()
        }
        .render();
        std::fs::write(session.prompt_path(), prompt)?;
        Ok(session.load_meta()?.session_id)
    })();
    if made.is_err() {
        let _ = std::fs::remove_dir_all(&folder);
    }
    made
}

/// Send work to bot `name`, which is on another computer: through the app's post office when this program is the
/// app (an answer at once, or why it can't go), or through this computer's outbox, which the app takes when it is
/// connected. `follow`: the ticket of work sent before.
fn send_away(
    asker: &Project,
    me: &Meta,
    name: &str,
    message: &str,
    title: &str,
    follow: &str,
) -> Result<String, String> {
    let ticket = if follow.is_empty() { leeway_core::util::new_session_id() } else { follow.to_string() };
    let req = Request {
        ticket: ticket.clone(),
        follow: !follow.is_empty(),
        from: asker.name.clone(),
        session: me.session_id.clone(),
        to: name.to_string(),
        message: message.to_string(),
        title: title.to_string(),
    };
    let then = format!(
        "Its answer arrives here as a report; carry on meanwhile. To follow up on the same work, call {MESSAGE_BOT} \
         with bot \"{name}\" and thread \"{ticket}\"."
    );
    if let Some(post) = crate::bot_post::running() {
        post.route(&req, None)?;
        return Ok(format!("Sent to {name}, on another computer, as thread {ticket}. {then}"));
    }
    bot_mail::post(&Letter::Request(req)).map_err(|e| format!("couldn't keep the request for {name}: {e:#}"))?;
    Ok(format!(
        "Sent to {name}, on another computer, as thread {ticket}. It goes there through the app on the person's \
         computer, so the answer can take longer; if it can't be delivered, a report says why. {then}"
    ))
}

/// Make the thread that does `req`, a request from a bot on another computer, for the bot it names on this computer
/// (or hand a follow-up to the thread made before), and start it. Its answers go back by `route`. Returns the
/// thread's id; an error says why nothing was sent.
pub fn take_request(
    registry: &BaseRegistry,
    host: &dyn ThreadHost,
    req: &Request,
    route: Route,
) -> Result<String, String> {
    let store = Projects::load(&project::default_path()).map_err(|e| format!("{e:#}"))?;
    let wanted = req.to.trim().to_lowercase();
    let to = store
        .projects
        .iter()
        .find(|p| {
            p.is_bot() && p.workdir.machine().is_none() && (p.name.to_lowercase() == wanted || p.id == req.to.trim())
        })
        .ok_or_else(|| format!("there's no bot named {:?} on that computer", req.to))?
        .clone();
    let root = Session::root();
    let chat = Bot::load(&to).ok().and_then(|b| b.chat).and_then(|id| {
        let s = Session::find_exact(&root, &id)?;
        Some((s.dir.clone(), s.load_meta().ok()?))
    });
    let Some((chat_dir, chat)) = chat else {
        return Err(format!("{} hasn't started yet; ask the person to open its chat once", to.name));
    };
    let text = thread::bot_message(&req.from, &req.message);
    if req.follow {
        // The thread has the ticket as its id; it has to be one this bot's chat made for the same asking chat.
        let m = Session::find_exact(&root, &req.ticket).and_then(|s| s.load_meta().ok());
        let ours = m.as_ref().is_some_and(|m| {
            m.thread_of.as_deref() == Some(chat.session_id.as_str())
                && m.asked_by.as_ref().is_some_and(|a| a.session == route.session && a.route.as_ref() == Some(&route))
        });
        if !ours {
            return Err(format!(
                "{} isn't work {} asked {} for; leave `thread` out to send a new request",
                req.ticket, req.from, to.name
            ));
        }
        host.send(&req.ticket, &text).map_err(|e| format!("couldn't send to {}: {e:#}", to.name))?;
        return Ok(req.ticket.clone());
    }
    let asked =
        Asked { session: route.session.clone(), from: req.from.clone(), to: to.name.clone(), route: Some(route) };
    let id =
        start(registry, &root, &to, &chat_dir, &chat, asked, &work_title(&req.title, &req.message), Some(&req.ticket))
            .map_err(|e| format!("couldn't reach {}: {e:#}", to.name))?;
    host.send(&id, &text).map_err(|e| format!("{}'s thread {id} was made but couldn't start: {e:#}", to.name))?;
    Ok(id)
}

/// Where the bot a request names is.
enum Target {
    /// On this computer.
    Here(Box<Project>),
    /// On another computer, by its name.
    Away(String),
}

/// The bot `name` names, other than `asker`: on this computer, or on another (a bot of this computer's list on
/// another computer, or for a host's copy a bot its roster names that isn't on the host).
fn target(store: &Projects, asker: &Project, name: &str) -> Result<Target, String> {
    let others: Vec<&Project> = store.projects.iter().filter(|p| p.is_bot() && p.id != asker.id).collect();
    let wanted = name.trim().to_lowercase();
    if let Some(p) = others.iter().find(|p| p.name.to_lowercase() == wanted || p.id == name.trim()) {
        if p.workdir.machine() != asker.workdir.machine() {
            return Ok(Target::Away(p.name.clone()));
        }
        return Ok(Target::Here(Box::new((*p).clone())));
    }
    let roster = Bot::load(asker).ok().and_then(|b| b.roster).unwrap_or_default();
    let roster: Vec<&str> = roster.iter().map(|o| o.name.as_str()).filter(|n| *n != asker.name).collect();
    if let Some(n) = roster.iter().find(|n| n.to_lowercase() == wanted) {
        return Ok(Target::Away(n.to_string()));
    }
    let mut names: Vec<&str> = others.iter().map(|p| p.name.as_str()).collect();
    for n in roster {
        if !names.contains(&n) {
            names.push(n);
        }
    }
    Err(if names.is_empty() {
        "there are no other bots".into()
    } else {
        format!("no bot named {name:?}; the other bots are: {}", names.join(", "))
    })
}

/// Hand `d`, a report for bot chat `session` on this computer from work it asked a bot on another computer for, to
/// that chat, and wake it. False when this computer has no such session.
pub fn deliver_report(host: &dyn ThreadHost, session: &str, d: &thread::Delivery) -> Result<bool, String> {
    let Some(s) = Session::find_exact(&Session::root(), session) else { return Ok(false) };
    thread::deliver(&s.dir, d).map_err(|e| format!("{e:#}"))?;
    host.wake(session);
    Ok(true)
}

/// Accept a cross-host report under its stable transport operation ID. The inbox receipt is durable before returning.
pub fn deliver_report_with_id(host: &dyn ThreadHost, session: &str, d: &thread::Delivery, id: &str) -> Result<bool, String> {
    let Some(s) = Session::find_exact(&Session::root(), session) else { return Ok(false) };
    thread::deliver_with_id(&s.dir, d, &format!("bot-mail:{id}")).map_err(|e| format!("{e:#}"))?;
    host.wake(session);
    Ok(true)
}
