//! Reading hook rules from a plugin's hooks.json and from config.json.

use super::*;

/// What [`hook_rules`] found: the hooks Leeway runs, the ones it doesn't (each with why, for `leeway hooks list`),
/// and a note for each of those and for anything it runs differently.
#[derive(Clone, Debug, Default)]
pub struct Rules {
    pub rules: Vec<HookRule>,
    pub skipped: Vec<HookListing>,
    pub notes: Vec<String>,
}

/// The hook rules in `{Event: [{matcher, hooks: [{type, command, ...}]}]}`, and a note for each hook Leeway won't run.
pub fn hook_rules(v: &Value) -> (Vec<HookRule>, Vec<String>) {
    let r = read_rules(v);
    (r.rules, r.notes)
}

/// [`hook_rules`], keeping the hooks Leeway won't run for listing.
pub fn read_rules(v: &Value) -> Rules {
    let (mut rules, mut notes, mut skipped) = (vec![], vec![], vec![]);
    let Some(events) = v.as_object() else {
        return Rules::default();
    };
    for (event, groups) in events {
        if event == "description" {
            continue;
        }
        let supported = SUPPORTED_EVENTS.contains(&event.as_str());
        for group in groups.as_array().into_iter().flatten() {
            let matcher = group.get("matcher").and_then(Value::as_str).map(str::to_string);
            for h in group.get("hooks").and_then(Value::as_array).into_iter().flatten() {
                let ty = h.get("type").and_then(Value::as_str).unwrap_or("command");
                let shown = h.get("command").and_then(Value::as_str).unwrap_or(ty);
                let if_rule =
                    h.get("if").and_then(Value::as_str).map(str::trim).filter(|r| !r.is_empty()).map(str::to_string);
                let shell = match h.get("shell").and_then(Value::as_str) {
                    None => Ok(None),
                    Some("bash") => Ok(Some(Shell::Bash)),
                    Some("powershell") => Ok(Some(Shell::PowerShell)),
                    Some(other) => Err(other.to_string()),
                };
                let timeout_s = h.get("timeout").and_then(Value::as_f64).filter(|t| *t > 0.0).map(|t| t.min(86_400.0));
                let why = if !supported {
                    Some(not_run_reason(event))
                } else if ty != "command" {
                    Some(format!("hooks of type {ty} are not run, only command hooks"))
                } else if if_rule.is_some() && !IF_EVENTS.contains(&event.as_str()) {
                    Some(format!("a hook with \"if\" runs only on {}", IF_EVENTS.join(", ")))
                } else if let Err(other) = &shell {
                    Some(format!("shell \"{other}\" is not \"bash\" or \"powershell\""))
                } else {
                    None
                };
                if let Some(why) = why {
                    notes.push(format!("{event} hook ({shown}) is not run: {why}"));
                    skipped.push(HookListing {
                        event: event.clone(),
                        matcher: matcher.clone(),
                        command: shown.to_string(),
                        source: String::new(),
                        timeout_s: timeout_s.unwrap_or_else(|| default_timeout(event)),
                        not_run: Some(why),
                    });
                    continue;
                }
                let command = h.get("command").and_then(Value::as_str).unwrap_or("").trim().to_string();
                if command.is_empty() {
                    continue;
                }
                let args = h
                    .get("args")
                    .and_then(Value::as_array)
                    .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect());
                let on = |k: &str| h.get(k).and_then(Value::as_bool) == Some(true);
                let background = match (on("asyncRewake"), on("async")) {
                    (true, _) => Background::Rewake,
                    (false, true) => Background::Async,
                    _ => Background::No,
                };
                rules.push(HookRule {
                    event: event.clone(),
                    matcher: matcher.clone(),
                    handler: Handler {
                        command,
                        args,
                        command_windows: h.get("commandWindows").and_then(Value::as_str).map(str::to_string),
                        timeout_s,
                        on_failure_block: h.get("onFailure").and_then(Value::as_str) == Some("block"),
                        if_rule,
                        status_message: h
                            .get("statusMessage")
                            .and_then(Value::as_str)
                            .map(str::to_string)
                            .filter(|m| !m.trim().is_empty()),
                        shell: shell.unwrap_or(None),
                        background,
                    },
                });
            }
        }
    }
    Rules { rules, skipped, notes }
}

/// The keys of Leeway's own command hooks in config.json (see [`leeway_core::hooks::CommandHooks`]).
pub const LEEWAY_HOOK_KEYS: &[&str] = &["on_session_start", "pre_tool", "post_tool", "post_turn"];

/// The event hooks in config.json's `hooks`, beside the older `pre_tool`/`post_turn` keys, which are left to
/// [`leeway_core::hooks::CommandHooks`]. They get the same JSON and exit codes as a plugin's hooks, with no plugin
/// variables and `plugin_version` null. None when there are none.
pub fn config_hooks(raw: Option<&Value>) -> Option<PluginHooks> {
    let theirs: serde_json::Map<String, Value> = raw?
        .as_object()?
        .iter()
        .filter(|(k, _)| !LEEWAY_HOOK_KEYS.contains(&k.as_str()))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let r = read_rules(&Value::Object(theirs));
    for n in &r.notes {
        tracing::warn!(target: "hook", "config.json hooks: {n}");
    }
    if r.rules.is_empty() && r.skipped.is_empty() {
        return None;
    }
    Some(PluginHooks {
        label: CONFIG_LABEL.into(),
        version: None,
        rules: r.rules,
        skipped: r.skipped,
        ..PluginHooks::default()
    })
}

/// The name the event hooks from config.json go under in hook stats and logs.
pub const CONFIG_LABEL: &str = "config.json event hooks";
