//! An installed plugin as a Leeway [`Plugin`]: its skills, commands and agents as skills, its hooks (unless
//! turned off) and instructions, and its MCP servers for the front end to start.

use crate::bundle::Bundle;
use crate::hooks::PluginHooks;
use crate::util::Vars;
use leeway_core::config::Config;
use leeway_core::plugin::{Plugin, Registry};
use leeway_core::skills::{Skill, SkillSource};
use serde_json::{json, Map, Value};
use std::path::Path;
use std::sync::Arc;

/// An installed, enabled plugin, ready to register.
pub struct MarketPlugin {
    /// `name@marketplace`.
    pub id: String,
    pub bundle: Bundle,
    pub vars: Vars,
    /// Whether its hooks run (they do unless the person turned them off).
    pub hooks_allowed: bool,
}

/// The skills, commands and agents of one plugin, named `plugin:name`.
pub struct BundleSkills {
    pub prefix: String,
    pub files: Vec<crate::bundle::SkillFile>,
}

impl SkillSource for BundleSkills {
    fn skills(&self, _cwd: &Path) -> Vec<Skill> {
        self.files
            .iter()
            .map(|f| Skill {
                name: format!("{}:{}", self.prefix, f.name),
                description: f.description.clone(),
                path: f.path.clone(),
                model_invocation: f.model_invocation,
            })
            .collect()
    }
}

impl MarketPlugin {
    /// Its MCP servers in Leeway's `mcp_servers` form, with its variables filled in for a session in `cwd`.
    pub fn mcp_servers(&self, cwd: &Path) -> Map<String, Value> {
        let mut vars = self.vars.clone();
        vars.project = Some(cwd.to_path_buf());
        let mut out = Map::new();
        for (name, spec) in &self.bundle.mcp_servers {
            crate::hooks::plugin_server(name, &self.bundle.name);
            let mut v = vars.expand_json(spec);
            if v.get("command").is_some() {
                let mut env = v.get("env").and_then(Value::as_object).cloned().unwrap_or_default();
                for (k, val) in vars.env() {
                    env.entry(k).or_insert(json!(val));
                }
                v["env"] = Value::Object(env);
                // OpenCode gives a local server's program relative to its config, here the plugin's folder.
                if self.bundle.format == crate::bundle::Format::Opencode && v.get("cwd").is_none() {
                    v["cwd"] = json!(self.vars.root.display().to_string());
                }
            }
            out.insert(name.clone(), v);
        }
        out
    }
}

impl Plugin for MarketPlugin {
    fn name(&self) -> &str {
        &self.id
    }

    fn description(&self) -> &str {
        &self.bundle.description
    }

    fn register(&self, r: &mut Registry, config: &Config) -> anyhow::Result<()> {
        if let Some(native) = &self.bundle.native {
            let mut n = native.clone();
            if !self.hooks_allowed {
                if let Some(o) = n.manifest.as_object_mut() {
                    o.remove("hooks");
                }
            }
            return n.register(r, config);
        }
        if !self.bundle.skills.is_empty() {
            r.add_skill_source(Arc::new(BundleSkills { prefix: self.bundle.name.clone(), files: self.bundle.skills.clone() }));
        }
        if self.hooks_allowed && (!self.bundle.hooks.is_empty() || !self.bundle.skipped_hooks.is_empty()) {
            r.add_hook(Arc::new(PluginHooks {
                label: format!("plugin {}", self.id),
                version: self.bundle.version.clone(),
                rules: self.bundle.hooks.clone(),
                skipped: self.bundle.skipped_hooks.clone(),
                vars: self.vars.clone(),
                ..PluginHooks::default()
            }));
        }
        for f in &self.bundle.instructions {
            r.add_instructions(&self.id, f.clone());
        }
        Ok(())
    }
}
