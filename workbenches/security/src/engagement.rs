//! A project's engagement: who it is for, when it runs, its targets (each in or out of scope), the scope in the
//! person's words and the rules of engagement. One file per project, kept with Leeway's own project data rather than
//! in the project folder, so the agent's file and shell tools can't change it:
//!
//! ```text
//! ~/.leeway/projects/<project>/security/engagement.json
//! ```
//!
//! The person changes it from the Engagement panel. The agent reads it and adds targets with the workbench's tools,
//! and the scope guardrail ([`crate::guard`]) reads it before every call that could reach a target.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// The kinds of target the panel offers. What a target matches is worked out from its value (a URL, a host name, an
/// address or range, a repository), not from its kind; the kind is for people.
pub const KINDS: [&str; 6] = ["web", "api", "host", "network", "repository", "other"];

/// Longest single field, in characters (the scope and rules can be longer).
const MAX_LINE: usize = 400;
const MAX_TEXT: usize = 20_000;
const MAX_TARGETS: usize = 500;
const MAX_ITEMS: usize = 100;

/// One target of the engagement.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Target {
    /// What the target is: a URL (`https://app.example.com`), a host name (`app.example.com`, or `*.example.com`
    /// for every host under it), an address or range (`10.20.0.5`, `10.20.0.0/24`), or a repository (a URL or a
    /// name like `org/repo`).
    pub value: String,
    /// One of [`KINDS`].
    pub kind: String,
    /// In scope, or listed as out of scope.
    pub in_scope: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub notes: String,
}

/// A contact for the engagement.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Contact {
    pub name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub role: String,
}

/// The engagement of one project.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Engagement {
    pub name: String,
    pub client: String,
    /// First and last day, as the person writes them.
    pub starts: String,
    pub ends: String,
    /// The kind of work, such as "Web, network and code review".
    #[serde(rename = "type")]
    pub kind: String,
    /// When testing may happen, such as "Mon to Fri, 09:00 to 18:00 UTC". Context for the agent, never enforced.
    pub window: String,
    /// The scope in the person's words.
    pub scope: String,
    pub targets: Vec<Target>,
    /// Rules of engagement: what is allowed and what isn't, one per line, and anything else in `rules`.
    pub allowed: Vec<String>,
    pub not_allowed: Vec<String>,
    pub rules: String,
    pub contacts: Vec<Contact>,
    /// The signed authorisation: where it is kept, or a note on it.
    pub authorisation: String,
    /// Goes up with every change.
    pub version: u64,
    pub updated: f64,
}

impl Engagement {
    /// Whether nothing has been filled in yet.
    pub fn is_empty(&self) -> bool {
        self.name.is_empty() && self.client.is_empty() && self.targets.is_empty() && self.scope.is_empty()
    }

    pub fn in_scope(&self) -> impl Iterator<Item = &Target> {
        self.targets.iter().filter(|t| t.in_scope)
    }

    pub fn out_of_scope(&self) -> impl Iterator<Item = &Target> {
        self.targets.iter().filter(|t| !t.in_scope)
    }

    /// Trim every field, drop empty targets, items and contacts, and refuse what is too long or not a known kind.
    pub fn tidy(mut self) -> Result<Engagement, String> {
        let line = |s: &mut String, what: &str| -> Result<(), String> {
            *s = s.trim().to_string();
            if s.chars().count() > MAX_LINE {
                return Err(format!("{what} is longer than {MAX_LINE} characters"));
            }
            Ok(())
        };
        let text = |s: &mut String, what: &str| -> Result<(), String> {
            *s = s.trim().to_string();
            if s.chars().count() > MAX_TEXT {
                return Err(format!("{what} is longer than {MAX_TEXT} characters"));
            }
            Ok(())
        };
        line(&mut self.name, "The name")?;
        line(&mut self.client, "The client")?;
        line(&mut self.starts, "The start")?;
        line(&mut self.ends, "The end")?;
        line(&mut self.kind, "The type")?;
        line(&mut self.window, "The testing window")?;
        line(&mut self.authorisation, "The authorisation")?;
        text(&mut self.scope, "The scope")?;
        text(&mut self.rules, "The rules")?;
        for t in &mut self.targets {
            line(&mut t.value, "A target")?;
            line(&mut t.notes, "A target's notes")?;
            t.kind = t.kind.trim().to_ascii_lowercase();
            if t.kind.is_empty() {
                t.kind = "other".into();
            }
            if !KINDS.contains(&t.kind.as_str()) {
                return Err(format!("{:?} isn't a kind of target (use one of {})", t.kind, KINDS.join(", ")));
            }
        }
        self.targets.retain(|t| !t.value.is_empty());
        if self.targets.len() > MAX_TARGETS {
            return Err(format!("An engagement can have at most {MAX_TARGETS} targets"));
        }
        for list in [&mut self.allowed, &mut self.not_allowed] {
            for i in list.iter_mut() {
                line(i, "A rule")?;
            }
            list.retain(|i| !i.is_empty());
            if list.len() > MAX_ITEMS {
                return Err(format!("A list of rules can have at most {MAX_ITEMS} lines"));
            }
        }
        for c in &mut self.contacts {
            line(&mut c.name, "A contact")?;
            line(&mut c.role, "A contact's role")?;
        }
        self.contacts.retain(|c| !c.name.is_empty());
        Ok(self)
    }

    /// The engagement as the agent reads it.
    pub fn text(&self) -> String {
        if self.is_empty() {
            return "This project's engagement hasn't been filled in yet. When the person names what to test, add it with \
                    target_add and start; ask them for anything else that bounds the work (what's out of scope, the rules), \
                    which they can also fill in on the Engagement panel."
                .into();
        }
        let mut out = vec![];
        let or_dash = |s: &str| if s.is_empty() { "(not given)".to_string() } else { s.to_string() };
        out.push(format!("Engagement: {}", or_dash(&self.name)));
        out.push(format!("Client: {}", or_dash(&self.client)));
        if !self.starts.is_empty() || !self.ends.is_empty() {
            out.push(format!("Dates: {} to {}", or_dash(&self.starts), or_dash(&self.ends)));
        }
        if !self.kind.is_empty() {
            out.push(format!("Type: {}", self.kind));
        }
        out.push(format!(
            "Testing window: {} (context from the rules of engagement: take it into account and decide for yourself whether to act now; Leeway doesn't enforce it)",
            or_dash(&self.window)
        ));
        out.push(String::new());
        out.push(targets_text(self));
        if !self.scope.is_empty() {
            out.push(String::new());
            out.push(format!("Scope:\n{}", self.scope));
        }
        if !self.allowed.is_empty() || !self.not_allowed.is_empty() || !self.rules.is_empty() {
            out.push(String::new());
            out.push("Rules of engagement:".into());
            for a in &self.allowed {
                out.push(format!("- Allowed: {a}"));
            }
            for n in &self.not_allowed {
                out.push(format!("- Not allowed: {n}"));
            }
            if !self.rules.is_empty() {
                out.push(self.rules.clone());
            }
        }
        if !self.contacts.is_empty() {
            out.push(String::new());
            out.push(format!(
                "Contacts: {}",
                self.contacts
                    .iter()
                    .map(|c| if c.role.is_empty() { c.name.clone() } else { format!("{} ({})", c.name, c.role) })
                    .collect::<Vec<_>>()
                    .join("; ")
            ));
        }
        if !self.authorisation.is_empty() {
            out.push(format!("Authorisation: {}", self.authorisation));
        }
        out.join("\n")
    }
}

/// The targets as lines: value · kind · in scope or out · notes.
pub fn targets_text(e: &Engagement) -> String {
    if e.targets.is_empty() {
        return "Targets: none listed yet. Add what the person asks you to test with target_add.".into();
    }
    let mut out =
        vec![format!("Targets ({} in scope, {} out of scope):", e.in_scope().count(), e.out_of_scope().count())];
    for t in &e.targets {
        let mut l = format!("- {} · {} · {}", t.value, t.kind, if t.in_scope { "in scope" } else { "OUT OF SCOPE" });
        if !t.notes.is_empty() {
            l.push_str(&format!(" · {}", t.notes));
        }
        out.push(l);
    }
    out.join("\n")
}

/// A project id Leeway makes: letters, digits, `-` and `_`.
fn plain(id: &str) -> bool {
    !id.is_empty() && id.len() <= 128 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// The folder Leeway keeps project `project`'s security data in.
pub fn dir(home: &Path, project: &str) -> Result<PathBuf, String> {
    if !plain(project) {
        return Err(format!("{project:?} isn't a project"));
    }
    Ok(home.join("projects").join(project).join("security"))
}

fn file(home: &Path, project: &str) -> Result<PathBuf, String> {
    Ok(dir(home, project)?.join("engagement.json"))
}

/// Project `project`'s engagement; an empty one when it hasn't been filled in.
pub fn load(home: &Path, project: &str) -> Result<Engagement, String> {
    let f = file(home, project)?;
    match std::fs::read(&f) {
        Ok(b) => serde_json::from_slice(&b).map_err(|e| format!("can't read {}: {e}", f.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Engagement::default()),
        Err(e) => Err(format!("can't read {}: {e}", f.display())),
    }
}

/// Save project `project`'s engagement, as the person changed it. `version` is the version they read; a save made
/// over a newer one is refused, so two windows don't undo each other.
pub fn save(home: &Path, project: &str, e: Engagement, version: Option<u64>) -> Result<Engagement, String> {
    let mut e = e.tidy()?;
    let old = load(home, project)?;
    if let Some(v) = version {
        if v != old.version {
            return Err("The engagement changed since you opened it. Close the editor and open it again.".into());
        }
    }
    e.version = old.version + 1;
    e.updated = leeway_core::util::now();
    let f = file(home, project)?;
    let bytes = serde_json::to_vec_pretty(&e).map_err(|e| e.to_string())?;
    write_atomic(&f, &bytes)?;
    Ok(e)
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = path.parent().ok_or("no folder")?;
    std::fs::create_dir_all(parent).map_err(|e| format!("can't make {}: {e}", parent.display()))?;
    let tmp =
        parent.join(format!(".{}.{}.tmp", path.file_name().unwrap_or_default().to_string_lossy(), std::process::id()));
    std::fs::write(&tmp, bytes).map_err(|e| format!("can't write {}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("can't write {}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(value: &str, kind: &str, in_scope: bool) -> Target {
        Target { value: value.into(), kind: kind.into(), in_scope, notes: String::new() }
    }

    #[test]
    fn saves_and_loads_with_versions() {
        let home = tempfile::tempdir().unwrap();
        assert!(load(home.path(), "p1").unwrap().is_empty());
        let e = Engagement {
            name: " Northwind ".into(),
            targets: vec![target(" app.example.com ", "WEB", true), target("", "web", true)],
            allowed: vec!["".into(), "Test accounts only".into()],
            ..Default::default()
        };
        let saved = save(home.path(), "p1", e, Some(0)).unwrap();
        assert_eq!(saved.version, 1);
        assert_eq!(saved.name, "Northwind");
        assert_eq!(saved.targets, vec![target("app.example.com", "web", true)]);
        assert_eq!(saved.allowed, vec!["Test accounts only".to_string()]);
        assert_eq!(load(home.path(), "p1").unwrap(), saved);
        // A save made over a newer version is refused.
        assert!(save(home.path(), "p1", saved.clone(), Some(0)).unwrap_err().contains("changed since"));
        assert_eq!(save(home.path(), "p1", saved, Some(1)).unwrap().version, 2);
    }

    #[test]
    fn refuses_bad_input() {
        let home = tempfile::tempdir().unwrap();
        assert!(save(home.path(), "../x", Engagement::default(), None).is_err());
        let e = Engagement { targets: vec![target("a.example", "satellite", true)], ..Default::default() };
        assert!(save(home.path(), "p", e, None).unwrap_err().contains("isn't a kind"));
        let e = Engagement { name: "x".repeat(MAX_LINE + 1), ..Default::default() };
        assert!(save(home.path(), "p", e, None).is_err());
    }

    #[test]
    fn text_marks_out_of_scope_and_the_window() {
        let e = Engagement {
            name: "N".into(),
            window: "Mon to Fri, 09:00 to 18:00 UTC".into(),
            targets: vec![target("app.example.com", "web", true), target("pay.example.com", "web", false)],
            not_allowed: vec!["Load testing".into()],
            ..Default::default()
        };
        let t = e.text();
        assert!(t.contains("pay.example.com · web · OUT OF SCOPE"), "{t}");
        assert!(t.contains("Mon to Fri, 09:00 to 18:00 UTC"), "{t}");
        assert!(t.contains("Leeway doesn't enforce it"), "{t}");
        assert!(t.contains("- Not allowed: Load testing"), "{t}");
        assert!(Engagement::default().text().contains("hasn't been filled in"));
    }
}
