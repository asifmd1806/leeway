//! Hook events the app runs itself, where no agent runs them: a commit from the git panel (`PreCommit` and
//! `PostCommit`) and a task the person marks done (`TaskCompleted`). The hooks are the ones a session in the same folder
//! with the same settings would run, and each run goes to the session's hooks log.

use crate::backend::{BaseRegistry, Use};
use leeway_core::config::Config;
use leeway_core::hooks::{fire_moment, Hook, HookInfo, HookResponse, SessionEvent};
use leeway_core::session::Session;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub struct AppHooks {
    hooks: Vec<Arc<dyn Hook>>,
    info: HookInfo,
    cwd: PathBuf,
    session_id: String,
    session: Option<Session>,
    _space_claim: Option<std::fs::File>,
}

impl AppHooks {
    /// The hooks of `session` (when there is one), which runs in `workdir` with `config`. None when the hooks can't
    /// be read, such as when a plugin in the settings is missing.
    pub fn new(registry: &BaseRegistry, config: &Config, workdir: &Path, session: Option<Session>) -> anyhow::Result<Option<AppHooks>> {
        let mut config = config.clone();
        let owner = config.space.clone();
        let _space_claim = owner.as_deref().map(|id| leeway_core::space::claim(id, false)).transpose()?;
        if let Some(id) = owner.as_deref() {
            let spaces = leeway_core::space::Spaces::load(&leeway_core::space::default_path())?;
            spaces.get(id).ok_or_else(|| anyhow::anyhow!("the Space no longer exists"))?.apply(&mut config)?;
        }
        let r = match registry(&config, workdir, Use::Probe) {
            Ok(r) => r,
            Err(e) => {
                tracing::warn!(target: "hooks", "could not read the hooks for {}: {e:#}", workdir.display());
                if owner.is_some() { return Err(e); }
                return Ok(None);
            }
        };
        let session_id = session.as_ref().and_then(|s| s.load_meta().ok()).map(|m| m.session_id).unwrap_or_default();
        let info = HookInfo {
            transcript_path: session.as_ref().map(Session::transcript_path),
            model: Some(config.model.clone()).filter(|m| !m.is_empty()),
            provider: Some(config.provider.clone()).filter(|p| !p.is_empty()),
            session_dir: session.as_ref().map(|s| s.dir.clone()),
            effort: config.reasoning_effort.clone().filter(|e| !e.is_empty()),
            ..HookInfo::default()
        };
        Ok(Some(AppHooks { hooks: r.hooks().to_vec(), info, cwd: workdir.to_path_buf(), session_id, session, _space_claim }))
    }

    /// Whether any hook runs for `event`.
    pub fn handles(&self, event: &str) -> bool {
        self.hooks.iter().any(|h| h.handles(event))
    }

    /// Run `event`'s hooks with `fields` as its input keys; `subject` is what their matchers are tried on.
    pub fn fire(&self, event: &str, subject: &str, fields: &Value) -> HookResponse {
        if !self.handles(event) {
            return HookResponse::default();
        }
        let ev = SessionEvent { session: &self.session_id, cwd: &self.cwd, info: &self.info };
        fire_moment(&self.hooks, &ev, event, subject, fields, self.session.as_ref())
    }
}
