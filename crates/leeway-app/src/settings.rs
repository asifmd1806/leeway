//! The app's own settings and API keys (desktop and web), kept beside Leeway's config in `~/.leeway` (or `$LEEWAY_HOME`).
//!
//! * `desktop.json`: the provider, model and other choices made in the Settings panel. They sit on top of
//!   `~/.leeway/config.json` when a new session starts, the way flags do in the CLI.
//! * `desktop-keys.json`: API keys entered in the app, by the name of the environment variable they stand for
//!   (`OPENAI_API_KEY`, `ANTHROPIC_API_KEY`...). Encrypted with the key `leeway_secrets` keeps in the system
//!   keychain (or a passphrase or key file), and owner-only. Keys are handed to the
//!   providers in memory and never put in the environment, so bash commands the model runs cannot read them.

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Settings this process uses in place of the file, when set: Leeway's relay on another computer runs sessions with
/// the settings of the app that connected to it, held in memory (see [`hold`]).
static HELD: std::sync::RwLock<Option<DesktopSettings>> = std::sync::RwLock::new(None);

/// Use `s` in place of the settings file, and save into memory too; `None` goes back to the file.
pub fn hold(s: Option<DesktopSettings>) {
    if let Ok(mut h) = HELD.write() {
        *h = s;
    }
}

/// An active relay may have changed its policy directly since its last settings sync.
pub(crate) fn held_permission_revision() -> Option<Option<String>> {
    HELD.read().ok().and_then(|h| h.as_ref().map(|s| s.permission_revision.clone()))
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DesktopSettings {
    pub provider: Option<String>,
    pub model: Option<String>,
    pub api_base: Option<String>,
    pub api_key_env: Option<String>,
    pub reasoning_effort: Option<String>,
    /// The old "Stop at cost" (USD per session). Now [`DesktopSettings::spend`]'s session limit, which it moves to
    /// once (see [`DesktopSettings::with_spend`]); no longer put in new sessions' config.
    pub max_cost_usd: Option<f64>,
    /// Spend limits (Settings › Session). What counts is the spend book's `limits.json`, which every session and
    /// scheduled run reads (see [`leeway_core::spend`]); this mirrors it for the window.
    pub spend: leeway_core::spend::Limits,
    /// Compiled-in plugins to enable for new sessions, on top of `plugins` in config.json.
    pub plugins: Vec<String>,
    /// Before settings had a permission mode: ask in the window before each tool call. Read only when
    /// `permissions` is unset.
    pub approve_tools: bool,
    /// The permission mode new sessions start in: `auto`, `bypass` or `ask` (see [`leeway_core::permission`]).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub permissions: Option<String>,
    /// This host's own revision invalidates older chat-specific permission choices on a default change.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub permission_revision: Option<String>,
    /// The folder the last session was started in.
    pub last_workdir: Option<PathBuf>,
    /// What sessions do between turns and how long they're kept.
    pub session: SessionPrefs,
    /// The models subagents ran on, by tier, in older versions. Read from older files, ignored and not saved again:
    /// helpers now pick a model from the models file.
    #[serde(default, skip_serializing)]
    pub model_tiers: Option<Value>,
    /// The sandbox commands run in (Settings > Sandbox). It lives in config.json's `sandbox`, where every session,
    /// scheduled run and the CLI read it; this mirrors it for the window. None: config.json has none, and the window
    /// left it alone.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sandbox: Option<leeway_sandbox::Policy>,
    /// What new sessions keep as artifacts (Settings > Session). None: config.json's own settings.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub artifacts: Option<ArtifactPrefs>,
    /// Settings > Session > Logs and telemetry: how many days of app log files are kept, and whether sessions keep traces. The
    /// CLI, the scheduler and `leeway serve` read it too.
    pub logs: LogPrefs,
    /// Settings > Notifications: each bot's On/Off setting.
    pub notifications: crate::notifications::Prefs,
    /// Settings > Voice: the speech-to-speech model voice mode uses, its voice, the shortcut and the island's look.
    pub voice: leeway_voice::Prefs,
    /// The window's own choices that older versions kept here (`appearance`, the session's `transcript` and `width`,
    /// `panels`), handed to a window once so it can take them into its own storage. The first save moves them aside
    /// to `old_window_choices`, where nothing else reads them, so the desktop app and the web app can each take them.
    #[serde(skip)]
    pub legacy_ui: Option<Value>,
}

/// Settings > Session > Logs and telemetry (see [`leeway_log`]). The log's level isn't a setting: it is `info`, or `debug` when
/// the program is started with `--debug` (or `LEEWAY_LOG` says otherwise).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LogPrefs {
    /// Days of log files kept.
    pub keep_days: u32,
    /// Whether sessions keep traces (what the model and tools did, step by step). Off until the person turns it on.
    pub traces: bool,
}

impl Default for LogPrefs {
    fn default() -> LogPrefs {
        LogPrefs { keep_days: leeway_log::KEEP_DAYS, traces: false }
    }
}

impl LogPrefs {
    pub fn normalized(mut self) -> LogPrefs {
        self.keep_days = self.keep_days.clamp(1, 365);
        self
    }

    /// Start the app log of the program `app` with these settings, at `debug` when it was started with `--debug`,
    /// and turn session traces on or off.
    pub fn start_log(&self, app: &str, stderr: bool, debug: bool) {
        leeway_log::init(leeway_log::Options {
            app: app.into(),
            level: Some(if debug { "debug" } else { "info" }.into()),
            keep_days: Some(self.keep_days),
            stderr,
        });
        leeway_core::trace::set_redactor(leeway_log::redact::text);
        self.apply_traces();
    }

    /// Turn session traces on or off for this process, and remove trace files older than the days kept (in the
    /// background). Traces are kept as long as the app log.
    pub fn apply_traces(&self) {
        leeway_core::trace::set_enabled(self.traces);
        let keep = self.keep_days;
        std::thread::spawn(move || {
            let n = leeway_core::trace::prune(&leeway_core::session::Session::root(), keep);
            if n > 0 {
                tracing::info!(target: "trace", removed = n, "removed {n} trace file(s) older than {keep} days");
            }
        });
    }
}

/// What sessions keep as artifacts (see [`leeway_core::artifact`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ArtifactPrefs {
    /// Keep the images, videos, recordings and PDFs that tool calls make, without the model saving them.
    pub auto: bool,
    /// Copy files up to this many megabytes into the session's folder; bigger ones are linked where they are.
    pub copy_max_mb: u64,
    /// Let the model look at image artifacts.
    pub images: bool,
}

impl Default for ArtifactPrefs {
    fn default() -> ArtifactPrefs {
        ArtifactPrefs { auto: true, copy_max_mb: 100, images: true }
    }
}

/// Choices about sessions: whether the app suggests the next message, whether it titles them, when quiet sessions
/// are archived, and whether they carry on after a restart. How the chat shows them is the window's own choice, kept in the window.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SessionPrefs {
    /// After each turn, ask the model for a likely next message and show it in the message box.
    /// Each suggestion is a small model call, so it is off unless turned on.
    pub suggestions: bool,
    /// After the first reply, ask the model once for a short title for the session. Off keeps the first line of
    /// the first message as the title.
    pub titles: bool,
    /// Archive sessions with no activity for this many days. 0 never archives.
    pub archive_after_days: u32,
    /// Start Leeway's daemon at login, so turns a restart stopped carry on and schedules run (see [`crate::login`]).
    pub start_at_login: bool,
    /// Where sessions' git worktrees are kept (see [`leeway_core::worktree`]); None: `~/.leeway/worktrees`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worktrees: Option<String>,
}

impl Default for SessionPrefs {
    fn default() -> SessionPrefs {
        SessionPrefs { suggestions: false, titles: true, archive_after_days: 0, start_at_login: true, worktrees: None }
    }
}

impl SessionPrefs {
    pub fn normalized(self) -> SessionPrefs {
        SessionPrefs {
            suggestions: self.suggestions,
            titles: self.titles,
            start_at_login: self.start_at_login,
            archive_after_days: if matches!(self.archive_after_days, 0 | 7 | 30 | 90) {
                self.archive_after_days
            } else {
                0
            },
            worktrees: self.worktrees.map(|w| w.trim().to_string()).filter(|w| !w.is_empty()),
        }
    }
}

const OLD_WINDOW_CHOICES: &str = "old_window_choices";

/// The window's choices an older version kept in desktop.json, if any: where it kept them, or set aside since.
fn legacy_ui(raw: &Value) -> Option<Value> {
    if raw[OLD_WINDOW_CHOICES].is_object() {
        return Some(raw[OLD_WINDOW_CHOICES].clone());
    }
    let mut m = Map::new();
    for k in ["appearance", "panels"] {
        if raw[k].is_object() {
            m.insert(k.into(), raw[k].clone());
        }
    }
    for k in ["transcript", "width"] {
        if let Some(v) = raw["session"][k].as_str() {
            m.insert(k.into(), json!(v));
        }
    }
    (!m.is_empty()).then_some(Value::Object(m))
}

fn blank_to_none(v: &mut Option<String>) {
    if v.as_deref().map(str::trim).is_some_and(str::is_empty) {
        *v = None;
    } else if let Some(s) = v {
        *s = s.trim().to_string();
    }
}

impl DesktopSettings {
    /// The permission mode new sessions start in. Settings from before the modes read "ask before each tool call"
    /// as Ask, and anything else as Auto.
    pub fn permission_mode(&self) -> leeway_core::permission::Mode {
        use leeway_core::permission::Mode;
        match self.permissions.as_deref().and_then(Mode::parse) {
            Some(m) => m,
            None if self.approve_tools => Mode::Ask,
            None => Mode::Auto,
        }
    }

    pub fn path(home: &Path) -> PathBuf {
        home.join("desktop.json")
    }

    pub fn load(home: &Path) -> DesktopSettings {
        if let Some(s) = HELD.read().ok().and_then(|h| h.clone()) {
            return s;
        }
        let Some(raw) =
            std::fs::read_to_string(Self::path(home)).ok().and_then(|s| serde_json::from_str::<Value>(&s).ok())
        else {
            return DesktopSettings::default();
        };
        let mut s: DesktopSettings = serde_json::from_value(raw.clone()).unwrap_or_default();
        s.legacy_ui = legacy_ui(&raw);
        s
    }

    /// The old window choices kept aside in the file as it is now, for a save that doesn't carry them.
    fn kept_aside(home: &Path) -> Option<Value> {
        let raw = serde_json::from_str::<Value>(&std::fs::read_to_string(Self::path(home)).ok()?).ok()?;
        legacy_ui(&raw)
    }

    pub fn save(&self, home: &Path) -> anyhow::Result<()> {
        if let Ok(mut h) = HELD.write() {
            if h.is_some() {
                *h = Some(self.clone());
                return Ok(());
            }
        }
        std::fs::create_dir_all(home)?;
        let mut v = serde_json::to_value(self)?;
        if let Some(old) = self.legacy_ui.clone().or_else(|| Self::kept_aside(home)) {
            v[OLD_WINDOW_CHOICES] = old;
        }
        use std::io::Write;
        let mut tmp = tempfile::NamedTempFile::new_in(home)?;
        tmp.write_all(&serde_json::to_vec_pretty(&v)?)?;
        tmp.as_file().sync_all()?;
        tmp.persist(Self::path(home))?;
        Ok(())
    }

    /// Empty text fields become unset, and the rest are trimmed.
    pub fn normalized(mut self) -> DesktopSettings {
        for f in
            [&mut self.provider, &mut self.model, &mut self.api_base, &mut self.api_key_env, &mut self.reasoning_effort]
        {
            blank_to_none(f);
        }
        if self.max_cost_usd.is_some_and(|c| c.is_nan() || c <= 0.0) {
            self.max_cost_usd = None;
        }
        self.spend = self.spend.normalized();
        self.plugins.retain(|p| !p.trim().is_empty());
        self.plugins.sort();
        self.plugins.dedup();
        self.session = self.session.normalized();
        self.logs = self.logs.normalized();
        self.notifications = self.notifications.normalized();
        self.voice = self.voice.normalized();
        if let Some(a) = &mut self.artifacts {
            a.copy_max_mb = a.copy_max_mb.min(10_000);
        }
        self
    }

    /// These settings with the spend limits in force: the book's, or, before the book has any, the old
    /// "Stop at cost" as a session limit.
    pub fn with_spend(mut self, book: &leeway_core::spend::SpendBook) -> DesktopSettings {
        if book.limits_path().exists() {
            self.spend = book.limits();
        } else if let Some(c) = self.max_cost_usd.filter(|c| c.is_finite() && *c > 0.0) {
            self.spend = leeway_core::spend::Limits { enabled: true, session_usd: Some(c), ..Default::default() };
        }
        self
    }

    /// The settings as a config layer: only what is set, so config.json keeps the rest.
    pub fn layer(&self) -> Value {
        let mut m = Map::new();
        let mut put = |k: &str, v: Value| {
            m.insert(k.to_string(), v);
        };
        if let Some(v) = &self.provider {
            put("provider", json!(v));
        }
        if let Some(v) = &self.model {
            put("model", json!(v));
        }
        if let Some(v) = &self.api_base {
            put("api_base", json!(v));
        }
        if let Some(v) = &self.api_key_env {
            put("api_key_env", json!(v));
        }
        if let Some(v) = &self.reasoning_effort {
            put("reasoning_effort", json!(v));
        }
        if let Some(a) = &self.artifacts {
            put("artifacts_auto", json!(a.auto));
            put("artifact_copy_max_mb", json!(a.copy_max_mb.min(10_000)));
            put("artifact_images", json!(a.images));
        }
        Value::Object(m)
    }
}

/// The environment variable a provider reads its key from, unless `api_key_env` names another.
pub fn key_env(provider: &str, api_key_env: Option<&str>) -> String {
    key_env_or(provider, api_key_env, None)
}

/// [`key_env`], with the variable the provider itself names (`own`, from its registry entry) before the guess.
pub fn key_env_or(provider: &str, api_key_env: Option<&str>, own: Option<&str>) -> String {
    if let Some(e) = api_key_env.filter(|e| !e.trim().is_empty()) {
        return e.trim().to_string();
    }
    if let Some(e) = own.filter(|e| !e.trim().is_empty()) {
        return e.to_string();
    }
    match provider {
        "anthropic" => "ANTHROPIC_API_KEY".into(),
        "bedrock" => "AWS_BEARER_TOKEN_BEDROCK".into(),
        "azure-openai" => "AZURE_OPENAI_API_KEY".into(),
        _ => "OPENAI_API_KEY".into(),
    }
}

/// API keys entered in the app, kept encrypted (see `leeway_secrets`).
#[derive(Clone, Debug, Default)]
pub struct KeyStore {
    keys: BTreeMap<String, String>,
    /// Why the saved keys couldn't be read. Saving is refused while this is set, so keys that are there but
    /// unreadable (the keychain said no, the passphrase is missing) are never written over with fewer.
    pub problem: Option<String>,
}

impl KeyStore {
    pub fn path(home: &Path) -> PathBuf {
        home.join("desktop-keys.json")
    }

    pub fn load(home: &Path) -> KeyStore {
        let path = Self::path(home);
        match leeway_secrets::Vault::at(home).read(&path) {
            Ok(None) => KeyStore::default(),
            Ok(Some(text)) => match serde_json::from_str(&text) {
                Ok(keys) => KeyStore { keys, problem: None },
                Err(e) => {
                    KeyStore { keys: BTreeMap::new(), problem: Some(format!("{} is unreadable: {e}", path.display())) }
                }
            },
            Err(e) => KeyStore { keys: BTreeMap::new(), problem: Some(e) },
        }
    }

    /// Write the keys, encrypted and readable by their owner only.
    pub fn save(&self, home: &Path) -> anyhow::Result<()> {
        if let Some(p) = &self.problem {
            anyhow::bail!("saved keys can't be read ({p}), so nothing was saved");
        }
        let raw = serde_json::to_string_pretty(&self.keys)?;
        leeway_secrets::Vault::at(home).write(&Self::path(home), &raw).map_err(anyhow::Error::msg)
    }

    /// Set (or, with an empty value, remove) the key for `env_name`.
    pub fn set(&mut self, env_name: &str, key: &str) {
        let key = key.trim();
        if key.is_empty() {
            self.keys.remove(env_name);
        } else {
            self.keys.insert(env_name.to_string(), key.to_string());
        }
    }

    pub fn has(&self, env_name: &str) -> bool {
        self.keys.contains_key(env_name)
    }

    pub fn names(&self) -> impl Iterator<Item = &String> {
        self.keys.keys()
    }

    /// Every key, by its environment variable's name.
    pub fn keys(&self) -> &BTreeMap<String, String> {
        &self.keys
    }

    /// Hand every key to the providers, in memory.
    pub fn apply(&self) {
        for (name, key) in &self.keys {
            leeway_log::redact::remember(name, key);
            leeway_providers::http::set_api_key(name, Some(key.clone()));
        }
    }
}

/// Where a provider's key comes from: `saved` in the app, the `environment`, or `missing`.
pub fn key_status(store: &KeyStore, env_name: &str) -> &'static str {
    if store.has(env_name) {
        "saved"
    } else if std::env::var(env_name).ok().is_some_and(|v| !v.trim().is_empty()) {
        "environment"
    } else {
        "missing"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn artifact_settings_reach_new_sessions() {
        assert!(DesktopSettings::default().layer().get("artifacts_auto").is_none());
        let s = DesktopSettings {
            artifacts: Some(ArtifactPrefs { auto: false, copy_max_mb: 50_000, images: false }),
            ..Default::default()
        }
        .normalized();
        let c = leeway_core::Config::layered(&[s.layer()]).unwrap();
        assert_eq!((c.artifacts_auto, c.artifact_copy_max_mb, c.artifact_images), (false, 10_000, false));
    }

    #[test]
    fn layer_has_only_what_is_set() {
        let s = DesktopSettings {
            provider: Some(" anthropic ".into()),
            model: Some("".into()),
            max_cost_usd: Some(0.0),
            plugins: vec!["example".into(), "example".into(), " ".into()],
            ..Default::default()
        }
        .normalized();
        assert_eq!(s.layer(), json!({"provider": "anthropic"}));
        assert_eq!(s.plugins, vec!["example"]);
    }

    #[test]
    fn stop_at_cost_becomes_a_session_limit() {
        use leeway_core::spend::{Limits, SpendBook};
        let tmp = tempfile::tempdir().unwrap();
        let book = SpendBook::new(tmp.path());
        let old = DesktopSettings { max_cost_usd: Some(4.0), ..Default::default() };
        assert_eq!(old.layer(), json!({}));
        let s = old.clone().with_spend(&book);
        assert_eq!(s.spend, Limits { enabled: true, session_usd: Some(4.0), ..Default::default() });
        // Once the book has limits, they are the ones in force.
        book.save_limits(&Limits { enabled: false, session_usd: Some(10.0), ..Default::default() }).unwrap();
        assert_eq!(old.with_spend(&book).spend, Limits { session_usd: Some(10.0), ..Default::default() });
    }

    #[test]
    fn the_windows_old_choices_are_set_aside_for_each_window() {
        let home = tempfile::tempdir().unwrap();
        std::fs::write(
            DesktopSettings::path(home.path()),
            r#"{"provider":"openai","appearance":{"theme":"dark"},"session":{"transcript":"verbose","width":"wide","titles":false},"panels":{"preview":"tab"}}"#,
        )
        .unwrap();
        let s = DesktopSettings::load(home.path());
        assert_eq!(s.provider.as_deref(), Some("openai"));
        assert!(!s.session.titles);
        assert_eq!(
            s.legacy_ui,
            Some(
                json!({"appearance": {"theme": "dark"}, "panels": {"preview": "tab"}, "transcript": "verbose", "width": "wide"})
            )
        );
        let old = s.legacy_ui.clone();
        s.save(home.path()).unwrap();
        let raw: Value =
            serde_json::from_str(&std::fs::read_to_string(DesktopSettings::path(home.path())).unwrap()).unwrap();
        assert!(
            raw.get("appearance").is_none()
                && raw.get("panels").is_none()
                && raw["session"].get("transcript").is_none(),
            "{raw}"
        );
        assert_eq!(raw["old_window_choices"], old.clone().unwrap());
        // A save from the window, which never has them, keeps them aside for the other window.
        DesktopSettings { provider: Some("groq".into()), ..Default::default() }.save(home.path()).unwrap();
        let again = DesktopSettings::load(home.path());
        assert_eq!((again.provider.as_deref(), again.legacy_ui), (Some("groq"), old));
    }

    #[test]
    fn session_choices_are_cleaned() {
        let p = SessionPrefs { suggestions: true, titles: true, archive_after_days: 12, ..SessionPrefs::default() }
            .normalized();
        assert_eq!(p, SessionPrefs { suggestions: true, ..SessionPrefs::default() });
        let p = SessionPrefs {
            suggestions: false,
            titles: false,
            archive_after_days: 30,
            start_at_login: false,
            worktrees: None,
        }
        .normalized();
        assert_eq!(p.archive_after_days, 30);
    }

    #[test]
    fn keys_are_private_files() {
        crate::test_vault_key();
        let home = tempfile::tempdir().unwrap();
        let mut ks = KeyStore::default();
        ks.set("ANTHROPIC_API_KEY", " abc ");
        ks.save(home.path()).unwrap();
        let back = KeyStore::load(home.path());
        assert!(back.has("ANTHROPIC_API_KEY"));
        // Encrypted on disk.
        assert!(!std::fs::read_to_string(KeyStore::path(home.path())).unwrap().contains("abc"));
        // Keys that can't be read are never written over.
        std::fs::write(
            KeyStore::path(home.path()),
            "{\"leeway_secret\":1,\"key_id\":\"x\",\"nonce\":\"\",\"data\":\"\"}",
        )
        .unwrap();
        let broken = KeyStore::load(home.path());
        assert!(broken.problem.is_some() && !broken.has("ANTHROPIC_API_KEY"));
        assert!(broken.save(home.path()).is_err());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(KeyStore::path(home.path())).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        assert_eq!(key_env("anthropic", None), "ANTHROPIC_API_KEY");
        assert_eq!(key_env("openai-chat", Some("OPENROUTER_API_KEY")), "OPENROUTER_API_KEY");
        assert_eq!(key_env_or("groq", None, Some("GROQ_API_KEY")), "GROQ_API_KEY");
        assert_eq!(key_env_or("groq", Some("MY_KEY"), Some("GROQ_API_KEY")), "MY_KEY");
    }

    #[test]
    fn tiers_an_older_version_saved_are_read_and_dropped() {
        let s: DesktopSettings = serde_json::from_value(json!({"model_tiers": {"fast": "groq/llama"}})).unwrap();
        assert!(s.layer().get("model_tiers").is_none());
        assert!(!serde_json::to_string(&s).unwrap().contains("model_tiers"));
    }
}
