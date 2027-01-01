//! Bot notifications: each bot's `notify` call is retained in the history and, when that bot is On,
//! goes out independently on the next delivery poll. Off keeps the note quietly in history, without
//! a system notification or unread badge. Priority and category are descriptive metadata, not a
//! delivery policy. The desktop window or scheduler takes pending items under the file lock so each
//! goes out once. Tool approvals and other waits for the person are independent.

use leeway_core::session::Session;
use leeway_core::tool::{Tool, ToolContext, ToolSpec};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub const NOTIFY: &str = "notify";

/// How long items are kept, read or not.
pub const KEEP_S: f64 = 30.0 * 86_400.0;

/// A window that hasn't asked for what is due this long is gone: `leeway scheduler run` shows them instead.
pub const WINDOW_GONE_S: f64 = 20.0;
const TITLE_MAX: usize = 80;
const BODY_MAX: usize = 300;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Priority {
    Urgent,
    #[default]
    Normal,
    Low,
}

/// Whether a bot's notes go out as system notifications.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BotSetting {
    #[default]
    All,
    // Urgent-only was a partially muted preference. Do not silently broaden it.
    #[serde(alias = "urgent")]
    Off,
}

/// Settings > Notifications. Retired fields in older settings are ignored by serde.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    /// Each bot's setting, by project id; an omitted bot is On.
    pub bots: BTreeMap<String, BotSetting>,
}

impl Prefs {
    pub fn normalized(mut self) -> Prefs {
        self.bots.retain(|_, s| *s != BotSetting::All);
        self
    }

    pub fn bot(&self, id: &str) -> BotSetting {
        self.bots.get(id).copied().unwrap_or_default()
    }
}

/// Where an item is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    /// Waiting for the next delivery poll.
    #[default]
    Pending,
    /// Went out (or would have, but the person was looking at its chat).
    Shown,
    /// Only in the list.
    Listed,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub id: String,
    /// When the bot sent it (Unix seconds).
    pub at: f64,
    /// The bot's project id and name.
    pub bot: String,
    pub bot_name: String,
    /// The session it came from (the bot's chat, a task or a routine run): opening the item opens it.
    pub session: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub body: String,
    pub priority: Priority,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub group: String,
    pub state: State,
    #[serde(default)]
    pub read: bool,
    /// On an SSH host: handed to the person's computer (see [`Store::take_unrelayed`]).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub relayed: bool,
    /// Original event identity on an SSH host. Retrying the same relay event is
    /// idempotent, independently of its title or category.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_id: Option<String>,
}

/// The file: retained items, oldest first, and the desktop delivery heartbeat.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Store {
    pub items: Vec<Item>,
    /// When a window (the desktop app or a `leeway serve` page) last asked for what is due.
    #[serde(skip_serializing_if = "is_zero")]
    pub window: f64,
}

fn is_zero(x: &f64) -> bool {
    *x == 0.0
}

/// A bot's call, checked.
#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    pub bot: String,
    pub bot_name: String,
    pub session: String,
    pub title: String,
    pub body: String,
    pub priority: Priority,
    pub group: String,
}

/// What became of a call, for the bot.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    /// Goes out at once.
    Now,
    /// Only in the list, and why.
    Listed(&'static str),
    /// An identical remote event was already imported.
    AlreadyImported,
}

/// One system notification for one independent item.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Out {
    pub title: String,
    pub body: String,
    /// The session clicking it opens.
    pub session: String,
    pub ids: Vec<String>,
}

pub fn default_path() -> PathBuf {
    leeway_core::config::home().join("notifications.json")
}

fn clip(s: &str, max: usize) -> String {
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.chars().count() <= max {
        return s;
    }
    let mut t: String = s.chars().take(max - 1).collect();
    t.push('…');
    t
}

/// Check a call's arguments.
pub fn checked(args: &Value) -> Result<(String, String, Priority, String), String> {
    let text = |k: &str| args.get(k).and_then(Value::as_str).unwrap_or("").trim().to_string();
    let title = clip(&text("title"), TITLE_MAX);
    if title.is_empty() {
        return Err("give the notification a title".into());
    }
    let priority = match text("priority").to_lowercase().as_str() {
        "" | "normal" => Priority::Normal,
        "urgent" => Priority::Urgent,
        "low" => Priority::Low,
        p => return Err(format!("priority {p:?} isn't one of urgent, normal, low")),
    };
    let body = args.get("body").and_then(Value::as_str).unwrap_or("").trim();
    let body: String = body.chars().take(BODY_MAX).collect();
    Ok((title, body, priority, clip(&text("group"), 40)))
}

impl Store {
    pub fn load(path: &Path) -> anyhow::Result<Store> {
        leeway_core::json_store::load(path, leeway_core::json_store::EmptyFile::Default)
    }

    fn save(&self, path: &Path) -> anyhow::Result<()> {
        leeway_core::json_store::save(path, self)
    }

    /// Read `path` under its lock, let `f` change it, and write it back if `f` succeeded.
    pub fn update<T>(path: &Path, f: impl FnOnce(&mut Store) -> anyhow::Result<T>) -> anyhow::Result<T> {
        let _held = crate::schedules::lock(path)?;
        let mut s = Store::load(path)?;
        let out = f(&mut s)?;
        s.save(path)?;
        Ok(out)
    }

    /// Drop expired history but retain pending deliveries.
    fn prune(&mut self, now: f64) {
        self.items.retain(|i| now - i.at < KEEP_S || i.state == State::Pending);
    }

    /// Add every independent bot note. Muted notes are quietly retained as read.
    pub fn add(&mut self, note: Note, prefs: &Prefs, now: f64) -> Outcome {
        self.prune(now);
        let off = prefs.bot(&note.bot) == BotSetting::Off;
        self.items.push(Item {
            id: format!("ntf-{}", leeway_core::util::new_session_id()),
            at: now,
            bot: note.bot,
            bot_name: note.bot_name,
            session: note.session,
            title: note.title,
            body: note.body,
            priority: note.priority,
            group: note.group,
            state: if off { State::Listed } else { State::Pending },
            read: off,
            relayed: false,
            remote_id: None,
        });
        if off {
            Outcome::Listed("the person turned this bot's notifications off")
        } else {
            Outcome::Now
        }
    }

    /// Import an SSH host event under this computer's policy. Only the same
    /// original event identity is deduplicated, never separate notes with the
    /// same title. Preserve its original timestamp and priority.
    pub fn import(&mut self, item: Item, bot: &str, prefs: &Prefs, now: f64) -> Outcome {
        self.prune(now);
        if self.items.iter().any(|i| i.bot == bot && i.remote_id.as_deref() == Some(item.id.as_str())) {
            return Outcome::AlreadyImported;
        }
        let note = Note {
            bot: bot.to_string(),
            bot_name: item.bot_name,
            session: item.session,
            title: item.title,
            body: item.body,
            priority: item.priority,
            group: item.group,
        };
        let outcome = self.add(note, prefs, now);
        if let Some(added) = self.items.last_mut() {
            added.at = item.at.min(now);
            added.remote_id = Some(item.id);
        }
        outcome
    }

    /// On an SSH host: the items not yet handed to the person's computer, marked handed.
    pub fn take_unrelayed(&mut self) -> Vec<Item> {
        let mut out = vec![];
        for i in self.items.iter_mut().filter(|i| !i.relayed) {
            i.relayed = true;
            out.push(i.clone());
        }
        out
    }

    /// For `leeway scheduler run`: what is due, when no window has asked for a while (else the window shows it).
    pub fn take_due_without_window(&mut self, prefs: &Prefs, now: f64) -> Vec<Out> {
        if now - self.window < WINDOW_GONE_S {
            return vec![];
        }
        self.take_due(prefs, now, |_| false)
    }

    /// Cancel pending notifications when a bot is turned Off. Keep every note
    /// in history, but clear the pending badge so enabling it later cannot replay.
    pub fn suppress_muted(&mut self, prefs: &Prefs) {
        for i in self.items.iter_mut().filter(|i| i.state == State::Pending && prefs.bot(&i.bot) == BotSetting::Off) {
            i.state = State::Listed;
            i.read = true;
        }
    }

    /// Take each pending item once. The latest preference applies at delivery,
    /// not just when the note was queued. Already-visible sessions are read and
    /// marked shown without an additional system notification.
    pub fn take_due(&mut self, prefs: &Prefs, now: f64, seen: impl Fn(&str) -> bool) -> Vec<Out> {
        self.prune(now);
        self.suppress_muted(prefs);
        let mut out = vec![];
        for i in self.items.iter_mut().filter(|i| i.state == State::Pending) {
            i.state = State::Shown;
            if seen(&i.session) {
                i.read = true;
                continue;
            }
            out.push(Out {
                title: format!("{}: {}", i.bot_name, i.title),
                body: i.body.clone(),
                session: i.session.clone(),
                ids: vec![i.id.clone()],
            });
        }
        out
    }

    /// Mark items read: `ids`, or all of them when `ids` is empty.
    pub fn mark_read(&mut self, ids: &[String]) {
        for i in self.items.iter_mut().filter(|i| ids.is_empty() || ids.contains(&i.id)) {
            i.read = true;
        }
    }

    /// Mark read every item of session `id` (the person opened it).
    pub fn mark_session_read(&mut self, id: &str) {
        for i in self.items.iter_mut().filter(|i| i.session == id) {
            i.read = true;
        }
    }

    /// Drop every item of session `id`, which was deleted: there's nothing left to open, and one still waiting
    /// to go out would bring the person to a chat that is gone.
    pub fn forget_session(&mut self, id: &str) -> bool {
        let before = self.items.len();
        self.items.retain(|i| i.session != id);
        self.items.len() != before
    }

    pub fn unread(&self) -> usize {
        self.items.iter().filter(|i| !i.read).count()
    }
}

/// The tool, for every session of a bot: its chat, its tasks and its routine runs.
pub fn tool_for(config: &leeway_core::Config) -> Option<Arc<dyn Tool>> {
    let persona = config.bot.as_ref()?;
    let bot = config.project.clone()?;
    Some(Arc::new(Notify { bot, name: persona.name.clone(), path: None }))
}

struct Notify {
    bot: String,
    name: String,
    /// The store, when not the default one (tests).
    path: Option<PathBuf>,
}

impl Tool for Notify {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: NOTIFY.into(),
            description: leeway_prompts::render("tools/notify.md.jinja", ()),
            parameters: json!({
                "type": "object",
                "properties": {
                    "title": {"type": "string", "description": "One short line, up to 80 characters: the news itself."},
                    "body": {"type": "string", "description": "A sentence or two more, plain text (optional)."},
                    "priority": {"type": "string", "enum": ["urgent", "normal", "low"]},
                    "group": {"type": "string", "description": "A few words naming the kind of news, like \"price changes\", as an optional category label."}
                },
                "required": ["title"]
            }),
        }
    }

    /// It only tells the person; it changes nothing else, so Auto-approve needn't check it.
    fn reads_only(&self, _args: &Value) -> bool {
        true
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let (title, body, priority, group) = checked(args).map_err(|e| format!("{NOTIFY}: {e}"))?;
        let session = Session::open(ctx.session_dir)
            .and_then(|s| s.load_meta())
            .map(|m| m.session_id)
            .map_err(|e| format!("{NOTIFY}: could not read this session: {e:#}"))?;
        let note = Note { bot: self.bot.clone(), bot_name: self.name.clone(), session, title, body, priority, group };
        let path = self.path.clone().unwrap_or_else(default_path);
        let now = leeway_core::util::now();
        let outcome = Store::update(&path, |s| {
            let prefs = crate::settings::DesktopSettings::load(&leeway_core::config::home()).notifications.normalized();
            Ok(s.add(note, &prefs, now))
        })
        .map_err(|e| format!("{NOTIFY}: {e:#}"))?;
        Ok(describe(&outcome))
    }
}

/// The tool's answer for the queued or quiet outcome.
pub fn describe(outcome: &Outcome) -> String {
    match outcome {
        Outcome::Now => "Queued for the next notification delivery.".into(),
        Outcome::Listed(why) => format!("Kept quietly in history ({why})."),
        Outcome::AlreadyImported => "This notification event was already received.".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(title: &str, p: Priority) -> Note {
        Note {
            bot: "b1".into(),
            bot_name: "Pricing".into(),
            session: "s1".into(),
            title: title.into(),
            body: String::new(),
            priority: p,
            group: String::new(),
        }
    }

    const T0: f64 = 1_000_000.0;

    #[test]
    fn notification_store_keeps_blank_policy_and_aborts_failed_or_malformed_updates() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("notifications.json");
        assert!(Store::load(&path).unwrap().items.is_empty());
        for blank in ["", " \n"] {
            std::fs::write(&path, blank).unwrap();
            assert!(Store::load(&path).unwrap().items.is_empty());
        }
        std::fs::write(&path, "{broken").unwrap();
        let mut called = false;
        assert!(Store::update(&path, |_| {
            called = true;
            Ok(())
        })
        .is_err());
        assert!(!called);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{broken");
        std::fs::write(&path, " ").unwrap();
        Store::update(&path, |s| {
            s.window = 123.0;
            Ok(())
        })
        .unwrap();
        let original = std::fs::read(&path).unwrap();
        assert!(Store::update::<()>(&path, |s| {
            s.window = 999.0;
            anyhow::bail!("abort")
        })
        .is_err());
        assert_eq!(std::fs::read(&path).unwrap(), original);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn notification_locked_updates_preserve_every_concurrent_change() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("notifications.json");
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    for _ in 0..10 {
                        Store::update(&path, |s| {
                            s.window += 1.0;
                            Ok(())
                        })
                        .unwrap();
                    }
                });
            }
        });
        assert_eq!(Store::load(&path).unwrap().window, 40.0);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn on_delivers_every_priority_including_identical_titles_and_categories_once() {
        let (mut s, p) = (Store::default(), Prefs::default());
        for i in 0..15 {
            let priority = [Priority::Urgent, Priority::Normal, Priority::Low][i % 3];
            let n = Note { group: "same category".into(), body: format!("detail {i}"), ..note("same title", priority) };
            assert_eq!(s.add(n, &p, T0), Outcome::Now);
        }
        let out = s.take_due(&p, T0, |_| false);
        assert_eq!(out.len(), 15);
        assert_eq!(s.unread(), 15);
        assert!(out.iter().all(|n| n.ids.len() == 1 && n.title == "Pricing: same title"));
        assert_eq!(
            out.iter().map(|n| n.body.as_str()).collect::<Vec<_>>(),
            (0..15).map(|i| format!("detail {i}")).collect::<Vec<_>>()
        );
        assert_eq!(s.items[2].priority, Priority::Low);
        assert!(s.take_due(&p, T0 + 1.0, |_| false).is_empty());
    }

    #[test]
    fn off_keeps_history_without_delivery_or_new_badge_and_never_replays_muted_items() {
        let (mut s, mut p) = (Store::default(), Prefs::default());
        s.add(note("pending", Priority::Urgent), &p, T0);
        p.bots.insert("b1".into(), BotSetting::Off);
        s.suppress_muted(&p);
        for pr in [Priority::Urgent, Priority::Normal, Priority::Low] {
            assert!(matches!(s.add(note("muted", pr), &p, T0), Outcome::Listed(_)));
        }
        assert!(s.take_due(&p, T0, |_| false).is_empty());
        assert_eq!(s.items.len(), 4);
        assert_eq!(s.unread(), 0);
        assert!(s.items.iter().all(|i| i.state == State::Listed));
        p.bots.clear();
        assert!(s.take_due(&p, T0, |_| false).is_empty());
        s.add(note("new", Priority::Low), &p, T0);
        assert_eq!(s.take_due(&p, T0, |_| false).len(), 1);
    }

    #[test]
    fn latest_policy_is_checked_when_taking_queued_items_and_other_bots_are_independent() {
        let (mut s, mut p) = (Store::default(), Prefs::default());
        s.add(note("queued", Priority::Urgent), &p, T0);
        s.add(Note { bot: "b2".into(), ..note("other", Priority::Low) }, &p, T0);
        p.bots.insert("b1".into(), BotSetting::Off);
        let out = s.take_due(&p, T0, |_| false);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].title, "Pricing: other");
        assert_eq!(s.items[0].state, State::Listed);
        assert_eq!(s.unread(), 1);
    }

    #[test]
    fn existing_pending_records_are_read_without_obsolete_scheduling_fields() {
        let (mut s, p) = (Store::default(), Prefs::default());
        s.add(note("one", Priority::Normal), &p, T0);
        s.add(note("two", Priority::Normal), &p, T0);
        let mut old = serde_json::to_value(&s).unwrap();
        old["items"][0]["due"] = json!(T0 + 3600.0);
        old["items"][1]["due"] = json!(T0 + 3600.0);
        old["sent"] = json!([{"at":T0,"bot":"b1","urgent":true}]);
        let mut loaded: Store = serde_json::from_value(old).unwrap();
        let out = loaded.take_due(&p, T0, |_| false);
        assert_eq!(out.iter().map(|n| n.title.as_str()).collect::<Vec<_>>(), ["Pricing: one", "Pricing: two"]);
        assert!(loaded.take_due(&p, T0 + 1.0, |_| false).is_empty());
    }

    #[test]
    fn looking_at_the_chat_shows_nothing() {
        let (mut s, p) = (Store::default(), Prefs::default());
        s.add(note("a", Priority::Urgent), &p, T0);
        assert!(s.take_due(&p, T0, |id| id == "s1").is_empty());
        assert_eq!(s.unread(), 0);
    }

    #[test]
    fn prefs_normalize_and_args_check() {
        let p: Prefs =
            serde_json::from_value(json!({"digest_min":15,"per_hour":3,"bots":{"a":"all","b":"urgent","c":"off"}}))
                .unwrap();
        let p = p.normalized();
        assert_eq!(p.bot("a"), BotSetting::All);
        assert_eq!(p.bot("b"), BotSetting::Off);
        assert_eq!(p.bot("c"), BotSetting::Off);
        assert_eq!(serde_json::to_value(&p).unwrap(), json!({"bots":{"b":"off","c":"off"}}));
        assert!(checked(&json!({"title": " "})).is_err());
        assert!(checked(&json!({"title": "x", "priority": "high"})).is_err());
        let (t, _, pr, _) = checked(&json!({"title": "x".repeat(200)})).unwrap();
        assert_eq!((t.chars().count(), pr), (80, Priority::Normal));
    }

    #[test]
    fn the_store_round_trips_and_keeps_30_days() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("notifications.json");
        let p = Prefs::default();
        Store::update(&path, |s| {
            s.add(note("old", Priority::Low), &p, T0);
            s.take_due(&p, T0, |_| false);
            Ok(())
        })
        .unwrap();
        Store::update(&path, |s| Ok(s.add(note("new", Priority::Low), &p, T0 + KEEP_S + 1.0))).unwrap();
        let s = Store::load(&path).unwrap();
        assert_eq!(s.items.iter().map(|i| i.title.as_str()).collect::<Vec<_>>(), ["new"]);
        Store::update(&path, |s| {
            s.mark_read(&[]);
            Ok(())
        })
        .unwrap();
        assert_eq!(Store::load(&path).unwrap().unread(), 0);
    }

    #[test]
    fn host_relay_retains_distinct_events_and_original_time_and_priority() {
        let prefs = Prefs::default();
        let mut host = Store::default();
        host.add(note("same", Priority::Urgent), &prefs, 1_000.0);
        host.add(note("same", Priority::Urgent), &prefs, 1_000.0);
        let items = host.take_unrelayed();
        assert_eq!(items.len(), 2);
        assert!(host.take_unrelayed().is_empty());
        let mut here = Store::default();
        assert_eq!(here.import(items[0].clone(), "here-id", &prefs, 1_200.0), Outcome::Now);
        assert_eq!(here.import(items[0].clone(), "here-id", &prefs, 1_200.0), Outcome::AlreadyImported);
        assert_eq!(here.import(items[1].clone(), "here-id", &prefs, 1_200.0), Outcome::Now);
        assert_eq!(here.items.len(), 2);
        assert_eq!(here.items[1].priority, Priority::Urgent);
        assert_eq!(here.items[1].at, 1_000.0);
        assert_eq!(here.take_due(&prefs, 1_200.0, |_| false).len(), 2);
        assert!(here.take_due(&prefs, 1_201.0, |_| false).is_empty());
    }

    #[test]
    fn the_login_scheduler_shows_them_only_without_a_window() {
        let prefs = Prefs::default();
        let mut s = Store::default();
        s.add(note("Now", Priority::Urgent), &prefs, 100.0);
        s.window = 95.0;
        assert!(s.take_due_without_window(&prefs, 100.0).is_empty(), "a window is showing them");
        assert_eq!(s.take_due_without_window(&prefs, 95.0 + WINDOW_GONE_S).len(), 1);
    }
}
