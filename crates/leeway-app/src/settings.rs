//! The app's own settings and API keys (desktop and web), kept beside Leeway's config in `~/.leeway` (or `$LEEWAY_HOME`).
//!
//! * `desktop.json`: the provider, model and other choices made in the Settings panel. They sit on top of
//!   `~/.leeway/config.json` when a new session starts, the way flags do in the CLI.
//! * `desktop-keys.json`: API keys entered in the app, by the name of the environment variable they stand for
//!   (`OPENAI_API_KEY`, `ANTHROPIC_API_KEY`...). Written with owner-only permissions. Keys are handed to the
//!   providers in memory and never put in the environment, so bash commands the model runs cannot read them.

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DesktopSettings {
    pub provider: Option<String>,
    pub model: Option<String>,
    pub api_base: Option<String>,
    pub api_key_env: Option<String>,
    pub reasoning_effort: Option<String>,
    pub max_cost_usd: Option<f64>,
    /// Compiled-in plugins to enable for new sessions, on top of `plugins` in config.json.
    pub plugins: Vec<String>,
    /// Ask in the window before each tool call runs.
    pub approve_tools: bool,
    /// The folder the last session was started in.
    pub last_workdir: Option<PathBuf>,
}

fn blank_to_none(v: &mut Option<String>) {
    if v.as_deref().map(str::trim).is_some_and(str::is_empty) {
        *v = None;
    } else if let Some(s) = v {
        *s = s.trim().to_string();
    }
}

impl DesktopSettings {
    pub fn path(home: &Path) -> PathBuf {
        home.join("desktop.json")
    }

    pub fn load(home: &Path) -> DesktopSettings {
        std::fs::read_to_string(Self::path(home))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, home: &Path) -> anyhow::Result<()> {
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
        self.plugins.retain(|p| !p.trim().is_empty());
        self.plugins.sort();
        self.plugins.dedup();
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
        if let Some(v) = self.max_cost_usd {
            put("max_cost_usd", json!(v));
        }
        Value::Object(m)
    }
}

/// The environment variable a provider reads its key from, unless `api_key_env` names another.
pub fn key_env(provider: &str, api_key_env: Option<&str>) -> String {
    if let Some(e) = api_key_env.filter(|e| !e.trim().is_empty()) {
        return e.trim().to_string();
    }
    match provider {
        "anthropic" => "ANTHROPIC_API_KEY".into(),
        "bedrock" => "AWS_BEARER_TOKEN_BEDROCK".into(),
        "azure-openai" => "AZURE_OPENAI_API_KEY".into(),
        _ => "OPENAI_API_KEY".into(),
    }
}

/// API keys entered in the app.
#[derive(Clone, Debug, Default)]
pub struct KeyStore {
    keys: BTreeMap<String, String>,
}

impl KeyStore {
    pub fn path(home: &Path) -> PathBuf {
        home.join("desktop-keys.json")
    }

    pub fn load(home: &Path) -> KeyStore {
        let keys = std::fs::read_to_string(Self::path(home))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        KeyStore { keys }
    }

    pub fn save(&self, home: &Path) -> anyhow::Result<()> {
        std::fs::create_dir_all(home)?;
        let raw = serde_json::to_string_pretty(&self.keys)?;
        let path = Self::path(home);
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        use std::io::Write;
        let mut f = opts.open(&path)?;
        f.write_all(raw.as_bytes())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
        }
        Ok(())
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

    /// Hand every key to the providers, in memory.
    pub fn apply(&self) {
        for (name, key) in &self.keys {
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
    fn keys_are_private_files() {
        let home = tempfile::tempdir().unwrap();
        let mut ks = KeyStore::default();
        ks.set("ANTHROPIC_API_KEY", " abc ");
        ks.save(home.path()).unwrap();
        let back = KeyStore::load(home.path());
        assert!(back.has("ANTHROPIC_API_KEY"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(KeyStore::path(home.path())).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        assert_eq!(key_env("anthropic", None), "ANTHROPIC_API_KEY");
        assert_eq!(key_env("openai-chat", Some("OPENROUTER_API_KEY")), "OPENROUTER_API_KEY");
    }
}
