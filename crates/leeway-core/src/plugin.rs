//! Plugins and the registry they register into.
//!
//! A plugin is any bundle of tools, providers, hooks, skill sources, context policies, environments and evaluators.
//! Plugins are compiled in (a Cargo dependency of the binary) and enabled by name in `config.json`'s `plugins` list
//! or with `--plugin NAME`.

use crate::config::Config;
use crate::context::ContextManager;
use crate::eval::{Environment, Evaluator};
use crate::hooks::{CommandHooks, Hook};
use crate::provider::{Provider, ProviderFactory};
use crate::skills::{standard_sources, SkillSource};
use crate::tool::Tool;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub trait Plugin: Send + Sync {
    /// The name used to enable it.
    fn name(&self) -> &str;
    /// One line for `leeway plugins`.
    fn description(&self) -> &str {
        ""
    }
    /// Add what the plugin provides. `config` holds the session's settings, including the plugin's own keys.
    fn register(&self, registry: &mut Registry, config: &Config) -> anyhow::Result<()>;
}

#[derive(Default, Clone)]
pub struct Registry {
    tools: Vec<Arc<dyn Tool>>,
    hooks: Vec<Arc<dyn Hook>>,
    /// The name of each hook in `hooks`, for hook stats.
    hook_names: Vec<String>,
    /// The plugin being installed, which names the hooks it adds.
    installing: Option<String>,
    /// `disable_all_hooks` is on: hooks the person set up are left out (see [`Registry::add_hook`]).
    hooks_off: bool,
    skill_sources: Vec<Arc<dyn SkillSource>>,
    // An explicit Space skill name is reserved for that selected source, not
    // silently substituted by a workbench/plugin skill when the file is missing.
    space_skill_names: Vec<String>,
    providers: BTreeMap<String, Arc<dyn ProviderFactory>>,
    context_managers: Vec<Arc<dyn ContextManager>>,
    environments: Vec<Arc<dyn Environment>>,
    /// What narrows the network of a project's commands (see [`crate::sandbox::NetLimit`]).
    net_limits: Vec<Arc<dyn crate::sandbox::NetLimit>>,
    evaluators: Vec<Arc<dyn Evaluator>>,
    installed: Vec<String>,
    /// Instruction files from plugins: `(plugin, path)`, sent at the start of a session.
    instructions: Vec<(String, PathBuf)>,
    /// The plugin that added each tool, by tool name.
    tool_origins: BTreeMap<String, String>,
    /// Where tool calls needing the person's permission go (see [`crate::permission`]). None runs every call.
    gate: Option<Arc<dyn crate::permission::Gate>>,
    /// What runs the threads a session starts (see [`crate::thread`]); without one, sessions get no thread tools.
    thread_host: Option<Arc<dyn crate::thread::ThreadHost>>,
}

impl Registry {
    pub fn new() -> Registry {
        Registry::default()
    }

    /// The harness's own parts: the bash tool, command hooks from config, and the standard skill directories.
    pub fn core(config: &Config, cwd: &Path) -> Registry {
        let mut r = Registry::new();
        r.hooks_off = config.disable_all_hooks;
        let mut tools: Vec<Arc<dyn Tool>> = vec![Arc::new(crate::bash::BashTool::default())];
        // Review comments on diffs (docs/review-comments.md): only where there is a repository to review.
        if config.review_comments && crate::review::in_git_repo(cwd) {
            tools.push(Arc::new(crate::review::ReviewTool));
        }
        // This is a fixed, developer-owned inventory, not external configuration.
        r.try_add_tools(tools).expect("built-in tool names must be unique");
        let mut hooks = CommandHooks::from_setting(config.hooks.as_ref());
        if !hooks.is_empty() {
            hooks.label = "config.json hooks".into();
            r.add_hook(Arc::new(hooks));
        }
        if config.space.is_some() {
            if let Some(root) = &config.space_skill_root {
                r.add_skill_source(Arc::new(crate::skills::SpaceSkillSource {
                    home: crate::config::home(), workdir: root.clone(), selected: config.space_skills.clone(),
                }));
            }
            r.space_skill_names = config.space_skills.iter().map(|s| s.name.clone()).collect();
        } else {
            for source in standard_sources(cwd, config.load_project_files) {
                r.add_skill_source(source);
            }
        }
        r
    }

    /// Add an intentional override. A tool with the same name replaces the earlier one, so a plugin can override `bash`.
    /// For inventories and external catalogs that must be unique, use `try_add_tools` instead.
    pub fn add_tool(&mut self, tool: Arc<dyn Tool>) -> &mut Self {
        let name = tool.spec().name;
        self.tools.retain(|t| t.spec().name != name);
        self.tools.push(tool);
        match &self.installing {
            Some(p) => self.tool_origins.insert(name, p.clone()),
            None => self.tool_origins.remove(&name),
        };
        self
    }

    /// Check a whole proposed inventory against the installed tools and itself before changing the registry.
    /// MCP identities are reported with their original names; regular tools retain the registered name and origin.
    pub fn check_tool_names(&self, tools: &[Arc<dyn Tool>]) -> anyhow::Result<()> {
        let origin = |tool: &dyn Tool, plugin: Option<&str>| {
            if let Some(id) = tool.mcp_identity() {
                format!("MCP server {:?} tool {:?}", id.server, id.tool)
            } else {
                format!("{} tool {:?}", plugin.unwrap_or("native"), tool.spec().name)
            }
        };
        let mut names = BTreeMap::new();
        for t in &self.tools {
            let name = t.spec().name;
            let who = origin(t.as_ref(), self.tool_origin(&name));
            names.insert(name, who);
        }
        for t in tools {
            let name = t.spec().name;
            let who = origin(t.as_ref(), self.installing.as_deref());
            if let Some(previous) = names.insert(name.clone(), who.clone()) {
                anyhow::bail!("duplicate tool name {name:?}: {previous} conflicts with {who}");
            }
        }
        Ok(())
    }

    /// Register unique tools atomically; no prior tool is replaced and no partial batch is installed on error.
    pub fn try_add_tools(&mut self, tools: Vec<Arc<dyn Tool>>) -> anyhow::Result<()> {
        self.check_tool_names(&tools)?;
        for tool in tools {
            self.add_tool(tool);
        }
        Ok(())
    }

    /// Send the file at `path` to the model at the start of a session, as instructions from `plugin`.
    pub fn add_instructions(&mut self, plugin: &str, path: PathBuf) -> &mut Self {
        self.instructions.retain(|(_, p)| p != &path);
        self.instructions.push((plugin.to_string(), path));
        self
    }

    /// Instruction files from plugins, in the order they were added: `(plugin, path)`.
    pub fn instructions(&self) -> &[(String, PathBuf)] {
        &self.instructions
    }

    /// The plugin that added the tool `name`, if a plugin did.
    pub fn tool_origin(&self, name: &str) -> Option<&str> {
        self.tool_origins.get(name).map(String::as_str)
    }

    pub fn remove_tool(&mut self, name: &str) -> &mut Self {
        self.tools.retain(|t| t.spec().name != name);
        self.tool_origins.remove(name);
        self
    }

    /// Add a hook. Its stats go under [`Hook::name`], or else the name of the plugin adding it. While
    /// `disable_all_hooks` is on, a hook with commands to list (one the person set up in config.json or a plugin) is
    /// left out; hooks written in Rust, which have none, are Leeway's own and still run.
    pub fn add_hook(&mut self, hook: Arc<dyn Hook>) -> &mut Self {
        if self.hooks_off && !hook.listing().is_empty() {
            return self;
        }
        let name = hook.name();
        let name = if !name.trim().is_empty() {
            name.trim().to_string()
        } else if let Some(p) = &self.installing {
            format!("plugin {p}")
        } else {
            "unnamed hook".to_string()
        };
        self.hooks.push(hook);
        self.hook_names.push(name);
        self
    }

    /// Set where tool calls that need the person's permission go. Subagents built from this registry share it.
    pub fn set_gate(&mut self, gate: Arc<dyn crate::permission::Gate>) -> &mut Self {
        self.gate = Some(gate);
        self
    }

    /// Run threads with `host`: the program that hosts sessions (the app) runs them in the background.
    pub fn set_thread_host(&mut self, host: Arc<dyn crate::thread::ThreadHost>) -> &mut Self {
        self.thread_host = Some(host);
        self
    }

    pub fn thread_host(&self) -> Option<Arc<dyn crate::thread::ThreadHost>> {
        self.thread_host.clone()
    }

    pub fn gate(&self) -> Option<Arc<dyn crate::permission::Gate>> {
        self.gate.clone()
    }

    pub fn add_skill_source(&mut self, source: Arc<dyn SkillSource>) -> &mut Self {
        let source: Arc<dyn SkillSource> = if self.space_skill_names.is_empty() { source } else {
            Arc::new(crate::skills::ExceptSkills { source, names: self.space_skill_names.clone() })
        };
        self.skill_sources.push(source);
        self
    }

    pub fn add_provider(&mut self, name: impl Into<String>, factory: Arc<dyn ProviderFactory>) -> &mut Self {
        self.providers.insert(name.into(), factory);
        self
    }

    pub fn remove_provider(&mut self, name: &str) -> &mut Self {
        self.providers.remove(name);
        self
    }

    pub fn add_context_manager(&mut self, m: Arc<dyn ContextManager>) -> &mut Self {
        self.context_managers.push(m);
        self
    }

    pub fn add_environment(&mut self, e: Arc<dyn Environment>) -> &mut Self {
        self.environments.push(e);
        self
    }

    /// Narrow the network of the session's commands when the sandbox is on (see [`crate::sandbox::effective`]).
    pub fn add_net_limit(&mut self, l: Arc<dyn crate::sandbox::NetLimit>) -> &mut Self {
        self.net_limits.push(l);
        self
    }

    pub fn add_evaluator(&mut self, e: Arc<dyn Evaluator>) -> &mut Self {
        self.evaluators.push(e);
        self
    }

    /// Let `plugin` register its parts.
    pub fn install(&mut self, plugin: &dyn Plugin, config: &Config) -> anyhow::Result<()> {
        let outer = self.installing.replace(plugin.name().to_string());
        let done = plugin.register(self, config);
        self.installing = outer;
        done?;
        self.installed.push(plugin.name().to_string());
        Ok(())
    }

    pub fn tools(&self) -> &[Arc<dyn Tool>] {
        &self.tools
    }
    pub fn hooks(&self) -> &[Arc<dyn Hook>] {
        &self.hooks
    }
    /// Whether `disable_all_hooks` left out the hooks the person set up.
    pub fn hooks_off(&self) -> bool {
        self.hooks_off
    }
    /// The hooks with the names their stats go under.
    pub fn named_hooks(&self) -> Vec<(String, Arc<dyn Hook>)> {
        self.hook_names.iter().cloned().zip(self.hooks.iter().cloned()).collect()
    }
    pub fn skill_sources(&self) -> &[Arc<dyn SkillSource>] {
        &self.skill_sources
    }
    pub fn context_managers(&self) -> &[Arc<dyn ContextManager>] {
        &self.context_managers
    }
    pub fn environments(&self) -> &[Arc<dyn Environment>] {
        &self.environments
    }
    pub fn net_limits(&self) -> &[Arc<dyn crate::sandbox::NetLimit>] {
        &self.net_limits
    }
    pub fn evaluators(&self) -> &[Arc<dyn Evaluator>] {
        &self.evaluators
    }
    pub fn installed(&self) -> &[String] {
        &self.installed
    }
    pub fn provider_names(&self) -> Vec<String> {
        self.providers.keys().cloned().collect()
    }
    pub fn provider_factory(&self, name: &str) -> Option<&Arc<dyn ProviderFactory>> {
        self.providers.get(name)
    }

    /// What displays show about the provider `name`.
    pub fn provider_meta(&self, name: &str) -> Option<crate::catalog::ProviderMeta> {
        self.providers.get(name).map(|f| f.meta(name))
    }

    /// Build the provider the config names.
    pub fn provider(&self, config: &Config) -> anyhow::Result<Box<dyn Provider>> {
        let f = self.providers.get(&config.provider).ok_or_else(|| {
            anyhow::anyhow!("unknown provider {:?}; available: {}", config.provider, self.provider_names().join(", "))
        })?;
        f.create(config)
    }

    /// Every skill from every source; a later source's skill replaces an earlier one with the same name.
    pub fn skills(&self, cwd: &Path) -> Vec<crate::skills::Skill> {
        crate::skills::merge(&self.skill_sources, cwd)
    }
}

#[cfg(test)]
mod checked_tool_tests {
    use super::*;
    use crate::tool::{ToolContext, ToolSpec};
    use serde_json::{json, Value};

    struct Native(&'static str);
    impl Tool for Native {
        fn spec(&self) -> ToolSpec {
            ToolSpec { name: self.0.into(), description: "native test tool".into(), parameters: json!({"type": "object"}) }
        }
        fn call(&self, _: &Value, _: &ToolContext<'_>) -> Result<String, String> { Ok("native".into()) }
    }

    #[test]
    fn actual_core_inventory_uses_the_checked_registration_path() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(std::process::Command::new("git").args(["init", "-q"]).current_dir(tmp.path()).status().unwrap().success());
        let config = Config { review_comments: true, ..Config::default() };
        let r = Registry::core(&config, tmp.path());
        let names: Vec<String> = r.tools().iter().map(|t| t.spec().name).collect();
        assert!(names.iter().any(|name| name == "bash"));
        assert_eq!(names.len(), 2, "{names:?}");
    }

    #[test]
    fn dev_inventory_collision_is_an_error_and_batch_is_atomic() {
        let mut r = Registry::new();
        r.try_add_tools(vec![Arc::new(Native("one"))]).unwrap();
        let err = r.try_add_tools(vec![Arc::new(Native("two")), Arc::new(Native("one"))]).unwrap_err();
        assert!(err.to_string().contains("duplicate tool name \"one\""));
        assert_eq!(r.tools().len(), 1);
        let err = r.try_add_tools(vec![Arc::new(Native("two")), Arc::new(Native("two"))]).unwrap_err();
        assert!(err.to_string().contains("duplicate tool name \"two\""));
        assert_eq!(r.tools().len(), 1);
    }
}
