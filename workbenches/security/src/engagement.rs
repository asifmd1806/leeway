//! A project's engagement: one Markdown file, `engagement.md`, in the project folder. The person and the agent both
//! write it, as the engagement skill says: how the work is done, the targets with a little about each, what is out of
//! scope, and the rules. Leeway reads two lists from it, the bullets under `## Targets` and under `## Out of scope`:
//! the offline review tools ([`crate::review_input`]) use these explicit file lists, and the Assessments
//! panel lays out coverage by target.
//!
//! A bullet is the target first, then an optional kind in brackets, then notes after a colon:
//!
//! ```text
//! - app.northwind.example (web): customer portal, two test accounts
//! - 10.20.0.0/24 (network)
//! ```

use std::path::{Path, PathBuf};

/// The file, in the project folder.
pub const FILE: &str = "engagement.md";

/// What a new engagement starts as.
pub const TEMPLATE: &str = "# Engagement\n\nOwner: · Source version: · Review date:\n\n## How we engage\n\n\n## Targets\n\n\n## Out of scope\n\n\n## Rules\n\n";

/// One target, from a bullet of `## Targets` (in scope) or `## Out of scope`.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Target {
    /// A URL, a host name (`*.example.com` for every host under it), an IPv4 address or range, or a repository.
    pub value: String,
    /// What the bullet says it is, such as `web`, `api`, `host`, `network` or `repository`; empty when it doesn't.
    pub kind: String,
    pub in_scope: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub notes: String,
}

/// The engagement of one project.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Engagement {
    /// The file as written.
    pub text: String,
    pub targets: Vec<Target>,
}

impl Engagement {
    pub fn is_empty(&self) -> bool {
        self.text.trim().is_empty()
    }

    pub fn in_scope(&self) -> impl Iterator<Item = &Target> {
        self.targets.iter().filter(|t| t.in_scope)
    }

    pub fn out_of_scope(&self) -> impl Iterator<Item = &Target> {
        self.targets.iter().filter(|t| !t.in_scope)
    }
}

/// One bullet: `value (kind): notes`.
fn target(line: &str, in_scope: bool) -> Option<Target> {
    let l = line.trim_start();
    let l = l.strip_prefix("- ").or_else(|| l.strip_prefix("* "))?.trim();
    let l = l.strip_prefix("[ ] ").or_else(|| l.strip_prefix("[x] ")).unwrap_or(l);
    let end = l.find(char::is_whitespace).unwrap_or(l.len());
    let value = l[..end].trim_matches(|c| matches!(c, '`' | '*' | ',' | ';')).trim_end_matches(':').to_string();
    if value.is_empty() {
        return None;
    }
    let mut rest = l[end..].trim();
    let mut kind = String::new();
    if let Some(r) = rest.strip_prefix('(') {
        if let Some(close) = r.find(')') {
            kind = r[..close].trim().to_ascii_lowercase();
            rest = r[close + 1..].trim();
        }
    }
    let notes = rest.trim_start_matches([':', '-', '–', '—']).trim().to_string();
    Some(Target { value, kind, in_scope, notes })
}

/// Read an engagement from its Markdown.
pub fn parse(text: &str) -> Engagement {
    let mut targets = vec![];
    let mut list: Option<bool> = None;
    let mut fenced = false;
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with("```") || t.starts_with("~~~") {
            fenced = !fenced;
            continue;
        }
        if fenced {
            continue;
        }
        if let Some(h) = t.strip_prefix('#') {
            let h = h.trim_start_matches('#').trim().to_ascii_lowercase();
            list = if h.starts_with("out of scope") || h == "out-of-scope" {
                Some(false)
            } else if h.starts_with("targets") || h == "in scope" {
                Some(true)
            } else {
                None
            };
            continue;
        }
        if let Some(in_scope) = list {
            if let Some(x) = target(line, in_scope) {
                targets.push(x);
            }
        }
    }
    Engagement { text: text.to_string(), targets }
}

/// The engagement in project folder `workdir`; an empty one when the file isn't there.
pub fn read(workdir: &Path) -> Engagement {
    let p = workdir.join(FILE);
    if !std::fs::symlink_metadata(&p).is_ok_and(|m| m.is_file() && !m.file_type().is_symlink()) {
        return Engagement::default();
    }
    parse(&std::fs::read_to_string(p).unwrap_or_default())
}

/// Write the template to `workdir`'s engagement file, unless there is one.
pub fn create(workdir: &Path) -> Result<(), String> {
    let p = workdir.join(FILE);
    if p.exists() {
        return Ok(());
    }
    std::fs::write(&p, TEMPLATE).map_err(|e| format!("can't write {FILE}: {e}"))
}

/// The folder project `project` works in, from Leeway's project list under `home`; None for one on another computer.
pub fn project_dir(home: &Path, project: &str) -> Option<PathBuf> {
    let ps = leeway_core::project::Projects::load(&home.join("projects.json")).ok()?;
    ps.get(project)?.workdir.local_path().map(Path::to_path_buf)
}

/// The authoritative local working folder for a Space, without any legacy migration.
pub fn space_dir(home: &Path, space: &str) -> Option<PathBuf> {
    let spaces = leeway_core::space::Spaces::load(&home.join("spaces.json")).ok()?;
    spaces.get(space)?.workdir.local_path().map(Path::to_path_buf)
}

/// A project id Leeway makes: letters, digits, `-` and `_`.
fn plain(id: &str) -> bool {
    !id.is_empty() && id.len() <= 128 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// The folder an earlier Leeway kept project `project`'s engagement in, before it was a Markdown file.
pub fn dir(home: &Path, project: &str) -> Result<PathBuf, String> {
    if !plain(project) {
        return Err(format!("{project:?} isn't a project"));
    }
    Ok(home.join("projects").join(project).join("security"))
}

/// An engagement kept by an earlier Leeway (`engagement.json` in [`dir`]) written as `workdir`'s engagement file,
/// once, when the project has none yet.
pub fn migrate(home: &Path, project: &str, workdir: &Path) {
    let md = workdir.join(FILE);
    if md.exists() {
        return;
    }
    let Ok(old) = dir(home, project).map(|d| d.join("engagement.json")) else { return };
    let Some(v) = std::fs::read(&old).ok().and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok()) else {
        return;
    };
    let _ = std::fs::write(md, from_old(&v));
}

/// The Markdown for an engagement kept as JSON by an earlier Leeway.
fn from_old(v: &serde_json::Value) -> String {
    let s = |k: &str| v[k].as_str().unwrap_or("").trim().to_string();
    let list = |k: &str| -> Vec<String> {
        v[k].as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str())
                    .map(str::trim)
                    .filter(|x| !x.is_empty())
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default()
    };
    let name = s("name");
    let mut out = vec![format!("# {}", if name.is_empty() { "Engagement".into() } else { name })];
    let dates = [s("starts"), s("ends")].iter().filter(|d| !d.is_empty()).cloned().collect::<Vec<_>>().join(" to ");
    let head: Vec<String> =
        [("Client", s("client")), ("Type", s("type")), ("Dates", dates), ("Testing window", s("window"))]
            .into_iter()
            .filter(|(_, v)| !v.is_empty())
            .map(|(k, v)| format!("{k}: {v}"))
            .collect();
    if !head.is_empty() {
        out.push(String::new());
        out.push(head.join(" · "));
    }
    out.push(String::new());
    out.push("## How we engage".into());
    for k in ["scope", "authorisation"] {
        if !s(k).is_empty() {
            out.push(String::new());
            out.push(s(k));
        }
    }
    let contacts: Vec<String> = v["contacts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| {
            let n = c["name"].as_str()?.trim();
            let r = c["role"].as_str().unwrap_or("").trim();
            (!n.is_empty()).then(|| if r.is_empty() { n.to_string() } else { format!("{n} ({r})") })
        })
        .collect();
    if !contacts.is_empty() {
        out.push(String::new());
        out.push(format!("Contacts: {}", contacts.join("; ")));
    }
    let targets: Vec<&serde_json::Value> = v["targets"].as_array().map(|a| a.iter().collect()).unwrap_or_default();
    for (title, inside) in [("Targets", true), ("Out of scope", false)] {
        out.push(String::new());
        out.push(format!("## {title}"));
        out.push(String::new());
        for t in targets.iter().filter(|t| t["in_scope"].as_bool().unwrap_or(false) == inside) {
            let value = t["value"].as_str().unwrap_or("").trim();
            if value.is_empty() {
                continue;
            }
            let kind = t["kind"].as_str().unwrap_or("").trim();
            let notes = t["notes"].as_str().unwrap_or("").trim();
            let mut l = format!("- {value}");
            if !kind.is_empty() {
                l.push_str(&format!(" ({kind})"));
            }
            if !notes.is_empty() {
                l.push_str(&format!(": {notes}"));
            }
            out.push(l);
        }
    }
    out.push(String::new());
    out.push("## Rules".into());
    out.push(String::new());
    out.extend(list("allowed").into_iter().map(|a| format!("- Allowed: {a}")));
    out.extend(list("not_allowed").into_iter().map(|a| format!("- Not allowed: {a}")));
    if !s("rules").is_empty() {
        out.push(String::new());
        out.push(s("rules"));
    }
    out.push(String::new());
    out.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_target_lists() {
        let e = parse(
            "# Northwind\n\n## How we engage\n\n- Two test accounts\n\n## Targets\n\n- app.northwind.example (web): customer portal, two accounts\n- `10.20.0.0/24` (Network)\n* https://github.com/northwind/billing: the billing code\n\n```\n- not.a.target\n```\n\n## Out of scope\n\n- payments.northwind.example\n\n## Rules\n\n- Allowed: scanning\n",
        );
        let got: Vec<(&str, &str, bool, &str)> =
            e.targets.iter().map(|t| (t.value.as_str(), t.kind.as_str(), t.in_scope, t.notes.as_str())).collect();
        assert_eq!(
            got,
            [
                ("app.northwind.example", "web", true, "customer portal, two accounts"),
                ("10.20.0.0/24", "network", true, ""),
                ("https://github.com/northwind/billing", "", true, "the billing code"),
                ("payments.northwind.example", "", false, ""),
            ]
        );
        assert!(parse(TEMPLATE).targets.is_empty());
        assert!(parse("").is_empty());
    }

    #[test]
    fn an_old_engagement_becomes_its_markdown_once() {
        let home = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let old = dir(home.path(), "p1").unwrap();
        std::fs::create_dir_all(&old).unwrap();
        let v = serde_json::json!({
            "name": "Northwind", "client": "Northwind Ltd", "window": "Mon to Fri",
            "targets": [
                {"value": "app.northwind.example", "kind": "web", "in_scope": true, "notes": "portal"},
                {"value": "payments.northwind.example", "kind": "web", "in_scope": false}
            ],
            "not_allowed": ["Load testing"], "contacts": [{"name": "Dana", "role": "CISO"}]
        });
        std::fs::write(old.join("engagement.json"), v.to_string()).unwrap();
        migrate(home.path(), "p1", work.path());
        let e = read(work.path());
        assert!(
            e.text.starts_with("# Northwind\n\nClient: Northwind Ltd · Testing window: Mon to Fri\n"),
            "{}",
            e.text
        );
        assert!(
            e.text.contains("Contacts: Dana (CISO)") && e.text.contains("- Not allowed: Load testing"),
            "{}",
            e.text
        );
        assert_eq!(e.in_scope().next().unwrap().notes, "portal");
        assert_eq!(e.out_of_scope().next().unwrap().value, "payments.northwind.example");
        // The file is the person's from then on.
        std::fs::write(work.path().join(FILE), "# Mine\n").unwrap();
        migrate(home.path(), "p1", work.path());
        assert_eq!(read(work.path()).text, "# Mine\n");
        assert!(dir(home.path(), "../x").is_err());
    }
}
