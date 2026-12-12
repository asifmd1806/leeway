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
    /// The folder the last session was started in.
    pub last_workdir: Option<PathBuf>,
    /// How the window looks. Only the window reads it; sessions ignore it.
    pub appearance: Appearance,
    /// How sessions are shown and kept.
    pub session: SessionPrefs,
    /// The models subagents run on, by tier (Settings > Providers). Unset leaves config.json's `model_tiers`;
    /// once set here, even to nothing, it replaces them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_tiers: Option<leeway_core::catalog::ModelTiers>,
    /// The sandbox commands run in (Settings > Sandbox). It lives in config.json's `sandbox`, where every session,
    /// scheduled run and the CLI read it; this mirrors it for the window. None: config.json has none, and the window
    /// left it alone.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sandbox: Option<leeway_sandbox::Policy>,
    /// Settings > Browser: the site list, which Chrome, and the profiles. It lives in config.json's `browser`, where
    /// the browser reads it; this mirrors it for the window. None: the window left it alone.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub browser: Option<serde_json::Value>,
    /// What new sessions keep as artifacts (Settings > Session). None: config.json's own settings.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub artifacts: Option<ArtifactPrefs>,
    /// Where a Markdown preview shows (Settings > Workbenches) and whether a new canvas opens the side panel
    /// (Settings > Session). Only the window reads it.
    pub panels: PanelPrefs,
    /// Settings > Session > Logs and telemetry: how many days of app log files are kept, and whether sessions keep traces. The
    /// CLI, the scheduler and `leeway serve` read it too.
    pub logs: LogPrefs,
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

/// Where the window shows a Markdown file's preview, and whether it opens the side panel on a new canvas.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PanelPrefs {
    /// A Markdown file's preview: `side` (beside the editor, in the file's tab) or `tab` (a tab of its own).
    pub preview: String,
    /// Open the side panel on a canvas the agent writes (see [`leeway_core::canvas`]).
    pub open_canvas: bool,
}

impl Default for PanelPrefs {
    fn default() -> PanelPrefs {
        PanelPrefs { preview: "side".into(), open_canvas: true }
    }
}

impl PanelPrefs {
    pub fn normalized(mut self) -> PanelPrefs {
        self.preview = one_of(self.preview, &["side", "tab"]);
        self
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

/// Choices about sessions: how much of one the chat shows, how wide it is, whether the app suggests the next
/// message, and when quiet sessions are archived.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SessionPrefs {
    /// How much of a session the chat shows: `normal` (replies, with tool calls folded into summaries),
    /// `thinking` (also the model's reasoning) or `verbose` (every tool call and step, and the reasoning).
    pub transcript: String,
    /// How wide the chat column is: `narrow`, `medium` or `wide`.
    pub width: String,
    /// After each turn, ask the model for a likely next message and show it in the message box.
    /// Each suggestion is a small model call, so it is off unless turned on.
    pub suggestions: bool,
    /// After the first reply, ask the model once for a short title for the session. Off keeps the first line of
    /// the first message as the title.
    pub titles: bool,
    /// Archive sessions with no activity for this many days. 0 never archives.
    pub archive_after_days: u32,
}

impl Default for SessionPrefs {
    fn default() -> SessionPrefs {
        SessionPrefs {
            transcript: "normal".into(),
            width: "medium".into(),
            suggestions: false,
            titles: true,
            archive_after_days: 0,
        }
    }
}

/// `v` if it is one of `allowed`, else the first of them.
fn one_of(v: String, allowed: &[&str]) -> String {
    if allowed.contains(&v.as_str()) { v } else { allowed[0].to_string() }
}

impl SessionPrefs {
    pub fn normalized(self) -> SessionPrefs {
        SessionPrefs {
            transcript: one_of(self.transcript, &["normal", "thinking", "verbose"]),
            width: one_of(self.width, &["medium", "narrow", "wide"]),
            suggestions: self.suggestions,
            titles: self.titles,
            archive_after_days: if matches!(self.archive_after_days, 0 | 7 | 30 | 90) { self.archive_after_days } else { 0 },
        }
    }
}

/// The window's look: theme, the fonts and sizes for chat text and code, how code is colored in each theme,
/// and a few accessibility choices.
///
/// A font is either the id of one of the window's own choices (`system`, `inter`, `jetbrains-mono`...) or the
/// family name of a font installed on the computer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Appearance {
    /// `system` (follow the computer), `light` or `dark`.
    pub theme: String,
    /// The colors used while the window is light: one of [`LIGHT_THEMES`].
    pub light_theme: String,
    /// The colors used while the window is dark: one of [`DARK_THEMES`].
    pub dark_theme: String,
    pub chat_font: String,
    /// Chat text size in CSS pixels.
    pub chat_size: u32,
    pub code_font: String,
    /// Code size in CSS pixels.
    pub code_size: u32,
    /// How code is colored in the light theme: `mono` (shades of grey, the window's own look), `quiet` (soft
    /// colors), `vivid` or `contrast` (the strongest colors, for reading at a distance or with low vision).
    pub code_light: String,
    /// How code is colored in the dark theme, from the same choices.
    pub code_dark: String,
    /// Space between lines of chat text: `compact`, `normal` or `relaxed`.
    pub line_spacing: String,
    /// The window's animations: `system` (on, unless the computer asks for less motion), `on` (reduce motion: no
    /// animations) or `off` (animate even when the computer asks for less motion). Settings saved when this was a
    /// tick box read `true` as `on` and `false` as `system`.
    #[serde(deserialize_with = "motion_choice")]
    pub reduce_motion: String,
    /// Darker text and stronger borders.
    pub high_contrast: bool,
    /// How many lines a terminal keeps above its screen to scroll back through (100 to 100,000).
    pub terminal_scrollback: u32,
    /// The character set a terminal reads what programs print in and sends typing in: a WHATWG encoding name from
    /// [`TERMINAL_CHARSETS`], `utf-8` unless a program or server uses an older one.
    pub terminal_charset: String,
    /// The terminal's font: `system` (the font of the computer's own terminal app), `code` (the code font), one of
    /// the window's monospace fonts or the family name of an installed font.
    pub terminal_font: String,
    /// The terminal's text size in CSS pixels.
    pub terminal_size: u32,
}

/// The window's color themes for light and for dark (the colors are in the window's index.css).
pub const LIGHT_THEMES: &[&str] = &["leeway", "paper", "mist", "solarized"];
pub const DARK_THEMES: &[&str] = &["leeway", "graphite", "midnight", "nord", "solarized"];

const CODE_THEMES: &[&str] = &["mono", "quiet", "vivid", "contrast"];

/// Reduce motion as saved now (`system`, `on`, `off`) or as it was saved when it was a tick box (`true`, `false`).
fn motion_choice<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Saved {
        Ticked(bool),
        Named(String),
    }
    Ok(match Saved::deserialize(d)? {
        Saved::Ticked(true) => "on".into(),
        Saved::Ticked(false) => "system".into(),
        Saved::Named(s) => s,
    })
}

/// The character sets a terminal can use (the window lists them with their names in Settings > Appearance).
pub const TERMINAL_CHARSETS: &[&str] = &[
    "utf-8",
    "windows-1252",
    "iso-8859-15",
    "iso-8859-2",
    "windows-1250",
    "iso-8859-5",
    "windows-1251",
    "koi8-r",
    "iso-8859-7",
    "windows-1254",
    "shift_jis",
    "euc-jp",
    "euc-kr",
    "gb18030",
    "big5",
];

impl Default for Appearance {
    fn default() -> Appearance {
        Appearance {
            theme: "system".into(),
            light_theme: "leeway".into(),
            dark_theme: "leeway".into(),
            chat_font: "inter".into(),
            chat_size: 15,
            code_font: "jetbrains-mono".into(),
            code_size: 13,
            code_light: "mono".into(),
            code_dark: "mono".into(),
            line_spacing: "normal".into(),
            reduce_motion: "system".into(),
            high_contrast: false,
            terminal_scrollback: 10_000,
            terminal_charset: "utf-8".into(),
            terminal_font: "system".into(),
            terminal_size: 13,
        }
    }
}

/// A font id or family name, kept to characters that can't break out of a CSS font list.
fn clean_font(v: &str, fallback: &str) -> String {
    let s: String = v
        .chars()
        .filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.'))
        .take(64)
        .collect();
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.is_empty() { fallback.to_string() } else { s }
}

impl Appearance {
    pub fn normalized(self) -> Appearance {
        let d = Appearance::default();
        Appearance {
            theme: if matches!(self.theme.as_str(), "system" | "light" | "dark") { self.theme } else { d.theme },
            light_theme: one_of(self.light_theme, LIGHT_THEMES),
            dark_theme: one_of(self.dark_theme, DARK_THEMES),
            chat_font: clean_font(&self.chat_font, &d.chat_font),
            chat_size: self.chat_size.clamp(12, 22),
            code_font: clean_font(&self.code_font, &d.code_font),
            code_size: self.code_size.clamp(11, 20),
            code_light: one_of(self.code_light, CODE_THEMES),
            code_dark: one_of(self.code_dark, CODE_THEMES),
            line_spacing: one_of(self.line_spacing, &["normal", "compact", "relaxed"]),
            reduce_motion: one_of(self.reduce_motion, &["system", "on", "off"]),
            high_contrast: self.high_contrast,
            terminal_scrollback: self.terminal_scrollback.clamp(100, 100_000),
            terminal_charset: one_of(self.terminal_charset.trim().to_ascii_lowercase(), TERMINAL_CHARSETS),
            terminal_font: clean_font(&self.terminal_font, &d.terminal_font),
            terminal_size: self.terminal_size.clamp(9, 24),
        }
    }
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
        std::fs::read_to_string(Self::path(home))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, home: &Path) -> anyhow::Result<()> {
        if let Ok(mut h) = HELD.write() {
            if h.is_some() {
                *h = Some(self.clone());
                return Ok(());
            }
        }
        std::fs::create_dir_all(home)?;
        std::fs::write(Self::path(home), serde_json::to_string_pretty(self)?)?;
        Ok(())
    }

    /// Empty text fields become unset, and the rest are trimmed.
    pub fn normalized(mut self) -> DesktopSettings {
        for f in [&mut self.provider, &mut self.model, &mut self.api_base, &mut self.api_key_env, &mut self.reasoning_effort] {
            blank_to_none(f);
        }
        if self.max_cost_usd.is_some_and(|c| c.is_nan() || c <= 0.0) {
            self.max_cost_usd = None;
        }
        self.spend = self.spend.normalized();
        self.plugins.retain(|p| !p.trim().is_empty());
        self.plugins.sort();
        self.plugins.dedup();
        self.appearance = self.appearance.normalized();
        self.session = self.session.normalized();
        self.panels = self.panels.normalized();
        self.logs = self.logs.normalized();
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
        if let Some(t) = &self.model_tiers {
            put("model_tiers", serde_json::to_value(t).unwrap_or_else(|_| json!({})));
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
                Err(e) => KeyStore { keys: BTreeMap::new(), problem: Some(format!("{} is unreadable: {e}", path.display())) },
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
        let s = DesktopSettings { artifacts: Some(ArtifactPrefs { auto: false, copy_max_mb: 50_000, images: false }), ..Default::default() }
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
    fn appearance_is_cleaned() {
        let a = Appearance {
            theme: "neon".into(),
            chat_font: "  Iosevka\"; } body { x: \"  Term ".into(),
            chat_size: 99,
            code_font: "".into(),
            code_size: 2,
            code_light: "rainbow".into(),
            code_dark: "vivid".into(),
            line_spacing: "huge".into(),
            reduce_motion: "always".into(),
            high_contrast: false,
            terminal_scrollback: 7,
            terminal_charset: " Shift_JIS ".into(),
            light_theme: "paper".into(),
            dark_theme: "plasma".into(),
            terminal_font: "".into(),
            terminal_size: 60,
        }
        .normalized();
        assert_eq!(a.theme, "system");
        assert_eq!((a.light_theme.as_str(), a.dark_theme.as_str()), ("paper", "leeway"));
        assert_eq!((a.terminal_font.as_str(), a.terminal_size), ("system", 24));
        assert_eq!((a.terminal_scrollback, a.terminal_charset.as_str()), (100, "shift_jis"));
        let b = Appearance { terminal_scrollback: 5_000_000, terminal_charset: "ebcdic".into(), ..Appearance::default() }.normalized();
        assert_eq!((b.terminal_scrollback, b.terminal_charset.as_str()), (100_000, "utf-8"));
        assert_eq!(a.chat_font, "Iosevka body x Term");
        assert_eq!(a.chat_size, 22);
        assert_eq!(a.code_font, "jetbrains-mono");
        assert_eq!(a.code_size, 11);
        assert_eq!((a.code_light.as_str(), a.code_dark.as_str()), ("mono", "vivid"));
        assert_eq!(a.line_spacing, "normal");
        assert_eq!(a.reduce_motion, "system");
        // Reduce motion was a tick box: ticked is On, unticked follows the computer.
        let old: Appearance = serde_json::from_str(r#"{"reduce_motion":true}"#).unwrap();
        assert_eq!(old.reduce_motion, "on");
        let old: Appearance = serde_json::from_str(r#"{"reduce_motion":false}"#).unwrap();
        assert_eq!(old.reduce_motion, "system");
        let new: Appearance = serde_json::from_str(r#"{"reduce_motion":"off"}"#).unwrap();
        assert_eq!(new.normalized().reduce_motion, "off");
        // Older desktop.json files have no appearance or session choices and get the defaults.
        let s: DesktopSettings = serde_json::from_str(r#"{"provider":"openai","appearance":{"theme":"dark"}}"#).unwrap();
        assert_eq!(s.appearance, Appearance { theme: "dark".into(), ..Appearance::default() });
        assert_eq!(s.session, SessionPrefs::default());
    }

    #[test]
    fn session_choices_are_cleaned() {
        let p = SessionPrefs { transcript: "everything".into(), width: "huge".into(), suggestions: true, titles: true, archive_after_days: 12 }
            .normalized();
        assert_eq!(p, SessionPrefs { suggestions: true, ..SessionPrefs::default() });
        let p = SessionPrefs { transcript: "thinking".into(), width: "wide".into(), suggestions: false, titles: false, archive_after_days: 30 }
            .normalized();
        assert_eq!((p.transcript.as_str(), p.width.as_str(), p.archive_after_days), ("thinking", "wide", 30));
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
        std::fs::write(KeyStore::path(home.path()), "{\"leeway_secret\":1,\"key_id\":\"x\",\"nonce\":\"\",\"data\":\"\"}").unwrap();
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
    fn tiers_set_in_the_app_replace_config_tiers() {
        let mut s = DesktopSettings::default();
        assert!(s.layer().get("model_tiers").is_none());
        s.model_tiers = Some(Default::default());
        assert_eq!(s.layer()["model_tiers"], json!({}));
        let t: leeway_core::catalog::ModelTiers = serde_json::from_value(json!({"fast": "groq/llama"})).unwrap();
        s.model_tiers = Some(t);
        let back: DesktopSettings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(back.layer()["model_tiers"]["fast"]["model"], "groq/llama");
    }

    #[test]
    fn markdown_preview_is_side_or_tab() {
        let s: DesktopSettings = serde_json::from_value(json!({"panels": {"preview": "window"}})).unwrap();
        assert_eq!(s.normalized().panels.preview, "side");
        let s: DesktopSettings = serde_json::from_value(json!({"panels": {"preview": "tab"}})).unwrap();
        assert_eq!(s.normalized().panels.preview, "tab");
        assert_eq!(DesktopSettings::default().panels.preview, "side");
        assert!(DesktopSettings::default().panels.open_canvas);
        let s: DesktopSettings = serde_json::from_value(json!({"panels": {"open_canvas": false}})).unwrap();
        assert!(!s.normalized().panels.open_canvas);
    }
}
