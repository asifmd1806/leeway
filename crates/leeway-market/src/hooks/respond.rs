//! What a hook's exit code and output decide for the moment it ran at.

use super::*;

/// What one hook command printed and how it ended.
#[derive(Clone, Debug, Default)]
pub struct Ran {
    /// None when it didn't start, timed out or was stopped.
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub timed_out: bool,
    /// It ran in the background and was stopped when the session ended.
    pub cancelled: bool,
    /// How long it was allowed, in seconds; 0 for no limit.
    pub limit_s: f64,
    /// Why it couldn't start.
    pub start_error: Option<String>,
    pub took: Duration,
}

/// The moment a hook ran for, as [`respond`] needs it.
#[derive(Clone, Copy, Debug)]
pub struct Moment<'a> {
    /// The event's name.
    pub event: &'a str,
    /// The tool's name (as hooks know it) for tool events, the reason for `SessionEnd`.
    pub subject: Option<&'a str>,
    /// `config.json` or `plugin@version`.
    pub source: &'a str,
    /// How a question a hook asks for is labelled: `[settings]` or `[plugin:NAME]`.
    pub ask_label: &'a str,
    /// The session's folder, for output too long to pass on whole.
    pub dir: Option<&'a Path>,
}

/// The events whose action a hook can stop.
pub fn can_block(event: &str) -> bool {
    matches!(
        event,
        "PreToolUse"
            | "UserPromptSubmit"
            | "PostToolUse"
            | "PostToolUseFailure"
            | "Stop"
            | "SubagentStop"
            | "UserPromptExpansion"
            | "PreCompact"
            | "PreModelSwitch"
            | "PreCommit"
            | "TaskCreated"
            | "TaskReadyForReview"
            | "TaskCompleted"
    )
}

/// The events whose block keeps the agent working instead of stopping an action: a failing hook there must not
/// keep it going.
fn keeps_going(event: &str) -> bool {
    matches!(event, "Stop" | "SubagentStop" | "TaskReadyForReview")
}

/// The events whose plain stdout (exit 0, not JSON) goes to the model as context, or for `PreCompact` to the
/// compaction summary as instructions.
fn stdout_is_context(event: &str) -> bool {
    matches!(
        event,
        "SessionStart" | "UserPromptSubmit" | "UserPromptExpansion" | "PostModelSwitch" | "PreCompact" | "TaskCreated"
    )
}

/// The events whose exit code, stderr and output are ignored: a run is logged and nothing else.
/// (`PermissionDenied` reads only `retry` from JSON output.)
fn output_ignored(event: &str) -> bool {
    matches!(event, "Notification" | "StopFailure" | "Interrupt" | "PermissionDenied")
}

/// The events whose `systemMessage` and `continue` are discarded.
fn discards_messages(event: &str) -> bool {
    matches!(event, "Notification" | "PreCompact" | "PostCompact" | "StopFailure" | "Interrupt" | "PermissionDenied")
}

/// The events whose `hookSpecificOutput.additionalContext` reaches the model.
fn takes_context(event: &str) -> bool {
    matches!(
        event,
        "PreToolUse"
            | "UserPromptSubmit"
            | "UserPromptExpansion"
            | "SessionStart"
            | "SubagentStart"
            | "PostToolUse"
            | "PostToolUseFailure"
            | "Stop"
            | "SubagentStop"
            | "PostModelSwitch"
            | "PreCommit"
            | "PostCommit"
            | "TaskCreated"
            | "TaskReadyForReview"
    )
}

/// How a hook's stdout is read.
#[derive(Debug, PartialEq)]
enum Stdout {
    Json(serde_json::Map<String, Value>),
    Text,
    Unreadable(String),
}

/// The JSON output fields, for telling a JSON line from text.
const OUTPUT_FIELDS: &[&str] = &[
    "continue",
    "stopReason",
    "suppressOutput",
    "systemMessage",
    "terminalSequence",
    "decision",
    "reason",
    "hookSpecificOutput",
];

/// Stdout is JSON only when it is one object with nothing around it but whitespace.
fn read_stdout(stdout: &str) -> Stdout {
    let t = stdout.trim();
    if !(t.starts_with('{') && t.ends_with('}')) {
        return Stdout::Text;
    }
    match serde_json::from_str::<Value>(t) {
        Ok(Value::Object(o)) => Stdout::Json(o),
        Ok(_) => Stdout::Text,
        Err(e) => {
            let lines: Vec<Value> =
                t.lines().filter(|l| !l.trim().is_empty()).filter_map(|l| serde_json::from_str(l).ok()).collect();
            if lines.len() >= 2 && lines.len() == t.lines().filter(|l| !l.trim().is_empty()).count() {
                let sets_a_field = lines
                    .iter()
                    .any(|v| v.as_object().is_some_and(|o| o.keys().any(|k| OUTPUT_FIELDS.contains(&k.as_str()))));
                return match sets_a_field {
                    true => Stdout::Unreadable("print one JSON object with nothing else on stdout".into()),
                    false => Stdout::Text,
                };
            }
            Stdout::Unreadable(format!("stdout is not valid JSON ({e})"))
        }
    }
}

fn first(s: &str, n: usize) -> String {
    s.trim().chars().take(n).collect()
}

/// A command as logs show it: the first 120 characters.
pub fn short_command(s: &str) -> String {
    let s = s.trim();
    if s.chars().count() <= 120 {
        return s.to_string();
    }
    format!("{}…", s.chars().take(119).collect::<String>())
}

/// What one hook command's run means: exit codes, JSON output, plain stdout and
/// `onFailure`. `stop_hook_active` is the `Stop` event's input of that name.
pub fn respond(m: &Moment<'_>, h: &Handler, ran: &Ran) -> HookResponse {
    let mut r = HookResponse::default();
    let mut run = HandlerRun {
        event: m.event.into(),
        subject: m.subject.map(str::to_string),
        source: m.source.into(),
        matcher: None,
        command: short_command(&h.shown()),
        exit_code: ran.code,
        duration_ms: ran.took.as_millis() as u64,
        outcome: RunResult::Ok,
        decision: Value::Null,
        stderr: first(&ran.stderr, 500),
        stdout: ran.stdout.clone(),
        background: false,
    };
    let label = run.label();
    let cmd = run.command.clone();
    // A failure: the action goes ahead with a notice, or, with `onFailure: "block"`, is blocked.
    let fail = |r: &mut HookResponse, run: &mut HandlerRun, why: String, timeout: bool| {
        run.outcome = if timeout { RunResult::Timeout } else { RunResult::Failed };
        if run.stderr.is_empty() {
            run.stderr = first(&why, 500);
        }
        let blocks = (h.on_failure_block && can_block(m.event) && !keeps_going(m.event))
            || (timeout && m.event == "PreModelSwitch");
        if blocks {
            let what = if timeout { "timed out" } else { "failed" };
            r.block = Some(format!("[{cmd}]: {what}; blocking because onFailure is \"block\": {why}"));
        } else {
            r.notices.push(format!("{label} hook failed: [{cmd}]: {why}"));
        }
    };
    if output_ignored(m.event) {
        // Logged as it ran; nothing reaches the person or the model, apart from `retry` on `PermissionDenied`.
        if ran.start_error.is_some() || ran.timed_out || ran.code != Some(0) {
            run.outcome = if ran.timed_out { RunResult::Timeout } else { RunResult::Failed };
            if run.stderr.is_empty() {
                run.stderr = first(ran.start_error.as_deref().unwrap_or(""), 500);
            }
        }
        if m.event == "PermissionDenied" {
            if let Stdout::Json(o) = read_stdout(&ran.stdout) {
                if check(m.event, &o).is_ok() {
                    apply(m, &o, &mut r, &mut run);
                }
            }
        }
        r.runs.push(run);
        return r;
    }
    if let Some(e) = &ran.start_error {
        fail(&mut r, &mut run, e.clone(), false);
        r.runs.push(run);
        return r;
    }
    if ran.timed_out {
        fail(&mut r, &mut run, format!("timed out after {}s", ran.limit_s), true);
        r.runs.push(run);
        return r;
    }
    let code = ran.code.unwrap_or(-1);
    let stderr = ran.stderr.trim();
    let parsed = read_stdout(&ran.stdout);
    match (code, parsed) {
        (2, parsed) => {
            let missing = keeps_going(m.event) && ran.stdout.trim().is_empty() && {
                let e = stderr.to_lowercase();
                e.contains("no such file") || e.contains("can't open")
            };
            if missing || !can_block(m.event) {
                let why = if stderr.is_empty() { "exit 2".to_string() } else { first(stderr, 2000) };
                fail(&mut r, &mut run, why, false);
            } else {
                // Exit 2 blocks; a blocking decision in its JSON gives the reason instead of stderr.
                if let Stdout::Json(o) = parsed {
                    apply(m, &o, &mut r, &mut run);
                }
                let reason = r.block.take().or_else(|| {
                    (r.permission == Some(Permission::Deny)).then(|| r.permission_reason.clone()).flatten()
                });
                let reason = reason.unwrap_or_else(|| {
                    let why = if stderr.is_empty() { "blocked by a hook".to_string() } else { first(stderr, 2000) };
                    if m.event == "PreToolUse" {
                        format!("{label} hook error: [{cmd}]: {why}")
                    } else {
                        why
                    }
                });
                r.block = Some(reason);
                run.outcome = RunResult::Blocked;
            }
        }
        (_, Stdout::Unreadable(why)) => fail(&mut r, &mut run, why, false),
        (0, Stdout::Text) => {
            let text = ran.stdout.trim();
            if stdout_is_context(m.event) && !text.is_empty() {
                r.additional_context.push(capped(text, m.dir));
            }
        }
        (code, Stdout::Text) => {
            let why = if stderr.is_empty() { format!("exit {code}") } else { first(stderr, 2000) };
            fail(&mut r, &mut run, why, false);
        }
        (code, Stdout::Json(o)) => {
            if code != 0 && h.on_failure_block {
                fail(&mut r, &mut run, format!("exit {code}"), false);
            } else if let Err(why) = check(m.event, &o) {
                fail(&mut r, &mut run, why, false);
            } else {
                apply(m, &o, &mut r, &mut run);
                if r.block.is_some() || r.permission == Some(Permission::Deny) {
                    run.outcome = RunResult::Blocked;
                }
            }
        }
    }
    r.runs.push(run);
    r
}

/// What makes JSON output fail the checks: `hookSpecificOutput` without the event's `hookEventName`.
fn check(event: &str, o: &serde_json::Map<String, Value>) -> Result<(), String> {
    match o.get("hookSpecificOutput") {
        None | Some(Value::Null) => Ok(()),
        Some(Value::Object(h)) => match h.get("hookEventName").and_then(Value::as_str) {
            Some(n) if n == event => Ok(()),
            Some(n) => Err(format!("hookSpecificOutput.hookEventName is \"{n}\", not \"{event}\"")),
            None => Err(format!("hookSpecificOutput needs \"hookEventName\": \"{event}\"")),
        },
        Some(_) => Err("hookSpecificOutput must be an object".into()),
    }
}

/// Apply a hook's JSON output fields for its event. Fields at the wrong level are ignored.
fn apply(m: &Moment<'_>, o: &serde_json::Map<String, Value>, r: &mut HookResponse, run: &mut HandlerRun) {
    let s = |v: Option<&Value>| v.and_then(Value::as_str).map(str::to_string);
    let hso = o
        .get("hookSpecificOutput")
        .and_then(Value::as_object)
        .filter(|h| h.get("hookEventName").and_then(Value::as_str) == Some(m.event));
    let mut decision = serde_json::Map::new();
    for k in ["continue", "stopReason", "decision", "reason"] {
        if let Some(v) = o.get(k) {
            decision.insert(k.into(), short_value(v));
        }
    }
    if let Some(h) = hso {
        for k in ["permissionDecision", "permissionDecisionReason"] {
            if let Some(v) = h.get(k) {
                decision.insert(k.into(), short_value(v));
            }
        }
        if h.get("updatedInput").is_some_and(Value::is_object) {
            decision.insert("updatedInput".into(), json!(true));
        }
        if let Some(d) = h.get("decision").and_then(Value::as_object) {
            let mut shown = serde_json::Map::new();
            for (k, v) in d {
                let v = match k.as_str() {
                    "updatedInput" | "updatedPermissions" => json!(true),
                    _ => short_value(v),
                };
                shown.insert(k.clone(), v);
            }
            decision.insert("decision".into(), Value::Object(shown));
        }
        if let Some(v) = h.get("retry") {
            decision.insert("retry".into(), v.clone());
        }
    }
    if !decision.is_empty() {
        run.decision = Value::Object(decision);
    }
    let messages = !discards_messages(m.event);
    if messages && o.get("continue").and_then(Value::as_bool) == Some(false) {
        r.stop_turn = Some(
            s(o.get("stopReason"))
                .filter(|x| !x.trim().is_empty())
                .unwrap_or_else(|| format!("{} hook stopped the turn", m.event)),
        );
    }
    if let Some(msg) = s(o.get("systemMessage")).filter(|x| messages && !x.trim().is_empty()) {
        r.system_message.push(capped(&msg, m.dir));
    }
    let context = hso.and_then(|h| s(h.get("additionalContext"))).filter(|x| !x.trim().is_empty());
    let decision = s(o.get("decision"));
    let reason = s(o.get("reason")).filter(|x| !x.trim().is_empty());
    match m.event {
        "PreToolUse" | "PreModelSwitch" => {
            let (mut perm, mut why) = (None, None);
            if let Some(h) = hso {
                perm = match h.get("permissionDecision").and_then(Value::as_str) {
                    Some("allow") => Some(Permission::Allow),
                    Some("ask") => Some(Permission::Ask),
                    Some("deny") => Some(Permission::Deny),
                    _ => None,
                };
                why = s(h.get("permissionDecisionReason")).filter(|x| !x.trim().is_empty());
                if let Some(input) = h.get("updatedInput").filter(|v| v.is_object() && m.event == "PreToolUse") {
                    r.updated_input = Some(input.clone());
                }
            }
            // The older top-level form: "approve" and "block"; a model switch takes "block" only.
            if perm.is_none() {
                perm = match decision.as_deref() {
                    Some("approve") if m.event == "PreToolUse" => Some(Permission::Allow),
                    Some("block") => Some(Permission::Deny),
                    _ => None,
                };
                why = why.or(reason);
            }
            if let Some(p) = perm {
                r.permission = Some(p);
                r.permission_reason = Some(why.unwrap_or_else(|| match p {
                    Permission::Deny => "denied by a hook".into(),
                    Permission::Ask => "a hook asks for your approval".into(),
                    Permission::Allow => "allowed by a hook".into(),
                }));
                r.permission_source = Some(m.ask_label.to_string());
            }
        }
        "PermissionRequest" => {
            // Exit 2 and a top-level decision aren't read here: only `decision.behavior`.
            if let Some(d) = hso.and_then(|h| h.get("decision")).and_then(Value::as_object) {
                match d.get("behavior").and_then(Value::as_str) {
                    Some("allow") => {
                        r.permission = Some(Permission::Allow);
                        r.permission_reason = Some("allowed by a hook".into());
                        if let Some(input) = d.get("updatedInput").filter(|v| v.is_object()) {
                            r.updated_input = Some(input.clone());
                        }
                    }
                    Some("deny") => {
                        let why = s(d.get("message"))
                            .filter(|x| !x.trim().is_empty())
                            .unwrap_or_else(|| "denied by a hook".into());
                        if d.get("interrupt").and_then(Value::as_bool) == Some(true) {
                            r.stop_turn = Some(why.clone());
                        }
                        r.permission = Some(Permission::Deny);
                        r.permission_reason = Some(why);
                    }
                    _ => {}
                }
                if r.permission.is_some() {
                    r.permission_source = Some(m.ask_label.to_string());
                }
            }
        }
        "PermissionDenied" => {
            if hso.and_then(|h| h.get("retry")).and_then(Value::as_bool) == Some(true) {
                r.retry = true;
            }
        }
        "UserPromptSubmit"
        | "UserPromptExpansion"
        | "PostToolUse"
        | "PostToolUseFailure"
        | "Stop"
        | "SubagentStop"
        | "PreCompact"
        | "PreCommit"
        | "TaskCreated"
        | "TaskReadyForReview"
        | "TaskCompleted"
            if decision.as_deref() == Some("block") =>
        {
            r.block = Some(reason.unwrap_or_else(|| "blocked by a hook".into()));
        }
        _ => {}
    }
    if let Some(c) = context {
        if takes_context(m.event) {
            r.additional_context.push(capped(&c, m.dir));
        }
    }
}

fn short_value(v: &Value) -> Value {
    match v {
        Value::String(s) => json!(first(s, 500)),
        other => other.clone(),
    }
}

/// What a hook that ran in the background said: its run, and for the model's next call the `additionalContext` and
/// `systemMessage` of its JSON (alone on stdout, or on a line of its own). Its decisions have no effect. An
/// `asyncRewake` hook that exits 2 also tells the model its stderr, or its stdout when stderr is empty.
pub fn respond_background(m: &Moment<'_>, h: &Handler, ran: &Ran) -> HookResponse {
    let json = json_line(&ran.stdout);
    let r = respond(m, h, &Ran { stdout: json.clone().unwrap_or_default(), ..ran.clone() });
    let mut out = HookResponse::default();
    for mut run in r.runs {
        run.background = true;
        run.stdout = ran.stdout.clone();
        if ran.cancelled {
            run.outcome = RunResult::Cancelled;
        } else if run.outcome == RunResult::Blocked {
            run.outcome = RunResult::Ok;
        }
        out.runs.push(run);
    }
    if ran.cancelled || ran.timed_out {
        return out;
    }
    if json.is_some() {
        for c in r.additional_context {
            out.additional_context.push(format!("{} hook additional context:\n{c}", m.event));
        }
        for s in r.system_message {
            out.additional_context.push(format!("{} hook message:\n{s}", m.event));
        }
    }
    if h.background == Background::Rewake && ran.code == Some(2) {
        let text = if ran.stderr.trim().is_empty() { ran.stdout.trim() } else { ran.stderr.trim() };
        out.additional_context.push(format!(
            "{} hook [{}] running in the background exited with code 2:\n{}",
            m.event,
            short_command(&h.shown()),
            capped(text, m.dir)
        ));
    }
    out
}

/// A background hook's JSON answer: all of stdout when that is one object, else the last line that is one.
fn json_line(stdout: &str) -> Option<String> {
    if let Stdout::Json(_) = read_stdout(stdout) {
        return Some(stdout.trim().to_string());
    }
    stdout
        .lines()
        .rev()
        .map(str::trim)
        .find(|l| l.starts_with('{') && matches!(serde_json::from_str::<Value>(l), Ok(Value::Object(_))))
        .map(str::to_string)
}
