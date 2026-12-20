//! Software bills of materials (SBOMs) imported into a security project. A CycloneDX file (JSON, or XML) lists the
//! components a piece of software is built from, with their versions and package URLs, which component depends on
//! which, and often the vulnerabilities a scanner found in them. Importing one:
//!
//! - keeps the components and their dependencies with the project's own data, out of the agent's file tools' reach:
//!
//!   ```text
//!   ~/.leeway/projects/<project>/security/sboms/<id>.json
//!   ```
//!
//! - adds the file's vulnerabilities to the vulnerability database ([`crate::vulndb`]) as imported entries, so they
//!   can be searched by product and version like the rest. A CVE the database already has from NVD is left as NVD
//!   says it.
//!
//! Each component is checked against the database when the import is read, so a later NVD update shows up without
//! importing again.

use crate::vulndb::{self, Affected, Link, Vuln};
use leeway_core::util::now;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

/// The largest file read, in bytes.
pub const MAX_BYTES: usize = 40 * 1024 * 1024;
const MAX_COMPONENTS: usize = 50_000;
const MAX_VULNS: usize = 20_000;
const MAX_FIELD: usize = 400;
const MAX_TEXT: usize = 1000;

/// One component of the software.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Component {
    /// The file's own name for it, which dependencies and vulnerabilities point to.
    #[serde(rename = "ref")]
    pub bom_ref: String,
    /// library, framework, application, container, operating-system and so on.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub kind: String,
    /// The namespace: a Maven group, an npm scope.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub group: String,
    pub name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub version: String,
    /// The package URL, `pkg:npm/lodash@4.17.20`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub purl: String,
    /// required, optional or excluded.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub scope: String,
}

impl Component {
    /// "lodash 4.17.20", or with the group, "org.apache.logging.log4j log4j-core 2.14.1".
    pub fn label(&self) -> String {
        let name = if self.group.is_empty() { self.name.clone() } else { format!("{} {}", self.group, self.name) };
        if self.version.is_empty() {
            name
        } else {
            format!("{name} {}", self.version)
        }
    }
}

/// One affected or unaffected version or range of a vulnerability in the file.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Versions {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub version: String,
    /// A version range as CycloneDX writes it, `vers:npm/>=1.0.0|<4.17.21`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub range: String,
    /// affected, unaffected or unknown.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub status: String,
}

/// A vulnerability the file lists.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FileVuln {
    /// CVE-2021-23337, GHSA-…, or another source's id.
    pub id: String,
    /// Who the id is from: NVD, GitHub and so on.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub source: String,
    /// One of [`vulndb::SEVERITIES`], or empty.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub severity: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cvss: Option<f64>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub vector: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub summary: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub advisories: Vec<String>,
    /// The components it affects, by their refs.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub affects: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub versions: Vec<Versions>,
    /// The file's word on whether it really applies (CycloneDX's analysis state): exploitable, in_triage,
    /// not_affected, false_positive, resolved and so on.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub state: String,
}

impl FileVuln {
    /// Whether the file says it doesn't apply.
    pub fn dismissed(&self) -> bool {
        matches!(self.state.as_str(), "not_affected" | "false_positive" | "resolved" | "resolved_with_pedigree")
    }
}

/// An imported SBOM.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sbom {
    /// From the file's name; importing a file of the same name again replaces it.
    pub id: String,
    /// The file's name.
    pub file: String,
    /// "CycloneDX 1.5 JSON".
    pub format: String,
    /// What the SBOM describes, from its metadata: "billing-api 2.3.0".
    #[serde(skip_serializing_if = "String::is_empty")]
    pub subject: String,
    /// The ref of what it describes, which dependencies can start from.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub root: String,
    pub components: Vec<Component>,
    /// Each component's ref and the refs it depends on.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub dependencies: BTreeMap<String, Vec<String>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub vulnerabilities: Vec<FileVuln>,
    pub imported: f64,
    /// "you" or the chat that imported it.
    pub by: String,
}

impl Sbom {
    /// "billing-api 2.3.0", or the file's name.
    pub fn name(&self) -> String {
        if self.subject.is_empty() {
            self.file.clone()
        } else {
            self.subject.clone()
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Reading CycloneDX

/// Reads a CycloneDX file, JSON or XML.
pub fn parse(file: &str, bytes: &[u8]) -> Result<Sbom, String> {
    if bytes.len() > MAX_BYTES {
        return Err(format!("{file} is larger than {} MB", MAX_BYTES / 1024 / 1024));
    }
    let text = std::str::from_utf8(bytes).map_err(|_| format!("{file} isn't a text file"))?;
    let text = text.trim_start_matches('\u{feff}').trim_start();
    let (v, kind) = if text.starts_with('{') {
        (serde_json::from_str::<Value>(text).map_err(|e| format!("{file} isn't valid JSON: {e}"))?, "JSON")
    } else if text.starts_with('<') {
        (xml_to_json(text).map_err(|e| format!("{file} isn't valid XML: {e}"))?, "XML")
    } else {
        return Err(format!("{file} isn't a CycloneDX file: it's neither JSON nor XML"));
    };
    if kind == "JSON"
        && !v.get("bomFormat").and_then(Value::as_str).is_some_and(|f| f.eq_ignore_ascii_case("CycloneDX"))
    {
        return Err(if v.get("spdxVersion").is_some() {
            format!("{file} is an SPDX file; only CycloneDX can be imported for now")
        } else {
            format!("{file} isn't a CycloneDX file (its bomFormat isn't CycloneDX)")
        });
    }
    let spec = s(&v, "specVersion");
    let mut out = Sbom {
        file: file.to_string(),
        format: format!("CycloneDX{} {kind}", if spec.is_empty() { String::new() } else { format!(" {spec}") }),
        ..Default::default()
    };
    let meta = v.get("metadata").and_then(|m| m.get("component"));
    if let Some(m) = meta {
        let c = component(m);
        out.subject = if c.version.is_empty() { c.name.clone() } else { format!("{} {}", c.name, c.version) };
        out.root = c.bom_ref;
    }
    // Components, nested ones too, once each.
    let mut seen = HashSet::new();
    let mut stack: Vec<&Value> = arr(&v, "components").iter().rev().collect();
    while let Some(c) = stack.pop() {
        let comp = component(c);
        if !comp.name.is_empty() && seen.insert(comp.bom_ref.clone()) {
            if out.components.len() >= MAX_COMPONENTS {
                return Err(format!("{file} lists more than {MAX_COMPONENTS} components"));
            }
            out.components.push(comp);
        }
        stack.extend(arr(c, "components").iter().rev());
    }
    for d in arr(&v, "dependencies") {
        let from = s(d, "ref");
        if from.is_empty() {
            continue;
        }
        let to: Vec<String> = arr(d, "dependsOn")
            .iter()
            .filter_map(|x| x.as_str().map(|x| x.trim().to_string()))
            .filter(|x| !x.is_empty() && *x != from)
            .collect();
        if to.is_empty() {
            continue;
        }
        let e = out.dependencies.entry(from).or_default();
        for t in to {
            if !e.contains(&t) {
                e.push(t);
            }
        }
    }
    for x in arr(&v, "vulnerabilities") {
        if out.vulnerabilities.len() >= MAX_VULNS {
            return Err(format!("{file} lists more than {MAX_VULNS} vulnerabilities"));
        }
        let fv = vulnerability(x);
        if fv.id.is_empty() {
            continue;
        }
        // A scanner may list the same id once for each component it affects.
        match out.vulnerabilities.iter_mut().find(|o| o.id == fv.id) {
            Some(o) => {
                for a in fv.affects {
                    if !o.affects.contains(&a) {
                        o.affects.push(a);
                    }
                }
                for w in fv.versions {
                    if !o.versions.contains(&w) {
                        o.versions.push(w);
                    }
                }
            }
            None => out.vulnerabilities.push(fv),
        }
    }
    Ok(out)
}

fn s(v: &Value, k: &str) -> String {
    match v.get(k) {
        Some(Value::String(x)) => clip(x.trim(), MAX_FIELD),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

fn arr<'a>(v: &'a Value, k: &str) -> &'a [Value] {
    v.get(k).and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[])
}

fn clip(x: &str, n: usize) -> String {
    if x.chars().count() <= n {
        x.to_string()
    } else {
        format!("{}…", x.chars().take(n).collect::<String>().trim_end())
    }
}

fn component(c: &Value) -> Component {
    let mut out = Component {
        kind: s(c, "type"),
        group: s(c, "group"),
        name: s(c, "name"),
        version: s(c, "version"),
        purl: s(c, "purl"),
        scope: s(c, "scope"),
        bom_ref: s(c, "bom-ref"),
    };
    if out.bom_ref.is_empty() {
        out.bom_ref = if out.purl.is_empty() {
            format!(
                "{}{}@{}",
                if out.group.is_empty() { String::new() } else { format!("{}/", out.group) },
                out.name,
                out.version
            )
        } else {
            out.purl.clone()
        };
    }
    out
}

/// CycloneDX's severity words as the database's.
fn severity(s: &str) -> String {
    match s.trim().to_lowercase().as_str() {
        x @ ("critical" | "high" | "medium" | "low" | "none") => x.to_string(),
        "info" => "none".into(),
        _ => String::new(),
    }
}

fn vulnerability(x: &Value) -> FileVuln {
    let mut out = FileVuln {
        id: s(x, "id"),
        source: x.get("source").map(|v| s(v, "name")).unwrap_or_default(),
        state: x.get("analysis").map(|a| s(a, "state")).unwrap_or_default(),
        ..Default::default()
    };
    // The worst rating, preferring one with a score.
    let order = |sev: &str| vulndb::SEVERITIES.iter().position(|x| *x == sev).unwrap_or(9);
    for r in arr(x, "ratings") {
        let sev = severity(&s(r, "severity"));
        let score = r
            .get("score")
            .and_then(|n| n.as_f64().or_else(|| n.as_str().and_then(|t| t.trim().parse().ok())))
            .filter(|n| (0.0..=10.0).contains(n));
        let better = match (out.severity.is_empty(), sev.is_empty()) {
            (_, true) => out.severity.is_empty() && score.is_some() && out.cvss.is_none(),
            (true, false) => true,
            (false, false) => {
                order(&sev) < order(&out.severity)
                    || (order(&sev) == order(&out.severity) && out.cvss.is_none() && score.is_some())
            }
        };
        if better {
            if !sev.is_empty() {
                out.severity = sev;
            }
            out.cvss = score;
            out.vector = s(r, "vector");
        }
    }
    if out.severity.is_empty() {
        if let Some(c) = out.cvss {
            out.severity = from_score(c).into();
        }
    }
    let desc = s(x, "description");
    out.summary = clip(if desc.is_empty() { s(x, "detail") } else { desc }.as_str(), MAX_TEXT);
    let mut urls = vec![];
    for a in arr(x, "advisories") {
        urls.push(s(a, "url"));
    }
    if let Some(src) = x.get("source") {
        urls.push(s(src, "url"));
    }
    for u in urls {
        if (u.starts_with("https://") || u.starts_with("http://"))
            && !u.contains(char::is_whitespace)
            && u.len() <= 500
            && !out.advisories.contains(&u)
        {
            out.advisories.push(u);
        }
    }
    for a in arr(x, "affects") {
        let r = s(a, "ref");
        if !r.is_empty() && !out.affects.contains(&r) {
            out.affects.push(r);
        }
        for w in arr(a, "versions") {
            let v = Versions { version: s(w, "version"), range: s(w, "range"), status: s(w, "status").to_lowercase() };
            if (!v.version.is_empty() || !v.range.is_empty()) && !out.versions.contains(&v) {
                out.versions.push(v);
            }
        }
    }
    out
}

fn from_score(c: f64) -> &'static str {
    match c {
        c if c >= 9.0 => "critical",
        c if c >= 7.0 => "high",
        c if c >= 4.0 => "medium",
        c if c > 0.0 => "low",
        _ => "none",
    }
}

// The XML form, turned into the JSON form's shape so one reader does both.

struct Node {
    name: String,
    attrs: Vec<(String, String)>,
    text: String,
    children: Vec<Node>,
}

impl Node {
    fn attr(&self, k: &str) -> Option<&str> {
        self.attrs.iter().find(|(a, _)| a == k).map(|(_, v)| v.as_str())
    }
    fn child(&self, k: &str) -> Option<&Node> {
        self.children.iter().find(|c| c.name == k)
    }
    fn kids<'a>(&'a self, k: &'a str) -> impl Iterator<Item = &'a Node> + 'a {
        self.children.iter().filter(move |c| c.name == k)
    }
    fn text_of(&self, k: &str) -> Option<String> {
        self.child(k).map(|c| c.text.trim().to_string())
    }
}

fn tree(text: &str) -> Result<Node, String> {
    use quick_xml::events::Event;
    let mut r = quick_xml::Reader::from_str(text);
    let mut stack: Vec<Node> = vec![Node { name: String::new(), attrs: vec![], text: String::new(), children: vec![] }];
    let open = |e: &quick_xml::events::BytesStart| -> Result<Node, String> {
        let mut attrs = vec![];
        for a in e.attributes() {
            let a = a.map_err(|e| e.to_string())?;
            attrs.push((
                a.key.local_name().as_ref().to_string(),
                a.normalized_value(quick_xml::XmlVersion::Implicit1_0).map_err(|e| e.to_string())?.to_string(),
            ));
        }
        Ok(Node { name: e.local_name().as_ref().to_string(), attrs, text: String::new(), children: vec![] })
    };
    loop {
        match r.read_event().map_err(|e| format!("at byte {}: {e}", r.buffer_position()))? {
            Event::Start(e) => {
                if stack.len() > 64 {
                    return Err("it's nested too deeply".into());
                }
                stack.push(open(&e)?);
            }
            Event::Empty(e) => {
                let n = open(&e)?;
                stack.last_mut().ok_or("unbalanced tags")?.children.push(n);
            }
            Event::End(_) => {
                let n = stack.pop().ok_or("unbalanced tags")?;
                stack.last_mut().ok_or("unbalanced tags")?.children.push(n);
            }
            Event::Text(t) => stack.last_mut().ok_or("unbalanced tags")?.text.push_str(&t.xml10_content()),
            Event::CData(t) => stack.last_mut().ok_or("unbalanced tags")?.text.push_str(&t.xml10_content()),
            Event::GeneralRef(g) => {
                let c = match g.resolve_char_ref().map_err(|e| e.to_string())? {
                    Some(c) => c.to_string(),
                    None => match g.xml10_content().as_ref() {
                        "lt" => "<".into(),
                        "gt" => ">".into(),
                        "amp" => "&".into(),
                        "apos" => "'".into(),
                        "quot" => "\"".into(),
                        other => return Err(format!("unknown entity &{other};")),
                    },
                };
                stack.last_mut().ok_or("unbalanced tags")?.text.push_str(&c);
            }
            Event::Eof => break,
            _ => {}
        }
    }
    let mut root = stack.pop().ok_or("unbalanced tags")?;
    if !stack.is_empty() {
        return Err("it ends before its tags close".into());
    }
    root.children.pop().ok_or_else(|| "it's empty".to_string())
}

fn xml_to_json(text: &str) -> Result<Value, String> {
    use serde_json::json;
    let bom = tree(text)?;
    if bom.name != "bom" {
        return Err(format!("its root is <{}>, not a CycloneDX <bom>", bom.name));
    }
    let spec = bom
        .attrs
        .iter()
        .find(|(k, _)| k == "xmlns")
        .and_then(|(_, ns)| ns.rsplit('/').next())
        .unwrap_or("")
        .to_string();
    fn comp(c: &Node) -> Value {
        json!({
            "type": c.attr("type").unwrap_or(""),
            "bom-ref": c.attr("bom-ref").unwrap_or(""),
            "group": c.text_of("group").unwrap_or_default(),
            "name": c.text_of("name").unwrap_or_default(),
            "version": c.text_of("version").unwrap_or_default(),
            "purl": c.text_of("purl").unwrap_or_default(),
            "scope": c.text_of("scope").unwrap_or_default(),
            "components": c.child("components").map(|l| l.kids("component").map(comp).collect::<Vec<_>>()).unwrap_or_default(),
        })
    }
    let meta = bom.child("metadata").and_then(|m| m.child("component")).map(comp);
    let components: Vec<Value> =
        bom.child("components").map(|l| l.kids("component").map(comp).collect()).unwrap_or_default();
    let dependencies: Vec<Value> = bom
        .child("dependencies")
        .map(|l| l.kids("dependency").map(|d| json!({"ref": d.attr("ref").unwrap_or(""), "dependsOn": d.kids("dependency").filter_map(|x| x.attr("ref")).collect::<Vec<_>>()})).collect())
        .unwrap_or_default();
    let vulnerabilities: Vec<Value> = bom
        .child("vulnerabilities")
        .map(|l| {
            l.kids("vulnerability")
                .map(|v| {
                    json!({
                        "id": v.text_of("id").unwrap_or_default(),
                        "source": {"name": v.child("source").and_then(|s| s.text_of("name")).unwrap_or_default(), "url": v.child("source").and_then(|s| s.text_of("url")).unwrap_or_default()},
                        "ratings": v.child("ratings").map(|r| r.kids("rating").map(|r| json!({"score": r.text_of("score").unwrap_or_default(), "severity": r.text_of("severity").unwrap_or_default(), "vector": r.text_of("vector").unwrap_or_default()})).collect::<Vec<_>>()).unwrap_or_default(),
                        "description": v.text_of("description").unwrap_or_default(),
                        "detail": v.text_of("detail").unwrap_or_default(),
                        "advisories": v.child("advisories").map(|a| a.kids("advisory").map(|a| json!({"url": a.text_of("url").unwrap_or_default()})).collect::<Vec<_>>()).unwrap_or_default(),
                        "analysis": {"state": v.child("analysis").and_then(|a| a.text_of("state")).unwrap_or_default()},
                        "affects": v.child("affects").map(|a| a.kids("target").map(|t| json!({
                            "ref": t.text_of("ref").unwrap_or_default(),
                            "versions": t.child("versions").map(|w| w.kids("version").map(|w| json!({"version": w.text_of("version").unwrap_or_default(), "range": w.text_of("range").unwrap_or_default(), "status": w.text_of("status").unwrap_or_default()})).collect::<Vec<_>>()).unwrap_or_default(),
                        })).collect::<Vec<_>>()).unwrap_or_default(),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let mut out = json!({"bomFormat": "CycloneDX", "specVersion": spec, "components": components, "dependencies": dependencies, "vulnerabilities": vulnerabilities});
    if let Some(m) = meta {
        out["metadata"] = json!({"component": m});
    }
    Ok(out)
}

// ---------------------------------------------------------------------------------------------------------------
// The vulnerabilities, as database entries

/// A `vers:` range ("vers:npm/>=1.0.0|<4.17.21") as one affected range, when it is one interval.
fn vers_range(r: &str) -> Option<(String, bool, String, bool)> {
    let body = r.strip_prefix("vers:")?.split_once('/')?.1;
    let (mut start, mut start_excl, mut end, mut end_excl) = (String::new(), false, String::new(), false);
    for part in body.split('|') {
        let p = part.trim();
        let (op, v) = if let Some(v) = p.strip_prefix(">=") {
            (">=", v)
        } else if let Some(v) = p.strip_prefix("<=") {
            ("<=", v)
        } else if let Some(v) = p.strip_prefix('>') {
            (">", v)
        } else if let Some(v) = p.strip_prefix('<') {
            ("<", v)
        } else if let Some(v) = p.strip_prefix('=') {
            ("=", v)
        } else {
            ("=", p)
        };
        let v = v.trim().to_string();
        if v.is_empty() || v == "*" {
            continue;
        }
        match op {
            ">=" | ">" if start.is_empty() => (start, start_excl) = (v, op == ">"),
            "<=" | "<" if end.is_empty() => (end, end_excl) = (v, op == "<"),
            "=" if start.is_empty() && end.is_empty() => (start, end) = (v.clone(), v),
            _ => return None,
        }
    }
    (!start.is_empty() || !end.is_empty()).then_some((start, start_excl, end, end_excl))
}

/// The database entry a vulnerability in the file makes, for the components it names.
pub fn entry(f: &FileVuln, components: &HashMap<&str, &Component>) -> Option<Vuln> {
    if f.dismissed() {
        return None;
    }
    let targets: Vec<&Component> = f.affects.iter().filter_map(|r| components.get(r.as_str()).copied()).collect();
    let mut affected = vec![];
    for c in &targets {
        let base = Affected {
            vendor: c.group.trim_start_matches('@').to_string(),
            product: c.name.clone(),
            ..Default::default()
        };
        let mut ranges = vec![];
        let mut fixed = String::new();
        for w in &f.versions {
            if w.status == "unaffected" {
                if fixed.is_empty() && !w.version.is_empty() {
                    fixed = w.version.clone();
                }
                continue;
            }
            if !w.version.is_empty() {
                ranges.push(Affected { version: w.version.clone(), ..base.clone() });
            } else if let Some((start, start_excl, end, end_excl)) = vers_range(&w.range) {
                if start == end {
                    ranges.push(Affected { version: start, ..base.clone() });
                } else {
                    ranges.push(Affected { start, start_excl, end, end_excl, ..base.clone() });
                }
            } else {
                ranges.push(Affected { text: clip(w.range.trim_start_matches("vers:"), 120), ..base.clone() });
            }
        }
        if ranges.is_empty() && !c.version.is_empty() {
            ranges.push(Affected { version: c.version.clone(), ..base.clone() });
        }
        for mut a in ranges {
            if !fixed.is_empty() && a.fixed_in().is_empty() {
                a.fixed = fixed.clone();
            }
            if !affected.contains(&a) {
                affected.push(a);
            }
        }
    }
    if affected.is_empty() {
        return None;
    }
    let id = if f.id.to_ascii_uppercase().starts_with("CVE-") { f.id.to_ascii_uppercase() } else { f.id.clone() };
    Some(Vuln {
        id,
        summary: f.summary.clone(),
        severity: f.severity.clone(),
        cvss: f.cvss,
        vector: f.vector.clone(),
        affected,
        references: f.advisories.iter().map(|u| Link { url: u.clone(), kind: "Advisory".into() }).collect(),
        ..Default::default()
    })
}

// ---------------------------------------------------------------------------------------------------------------
// Keeping imports

/// The project's SBOMs folder.
pub fn dir(home: &Path, project: &str) -> Result<PathBuf, String> {
    Ok(crate::engagement::dir(home, project)?.join("sboms"))
}

fn slug(file: &str) -> String {
    let stem = file.rsplit(['/', '\\']).next().unwrap_or(file);
    let stem =
        stem.trim_end_matches(".json").trim_end_matches(".xml").trim_end_matches(".cdx").trim_end_matches(".bom");
    let mut out = String::new();
    for c in stem.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    let out: String = out.trim_end_matches('-').chars().take(60).collect();
    if out.is_empty() {
        "sbom".into()
    } else {
        out
    }
}

fn valid(id: &str) -> Result<(), String> {
    if !id.is_empty() && id.len() <= 60 && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    {
        Ok(())
    } else {
        Err(format!("{id:?} isn't an import"))
    }
}

/// What an import did.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Imported {
    pub sbom: Sbom,
    /// Entries the file's vulnerabilities added to or changed in the database.
    pub added: usize,
    /// The file's vulnerabilities the database already had from NVD, left as they are.
    pub known: usize,
}

/// Reads a CycloneDX file into project `project`, and adds its vulnerabilities to the database. `by` is "you" or the
/// chat.
pub fn import(home: &Path, project: &str, file: &str, bytes: &[u8], by: &str) -> Result<Imported, String> {
    let file = file.rsplit(['/', '\\']).next().unwrap_or(file).trim();
    let file = if file.is_empty() { "sbom.json" } else { file };
    let mut sbom = parse(file, bytes)?;
    if sbom.components.is_empty() && sbom.vulnerabilities.is_empty() {
        return Err(format!("{file} lists no components"));
    }
    sbom.id = slug(file);
    sbom.imported = now();
    sbom.by = by.to_string();
    let by_ref: HashMap<&str, &Component> = sbom.components.iter().map(|c| (c.bom_ref.as_str(), c)).collect();
    let entries: Vec<Vuln> = sbom.vulnerabilities.iter().filter_map(|f| entry(f, &by_ref)).collect();
    let (added, known) = vulndb::import(home, entries, &format!("cyclonedx:{file}"))?;
    let d = dir(home, project)?;
    std::fs::create_dir_all(&d).map_err(|e| format!("can't make {}: {e}", d.display()))?;
    let p = d.join(format!("{}.json", sbom.id));
    let tmp = p.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec(&sbom).map_err(|e| e.to_string())?)
        .map_err(|e| format!("can't write {}: {e}", p.display()))?;
    std::fs::rename(&tmp, &p).map_err(|e| format!("can't write {}: {e}", p.display()))?;
    Ok(Imported { sbom, added, known })
}

/// The project's imports, newest first.
pub fn list(home: &Path, project: &str) -> Vec<Sbom> {
    let Ok(d) = dir(home, project) else { return vec![] };
    let mut out: Vec<Sbom> = std::fs::read_dir(d)
        .map(|d| {
            d.flatten()
                .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
                .filter_map(|e| serde_json::from_slice(&std::fs::read(e.path()).ok()?).ok())
                .collect()
        })
        .unwrap_or_default();
    out.sort_by(|a: &Sbom, b| b.imported.total_cmp(&a.imported).then_with(|| a.id.cmp(&b.id)));
    out
}

pub fn get(home: &Path, project: &str, id: &str) -> Result<Sbom, String> {
    valid(id)?;
    let p = dir(home, project)?.join(format!("{id}.json"));
    let b = std::fs::read(&p).map_err(|_| format!("there's no import {id:?}"))?;
    serde_json::from_slice(&b).map_err(|e| format!("can't read {}: {e}", p.display()))
}

/// Removes an import. The database entries it added stay.
pub fn remove(home: &Path, project: &str, id: &str) -> Result<(), String> {
    valid(id)?;
    let p = dir(home, project)?.join(format!("{id}.json"));
    std::fs::remove_file(&p).map_err(|_| format!("there's no import {id:?}"))
}

// ---------------------------------------------------------------------------------------------------------------
// Checking the components

/// One vulnerability known for a component.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Known {
    pub id: String,
    pub severity: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cvss: Option<f64>,
    pub known_exploited: bool,
    pub exploit: bool,
    pub fixed: Vec<String>,
    /// The file listed it.
    pub in_file: bool,
    /// The file's word on it, when it gave one.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub state: String,
}

/// A component, with what it depends on, what depends on it and the vulnerabilities known for it.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Row {
    #[serde(flatten)]
    pub component: Component,
    pub depends_on: Vec<String>,
    pub used_by: Vec<String>,
    pub known: Vec<Known>,
}

impl Row {
    /// Whether a vulnerability the file didn't dismiss is known for it.
    pub fn vulnerable(&self) -> bool {
        self.known.iter().any(|k| {
            !matches!(k.state.as_str(), "not_affected" | "false_positive" | "resolved" | "resolved_with_pedigree")
        })
    }
}

/// Every component with what's known about it, vulnerable ones first (worst first), then by name.
pub fn check(home: &Path, sbom: &Sbom) -> Vec<Row> {
    let mut names: HashMap<&str, String> = sbom.components.iter().map(|c| (c.bom_ref.as_str(), c.label())).collect();
    if !sbom.root.is_empty() {
        names.entry(sbom.root.as_str()).or_insert_with(|| sbom.name());
    }
    let mut used_by: HashMap<&str, Vec<String>> = HashMap::new();
    for (from, to) in &sbom.dependencies {
        for t in to {
            if let Some(n) = names.get(from.as_str()) {
                used_by.entry(t.as_str()).or_default().push(n.clone());
            }
        }
    }
    let asks: Vec<(String, String, String, String)> =
        sbom.components.iter().map(|c| (c.group.clone(), c.name.clone(), c.version.clone(), c.purl.clone())).collect();
    let found = vulndb::for_components(home, &asks);
    let mut rows: Vec<Row> = sbom
        .components
        .iter()
        .zip(found)
        .map(|(c, db)| {
            let mut known: Vec<Known> = db
                .iter()
                .map(|v| Known {
                    id: v.id.clone(),
                    severity: v.severity.clone(),
                    cvss: v.cvss,
                    known_exploited: v.known_exploited.is_some(),
                    exploit: !v.exploits.is_empty(),
                    fixed: v.fixed(),
                    in_file: false,
                    state: String::new(),
                })
                .collect();
            for f in sbom.vulnerabilities.iter().filter(|f| f.affects.contains(&c.bom_ref)) {
                let id = if f.id.to_ascii_uppercase().starts_with("CVE-") {
                    f.id.to_ascii_uppercase()
                } else {
                    f.id.clone()
                };
                // A GitHub advisory the database keeps under its CVE is that CVE's entry.
                let id = if vulndb::github::is_ghsa(&id) { vulndb::github::alias(home, &id).unwrap_or(id) } else { id };
                match known.iter_mut().find(|k| k.id == id) {
                    Some(k) => {
                        k.in_file = true;
                        k.state = f.state.clone();
                    }
                    None => known.push(Known {
                        id,
                        severity: f.severity.clone(),
                        cvss: f.cvss,
                        in_file: true,
                        state: f.state.clone(),
                        ..Default::default()
                    }),
                }
            }
            known.sort_by_key(|k| {
                (
                    vulndb::SEVERITIES.iter().position(|s| *s == k.severity).unwrap_or(9),
                    std::cmp::Reverse((k.cvss.unwrap_or(0.0) * 10.0) as i64),
                    k.id.clone(),
                )
            });
            let mut depends_on: Vec<String> = sbom
                .dependencies
                .get(&c.bom_ref)
                .map(|l| l.iter().filter_map(|r| names.get(r.as_str()).cloned()).collect())
                .unwrap_or_default();
            depends_on.sort();
            let mut ub = used_by.remove(c.bom_ref.as_str()).unwrap_or_default();
            ub.sort();
            ub.dedup();
            Row { component: c.clone(), depends_on, used_by: ub, known }
        })
        .collect();
    let worst = |r: &Row| {
        if r.vulnerable() {
            r.known.iter().filter_map(|k| vulndb::SEVERITIES.iter().position(|s| *s == k.severity)).min().unwrap_or(5)
        } else {
            9
        }
    };
    rows.sort_by(|a, b| {
        worst(a)
            .cmp(&worst(b))
            .then_with(|| a.component.name.to_lowercase().cmp(&b.component.name.to_lowercase()))
            .then_with(|| vulndb::compare(&a.component.version, &b.component.version))
    });
    rows
}

/// "142 components, 6 with known vulnerabilities".
pub fn counts(rows: &[Row]) -> (usize, usize) {
    (rows.len(), rows.iter().filter(|r| r.vulnerable()).count())
}

/// An import, for the agent: what it is, then one line a component (vulnerable ones only when `only_vulnerable`).
pub fn text(sbom: &Sbom, rows: &[Row], only_vulnerable: bool, query: &str) -> String {
    let (n, bad) = counts(rows);
    let mut out = format!(
        "{} ({}, {}, imported {}): {n} component{}, {bad} with known vulnerabilities.\n",
        sbom.name(),
        sbom.file,
        sbom.format,
        vulndb::date(sbom.imported),
        if n == 1 { "" } else { "s" }
    );
    let q = query.trim().to_lowercase();
    let mut shown = 0;
    for r in rows {
        if only_vulnerable && !r.vulnerable() {
            continue;
        }
        let c = &r.component;
        if !q.is_empty()
            && !(c.name.to_lowercase().contains(&q)
                || c.group.to_lowercase().contains(&q)
                || c.purl.to_lowercase().contains(&q))
        {
            continue;
        }
        shown += 1;
        if shown > 300 {
            out.push_str("…and more; narrow it with query.\n");
            break;
        }
        let mut bits = vec![c.label()];
        if !c.purl.is_empty() {
            bits.push(c.purl.clone());
        }
        if r.known.is_empty() {
            bits.push("no known vulnerabilities".into());
        } else {
            let ks: Vec<String> = r
                .known
                .iter()
                .map(|k| {
                    let mut s = k.id.clone();
                    if !k.severity.is_empty() {
                        s.push_str(&format!(" {}", k.severity));
                    }
                    if k.known_exploited {
                        s.push_str(" known exploited");
                    }
                    if !k.fixed.is_empty() {
                        s.push_str(&format!(" fixed in {}", k.fixed.join("/")));
                    }
                    if !k.state.is_empty() {
                        s.push_str(&format!(" (file says {})", k.state));
                    }
                    s
                })
                .collect();
            bits.push(ks.join(", "));
        }
        if !r.depends_on.is_empty() {
            bits.push(format!("depends on {}", r.depends_on.len()));
        }
        if !r.used_by.is_empty() {
            bits.push(format!("used by {}", r.used_by.iter().take(3).cloned().collect::<Vec<_>>().join(", ")));
        }
        out.push_str(&bits.join(" · "));
        out.push('\n');
    }
    if shown == 0 {
        out.push_str(if only_vulnerable { "No component has a known vulnerability. That means none the database or the file lists, not that it's safe.\n" } else { "No component matches.\n" });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const JSON: &str = include_str!("../tests/fixtures/billing.cdx.json");
    const XML: &str = include_str!("../tests/fixtures/billing.cdx.xml");
    const NVD: &str = r#"{"vulnerabilities":[
      {"cve":{"id":"CVE-2020-11023","published":"2020-04-29T21:15:11.743","vulnStatus":"Analyzed",
        "descriptions":[{"lang":"en","value":"In jQuery versions greater than or equal to 1.0.3 and before 3.5.0, passing HTML containing option elements from untrusted sources to one of jQuery's DOM manipulation methods may execute untrusted code."}],
        "metrics":{"cvssMetricV31":[{"type":"Primary","cvssData":{"baseScore":6.9,"baseSeverity":"MEDIUM","vectorString":"CVSS:3.1/AV:N"}}]},
        "configurations":[{"nodes":[{"cpeMatch":[{"vulnerable":true,"criteria":"cpe:2.3:a:jquery:jquery:*:*:*:*:*:*:*:*","versionStartIncluding":"1.0.3","versionEndExcluding":"3.5.0"}]}]}]}},
      {"cve":{"id":"CVE-2018-3721","published":"2018-06-07T02:29:08.317","vulnStatus":"Analyzed",
        "descriptions":[{"lang":"en","value":"lodash node module before 4.17.5 suffers from a Modification of Assumed-Immutable Data vulnerability."}],
        "metrics":{"cvssMetricV31":[{"type":"Primary","cvssData":{"baseScore":6.5,"baseSeverity":"MEDIUM","vectorString":"CVSS:3.1/AV:N"}}]},
        "configurations":[{"nodes":[{"cpeMatch":[{"vulnerable":true,"criteria":"cpe:2.3:a:lodash:lodash:*:*:*:*:*:node.js:*:*","versionEndExcluding":"4.17.5"}]}]}]}},
      {"cve":{"id":"CVE-2021-0001","published":"2021-01-01T00:00:00.000","vulnStatus":"Analyzed",
        "descriptions":[{"lang":"en","value":"A made-up flaw in some other vendor's product called core."}],
        "configurations":[{"nodes":[{"cpeMatch":[{"vulnerable":true,"criteria":"cpe:2.3:a:acme:core:7.22.5:*:*:*:*:*:*:*"}]}]},{"nodes":[{"cpeMatch":[{"vulnerable":true,"criteria":"cpe:2.3:a:globex:core:7.22.5:*:*:*:*:*:*:*"}]}]}]}}
    ]}"#;

    fn home() -> tempfile::TempDir {
        let t = tempfile::tempdir().unwrap();
        vulndb::fill(
            t.path(),
            &[NVD],
            r#"{"vulnerabilities":[]}"#,
            "id,file,description,date_published,author,type,platform,port,date_added,date_updated,verified,codes\n",
        )
        .unwrap();
        t
    }

    #[test]
    fn reads_components_dependencies_and_vulnerabilities_from_json() {
        let b = parse("billing.cdx.json", JSON.as_bytes()).unwrap();
        assert_eq!(b.format, "CycloneDX 1.5 JSON");
        assert_eq!(b.subject, "billing-api 2.3.0");
        let names: Vec<&str> = b.components.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["jquery", "lodash", "express", "body-parser", "core", "log4j-core", "left-pad"]);
        let core = &b.components[4];
        assert_eq!(
            (core.group.as_str(), core.scope.as_str(), core.label()),
            ("@babel", "excluded", "@babel core 7.22.5".to_string())
        );
        assert_eq!(b.components[6].bom_ref, "left-pad@1.3.0");
        assert_eq!(b.dependencies["pkg:npm/express@4.18.2"], ["pkg:npm/body-parser@1.20.1"]);
        assert_eq!(b.dependencies["billing-api"].len(), 4);
        assert!(!b.dependencies.contains_key("pkg:npm/body-parser@1.20.1"));
        assert_eq!(b.vulnerabilities.len(), 4);
        let lodash = &b.vulnerabilities[0];
        assert_eq!((lodash.severity.as_str(), lodash.cvss, lodash.source.as_str()), ("high", Some(7.2), "NVD"));
        assert_eq!(
            lodash.advisories,
            ["https://github.com/advisories/GHSA-35jh-r3h4-6jhm", "https://nvd.nist.gov/vuln/detail/CVE-2021-23337"]
        );
        // No severity given: worked out from the score.
        assert_eq!(b.vulnerabilities[1].severity, "medium");
        // The worst rating wins.
        assert_eq!((b.vulnerabilities[2].severity.as_str(), b.vulnerabilities[2].cvss), ("critical", Some(10.0)));
        assert!(b.vulnerabilities[3].dismissed());
    }

    #[test]
    fn xml_reads_the_same_as_json() {
        let j = parse("billing.cdx.json", JSON.as_bytes()).unwrap();
        let x = parse("billing.cdx.xml", XML.as_bytes()).unwrap();
        assert_eq!(x.format, "CycloneDX 1.5 XML");
        assert_eq!(x.subject, j.subject);
        assert_eq!(x.components, j.components);
        assert_eq!(x.dependencies, j.dependencies);
        assert_eq!(x.vulnerabilities, j.vulnerabilities);
    }

    #[test]
    fn refuses_what_isnt_cyclonedx() {
        assert!(parse("a.spdx.json", br#"{"spdxVersion":"SPDX-2.3"}"#).unwrap_err().contains("SPDX"));
        assert!(parse("a.json", br#"{"bomFormat":"Other"}"#).unwrap_err().contains("isn't a CycloneDX"));
        assert!(parse("a.txt", b"name,version").unwrap_err().contains("neither JSON nor XML"));
        assert!(parse("a.xml", b"<project><x/></project>").unwrap_err().contains("<project>"));
        assert!(parse("a.xml", b"<bom><components>").is_err());
        assert!(parse("a.json", b"{\"bomFormat\":").is_err());
        assert!(parse("a.bin", &[0xff, 0xfe, 0x00]).unwrap_err().contains("isn't a text file"));
    }

    #[test]
    fn reads_vers_ranges() {
        assert_eq!(vers_range("vers:npm/<4.17.21"), Some((String::new(), false, "4.17.21".into(), true)));
        assert_eq!(
            vers_range("vers:maven/>=2.0-beta9|<2.15.0"),
            Some(("2.0-beta9".into(), false, "2.15.0".into(), true))
        );
        assert_eq!(vers_range("vers:pypi/>1.0|<=1.4"), Some(("1.0".into(), true, "1.4".into(), false)));
        assert_eq!(vers_range("vers:npm/1.2.3"), Some(("1.2.3".into(), false, "1.2.3".into(), false)));
        // Two intervals can't be one range.
        assert_eq!(vers_range("vers:npm/>=1.0|<1.5|>=2.0|<2.3"), None);
        assert_eq!(vers_range("<1.0"), None);
    }

    #[test]
    fn import_keeps_the_sbom_adds_its_vulnerabilities_and_checks_every_component() {
        let h = home();
        let home = h.path();
        let r = import(home, "p1", "billing.cdx.json", JSON.as_bytes(), "you").unwrap();
        // The dismissed one isn't added; the rest are new to the database.
        assert_eq!((r.added, r.known), (3, 0));
        assert_eq!(r.sbom.id, "billing");
        assert_eq!(list(home, "p1").len(), 1);
        assert!(list(home, "p2").is_empty());

        // Searchable by product and version like any entry.
        let f = vulndb::search(
            home,
            &vulndb::Query { query: "lodash".into(), version: "4.17.20".into(), ..Default::default() },
        );
        let ids: Vec<&str> = f.entries.iter().map(|v| v.id.as_str()).collect();
        assert!(ids.contains(&"CVE-2021-23337") && ids.contains(&"GHSA-29mw-wpgm-hmr9"), "{ids:?}");
        let f = vulndb::search(
            home,
            &vulndb::Query { query: "lodash".into(), version: "4.17.21".into(), ..Default::default() },
        );
        assert!(f.entries.iter().all(|v| v.id != "CVE-2021-23337" && v.id != "GHSA-29mw-wpgm-hmr9"));
        let g = vulndb::get(home, "GHSA-29mw-wpgm-hmr9").unwrap();
        assert!(vulndb::imported(&g));
        assert_eq!(g.fixed(), ["4.17.21"]);
        let l = vulndb::get(home, "CVE-2021-44228").unwrap();
        assert_eq!(l.affected[0].versions(), "2.0-beta9 to before 2.15.0");
        assert!(vulndb::get(home, "CVE-2024-29041").is_err());

        let rows = check(home, &get(home, "p1", "billing").unwrap());
        assert_eq!(counts(&rows), (7, 3));
        // Worst first.
        assert_eq!(rows[0].component.name, "log4j-core");
        let row = |n: &str| rows.iter().find(|r| r.component.name == n).unwrap();
        // jQuery's from the NVD copy, which the file didn't list.
        let jq = row("jquery");
        assert_eq!(jq.known.len(), 1);
        assert_eq!((jq.known[0].id.as_str(), jq.known[0].in_file), ("CVE-2020-11023", false));
        // lodash: the file's two and NVD's older one, which 4.17.20 isn't in.
        let lo = row("lodash");
        assert_eq!(
            lo.known.iter().map(|k| k.id.as_str()).collect::<Vec<_>>(),
            ["CVE-2021-23337", "GHSA-29mw-wpgm-hmr9"]
        );
        assert!(lo.known.iter().all(|k| k.in_file));
        assert_eq!(lo.used_by, ["billing-api 2.3.0"]);
        // Dismissed in the file: shown, not counted.
        let ex = row("express");
        assert_eq!(ex.known[0].state, "not_affected");
        assert!(!ex.vulnerable());
        assert_eq!(ex.depends_on, ["body-parser 1.20.1"]);
        assert_eq!(row("body-parser").used_by, ["express 4.18.2"]);
        // Two vendors have a product called core and neither is @babel: no match.
        assert!(row("core").known.is_empty());

        let t = text(&get(home, "p1", "billing").unwrap(), &rows, true, "");
        assert!(t.starts_with("billing-api 2.3.0 (billing.cdx.json, CycloneDX 1.5 JSON"));
        assert!(t.contains("log4j-core 2.14.1 · pkg:maven/"));
        assert!(!t.contains("express"));
        assert!(text(&get(home, "p1", "billing").unwrap(), &rows, false, "express").contains("file says not_affected"));
    }

    #[test]
    fn importing_again_replaces_and_nvd_entries_stay_as_nvd_has_them() {
        let h = home();
        let home = h.path();
        import(home, "p1", "billing.cdx.json", JSON.as_bytes(), "you").unwrap();
        let again = import(home, "p1", "/tmp/x/billing.cdx.json", JSON.as_bytes(), "chat-1").unwrap();
        assert_eq!(again.sbom.file, "billing.cdx.json");
        assert_eq!(list(home, "p1").len(), 1);
        assert_eq!(vulndb::get(home, "CVE-2021-23337").unwrap().affected.len(), 1);

        let file = r#"{"bomFormat":"CycloneDX","specVersion":"1.6","components":[{"bom-ref":"jq","name":"jquery","version":"3.4.1"}],
            "vulnerabilities":[{"id":"CVE-2020-11023","description":"changed","affects":[{"ref":"jq"}]}]}"#;
        let r = import(home, "p1", "front.json", file.as_bytes(), "you").unwrap();
        assert_eq!((r.added, r.known), (0, 1));
        let v = vulndb::get(home, "CVE-2020-11023").unwrap();
        assert_eq!(v.source, "nvd");
        assert!(v.summary.starts_with("In jQuery"));
        assert_eq!(list(home, "p1").len(), 2);

        remove(home, "p1", "front").unwrap();
        assert_eq!(list(home, "p1").len(), 1);
        assert!(remove(home, "p1", "front").is_err());
        assert!(get(home, "p1", "../x").is_err());
        assert!(import(home, "../p", "a.json", file.as_bytes(), "you").is_err());
    }
}
