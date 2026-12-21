//! The Changes view's AI help (see [`crate::git_ai`]): the model call, on the cheapest of the person's selected models
//! when there is one, else the model new sessions use.

use super::*;
use leeway_core::provider::{Provider, ProviderError};

impl Backend {
    /// Run `task` with a provider and its config: the fast model first, the usual one if there is none or it fails.
    pub(crate) fn git_ai<T>(&self, task: impl Fn(&dyn Provider, &Config) -> Result<T, ProviderError>) -> Res<T> {
        let s = DesktopSettings::load(&home());
        let cwd = s.last_workdir.clone().unwrap_or_else(|| PathBuf::from("."));
        let cfg = self.new_config(&s, &cwd).map_err(err)?;
        let probe = (self.registry)(&cfg, &cwd, Use::Probe).map_err(err)?;
        let run = |cfg: &Config| -> Res<T> {
            let provider = probe.provider(cfg).map_err(|e| format!("{e:#}"))?;
            task(provider.as_ref(), cfg).map_err(|e| e.to_string())
        };
        let fast = leeway_core::suggest::choose(&cfg, &probe).map(|c| leeway_core::catalog::subagent_config(&cfg, &c));
        match fast.map(|f| run(&f)) {
            Some(Ok(v)) => Ok(v),
            _ => run(&cfg),
        }
    }
}
