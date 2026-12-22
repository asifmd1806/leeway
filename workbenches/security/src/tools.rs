//! The tools the agent gets in a security project. They read the engagement and add targets to it, and keep the
//! project's assessments and findings ([`crate::assessments`]) and its reports ([`crate::reports`]), and search and
//! add to the vulnerability database every security project shares ([`crate::vulndb`]), and import and read SBOMs
//! ([`crate::sbom`]).

use crate::assessments::{self as asm, AssessmentInput, FindingInput};
use crate::engagement::{self, Engagement};
use crate::reports::{self, Change, Sources};
use crate::sbom;
use crate::scope::{Scope, Verdict};
use crate::vulndb::{self, Query};
use leeway_core::tool::{Tool, ToolContext, ToolSpec};
use serde_json::{json, Value};
use std::path::Path;
use std::sync::Arc;

pub fn all() -> Vec<Arc<dyn Tool>> {
    vec![
        Arc::new(EngagementGet),
        Arc::new(TargetList),
        Arc::new(ScopeCheck),
        Arc::new(TargetAdd),
        Arc::new(ScopeChangeDraft),
        Arc::new(AssessmentList),
        Arc::new(AssessmentGet),
        Arc::new(AssessmentWrite),
        Arc::new(FindingList),
        Arc::new(FindingWrite { add: true }),
        Arc::new(FindingWrite { add: false }),
        Arc::new(ReportList),
        Arc::new(ReportGet),
        Arc::new(ReportWrite),
        Arc::new(ReportRefresh),
        Arc::new(VulnSearch),
        Arc::new(VulnGet),
        Arc::new(VulnWrite { add: true }),
        Arc::new(VulnWrite { add: false }),
        Arc::new(SbomImport),
        Arc::new(SbomList),
        Arc::new(SbomGet),
    ]
}

/// The session's project, or why a chat without one has no engagement.
fn project_of(session_dir: &Path) -> Result<String, String> {
    let meta = leeway_core::session::Session { dir: session_dir.to_path_buf() }.load_meta().ok();
    meta.and_then(|m| m.project)
        .filter(|p| !p.is_empty())
        .ok_or_else(|| "an engagement belongs to a project, and this chat has none".to_string())
}

fn engagement_of(name: &str, ctx: &ToolContext<'_>) -> Result<Engagement, String> {
    let project = project_of(ctx.session_dir).map_err(|e| format!("{name}: {e}"))?;
    engagement::load(&leeway_core::config::home(), &project).map_err(|e| format!("{name}: {e}"))
}

pub struct EngagementGet;

impl Tool for EngagementGet {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "engagement_get".into(),
            description: "Read this project's engagement: client, dates, type, testing window, targets (each in or out of scope), \
                          the scope in the person's words, the rules of engagement and the contacts. Read it before working on \
                          any target. target_add adds targets; the person changes the rest on the Engagement panel."
                .into(),
            parameters: json!({"type": "object", "properties": {}}),
        }
    }

    fn call(&self, _args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        Ok(engagement_of("engagement_get", ctx)?.text())
    }

    fn reads_only(&self, _args: &Value) -> bool {
        true
    }
}

pub struct TargetList;

impl Tool for TargetList {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "target_list".into(),
            description: "List this engagement's targets: value · kind · in scope or OUT OF SCOPE · notes.".into(),
            parameters: json!({
                "type": "object",
                "properties": {"scope": {"type": "string", "enum": ["all", "in", "out"], "description": "Only in-scope or only out-of-scope targets. Default all."}}
            }),
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let mut e = engagement_of("target_list", ctx)?;
        match args.get("scope").and_then(Value::as_str).unwrap_or("all") {
            "in" => e.targets.retain(|t| t.in_scope),
            "out" => e.targets.retain(|t| !t.in_scope),
            _ => {}
        }
        Ok(engagement::targets_text(&e))
    }

    fn reads_only(&self, _args: &Value) -> bool {
        true
    }
}

pub struct ScopeCheck;

impl Tool for ScopeCheck {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "scope_check".into(),
            description: "Check whether hosts, URLs, IPv4 addresses or ranges, or repositories are in this engagement's scope, \
                          and why. Leeway stops any call that names an out-of-scope or unlisted target, so check before you \
                          plan work on one."
                .into(),
            parameters: json!({
                "type": "object",
                "properties": {"targets": {"type": "array", "items": {"type": "string"}, "description": "What to check, such as https://app.example.com, 10.0.0.5 or org/repo."}},
                "required": ["targets"]
            }),
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let e = engagement_of("scope_check", ctx)?;
        let asked: Vec<String> = match args.get("targets") {
            Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).map(str::to_string).collect(),
            Some(Value::String(s)) => vec![s.clone()],
            _ => vec![],
        };
        if asked.is_empty() {
            return Err("scope_check: name at least one target".into());
        }
        Ok(check_text(&e, &asked))
    }

    fn reads_only(&self, _args: &Value) -> bool {
        true
    }
}

/// One line per thing checked.
pub fn check_text(e: &Engagement, asked: &[String]) -> String {
    let s = Scope::new(e);
    let mut out = vec![];
    for a in asked.iter().take(100) {
        for (name, v) in s.check(a) {
            out.push(match v {
                Verdict::In(t) => format!("{name}: in scope (target {t})"),
                Verdict::Out(t) => {
                    format!("{name}: OUT OF SCOPE (listed as out of scope: {t}). Leeway stops any call to it.")
                }
                Verdict::Unlisted => {
                    format!(
                        "{name}: not an in-scope target yet. Leeway stops calls to it until it is added (target_add)."
                    )
                }
                Verdict::Other => format!("{name}: not one of the client's targets (not checked by the guardrail)"),
            });
        }
    }
    out.join("\n")
}

pub struct TargetAdd;

/// The kind of target a value looks like.
fn kind_of(value: &str) -> &'static str {
    let v = value.trim();
    if crate::scope::parse_net(v).is_some_and(|n| n.is_range()) {
        "network"
    } else if crate::scope::parse_net(v).is_some() {
        "host"
    } else if v.contains("://") {
        "web"
    } else if !v.contains('.') && v.contains('/') {
        "repository"
    } else {
        "host"
    }
}

/// Add the targets `asked` for to `e`: whether any was added, and a line for each.
fn add_targets(e: &mut Engagement, asked: &[Value]) -> (bool, Vec<String>) {
    let mut done = vec![];
    let mut refused = vec![];
    let mut changed = false;
    for a in asked {
        let s = |k: &str| a.get(k).and_then(Value::as_str).unwrap_or("").trim().to_string();
        let value = s("value");
        if value.is_empty() {
            continue;
        }
        let in_scope = a.get("in_scope").and_then(Value::as_bool).unwrap_or(true);
        if e.targets.iter().any(|t| t.value.eq_ignore_ascii_case(&value) && t.in_scope == in_scope) {
            done.push(format!("{value}: already listed"));
            continue;
        }
        if in_scope {
            let out = Scope::new(e).check(&value).into_iter().find_map(|(n, v)| match v {
                Verdict::Out(t) => Some(format!("{n} falls under {t}, which the person listed as out of scope")),
                _ => None,
            });
            if let Some(why) = out {
                refused.push(format!("{value}: not added, {why}. Ask the person; only they can bring it into scope."));
                continue;
            }
        }
        let kind = Some(s("kind")).filter(|k| !k.is_empty()).unwrap_or_else(|| kind_of(&value).to_string());
        e.targets.push(engagement::Target { value: value.clone(), kind, in_scope, notes: s("notes") });
        changed = true;
        done.push(format!("{value}: added{}", if in_scope { "" } else { " as out of scope" }));
    }
    done.extend(refused);
    (changed, done)
}

impl Tool for TargetAdd {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "target_add".into(),
            description: "Add targets to this engagement, in scope unless you say otherwise: what the person asks you to test, \
                          or what you find that the scope covers (a subdomain, the address a host resolves to, a service, a \
                          repository). Each shows on the Engagement panel at once. A target the person listed as out of scope \
                          stays out: ask them."
                .into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "targets": {"type": "array", "items": {"type": "object", "properties": {
                        "value": {"type": "string", "description": "A URL, host name (*.example.com for every host under it), IPv4 address or range, or repository."},
                        "kind": {"type": "string", "enum": engagement::KINDS, "description": "Worked out from the value when left out."},
                        "in_scope": {"type": "boolean", "description": "Default true."},
                        "notes": {"type": "string", "description": "Where it came from or why, in a few words."}
                    }, "required": ["value"]}}
                },
                "required": ["targets"]
            }),
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let project = project_of(ctx.session_dir).map_err(|e| format!("target_add: {e}"))?;
        let home = leeway_core::config::home();
        let mut e = engagement::load(&home, &project).map_err(|e| format!("target_add: {e}"))?;
        let asked = args.get("targets").and_then(Value::as_array).cloned().unwrap_or_default();
        let (changed, out) = add_targets(&mut e, &asked);
        if changed {
            let version = e.version;
            engagement::save(&home, &project, e, Some(version)).map_err(|e| format!("target_add: {e}"))?;
        }
        if out.is_empty() {
            return Err("target_add: name at least one target".into());
        }
        Ok(out.join("\n"))
    }
}

pub struct ScopeChangeDraft;

impl Tool for ScopeChangeDraft {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "scope_change_draft".into(),
            description:
                "Draft a request to the client to change the scope (add or remove targets), for the person to send. It \
                          changes nothing. Use it for what the scope doesn't cover or the person listed as out of scope."
                    .into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "add": {"type": "array", "items": {"type": "string"}, "description": "Targets to ask to bring into scope."},
                    "remove": {"type": "array", "items": {"type": "string"}, "description": "Targets to ask to take out of scope."},
                    "reason": {"type": "string", "description": "Why, in a sentence or two."}
                },
                "required": ["reason"]
            }),
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let e = engagement_of("scope_change_draft", ctx)?;
        let list = |k: &str| -> Vec<String> {
            args.get(k)
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter().filter_map(Value::as_str).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()
                })
                .unwrap_or_default()
        };
        let (add, remove) = (list("add"), list("remove"));
        if add.is_empty() && remove.is_empty() {
            return Err("scope_change_draft: name targets to add or remove".into());
        }
        let reason = args.get("reason").and_then(Value::as_str).unwrap_or("").trim();
        let to = e.contacts.first().map(|c| c.name.clone()).unwrap_or_else(|| "the client contact".into());
        let mut d =
            vec![format!("Draft for the person to send to {to} (nothing has been sent or changed):"), String::new()];
        d.push(format!(
            "Subject: Scope change request{}",
            if e.name.is_empty() { String::new() } else { format!(" for {}", e.name) }
        ));
        d.push(String::new());
        if !add.is_empty() {
            d.push("We'd like to add these to the scope:".into());
            d.extend(add.iter().map(|a| format!("- {a}")));
        }
        if !remove.is_empty() {
            d.push("We'd like to take these out of the scope:".into());
            d.extend(remove.iter().map(|a| format!("- {a}")));
        }
        if !reason.is_empty() {
            d.push(String::new());
            d.push(reason.to_string());
        }
        d.push(String::new());
        d.push("Could you confirm in writing? We won't test these until the scope is updated.".into());
        Ok(d.join("\n"))
    }

    fn reads_only(&self, _args: &Value) -> bool {
        true
    }
}

/// Who made a change: the chat's session id.
fn by(ctx: &ToolContext<'_>) -> String {
    ctx.session_dir.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "agent".into())
}

/// A target an assessment or finding is about must be one of the engagement's in-scope targets.
fn in_scope(name: &str, e: &Engagement, target: &str) -> Result<(), String> {
    let s = Scope::new(e);
    let verdicts = s.check(target);
    if verdicts.is_empty() {
        return Err(format!("{name}: {target:?} isn't a target"));
    }
    for (n, v) in verdicts {
        match v {
            Verdict::In(_) => {}
            Verdict::Out(t) => {
                return Err(format!("{name}: {n} is out of scope for this engagement (it falls under {t})"))
            }
            _ => return Err(format!("{name}: {n} isn't one of this engagement's in-scope targets")),
        }
    }
    Ok(())
}

fn opt(args: &Value, k: &str) -> Option<String> {
    args.get(k).and_then(Value::as_str).map(str::to_string)
}

fn has(hay: &str, q: &str) -> bool {
    hay.to_lowercase().contains(&q.to_lowercase())
}

pub struct AssessmentList;

impl Tool for AssessmentList {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "assessment_list".into(),
            description:
                "List this project's assessments (files in assessments/): id · target · what was assessed · status · \
                          file · its findings. Filter by target, status or words in what was assessed."
                    .into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "target": {"type": "string", "description": "Only assessments of targets containing this."},
                    "status": {"type": "string", "description": "Only this status, such as planned, in progress or done."},
                    "query": {"type": "string", "description": "Only assessments whose area, target or fields contain this."}
                }
            }),
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let all = asm::assessments(ctx.workdir);
        let fs = asm::findings(ctx.workdir);
        let (t, st, q) = (
            opt(args, "target").unwrap_or_default(),
            opt(args, "status").unwrap_or_default(),
            opt(args, "query").unwrap_or_default(),
        );
        let shown: Vec<String> = all
            .iter()
            .filter(|a| t.is_empty() || has(&a.target, &t))
            .filter(|a| st.is_empty() || a.status.eq_ignore_ascii_case(st.trim()))
            .filter(|a| {
                q.is_empty() || has(&a.assessed, &q) || has(&a.target, &q) || a.fields.values().any(|v| has(v, &q))
            })
            .map(|a| asm::assessment_line(a, &fs))
            .collect();
        Ok(if all.is_empty() {
            "No assessments yet. assessment_write makes one.".into()
        } else if shown.is_empty() {
            format!("None of the {} assessments match.", all.len())
        } else {
            shown.join("\n")
        })
    }

    fn reads_only(&self, _args: &Value) -> bool {
        true
    }
}

pub struct AssessmentGet;

impl Tool for AssessmentGet {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "assessment_get".into(),
            description:
                "Read one assessment in full (its fields and text) with the findings found or confirmed in it.".into(),
            parameters: json!({"type": "object", "properties": {"id": {"type": "string", "description": "Such as A-04."}}, "required": ["id"]}),
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let id = opt(args, "id").unwrap_or_default();
        let a = asm::find_assessment(ctx.workdir, &id).map_err(|e| format!("assessment_get: {e}"))?;
        let fs = asm::findings(ctx.workdir);
        let mut out = vec![
            format!("{} ({})", a.id, a.file),
            format!("Target: {}", a.target),
            format!("Assessed: {}", a.assessed),
            format!("Status: {}", a.status),
        ];
        out.extend(a.fields.iter().map(|(k, v)| format!("{k}: {v}")));
        let mine: Vec<String> = fs
            .iter()
            .filter(|f| f.assessments().iter().any(|x| x.eq_ignore_ascii_case(&a.id)))
            .map(asm::finding_line)
            .collect();
        out.push(String::new());
        out.push(if a.text.trim().is_empty() { "(no text yet)".into() } else { a.text.trim().to_string() });
        out.push(String::new());
        out.push(if mine.is_empty() { "Findings: none".into() } else { format!("Findings:\n{}", mine.join("\n")) });
        Ok(out.join("\n"))
    }

    fn reads_only(&self, _args: &Value) -> bool {
        true
    }
}

pub struct AssessmentWrite;

impl Tool for AssessmentWrite {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "assessment_write".into(),
            description: "Make an assessment (leave out id) or change one, as a Markdown file in assessments/. The target must be \
                          one of the engagement's in-scope targets. The text is free: write it in whatever shape fits, \
                          covering what the assessment skill lists. Changing one keeps what you leave out."
                .into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "id": {"type": "string", "description": "The assessment to change, such as A-04. Leave out to make one."},
                    "target": {"type": "string", "description": "The in-scope target, as the engagement lists it."},
                    "assessed": {"type": "string", "description": "What was assessed, in a few words, such as Access control or Secrets in code."},
                    "status": {"type": "string", "description": "Such as planned, in progress or done. A new one starts in progress."},
                    "text": {"type": "string", "description": "The whole text (Markdown), replacing what was there."}
                }
            }),
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let e = engagement_of("assessment_write", ctx)?;
        let input = AssessmentInput {
            id: opt(args, "id"),
            target: opt(args, "target"),
            assessed: opt(args, "assessed"),
            status: opt(args, "status"),
            text: opt(args, "text"),
        };
        if let Some(t) = &input.target {
            in_scope("assessment_write", &e, t)?;
        }
        let a = asm::write_assessment(ctx.workdir, input.clone(), &by(ctx))
            .map_err(|e| format!("assessment_write: {e}"))?;
        Ok(format!(
            "{} {} in {}: {} · {} · {}",
            a.id,
            if input.id.is_some() { "changed" } else { "made" },
            a.file,
            a.target,
            a.assessed,
            a.status
        ))
    }
}

pub struct FindingList;

impl Tool for FindingList {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "finding_list".into(),
            description:
                "List this project's findings, worst first: id · severity · verified · target · title (the assessments \
                          it was found and confirmed in). Filter by severity, target or verified."
                    .into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "severity": {"type": "string", "enum": asm::SEVERITIES},
                    "target": {"type": "string"},
                    "verified": {"type": "string", "enum": asm::VERIFIED}
                }
            }),
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let all = asm::findings(ctx.workdir);
        let (sev, t, v) = (
            opt(args, "severity").unwrap_or_default(),
            opt(args, "target").unwrap_or_default(),
            opt(args, "verified").unwrap_or_default(),
        );
        let shown: Vec<String> = all
            .iter()
            .filter(|f| sev.is_empty() || f.severity.eq_ignore_ascii_case(&sev))
            .filter(|f| t.is_empty() || has(&f.target, &t))
            .filter(|f| v.is_empty() || f.verified.eq_ignore_ascii_case(&v))
            .map(asm::finding_line)
            .collect();
        Ok(if all.is_empty() {
            "No findings yet. finding_add adds one.".into()
        } else if shown.is_empty() {
            format!("None of the {} findings match.", all.len())
        } else {
            shown.join("\n")
        })
    }

    fn reads_only(&self, _args: &Value) -> bool {
        true
    }
}

/// `finding_add` (add: true) and `finding_update`.
pub struct FindingWrite {
    pub add: bool,
}

impl Tool for FindingWrite {
    fn spec(&self) -> ToolSpec {
        let mut props = json!({
            "title": {"type": "string", "description": "The finding in a line."},
            "severity": {"type": "string", "enum": asm::SEVERITIES},
            "target": {"type": "string", "description": "The affected in-scope target, as the engagement lists it."},
            "verified": {"type": "string", "enum": asm::VERIFIED, "description": "Whether it was confirmed. If not, the text says why."},
            "found_in": {"type": "string", "description": "The assessment it was found in, such as A-09."},
            "confirmed_in": {"type": "string", "description": "The assessment it was confirmed in, if another one, such as A-04."},
            "cvss": {"type": "string", "description": "A CVSS score or vector, if there is one."},
            "cve": {"type": "string", "description": "A CVE id, if there is one."},
            "evidence": {"type": "array", "items": {"type": "string"}, "description": "Paths to evidence files in the project, such as assessments/evidence/x.png."},
            "text": {"type": "string", "description": "The whole text (Markdown), replacing what was there: what the assessment skill lists for a finding."}
        });
        let (name, description, required) = if self.add {
            (
                "finding_add",
                "Add a finding, as a Markdown file in assessments/findings/. It needs a title, severity, the affected in-scope \
                 target, whether it was verified and the assessment it was found in; the text says how it was found and how it \
                 was confirmed, or why it couldn't be.",
                json!(["title", "severity", "target", "verified", "found_in", "text"]),
            )
        } else {
            props["id"] = json!({"type": "string", "description": "The finding to change, such as F-004."});
            (
                "finding_update",
                "Change a finding: any of its fields or its text. What you leave out stays as it is.",
                json!(["id"]),
            )
        };
        ToolSpec {
            name: name.into(),
            description: description.into(),
            parameters: json!({"type": "object", "properties": props, "required": required}),
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let name = if self.add { "finding_add" } else { "finding_update" };
        let e = engagement_of(name, ctx)?;
        let evidence = args
            .get("evidence")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect());
        let input = FindingInput {
            id: if self.add { None } else { opt(args, "id") },
            title: opt(args, "title"),
            severity: opt(args, "severity"),
            target: opt(args, "target"),
            verified: opt(args, "verified"),
            found_in: opt(args, "found_in"),
            confirmed_in: opt(args, "confirmed_in"),
            cvss: opt(args, "cvss"),
            cve: opt(args, "cve"),
            evidence,
            text: opt(args, "text"),
        };
        if !self.add && input.id.as_deref().map(str::trim).unwrap_or("").is_empty() {
            return Err("finding_update: name the finding's id".into());
        }
        if let Some(t) = &input.target {
            in_scope(name, &e, t)?;
        }
        let f = asm::write_finding(ctx.workdir, input, &by(ctx)).map_err(|e| format!("{name}: {e}"))?;
        Ok(format!("{} {} in {}: {}", f.id, if self.add { "added" } else { "changed" }, f.file, asm::finding_line(&f)))
    }
}

/// What a report's live parts are drawn from: the engagement and the chats' actions (when the chat has a project), and
/// the assessment files.
fn sources(ctx: &ToolContext<'_>) -> Sources {
    let home = leeway_core::config::home();
    let Ok(project) = project_of(ctx.session_dir) else { return Sources::read(ctx.workdir, None) };
    let e = engagement::load(&home, &project).ok().filter(|e| !e.is_empty());
    Sources::read(ctx.workdir, e).with_chats(&home, &project)
}

const LIVE_HELP: &str = "A block can be a live part, {\"type\": \"live\", \"part\": ...}, which shows what the files say and \
                         is brought up to date by report_refresh and the panel's Update: `counts` (findings by severity), \
                         `findings` (a table), `assessments` (a table), `activity` (every command and tool call of the \
                         project's chats, with when, where and what came of it), each optionally for one `target`; \
                         `finding` (one finding in full, by its id in `finding`); `engagement` (the scope and rules). Give \
                         a `title` to name a counts, table, activity or engagement part. Write everything else as ordinary \
                         canvas blocks.";

pub struct ReportList;

impl Tool for ReportList {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "report_list".into(),
            description:
                "List this project's reports (files in reports/): id · title · blocks and live parts · version · file. \
                          The most recently changed first."
                    .into(),
            parameters: json!({"type": "object", "properties": {}}),
        }
    }

    fn call(&self, _args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let all = reports::list(ctx.workdir);
        Ok(if all.is_empty() {
            "No reports yet. report_write makes one.".into()
        } else {
            all.iter().map(reports::line).collect::<Vec<_>>().join("\n")
        })
    }

    fn reads_only(&self, _args: &Value) -> bool {
        true
    }
}

pub struct ReportGet;

impl Tool for ReportGet {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "report_get".into(),
            description: "Read one report: an outline with a line per block (its id and version, and for a live part what it \
                          shows and whether it is out of date); with `ids`, those blocks in full; with `full`, every block."
                .into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "report": {"type": "string", "description": "The report's id, from report_list."},
                    "ids": {"type": "array", "items": {"type": "string"}},
                    "full": {"type": "boolean"}
                },
                "required": ["report"]
            }),
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let r = reports::get(ctx.workdir, &opt(args, "report").unwrap_or_default())
            .map_err(|e| format!("report_get: {e}"))?;
        let mut out = vec![format!("Report {} {:?} (version {}, {})", r.id, r.title, r.version, r.file())];
        let ids: Vec<String> = match args.get("ids") {
            Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).map(String::from).collect(),
            Some(Value::String(s)) => vec![s.clone()],
            _ => vec![],
        };
        let block = |b: &Value| {
            let mut s = serde_json::to_string(b).unwrap_or_default();
            if let Some(l) = b.get("id").and_then(Value::as_str).and_then(|i| r.live.get(i)) {
                s.push_str(&format!(" [live: {}]", l.describe()));
            }
            s
        };
        if args.get("full").and_then(Value::as_bool).unwrap_or(false) {
            out.extend(r.blocks.iter().map(block));
        } else if !ids.is_empty() {
            for i in &ids {
                match r.blocks.iter().find(|b| b.get("id").and_then(Value::as_str) == Some(i.trim())) {
                    Some(b) => out.push(block(b)),
                    None => out.push(format!("{i}: no such block")),
                }
            }
        } else if r.blocks.is_empty() {
            out.push("(no blocks yet)".into());
        } else {
            out.extend(reports::outline(&r, &sources(ctx), ctx.session_dir));
        }
        Ok(out.join("\n"))
    }

    fn reads_only(&self, _args: &Value) -> bool {
        true
    }
}

pub struct ReportWrite;

impl Tool for ReportWrite {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "report_write".into(),
            description: format!(
                "Make a report (give `title` and `blocks`) or change one (give `report` and `title`, `blocks` to write all its \
                 blocks over, or `ops` to edit some, as canvas_edit: insert, update, replace_text, move, delete, check; give \
                 `v` to make sure a block hasn't changed since you read it). Blocks are canvas blocks. {LIVE_HELP} What a \
                 report covers and how it is laid out is up to the person; the report skill says what it needs to include."
            ),
            parameters: json!({
                "type": "object",
                "properties": {
                    "report": {"type": "string", "description": "The report to change. Leave out to make one."},
                    "title": {"type": "string"},
                    "blocks": {"type": "array", "items": {"type": "object"}},
                    "ops": {"type": "array", "items": {"type": "object", "description": "A canvas_edit op."}}
                }
            }),
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let name = "report_write";
        let blocks = args.get("blocks").and_then(Value::as_array);
        let ops = args.get("ops").and_then(Value::as_array).filter(|o| !o.is_empty());
        let change = match (blocks, ops) {
            (Some(_), Some(_)) => return Err(format!("{name}: give `blocks` or `ops`, not both")),
            (Some(b), None) => Change::Blocks(b),
            (None, Some(o)) => Change::Ops(o),
            (None, None) => Change::None,
        };
        let id = opt(args, "report");
        let title = opt(args, "title");
        if id.as_deref().is_some_and(|i| !i.trim().is_empty()) && title.is_none() && matches!(change, Change::None) {
            return Err(format!("{name}: give `title`, `blocks` or `ops`"));
        }
        let (r, done, made) =
            reports::write(ctx.workdir, id.as_deref(), title.as_deref(), change, &sources(ctx), ctx, &by(ctx))
                .map_err(|e| format!("{name}: {e}"))?;
        let ids: Vec<&str> = r.blocks.iter().filter_map(|b| b.get("id").and_then(Value::as_str)).collect();
        Ok(if made {
            format!(
                "Made report {} {:?} in {}; the person sees it in the Reports panel. Blocks: {} ({} live).",
                r.id,
                r.title,
                r.file(),
                if ids.is_empty() { "none".to_string() } else { ids.join(", ") },
                r.live.len()
            )
        } else {
            format!(
                "Report {} is now version {}: {}.",
                r.id,
                r.version,
                if done.is_empty() { "nothing changed".to_string() } else { done.join("; ") }
            )
        })
    }
}

pub struct ReportRefresh;

impl Tool for ReportRefresh {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "report_refresh".into(),
            description:
                "Bring a report's live parts up to date with the engagement and the assessment files (as the panel's \
                          Update does). Hand-written blocks are left as they are."
                    .into(),
            parameters: json!({"type": "object", "properties": {"report": {"type": "string"}}, "required": ["report"]}),
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let (r, changed) =
            reports::refresh(ctx.workdir, &opt(args, "report").unwrap_or_default(), &sources(ctx), &by(ctx))
                .map_err(|e| format!("report_refresh: {e}"))?;
        Ok(if changed.is_empty() {
            format!(
                "Report {}'s {} live part{} already show the files as they are.",
                r.id,
                r.live.len(),
                if r.live.len() == 1 { "" } else { "s" }
            )
        } else {
            format!("Report {} is now version {}: updated {}.", r.id, r.version, changed.join(", "))
        })
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The vulnerability database (shared by every security project)

fn vulndb_home() -> std::path::PathBuf {
    leeway_core::config::home()
}

/// What to say when the database is empty.
fn empty_db() -> Option<String> {
    vulndb::is_empty(&vulndb_home())
        .then(|| "The vulnerability database is empty: the person can fill it from NVD, GitHub's advisories, CISA's known exploited list and ExploitDB's index with Update now on the Vulnerabilities panel.".into())
}

pub struct VulnSearch;

impl Tool for VulnSearch {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "vuln_search".into(),
            description: "Search the vulnerability database (NVD's CVEs, GitHub's reviewed advisories, CISA's known exploited \
                          list, ExploitDB's index, and entries people added) for known vulnerabilities and public exploits: by product, service or server \
                          and version (\"nginx 1.18.0\", \"apache tomcat\" with version 9.0.30), or by CVE, GHSA or ExploitDB id. \
                          With no query, lists what's known to be exploited (or, with exploit, what has a public exploit). \
                          One line an entry: id · severity · known exploited · public exploit · affected versions · fixed in · \
                          name. Reading it touches no target."
                .into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "query": {"type": "string", "description": "A product, service, server or package, optionally with its version; or a CVE, GHSA- or EDB- id."},
                    "version": {"type": "string", "description": "Only entries that affect this version."},
                    "severity": {"type": "array", "items": {"type": "string", "enum": vulndb::SEVERITIES}, "description": "Only these severities."},
                    "known_exploited": {"type": "boolean", "description": "Only entries on CISA's known exploited list."},
                    "exploit": {"type": "boolean", "description": "Only entries with a public exploit."},
                    "limit": {"type": "integer", "description": "At most this many (default 20, at most 100)."}
                }
            }),
        }
    }

    fn call(&self, args: &Value, _ctx: &ToolContext<'_>) -> Result<String, String> {
        let mut q: Query = serde_json::from_value(args.clone()).map_err(|e| format!("vuln_search: {e}"))?;
        q.limit = if q.limit == 0 { 20 } else { q.limit.min(100) };
        let home = vulndb_home();
        let f = vulndb::search(&home, &q);
        if f.entries.is_empty() {
            if let Some(e) = empty_db() {
                return Ok(e);
            }
            let what = if q.query.trim().is_empty() {
                "the filters".to_string()
            } else {
                format!(
                    "{:?}{}",
                    q.query.trim(),
                    if q.version.trim().is_empty() { String::new() } else { format!(" version {}", q.version.trim()) }
                )
            };
            return Ok(format!("Nothing in the database matches {what}. That means no known entry, not that it's safe: the database only holds what its sources list."));
        }
        let mut out = format!(
            "{} entr{}{}:\n",
            f.total,
            if f.total == 1 { "y" } else { "ies" },
            if f.total > f.entries.len() { format!(", the first {} shown", f.entries.len()) } else { String::new() }
        );
        for v in &f.entries {
            out.push_str(&v.line());
            out.push('\n');
        }
        if !f.products.is_empty() {
            out.push_str(&format!("Products matched: {}\n", f.products.join(", ")));
        }
        let st = vulndb::status(&home);
        let ages: Vec<String> = st
            .sources
            .iter()
            .filter(|s| s.updated > 0.0)
            .map(|s| format!("{} {}", label(&s.name), vulndb::date(s.updated)))
            .collect();
        if !ages.is_empty() {
            out.push_str(&format!("Sources last read: {}\n", ages.join(", ")));
        }
        Ok(out)
    }

    fn reads_only(&self, _args: &Value) -> bool {
        true
    }
}

fn label(source: &str) -> &str {
    match source {
        "nvd" => "NVD",
        "kev" => "CISA KEV",
        "exploitdb" => "ExploitDB",
        "github" => "GitHub",
        s => s,
    }
}

pub struct VulnGet;

impl Tool for VulnGet {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "vuln_get".into(),
            description: "Read one vulnerability database entry in full: affected versions, fixed version, severity and CVSS, \
                          whether it's on CISA's known exploited list, pointers to public exploits (ExploitDB ids, Metasploit \
                          module names), advisory links (GitHub's advisory among them), notes and when it was last checked."
                .into(),
            parameters: json!({
                "type": "object",
                "properties": {"id": {"type": "string", "description": "A CVE, a GHSA- id, an EDB- id, or a V- id."}},
                "required": ["id"]
            }),
        }
    }

    fn call(&self, args: &Value, _ctx: &ToolContext<'_>) -> Result<String, String> {
        let id = opt(args, "id").unwrap_or_default();
        vulndb::get(&vulndb_home(), &id).map(|v| v.text()).map_err(|e| format!("vuln_get: {e}"))
    }

    fn reads_only(&self, _args: &Value) -> bool {
        true
    }
}

/// `vuln_add` and `vuln_update`.
pub struct VulnWrite {
    pub add: bool,
}

impl Tool for VulnWrite {
    fn spec(&self) -> ToolSpec {
        let range = json!({
            "type": "object",
            "properties": {
                "vendor": {"type": "string"},
                "product": {"type": "string"},
                "version": {"type": "string", "description": "One affected version, or * for every version."},
                "start": {"type": "string", "description": "The first affected version."},
                "start_excl": {"type": "boolean", "description": "The range starts after `start`."},
                "end": {"type": "string", "description": "The last affected version, or with end_excl the first fixed one."},
                "end_excl": {"type": "boolean", "description": "`end` is the first version that isn't affected."},
                "fixed": {"type": "string", "description": "The fixed version, when it isn't `end`."},
                "text": {"type": "string", "description": "The versions in words, when they aren't a range."}
            },
            "required": ["product"]
        });
        let props = json!({
            "id": {"type": "string", "description": if self.add { "The CVE, if there is one. Leave it out for an entry with no CVE (it gets a V- id)." } else { "The entry's id: a CVE, EDB- or V- id." }},
            "title": {"type": "string"},
            "summary": {"type": "string", "description": "What the vulnerability is and what it allows, in a few sentences."},
            "severity": {"type": "string", "enum": vulndb::SEVERITIES},
            "cvss": {"type": "number"},
            "affected": {"type": "array", "items": range, "description": if self.add { "The products and versions it affects." } else { "Replaces the affected ranges." }},
            "references": {"type": "array", "items": {"type": "object", "properties": {"url": {"type": "string"}, "kind": {"type": "string", "description": "Vendor advisory, Patch, Advisory, Exploit…"}}, "required": ["url"]}, "description": "Advisory and other public links, added to the entry's."},
            "exploits": {"type": "array", "items": {"type": "object", "properties": {"source": {"type": "string", "description": "exploitdb, metasploit, or another source's name."}, "id": {"type": "string", "description": "ExploitDB's number or Metasploit's module name."}, "title": {"type": "string"}}, "required": ["source", "id"]}, "description": "Pointers to public exploits, added to the entry's."},
            "notes": {"type": "string"}
        });
        ToolSpec {
            name: if self.add { "vuln_add" } else { "vuln_update" }.into(),
            description: if self.add {
                "Add an entry to the vulnerability database: the product and affected versions, the fixed version, the \
                 CVE if there is one, severity, and pointers to any public exploit and advisories. Store pointers to public \
                 sources only, never exploit code or payloads. Adding a CVE that's already there changes it instead."
            } else {
                "Change a vulnerability database entry: its versions, severity, references, exploit pointers or notes. It's \
                 marked as checked now. A change to an NVD entry is kept beside it, so the next NVD update doesn't undo it. \
                 Pointers only, never exploit code or payloads."
            }
            .into(),
            parameters: json!({"type": "object", "properties": props, "required": if self.add { json!(["affected"]) } else { json!(["id"]) }}),
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let name = if self.add { "vuln_add" } else { "vuln_update" };
        let c: vulndb::Change = serde_json::from_value(args.clone()).map_err(|e| format!("{name}: {e}"))?;
        let v = vulndb::write(&vulndb_home(), c, &by(ctx), self.add).map_err(|e| format!("{name}: {e}"))?;
        Ok(format!("{} {}: {}", v.id, if self.add { "added" } else { "changed" }, v.line()))
    }
}

pub struct SbomImport;

impl Tool for SbomImport {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "sbom_import".into(),
            description:
                "Import a CycloneDX SBOM (JSON or XML) from a file into this project: its components, versions, \
                          package URLs and dependencies, and its vulnerabilities, which are added to the vulnerability \
                          database. Importing a file of the same name again replaces the earlier import. Says how many \
                          components have known vulnerabilities."
                    .into(),
            parameters: json!({
                "type": "object",
                "properties": {"path": {"type": "string", "description": "The file, relative to the project folder or absolute."}},
                "required": ["path"]
            }),
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let project = project_of(ctx.session_dir).map_err(|e| format!("sbom_import: {e}"))?;
        let path = opt(args, "path").ok_or("sbom_import: say which file")?;
        let p = ctx.workdir.join(&path);
        let size = std::fs::metadata(&p).map_err(|e| format!("sbom_import: can't read {path}: {e}"))?.len();
        if size as usize > sbom::MAX_BYTES {
            return Err(format!("sbom_import: {path} is larger than {} MB", sbom::MAX_BYTES / 1024 / 1024));
        }
        let bytes = std::fs::read(&p).map_err(|e| format!("sbom_import: can't read {path}: {e}"))?;
        let home = vulndb_home();
        let r = sbom::import(&home, &project, &path, &bytes, &by(ctx)).map_err(|e| format!("sbom_import: {e}"))?;
        let rows = sbom::check(&home, &r.sbom);
        let (n, bad) = sbom::counts(&rows);
        let mut out = format!(
            "Imported {} as {:?}: {n} component{}, {bad} with known vulnerabilities. {} vulnerabilit{} in the file added to the database",
            r.sbom.name(),
            r.sbom.id,
            if n == 1 { "" } else { "s" },
            r.added,
            if r.added == 1 { "y" } else { "ies" }
        );
        if r.known > 0 {
            out.push_str(&format!(", {} already there from NVD", r.known));
        }
        out.push_str(&format!(". Read it with sbom_get {{\"id\": \"{}\"}}.", r.sbom.id));
        Ok(out)
    }
}

pub struct SbomList;

impl Tool for SbomList {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "sbom_list".into(),
            description: "List the SBOMs imported into this project: id · what it describes · file · components · how many have known vulnerabilities.".into(),
            parameters: json!({"type": "object", "properties": {}}),
        }
    }

    fn call(&self, _args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let project = project_of(ctx.session_dir).map_err(|e| format!("sbom_list: {e}"))?;
        let home = vulndb_home();
        let all = sbom::list(&home, &project);
        if all.is_empty() {
            return Ok("No SBOM has been imported into this project. Import a CycloneDX file with sbom_import, or the person can on the Vulnerabilities panel.".into());
        }
        let mut out = String::new();
        for b in &all {
            let (n, bad) = sbom::counts(&sbom::check(&home, b));
            out.push_str(&format!(
                "{} · {} · {} · {n} components · {bad} with known vulnerabilities · imported {}\n",
                b.id,
                b.name(),
                b.file,
                vulndb::date(b.imported)
            ));
        }
        Ok(out)
    }

    fn reads_only(&self, _args: &Value) -> bool {
        true
    }
}

pub struct SbomGet;

impl Tool for SbomGet {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "sbom_get".into(),
            description:
                "Read an imported SBOM, checked against the vulnerability database now: one line a component, \
                          worst first: name and version · package URL · known vulnerabilities (id, severity, known \
                          exploited, fixed in, and the file's own word on it) · dependencies · what uses it."
                    .into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "id": {"type": "string", "description": "The import's id, from sbom_list."},
                    "only_vulnerable": {"type": "boolean", "description": "Only components with known vulnerabilities."},
                    "query": {"type": "string", "description": "Only components whose name, group or package URL contains this."}
                },
                "required": ["id"]
            }),
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let project = project_of(ctx.session_dir).map_err(|e| format!("sbom_get: {e}"))?;
        let id = opt(args, "id").unwrap_or_default();
        let home = vulndb_home();
        let b = sbom::get(&home, &project, &id).map_err(|e| format!("sbom_get: {e}"))?;
        let rows = sbom::check(&home, &b);
        Ok(sbom::text(
            &b,
            &rows,
            args.get("only_vulnerable").and_then(Value::as_bool).unwrap_or(false),
            &opt(args, "query").unwrap_or_default(),
        ))
    }

    fn reads_only(&self, _args: &Value) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engagement::Target;

    #[test]
    fn names_are_unique_and_schemas_are_objects() {
        let specs: Vec<ToolSpec> = all().iter().map(|t| t.spec()).collect();
        let mut names: Vec<&str> = specs.iter().map(|s| s.name.as_str()).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), 22);
        assert!(specs.iter().all(|s| s.parameters["type"] == "object"));
        // Only target_add and the assessment, finding, report, vulnerability database and SBOM import writers change
        // anything.
        let writes: Vec<String> = all().iter().filter(|t| !t.reads_only(&json!({}))).map(|t| t.spec().name).collect();
        assert_eq!(
            writes,
            [
                "target_add",
                "assessment_write",
                "finding_add",
                "finding_update",
                "report_write",
                "report_refresh",
                "vuln_add",
                "vuln_update",
                "sbom_import"
            ]
        );
    }

    #[test]
    fn targets_are_added_unless_listed_out_of_scope() {
        let mut e = Engagement {
            targets: vec![Target {
                value: "payments.northwind.example".into(),
                kind: "web".into(),
                in_scope: false,
                notes: String::new(),
            }],
            ..Default::default()
        };
        let asked = [
            json!({"value": "https://app.northwind.example", "notes": "the person asked"}),
            json!({"value": "10.20.0.0/24"}),
            json!({"value": "northwind/billing"}),
            json!({"value": "https://payments.northwind.example/api"}),
            json!({"value": "https://app.northwind.example"}),
        ];
        let (changed, lines) = add_targets(&mut e, &asked);
        assert!(changed);
        assert_eq!(lines[0], "https://app.northwind.example: added");
        assert_eq!(lines[3], "https://app.northwind.example: already listed");
        assert!(lines[4].contains("not added") && lines[4].contains("out of scope"), "{}", lines[4]);
        let kinds: Vec<(&str, &str)> = e.targets.iter().map(|t| (t.value.as_str(), t.kind.as_str())).collect();
        assert_eq!(
            kinds,
            [
                ("payments.northwind.example", "web"),
                ("https://app.northwind.example", "web"),
                ("10.20.0.0/24", "network"),
                ("northwind/billing", "repository"),
            ]
        );
        assert!(e.clone().tidy().is_ok());
        assert_eq!(Scope::new(&e).stop(&["curl https://app.northwind.example/login"]), None);
    }

    #[test]
    fn check_text_reads_plainly() {
        let e = Engagement {
            targets: vec![
                Target {
                    value: "app.northwind.example".into(),
                    kind: "web".into(),
                    in_scope: true,
                    notes: String::new(),
                },
                Target {
                    value: "payments.northwind.example".into(),
                    kind: "web".into(),
                    in_scope: false,
                    notes: String::new(),
                },
            ],
            ..Default::default()
        };
        let t = check_text(
            &e,
            &[
                "https://app.northwind.example/x".into(),
                "payments.northwind.example".into(),
                "www.northwind.example".into(),
                "nvd.nist.gov".into(),
            ],
        );
        let lines: Vec<&str> = t.lines().collect();
        assert_eq!(lines[0], "app.northwind.example: in scope (target app.northwind.example)");
        assert!(lines[1].contains("OUT OF SCOPE"));
        assert!(lines[2].contains("not an in-scope target"));
        assert!(lines[3].contains("not one of the client's targets"));
    }

    #[test]
    fn assessments_and_findings_stay_on_in_scope_targets() {
        let e = Engagement {
            targets: vec![
                Target {
                    value: "app.northwind.example".into(),
                    kind: "web".into(),
                    in_scope: true,
                    notes: String::new(),
                },
                Target {
                    value: "northwind/billing".into(),
                    kind: "repository".into(),
                    in_scope: true,
                    notes: String::new(),
                },
                Target {
                    value: "payments.northwind.example".into(),
                    kind: "web".into(),
                    in_scope: false,
                    notes: String::new(),
                },
            ],
            ..Default::default()
        };
        assert!(in_scope("x", &e, "app.northwind.example").is_ok());
        assert!(in_scope("x", &e, "https://app.northwind.example/login").is_ok());
        assert!(in_scope("x", &e, "northwind/billing").is_ok());
        assert!(in_scope("x", &e, "payments.northwind.example").unwrap_err().contains("out of scope"));
        assert!(in_scope("x", &e, "www.northwind.example").unwrap_err().contains("isn't one of"));
        assert!(in_scope("x", &e, "someone/else").is_err());
    }
}
