//! Bot notifications: what a bot tells the person outside its chat. A bot's sessions (its chat, its tasks and its
//! routine runs) have the `notify` tool; each call becomes an item in `~/.leeway/notifications.json`, kept 30 days,
//! that the window lists and counts, and that may also go out as a system notification:
//!
//! * **urgent** goes out at once, at most [`URGENT_PER_BOT_HOUR`] per bot an hour; the rest are taken as normal.
//! * **normal** waits for the bot's digest: the first one starts a window ([`Prefs::digest_min`], 30 minutes unless
//!   the person picked another), and when it ends everything the bot sent meanwhile goes out as one notification.
//! * **low** never goes out; it is only in the list.
//!
//! Over all bots, at most [`Prefs::per_hour`] system notifications go out an hour (urgent included); what is due
//! past that waits until the hour has room, and goes out together. A bot set to Urgent only keeps its normal items
//! in the list; one set to Off keeps everything in the list. The same title from the same bot, while the first is
//! still waiting, is kept once.
//!
//! Any program may add items (a bot runs in the desktop app, `leeway serve` or `leeway scheduler run`), and the
//! program that shows system notifications takes what is due with [`take_due`], under the file's lock, so each goes
//! out once. Tool calls that wait on the person are not items here: they go out at once, as before.

use leeway_core::session::Session;
use leeway_core::tool::{Tool, ToolContext, ToolSpec};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub const NOTIFY: &str = "notify";

/// Urgent items one bot may send out in an hour; later ones are taken as normal.
pub const URGENT_PER_BOT_HOUR: usize = 3;

/// How long items are kept, read or not.
pub const KEEP_S: f64 = 30.0 * 86_400.0;

const HOUR: f64 = 3_600.0;
/// A window that hasn't asked for what is due this long is gone: `leeway scheduler run` shows them instead.
pub const WINDOW_GONE_S: f64 = 20.0;
/// An item from an SSH host this much older than its arrival came while the host wasn't connected: it goes out in
/// its bot's digest straight away, urgent or not, so a backlog doesn't arrive as one notification each.
pub const LATE_S: f64 = 120.0;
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

/// Which of a bot's items may go out as system notifications (Settings > Notifications, and the bot's settings).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BotSetting {
    #[default]
    All,
    Urgent,
    Off,
}

/// Settings > Notifications.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    /// Minutes a bot's normal items wait to go out together: 15, 30 or 60.
    pub digest_min: u32,
    /// System notifications an hour, all bots together: 3, 6 or 12.
    pub per_hour: u32,
    /// Each bot's setting, by its project id; a bot not here is [`BotSetting::All`].
    pub bots: BTreeMap<String, BotSetting>,
}

impl Default for Prefs {
    fn default() -> Prefs {
        Prefs { digest_min: 30, per_hour: 6, bots: BTreeMap::new() }
    }
}

impl Prefs {
    pub fn normalized(mut self) -> Prefs {
        if !matches!(self.digest_min, 15 | 30 | 60) {
            self.digest_min = 30;
        }
        if !matches!(self.per_hour, 3 | 6 | 12) {
            self.per_hour = 6;
        }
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
    /// Waiting to go out as a system notification, at `due`.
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
    /// For a pending item: when it is due to go out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub due: Option<f64>,
    #[serde(default)]
    pub read: bool,
    /// On an SSH host: handed to the person's computer (see [`Store::take_unrelayed`]).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub relayed: bool,
}

/// The file: the items, oldest first, and when system notifications went out (for the hourly limits).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Store {
    pub items: Vec<Item>,
    /// (when, bot, whether it carried an urgent item), the last hour's.
    pub sent: Vec<Sent>,
    /// When a window (the desktop app or a `leeway serve` page) last asked for what is due.
    #[serde(skip_serializing_if = "is_zero")]
    pub window: f64,
}

fn is_zero(x: &f64) -> bool {
    *x == 0.0
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Sent {
    pub at: f64,
    pub bot: String,
    #[serde(default)]
    pub urgent: bool,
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
    /// Goes out with the bot's digest at this time (Unix seconds).
    Digest(f64),
    /// Only in the list, and why.
    Listed(&'static str),
    /// The same title is already waiting to go out.
    Same,
}

/// One system notification to show: a single item, or a bot's digest.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Out {
    pub title: String,
    pub body: String,
    /// The session clicking it opens: the newest item's.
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

    /// Drop what is older than [`KEEP_S`], and sends older than an hour.
    fn prune(&mut self, now: f64) {
        self.items.retain(|i| now - i.at < KEEP_S || i.state == State::Pending);
        self.sent.retain(|s| now - s.at < HOUR);
    }

    /// Add a bot's note, deciding when it goes out.
    pub fn add(&mut self, note: Note, prefs: &Prefs, now: f64) -> Outcome {
        self.prune(now);
        let same = self
            .items
            .iter()
            .any(|i| i.bot == note.bot && i.state == State::Pending && i.title.eq_ignore_ascii_case(&note.title));
        if same {
            return Outcome::Same;
        }
        let mut priority = note.priority;
        let setting = prefs.bot(&note.bot);
        let urgent_sent = self.sent.iter().filter(|s| s.bot == note.bot && s.urgent).count()
            + self
                .items
                .iter()
                .filter(|i| i.bot == note.bot && i.state == State::Pending && i.priority == Priority::Urgent)
                .count();
        if priority == Priority::Urgent && urgent_sent >= URGENT_PER_BOT_HOUR {
            priority = Priority::Normal;
        }
        let (state, due, outcome) = match (priority, setting) {
            (Priority::Low, _) => (State::Listed, None, Outcome::Listed("low priority")),
            (_, BotSetting::Off) => {
                (State::Listed, None, Outcome::Listed("the person turned this bot's notifications off"))
            }
            (Priority::Normal, BotSetting::Urgent) => {
                (State::Listed, None, Outcome::Listed("the person gets only urgent ones from this bot"))
            }
            (Priority::Urgent, _) => (State::Pending, Some(now), Outcome::Now),
            (Priority::Normal, BotSetting::All) => {
                // Join the digest the bot already has waiting, or start one.
                let due = self
                    .items
                    .iter()
                    .filter(|i| i.bot == note.bot && i.state == State::Pending && i.priority == Priority::Normal)
                    .filter_map(|i| i.due)
                    .fold(None, |a: Option<f64>, d| Some(a.map_or(d, |a| a.min(d))))
                    .unwrap_or(now + f64::from(prefs.digest_min) * 60.0);
                (State::Pending, Some(due), Outcome::Digest(due))
            }
        };
        self.items.push(Item {
            id: format!("ntf-{}", leeway_core::util::new_session_id()),
            at: now,
            bot: note.bot,
            bot_name: note.bot_name,
            session: note.session,
            title: note.title,
            body: note.body,
            // An urgent one over the bot's limit is kept as normal, so the list shows what it went out as.
            priority,
            group: note.group,
            state,
            due,
            read: false,
            relayed: false,
        });
        outcome
    }

    /// Add an item a bot on an SSH host sent, as bot `bot` of this computer, by this computer's rules. One that came
    /// [`LATE_S`] or more before `now` goes out with its bot's digest at once (urgent ones too).
    pub fn import(&mut self, item: Item, bot: &str, prefs: &Prefs, now: f64) -> Outcome {
        let late = now - item.at >= LATE_S;
        let priority = if late && item.priority == Priority::Urgent { Priority::Normal } else { item.priority };
        let note = Note {
            bot: bot.to_string(),
            bot_name: item.bot_name,
            session: item.session,
            title: item.title,
            body: item.body,
            priority,
            group: item.group,
        };
        let outcome = self.add(note, prefs, now);
        if outcome != Outcome::Same {
            if let Some(added) = self.items.last_mut() {
                added.at = item.at.min(now);
            }
            if late {
                for i in self.items.iter_mut().filter(|i| i.bot == bot && i.state == State::Pending) {
                    i.due = Some(now);
                }
            }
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

    /// The pending items due by `now`, as the system notifications to show (one per bot), marked shown. Items whose
    /// session `seen` says the person is looking at are marked shown and read, with nothing shown. What the hourly
    /// limit leaves waits, and goes out with a later one.
    pub fn take_due(&mut self, prefs: &Prefs, now: f64, seen: impl Fn(&str) -> bool) -> Vec<Out> {
        self.prune(now);
        for i in self.items.iter_mut().filter(|i| i.state == State::Pending && seen(&i.session)) {
            i.state = State::Shown;
            i.read = true;
            i.due = None;
        }
        // Bots with something due, the one due first first; urgent before the rest.
        let mut bots: Vec<(bool, f64, String)> = vec![];
        for i in self.items.iter().filter(|i| i.state == State::Pending && i.due.is_some_and(|d| d <= now)) {
            let urgent = i.priority == Priority::Urgent;
            match bots.iter_mut().find(|b| b.2 == i.bot) {
                Some(b) => {
                    b.0 |= urgent;
                    b.1 = b.1.min(i.due.unwrap_or(now));
                }
                None => bots.push((urgent, i.due.unwrap_or(now), i.bot.clone())),
            }
        }
        bots.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.total_cmp(&b.1)));
        let room = (prefs.per_hour as usize).saturating_sub(self.sent.len());
        let mut out = vec![];
        for (n, (urgent, _, bot)) in bots.into_iter().enumerate() {
            if n >= room {
                break;
            }
            // Everything of the bot's that is waiting goes now, due or not: one notification says it all.
            let mut items: Vec<&mut Item> =
                self.items.iter_mut().filter(|i| i.bot == bot && i.state == State::Pending).collect();
            items.sort_by(|a, b| {
                (b.priority == Priority::Urgent).cmp(&(a.priority == Priority::Urgent)).then(a.at.total_cmp(&b.at))
            });
            out.push(digest(&items));
            for i in items {
                i.state = State::Shown;
                i.due = None;
            }
            self.sent.push(Sent { at: now, bot, urgent });
        }
        // What is due but over the limit waits for the hour to have room.
        if let Some(free) =
            self.sent.iter().map(|s| s.at + HOUR).fold(None, |a: Option<f64>, t| Some(a.map_or(t, |a| a.min(t))))
        {
            if self.sent.len() >= prefs.per_hour as usize {
                for i in self.items.iter_mut().filter(|i| i.state == State::Pending && i.due.is_some_and(|d| d <= now))
                {
                    i.due = Some(free);
                }
            }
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

/// The notification for a bot's waiting items (not empty), urgent first then oldest first.
fn digest(items: &[&mut Item]) -> Out {
    let bot = &items[0].bot_name;
    let session = items.iter().max_by(|a, b| a.at.total_cmp(&b.at)).map(|i| i.session.clone()).unwrap_or_default();
    let ids = items.iter().map(|i| i.id.clone()).collect();
    if let [one] = items {
        let title = format!("{bot}: {}", one.title);
        return Out { title, body: one.body.clone(), session, ids };
    }
    // Lines by group: a group's items fold into one line with their count.
    let mut lines: Vec<(String, usize)> = vec![];
    for i in items {
        let key = if i.group.is_empty() { i.title.clone() } else { i.group.clone() };
        match lines.iter_mut().find(|l| !i.group.is_empty() && l.0 == key) {
            Some(l) => l.1 += 1,
            None => lines.push((key, 1)),
        }
    }
    let shown: Vec<String> =
        lines.iter().take(2).map(|(t, n)| if *n > 1 { format!("{t} ({n})") } else { t.clone() }).collect();
    let rest: usize = lines.iter().skip(2).map(|l| l.1).sum();
    let mut body = shown.join("\n");
    if rest > 0 {
        body.push_str(&format!("\nand {rest} more"));
    }
    Out { title: format!("{bot}: {} updates", items.len()), body, session, ids }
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
                    "group": {"type": "string", "description": "A few words naming the kind of news, like \"price changes\", so several fold into one line of a digest (optional)."}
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
        let prefs = crate::settings::DesktopSettings::load(&leeway_core::config::home()).notifications.normalized();
        let note = Note { bot: self.bot.clone(), bot_name: self.name.clone(), session, title, body, priority, group };
        let path = self.path.clone().unwrap_or_else(default_path);
        let now = leeway_core::util::now();
        let outcome = Store::update(&path, |s| Ok(s.add(note, &prefs, now))).map_err(|e| format!("{NOTIFY}: {e:#}"))?;
        Ok(describe(&outcome, priority))
    }
}

/// `at` on this computer's clock: `14:30`.
fn clock(at: f64) -> String {
    match jiff::Timestamp::from_second(at.floor() as i64) {
        Ok(t) => t.to_zoned_datetime(jiff::tz::TimeZone::system()).strftime("%H:%M").to_string(),
        Err(_) => String::new(),
    }
}

/// The tool's answer for `outcome`.
pub fn describe(outcome: &Outcome, asked: Priority) -> String {
    match outcome {
        Outcome::Now => "Sent: it shows now.".into(),
        Outcome::Digest(at) => {
            let when = clock(*at);
            if asked == Priority::Urgent {
                format!("In the list, and in your next digest ({when}): you've sent the most urgent ones this hour.")
            } else {
                format!("In the list, and in your next digest ({when}).")
            }
        }
        Outcome::Listed(why) => format!("In the list only ({why})."),
        Outcome::Same => "Already waiting to go out with the same title; not added again.".into(),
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
        assert!(Store::update(&path, |_| { called = true; Ok(()) }).is_err());
        assert!(!called);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{broken");
        std::fs::write(&path, " ").unwrap();
        Store::update(&path, |s| { s.window = 123.0; Ok(()) }).unwrap();
        let original = std::fs::read(&path).unwrap();
        assert!(Store::update::<()>(&path, |s| { s.window = 999.0; anyhow::bail!("abort") }).is_err());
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
                        Store::update(&path, |s| { s.window += 1.0; Ok(()) }).unwrap();
                    }
                });
            }
        });
        assert_eq!(Store::load(&path).unwrap().window, 40.0);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn urgent_goes_now_normal_waits_low_lists() {
        let (mut s, p) = (Store::default(), Prefs::default());
        assert_eq!(s.add(note("a", Priority::Urgent), &p, T0), Outcome::Now);
        assert_eq!(s.add(note("b", Priority::Normal), &p, T0), Outcome::Digest(T0 + 1800.0));
        assert_eq!(s.add(note("c", Priority::Low), &p, T0), Outcome::Listed("low priority"));
        // The urgent one goes now and takes the bot's waiting digest with it.
        let out = s.take_due(&p, T0, |_| false);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].title, "Pricing: 2 updates");
        assert_eq!(out[0].body, "a\nb");
        assert_eq!(s.unread(), 3);
        assert!(s.take_due(&p, T0 + 3600.0, |_| false).is_empty());
    }

    #[test]
    fn normal_items_join_one_digest() {
        let (mut s, p) = (Store::default(), Prefs::default());
        s.add(note("one", Priority::Normal), &p, T0);
        assert_eq!(s.add(note("two", Priority::Normal), &p, T0 + 600.0), Outcome::Digest(T0 + 1800.0));
        assert!(s.take_due(&p, T0 + 1799.0, |_| false).is_empty());
        let out = s.take_due(&p, T0 + 1800.0, |_| false);
        assert_eq!(
            out,
            vec![Out {
                title: "Pricing: 2 updates".into(),
                body: "one\ntwo".into(),
                session: "s1".into(),
                ids: out[0].ids.clone()
            }]
        );
        // A single item shows as itself.
        s.add(note("three", Priority::Normal), &p, T0 + 2000.0);
        let out = s.take_due(&p, T0 + 4000.0, |_| false);
        assert_eq!(out[0].title, "Pricing: three");
    }

    #[test]
    fn groups_fold_and_the_rest_is_counted() {
        let (mut s, p) = (Store::default(), Prefs::default());
        for t in ["x1", "x2", "x3"] {
            s.add(Note { group: "price changes".into(), ..note(t, Priority::Normal) }, &p, T0);
        }
        s.add(note("launch", Priority::Normal), &p, T0);
        s.add(note("hiring", Priority::Normal), &p, T0);
        let out = s.take_due(&p, T0 + 1800.0, |_| false);
        assert_eq!(out[0].title, "Pricing: 5 updates");
        assert_eq!(out[0].body, "price changes (3)\nlaunch\nand 1 more");
    }

    #[test]
    fn urgent_over_the_bot_limit_is_normal() {
        let (mut s, p) = (Store::default(), Prefs::default());
        for n in 0..3 {
            assert_eq!(s.add(note(&format!("u{n}"), Priority::Urgent), &p, T0), Outcome::Now);
            s.take_due(&p, T0, |_| false);
        }
        assert!(matches!(s.add(note("u3", Priority::Urgent), &p, T0), Outcome::Digest(_)));
        assert_eq!(s.items.last().unwrap().priority, Priority::Normal);
        // An hour on, urgent goes at once again.
        assert_eq!(s.add(note("u4", Priority::Urgent), &p, T0 + 3601.0), Outcome::Now);
    }

    #[test]
    fn hourly_limit_holds_the_rest_until_there_is_room() {
        let p = Prefs { per_hour: 3, ..Prefs::default() };
        let mut s = Store::default();
        for b in 0..5 {
            s.add(Note { bot: format!("b{b}"), ..note("hi", Priority::Urgent) }, &p, T0);
        }
        assert_eq!(s.take_due(&p, T0, |_| false).len(), 3);
        assert!(s.take_due(&p, T0 + 60.0, |_| false).is_empty());
        let held: Vec<_> = s.items.iter().filter(|i| i.state == State::Pending).collect();
        assert_eq!(held.len(), 2);
        assert!(held.iter().all(|i| i.due == Some(T0 + 3600.0)));
        assert_eq!(s.take_due(&p, T0 + 3600.0, |_| false).len(), 2);
    }

    #[test]
    fn bot_settings_and_same_title() {
        let mut p = Prefs::default();
        let mut s = Store::default();
        p.bots.insert("b1".into(), BotSetting::Urgent);
        assert!(matches!(s.add(note("n", Priority::Normal), &p, T0), Outcome::Listed(_)));
        assert_eq!(s.add(note("u", Priority::Urgent), &p, T0), Outcome::Now);
        assert_eq!(s.add(note("U", Priority::Urgent), &p, T0), Outcome::Same);
        p.bots.insert("b1".into(), BotSetting::Off);
        assert!(matches!(s.add(note("v", Priority::Urgent), &p, T0), Outcome::Listed(_)));
    }

    #[test]
    fn looking_at_the_chat_shows_nothing() {
        let (mut s, p) = (Store::default(), Prefs::default());
        s.add(note("a", Priority::Urgent), &p, T0);
        assert!(s.take_due(&p, T0, |id| id == "s1").is_empty());
        assert_eq!(s.unread(), 0);
        assert!(s.sent.is_empty());
    }

    #[test]
    fn prefs_normalize_and_args_check() {
        let p = Prefs { digest_min: 7, per_hour: 100, bots: [("b".to_string(), BotSetting::All)].into() }.normalized();
        assert_eq!((p.digest_min, p.per_hour, p.bots.len()), (30, 6, 0));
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
        Store::update(&path, |s| Ok(s.add(note("old", Priority::Low), &p, T0))).unwrap();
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
    fn host_items_come_once_and_late_ones_join_a_digest() {
        let prefs = Prefs::default();
        let mut host = Store::default();
        host.add(note("Fresh", Priority::Urgent), &prefs, 1_000.0);
        host.add(note("Old", Priority::Urgent), &prefs, 1_000.0);
        let items = host.take_unrelayed();
        assert_eq!(items.len(), 2);
        assert!(host.take_unrelayed().is_empty(), "each item is handed over once");

        // Here, as bot "here-id": the fresh one at once, the late one in the digest that goes now.
        let mut here = Store::default();
        assert_eq!(here.import(items[0].clone(), "here-id", &prefs, 1_010.0), Outcome::Now);
        let out = here.take_due(&prefs, 1_010.0, |_| false);
        assert_eq!(out[0].title, "Pricing: Fresh");
        assert_eq!(here.items[0].bot, "here-id");
        here.import(items[1].clone(), "here-id", &prefs, 1_000.0 + LATE_S + 5.0);
        assert_eq!(here.items[1].priority, Priority::Normal, "a late urgent item isn't shown as urgent");
        assert_eq!(here.items[1].at, 1_000.0, "it keeps when the bot sent it");
        assert_eq!(here.take_due(&prefs, 1_000.0 + LATE_S + 5.0, |_| false).len(), 1);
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
