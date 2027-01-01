//! Leeway's prompts: the system prompts, the notes Leeway adds to a conversation, the prompts of the small model calls
//! (titles, commit messages, summaries) and the tools' descriptions. Each is a template in the workspace's `prompts/`
//! folder, written in MiniJinja's syntax, and code fills it in by its path:
//!
//! ```
//! let ctx = leeway_prompts::context! { name => "Scout", purpose => "Watches prices." };
//! let text = leeway_prompts::render("bots/thread.md.jinja", ctx);
//! assert!(text.contains("Scout"));
//! ```
//!
//! Blocks (`{% if %}`, `{% for %}`) take the newline after their tag with them, and the newline that ends a file is
//! not part of its text. See `prompts/README.md`.

use std::sync::OnceLock;

use minijinja::syntax::SyntaxConfig;
use minijinja::{AutoEscape, Environment, UndefinedBehavior};

pub use minijinja::value::Serde;
pub use minijinja::{context, Value};

include!(concat!(env!("OUT_DIR"), "/templates.rs"));

/// The text of template `name` (its path under `prompts/`, such as `"tools/bash.md.jinja"`) filled in with `ctx`. Use
/// [`context!`] for `ctx`, or `()` for a template with nothing to fill in.
///
/// A value the template uses that `ctx` leaves out fails a debug build, and so every test that renders it; a release
/// build leaves that spot empty rather than stop a session.
pub fn render(name: &str, ctx: impl Into<Value>) -> String {
    environment()
        .get_template(name)
        .and_then(|t| t.render(ctx.into()))
        .unwrap_or_else(|e| panic!("prompts/{name}: {e:#}"))
}

/// The paths of every template, as `render` takes them.
pub fn names() -> impl Iterator<Item = &'static str> {
    TEMPLATES.iter().map(|(name, _)| *name)
}

fn environment() -> &'static Environment<'static> {
    static ENV: OnceLock<Environment<'static>> = OnceLock::new();
    ENV.get_or_init(|| build(cfg!(debug_assertions)))
}

/// Every template, loaded; `strict`: a value a template uses that its context leaves out is an error.
fn build(strict: bool) -> Environment<'static> {
    let mut env = Environment::new();
    env.set_syntax(
        SyntaxConfig::builder()
            .trim_blocks(true)
            .lstrip_blocks(true)
            .build()
            .expect("the default delimiters are valid"),
    );
    env.set_auto_escape_callback(|_| AutoEscape::None);
    if strict {
        env.set_undefined_behavior(UndefinedBehavior::Strict);
    }
    for (name, source) in TEMPLATES {
        env.add_template(name, source).unwrap_or_else(|e| panic!("prompts/{name}: {e:#}"));
    }
    env
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every template parses, and renders once each value it uses is given. A value only a list or a record would have
    /// (such as `bot.name`) is left empty here, so the test fills each one in with a word.
    #[test]
    fn every_template_renders() {
        let env = build(false);
        let mut count = 0;
        for name in names() {
            assert!(name.ends_with(".md.jinja"), "not a template source: {name}");
            let t = env.get_template(name).unwrap();
            let mut ctx = std::collections::BTreeMap::new();
            for var in t.undeclared_variables(true) {
                ctx.insert(var.clone(), minijinja::Value::from(var));
            }
            // The top-level system prompt uses a structured context instead of independent flat values.
            if name == "session/system-prompt.md.jinja" {
                ctx.insert(
                    "prompt".into(),
                    context! {
                        base_prompt => Value::from(()),
                        resolve_legacy => false, interactive => false, thread_source => false,
                        asked_source => Value::from(()), agent_source => Value::from(()), bot => Value::from(()),
                        channel_interaction => false, coordinator => Value::from(()),
                        worktree => context! {
                            git_repository => false, tool_available => false, independent_session => false,
                            helper => false, has_worktree => false, owns_worktree => false,
                            parent_owns_worktree => false, branch => Value::from(()), checkout => Value::from(()),
                        }
                    },
                );
            }
            // The included Coordinator partial also renders independently with its real structured context.
            if name == "session/coordinator.md.jinja" {
                ctx.insert(
                    "prompt".into(),
                    context! { coordinator => context! { name => "Example Space", objective => "Compare options." } },
                );
            }
            let text = t.render(Value::from(ctx)).unwrap_or_else(|e| panic!("prompts/{name}: {e:#}"));
            assert!(!text.trim().is_empty(), "prompts/{name} renders empty");
            count += 1;
        }
        assert!(count > 0, "no templates found under prompts/");
    }
}
