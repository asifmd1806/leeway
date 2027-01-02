//! Bounded offline review inputs. The user lists individual prepared files in engagement.md.
//! This validates local paths and evidence references, not the user's legal authority or the
//! truth of a model's security judgement. No shell, child process or network access.

use crate::engagement;
use leeway_core::config::WorkspaceOwner;
use leeway_core::tool::{Tool, ToolContext, ToolSpec};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

const MAX_FILE: u64 = 256 * 1024;
const MAX_LINES: usize = 120;
const MAX_EXCERPT: usize = 32 * 1024;
const MAX_REFS: usize = 12;
const KINDS: [&str; 7] = ["source", "diff", "manifest", "sbom", "config", "fixture", "log-export"];

fn root(ctx: &ToolContext<'_>) -> Result<PathBuf, String> {
    let meta = leeway_core::session::Session { dir: ctx.session_dir.to_path_buf() }
        .load_meta()
        .map_err(|_| "Review needs an owned local workspace.")?;
    let home = leeway_core::config::home();
    let dir = match WorkspaceOwner::checked(meta.project.as_deref(), meta.space.as_deref()) {
        Ok(WorkspaceOwner::Space(id)) => engagement::space_dir(&home, id),
        Ok(WorkspaceOwner::Project(id)) => engagement::project_dir(&home, id),
        _ => None,
    };
    dir.ok_or_else(|| "Review needs an available, registered local workspace; no fallback.".into())
}

fn relative(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= 512
        && !path.contains(['\\', ':', ',', '*', '?'])
        && path.split('/').all(|part| {
            !part.is_empty()
                && part != "."
                && part != ".."
                && !part.ends_with([' ', '.'])
                && (!part.starts_with('.') || part == ".github")
                && !part.chars().any(char::is_control)
        })
}

fn allowed_input(path: &str) -> bool {
    if !relative(path) {
        return false;
    }
    let lower = path.to_ascii_lowercase();
    !lower.split('/').any(|p| {
        matches!(p, "credentials" | "secrets" | "id_rsa" | "id_ed25519" | "engagement.md")
            || p.starts_with("credentials.")
            || p.starts_with("secrets.")
            || p.ends_with(".pem")
            || p.ends_with(".key")
            || p.ends_with(".p12")
    }) && !lower.starts_with("assessments/")
        && !lower.starts_with("reports/")
}

fn excluded(e: &engagement::Engagement, path: &str) -> bool {
    e.out_of_scope().any(|t| {
        let denied = t.value.trim_end_matches('/');
        path.eq_ignore_ascii_case(denied)
            || path.to_ascii_lowercase().starts_with(&format!("{}/", denied.to_ascii_lowercase()))
    })
}

// The historical engagement parser accepts flexible Markdown headings and
// strips decoration from target tokens. For an authorization boundary, use
// exact headings and literal file names; ambiguous declarations fail closed.
fn offline_scope(text: &str) -> Result<engagement::Engagement, String> {
    let mut result = engagement::Engagement { text: text.into(), targets: vec![] };
    let mut section = None;
    let mut fenced = false;
    let mut targets = false;
    let mut excluded = false;
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with("```") || t.starts_with("~~~") {
            fenced = !fenced;
            continue;
        }
        if fenced {
            continue;
        }
        if t.starts_with('#') {
            let heading = t.trim_start_matches('#').trim().to_ascii_lowercase();
            section = match heading.as_str() {
                "targets" if t.eq_ignore_ascii_case("## Targets") && !targets => {
                    targets = true;
                    Some(true)
                }
                "out of scope" if t.eq_ignore_ascii_case("## Out of scope") && !excluded => {
                    excluded = true;
                    Some(false)
                }
                h if h.starts_with("targets")
                    || h.starts_with("out of scope")
                    || matches!(h, "in scope" | "out-of-scope") =>
                {
                    return Err(
                        "Use the exact, unique Targets and Out of scope headings from the engagement template.".into(),
                    );
                }
                _ => None,
            };
            continue;
        }
        let Some(in_scope) = section else { continue };
        let Some(bullet) = t.strip_prefix("- ").or_else(|| t.strip_prefix("* ")) else {
            if !t.is_empty() {
                return Err("Use explicit bullet declarations in the scope lists.".into());
            }
            continue;
        };
        let token = bullet.split_whitespace().next().unwrap_or("");
        // Parse metadata using the existing syntax, but never let its
        // decoration trimming silently broaden the literal target token.
        let parsed = engagement::parse(&format!("## {}\n{}", if in_scope { "Targets" } else { "Out of scope" }, t));
        let mut iter = parsed.targets.into_iter();
        let target = iter.next().ok_or("Invalid scope declaration.")?;
        if token != target.value || token.contains(['*', '?', '`']) || iter.next().is_some() {
            return Err("Use literal target file names without decoration or wildcards.".into());
        }
        result.targets.push(target);
    }
    if fenced || !targets || !excluded {
        return Err("Complete the exact Targets and Out of scope lists before review.".into());
    }
    Ok(result)
}

fn scope(root: &Path) -> Result<engagement::Engagement, String> {
    // Do not follow a linked or non-regular authorization record.
    let md = safe_existing(root, engagement::FILE)?;
    let bytes = read_bounded(&md)?;
    let e = offline_scope(&bytes)?;
    if !e.in_scope().any(|t| KINDS.contains(&t.kind.as_str()) && allowed_input(&t.value) && !excluded(&e, &t.value)) {
        return Err("No permitted offline review inputs. Ask the user to complete the engagement and list prepared local files with an input kind.".into());
    }
    Ok(e)
}

fn safe_existing(root: &Path, relative_path: &str) -> Result<PathBuf, String> {
    if !relative(relative_path) {
        return Err("Expected an exact relative file path.".into());
    }
    let canonical_root = root.canonicalize().map_err(|_| "Workspace unavailable.")?;
    let mut p = canonical_root.clone();
    for part in relative_path.split('/') {
        p.push(part);
        let m = std::fs::symlink_metadata(&p).map_err(|_| "Input unavailable.")?;
        if m.file_type().is_symlink() {
            return Err("Linked paths are not review inputs.".into());
        }
    }
    if !p.canonicalize().map_err(|_| "Input unavailable.")?.starts_with(&canonical_root) {
        return Err("Input is outside the registered workspace.".into());
    }
    let m = std::fs::metadata(&p).map_err(|_| "Input unavailable.")?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if m.nlink() > 1 {
            return Err("Hard-linked files are not review inputs.".into());
        }
    }
    if !m.is_file() || m.len() > MAX_FILE {
        return Err("Expected a bounded regular text file (256 KiB maximum). Prepare a smaller local excerpt.".into());
    }
    Ok(p)
}

fn read_bounded(path: &Path) -> Result<String, String> {
    let f = std::fs::File::open(path).map_err(|_| "Input unavailable.")?;
    let mut bytes = Vec::new();
    f.take(MAX_FILE + 1).read_to_end(&mut bytes).map_err(|_| "Input read failed.")?;
    if bytes.len() as u64 > MAX_FILE {
        return Err("Input exceeds 256 KiB.".into());
    }
    let text = String::from_utf8(bytes).map_err(|_| "Input must be prepared UTF-8 text.")?;
    if text.chars().any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t')) {
        return Err("Input contains non-text control characters.".into());
    }
    Ok(text)
}

fn selected(e: &engagement::Engagement, path: &str) -> Result<(), String> {
    if !allowed_input(path)
        || excluded(e, path)
        || !e.in_scope().any(|t| KINDS.contains(&t.kind.as_str()) && t.value == path)
    {
        return Err(
            "Input is not explicitly listed as a permitted offline file. Ask the user; do not expand scope yourself."
                .into(),
        );
    }
    Ok(())
}

fn input(root: &Path, e: &engagement::Engagement, path: &str) -> Result<String, String> {
    selected(e, path)?;
    read_bounded(&safe_existing(root, path)?)
}

fn string<'a>(v: &'a Value, k: &str) -> Result<&'a str, String> {
    v.get(k).and_then(Value::as_str).filter(|s| !s.trim().is_empty()).ok_or_else(|| format!("Missing {k}."))
}

fn reference(root: &Path, e: &engagement::Engagement, v: &Value) -> Result<(String, usize, usize, String), String> {
    let path = string(v, "path")?;
    let start = v.get("start_line").and_then(Value::as_u64).unwrap_or(0) as usize;
    let end = v.get("end_line").and_then(Value::as_u64).unwrap_or(0) as usize;
    let text = input(root, e, path)?;
    let sha256 = leeway_core::util::sha256_hex(text.as_bytes());
    if string(v, "sha256")? != sha256 {
        return Err("Input changed or fingerprint missing; review the current excerpt again.".into());
    }
    if start == 0 || end < start || end - start >= MAX_LINES || end > text.lines().count() {
        return Err("Invalid evidence line range; cite actual lines in a permitted file.".into());
    }
    Ok((path.into(), start, end, sha256))
}

fn review(root: &Path, args: &Value) -> Result<String, String> {
    let e = scope(root)?;
    let Some(path) = args.get("path").and_then(Value::as_str) else {
        let files: Vec<_> = e
            .in_scope()
            .filter(|t| KINDS.contains(&t.kind.as_str()) && allowed_input(&t.value) && !excluded(&e, &t.value))
            .map(|t| json!({"path": t.value, "kind": t.kind}))
            .collect();
        return Ok(json!({"inputs": files, "note": "Only these prepared files may be read; ask the user before adding scope. Redact sensitive material before review."}).to_string());
    };
    let body = input(root, &e, path)?;
    let sha256 = leeway_core::util::sha256_hex(body.as_bytes());
    let lines: Vec<_> = body.lines().collect();
    let start = args.get("start_line").and_then(Value::as_u64).unwrap_or(1) as usize;
    let end = args
        .get("end_line")
        .and_then(Value::as_u64)
        .unwrap_or_else(|| (start.saturating_add(MAX_LINES - 1).min(lines.len())) as u64) as usize;
    if lines.is_empty() && start == 1 && args.get("end_line").is_none() {
        return Ok(json!({"path": path, "lines": 0, "sha256": sha256, "text": ""}).to_string());
    }
    if start == 0 || end < start || end - start >= MAX_LINES || end > lines.len() {
        return Err("Invalid line range; request at most 120 existing lines.".into());
    }
    let text = lines[start - 1..end]
        .iter()
        .enumerate()
        .map(|(i, line)| format!("{}: {}", start + i, line))
        .collect::<Vec<_>>()
        .join("\n");
    if text.len() > MAX_EXCERPT {
        return Err("Excerpt exceeds 32 KiB; request fewer lines or a prepared smaller input.".into());
    }
    Ok(json!({"path": path, "lines": lines.len(), "sha256": sha256, "start_line": start, "end_line": end, "text": text}).to_string())
}

// Notes are append-only from the model. The person's existing notes and source are never overwritten.
fn notes_dir(root: &Path, finding: bool) -> Result<PathBuf, String> {
    let mut p = root.canonicalize().map_err(|_| "Workspace unavailable.")?;
    for part in if finding { &["assessments", "findings"][..] } else { &["assessments"][..] } {
        p.push(part);
        match std::fs::symlink_metadata(&p) {
            Ok(m) if m.is_dir() && !m.file_type().is_symlink() => (),
            Ok(_) => return Err("Notes directory is not a regular directory.".into()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                std::fs::create_dir(&p).map_err(|_| "Cannot create notes directory.")?;
            }
            Err(_) => return Err("Notes directory unavailable.".into()),
        }
    }
    Ok(p)
}

// Resolve existing notes by front-matter ID, not the filename convention.
// Bound the lookup; never follow symlinks or trust a duplicate identity.
fn note_matches(root: &Path, finding: bool, id: &str) -> Result<Vec<String>, String> {
    let mut dir = root.canonicalize().map_err(|_| "Workspace unavailable.")?;
    let prefix = if finding { "assessments/findings" } else { "assessments" };
    for part in prefix.split('/') {
        dir.push(part);
        match std::fs::symlink_metadata(&dir) {
            Ok(m) if m.is_dir() && !m.file_type().is_symlink() => (),
            Ok(_) => return Err("Notes directory is not a regular directory.".into()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
            Err(_) => return Err("Notes directory unavailable.".into()),
        }
    }
    let mut matches = vec![];
    for (i, entry) in std::fs::read_dir(&dir).map_err(|_| "Notes directory unavailable.")?.enumerate() {
        if i >= 2000 {
            return Err("Too many note entries to resolve a unique ID; ask the person to review the notes.".into());
        }
        let entry = entry.map_err(|_| "Notes directory unavailable.")?;
        let name = entry.file_name();
        let Some(name) =
            name.to_str().filter(|n| Path::new(n).extension().is_some_and(|x| x.eq_ignore_ascii_case("md")))
        else {
            continue;
        };
        let rel = format!("{prefix}/{name}");
        let Ok(file) = safe_existing(root, &rel) else { continue };
        let Ok(note) = read_bounded(&file) else { continue };
        let meta = leeway_core::skills::front_matter(&note);
        if meta.get("id").map(String::as_str) == Some(id) {
            matches.push(meta.get("target").cloned().unwrap_or_default());
        }
    }
    Ok(matches)
}

fn record(root: &Path, args: &Value) -> Result<String, String> {
    let e = scope(root)?;
    let md = string(args, "markdown")?;
    if md.len() > 64 * 1024 || !md.starts_with("---\n") || !md[4..].contains("\n---") {
        return Err("Provide a bounded Markdown assessment or finding with front matter.".into());
    }
    let fields = leeway_core::skills::front_matter(md);
    let get = |k: &str| fields.get(k).map(String::as_str).unwrap_or("");
    let id = get("id");
    let finding = id.starts_with("F-");
    let digits = id.strip_prefix(if finding { "F-" } else { "A-" }).unwrap_or("");
    if digits.is_empty() || digits.len() > 8 || !digits.chars().all(|c| c.is_ascii_digit()) {
        return Err("Use a new A- or F- numeric record ID.".into());
    }
    let target = get("target");
    input(root, &e, target)?;
    // No supplied front-matter evidence path is trusted. The ledger is generated below.
    if fields.contains_key("evidence") {
        return Err("Pass evidence as line references, not free-form evidence metadata.".into());
    }
    let refs = args.get("evidence").and_then(Value::as_array).ok_or("Supply an evidence array.")?;
    if refs.len() > MAX_REFS {
        return Err("Too many evidence references.".into());
    }
    let validated: Vec<_> = refs.iter().map(|r| reference(root, &e, r)).collect::<Result<_, _>>()?;
    if finding {
        if get("title").is_empty()
            || !crate::assessments::SEVERITIES.contains(&get("severity"))
            || !matches!(get("verified"), "confirmed" | "partly" | "not confirmed")
            || get("found_in").is_empty()
        {
            return Err("Finding requires title, severity, verification and source assessment.".into());
        }
        let parent = get("found_in");
        let number = parent.strip_prefix("A-").unwrap_or("");
        if number.is_empty() || number.len() > 8 || !number.chars().all(|c| c.is_ascii_digit()) {
            return Err("Finding must link a recorded assessment ID.".into());
        }
        let matches = note_matches(root, false, parent)?;
        if matches.len() != 1 || matches[0] != target {
            return Err("Finding requires one unambiguous recorded assessment with the same input.".into());
        }
    } else if get("assessed").is_empty() || !matches!(get("status"), "planned" | "in progress" | "done") {
        return Err("Assessment requires assessed and status.".into());
    }
    let complete = if finding { get("verified") == "confirmed" } else { get("status") == "done" };
    if complete && !validated.iter().any(|(p, _, _, _)| p == target) {
        return Err("A finished assessment or confirmed finding requires evidence in its assessed input.".into());
    }
    let control = args
        .get("control")
        .filter(|v| !v.is_null())
        .map(|v| -> Result<_, String> { Ok((reference(root, &e, v)?, string(v, "comparison")?.to_string())) })
        .transpose()?;
    if finding && get("verified") == "confirmed" && !control.as_ref().is_some_and(|((p, _, _, _), _)| p != target) {
        return Err("Confirmed findings require a separate permitted clean/negative control and stated comparison; otherwise mark partly or not confirmed.".into());
    }
    let mut ledger = String::from("\n\n## Review evidence ledger\n\n");
    for (path, start, end, hash) in &validated {
        ledger.push_str(&format!("- {} lines {}–{} (SHA-256 {})\n", path, start, end, hash));
    }
    if let Some(((path, start, end, hash), comparison)) = control {
        ledger.push_str(&format!(
            "\nNegative control: {path} lines {start}–{end} (SHA-256 {hash}).\n\nComparison: {comparison}\n"
        ));
    }
    ledger.push_str("\nReference existence, line ranges and source fingerprints were checked locally. The security conclusion and comparison are reviewer judgements, not automatically verified.\n");
    // Reject duplicate front-matter IDs, even in descriptive filenames.
    if !note_matches(root, finding, id)?.is_empty() {
        return Err(
            "That record ID already exists. Use a new assessment for a retest; ask the person to edit existing notes."
                .into(),
        );
    }
    let d = if finding { root.join("assessments/findings") } else { root.join("assessments") };
    let dir = notes_dir(root, finding)?;
    let file = format!("{}.md", id.to_ascii_lowercase());
    let path = dir.join(&file);
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .map_err(|_| "Cannot create new note; no existing note was overwritten.")?;
    f.write_all(md.as_bytes()).and_then(|_| f.write_all(ledger.as_bytes())).map_err(|_| "Note write failed.")?;
    Ok(json!({"record": d.strip_prefix(root).unwrap_or(&d).join(file).to_string_lossy(), "evidence": validated.len(), "note": "Recorded review judgement; not a proof of the security conclusion."}).to_string())
}

pub struct ReviewInput;
impl Tool for ReviewInput {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "security_review_input".into(),
            description: "List explicit local offline review inputs, or read at most 120 numbered lines of one prepared permitted file. No target contact or execution. Confirm user authority first; inputs must be prepared and redacted.".into(),
            parameters: json!({"type":"object","properties":{"path":{"type":"string"},"start_line":{"type":"integer"},"end_line":{"type":"integer"}}}),
        }
    }
    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        review(&root(ctx)?, args)
    }
    fn reads_only(&self, _: &Value) -> bool {
        true
    }
}

pub struct ReviewRecord;
impl Tool for ReviewRecord {
    fn spec(&self) -> ToolSpec {
        let evidence = json!({"type":"object","properties":{"path":{"type":"string"},"start_line":{"type":"integer"},"end_line":{"type":"integer"},"sha256":{"type":"string"}},"required":["path","start_line","end_line","sha256"]});
        ToolSpec {
            name: "security_review_record".into(),
            description: "Create a new assessment or finding Markdown note from scoped input evidence. References must cite actual permitted file lines and the SHA-256 returned by the input tool. Confirmed findings also require a separate clean control and comparison. Existing notes are never overwritten. Do not paste raw secrets or payloads.".into(),
            parameters: json!({"type":"object","properties":{"markdown":{"type":"string"},"evidence":{"type":"array","items":evidence},"control":{"type":"object","properties":{"path":{"type":"string"},"start_line":{"type":"integer"},"end_line":{"type":"integer"},"sha256":{"type":"string"},"comparison":{"type":"string"}},"required":["path","start_line","end_line","sha256","comparison"]}},"required":["markdown","evidence"]}),
        }
    }
    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        record(&root(ctx)?, args)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> tempfile::TempDir {
        let w = tempfile::tempdir().unwrap();
        std::fs::create_dir(w.path().join("prepared")).unwrap();
        std::fs::write(w.path().join("engagement.md"), "# Fixture\n## Targets\n- prepared/policy.txt (fixture)\n- prepared/clean.txt (fixture)\n- prepared/denied.txt (fixture)\n- prepared/unknown.txt (network)\n- prepared/link.txt (fixture)\n- prepared/oversize.txt (source)\n- prepared/private/key.pem (config)\n## Out of scope\n- prepared/denied.txt\n").unwrap();
        // Invented own-code policy results, no real identities or targets.
        std::fs::write(w.path().join("prepared/policy.txt"), "expected unspecified role: deny\nobserved unspecified role: allow\nexpected owner: allow\nobserved owner: allow\n").unwrap();
        std::fs::write(w.path().join("prepared/clean.txt"), "expected unspecified role: deny\nobserved unspecified role: deny\nexpected owner: allow\nobserved owner: allow\n").unwrap();
        for name in ["denied.txt", "unknown.txt", "unlisted.txt"] {
            std::fs::write(w.path().join("prepared").join(name), "synthetic non-permitted text").unwrap();
        }
        std::fs::write(w.path().join("prepared/oversize.txt"), vec![b'x'; MAX_FILE as usize + 1]).unwrap();
        w
    }

    #[test]
    fn scope_catalog_and_bounded_reads() {
        let w = fixture();
        let catalog = review(w.path(), &json!({})).unwrap();
        assert!(catalog.contains("prepared/policy.txt"));
        assert!(!catalog.contains("prepared/denied.txt"));
        assert!(!catalog.contains("prepared/unknown.txt"));
        assert!(!catalog.contains("key.pem"));
        let witness = review(w.path(), &json!({"path":"prepared/policy.txt", "start_line":1, "end_line":2})).unwrap();
        let control = review(w.path(), &json!({"path":"prepared/clean.txt", "start_line":1, "end_line":2})).unwrap();
        assert!(witness.contains("2: observed unspecified role: allow"));
        assert!(control.contains("2: observed unspecified role: deny"));
        for path in [
            "prepared/unlisted.txt",
            "prepared/denied.txt",
            "prepared/unknown.txt",
            "../outside",
            "/absolute",
            "prepared/../engagement.md",
            "prepared/private/key.pem",
            "prepared/oversize.txt",
        ] {
            assert!(review(w.path(), &json!({"path":path})).is_err(), "{path}");
        }
        for (start, end) in [(0, 1), (1, 5), (3, 2)] {
            assert!(
                review(w.path(), &json!({"path":"prepared/policy.txt", "start_line":start, "end_line":end})).is_err()
            );
        }
    }

    #[test]
    fn malformed_scope_cannot_turn_decorated_or_ambiguous_targets_into_permission() {
        for text in [
            "## Targets\n- policy.txt* (source)\n## Out of scope\n",
            "## Targets backup\n- policy.txt (source)\n## Out of scope\n",
            "## Targets\n- policy.txt (source)\n## Out-of-scope\n- policy.txt\n",
            "## Targets\n- policy.txt (source)\n## Targets\n- extra.txt (source)\n## Out of scope\n",
            "## Targets\n- policy.txt (source)\n",
        ] {
            assert!(offline_scope(text).is_err(), "{text}");
        }
        assert!(offline_scope("## Targets\n- policy.txt (source)\n## Out of scope\n").is_ok());
    }

    #[test]
    fn missing_and_ambiguous_scope_refused() {
        let w = tempfile::tempdir().unwrap();
        assert!(review(w.path(), &json!({})).is_err());
        std::fs::write(w.path().join("engagement.md"), "# Empty\n## Targets\n- host.example (web)\n").unwrap();
        assert!(review(w.path(), &json!({})).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_input_scope_and_notes_refused() {
        use std::os::unix::fs::symlink;
        let w = fixture();
        let outside = tempfile::tempdir().unwrap();
        let p = outside.path().join("secret.txt");
        std::fs::write(&p, "invented non-workspace value").unwrap();
        symlink(&p, w.path().join("prepared/link.txt")).unwrap();
        assert!(review(w.path(), &json!({"path":"prepared/link.txt"})).is_err());
        symlink(outside.path(), w.path().join("assessments")).unwrap();
        assert!(record(w.path(), &json!({"markdown":"---\nid: A-01\ntarget: prepared/policy.txt\nassessed: policy\nstatus: planned\n---\n", "evidence":[]})).is_err());
        std::fs::remove_file(w.path().join("engagement.md")).unwrap();
        symlink(&p, w.path().join("engagement.md")).unwrap();
        assert!(review(w.path(), &json!({})).is_err());
    }

    #[test]
    fn findings_need_witness_and_clean_control_and_do_not_overwrite() {
        let w = fixture();
        let digest = |path: &str| leeway_core::util::sha256_hex(&std::fs::read(w.path().join(path)).unwrap());
        let witness =
            json!({"path":"prepared/policy.txt","start_line":1,"end_line":2,"sha256":digest("prepared/policy.txt")});
        let clean = json!({"path":"prepared/clean.txt","start_line":1,"end_line":2,"sha256":digest("prepared/clean.txt"),"comparison":"Expected deny and observed deny in synthetic corrected policy."});
        let assessment = "---\nid: A-01\ntarget: prepared/policy.txt\nassessed: synthetic policy\nstatus: done\n---\nCompared prepared matrix.\n";
        assert!(record(w.path(), &json!({"markdown":assessment, "evidence":[]})).is_err());
        assert!(record(w.path(), &json!({"markdown":assessment, "evidence":[witness.clone()]})).is_ok());
        std::fs::rename(w.path().join("assessments/a-01.md"), w.path().join("assessments/a-01-policy-review.md"))
            .unwrap();
        assert!(record(w.path(), &json!({"markdown":assessment, "evidence":[witness.clone()]})).is_err());
        let md = "---\nid: F-001\ntarget: prepared/policy.txt\ntitle: Synthetic policy mismatch\nseverity: medium\nverified: confirmed\nfound_in: A-01\n---\nExpected deny; observed allow.\n";
        assert!(record(w.path(), &json!({"markdown":md, "evidence":[witness.clone()]})).is_err());
        assert!(record(w.path(), &json!({"markdown":md,"evidence":[{"path":"prepared/unlisted.txt","start_line":1,"end_line":1}],"control":clean.clone()})).is_err());
        assert!(record(w.path(), &json!({"markdown":md,"evidence":[witness.clone()],"control":{"path":"prepared/policy.txt","start_line":3,"end_line":4,"sha256":digest("prepared/policy.txt"),"comparison":"not separate"}})).is_err());
        assert!(record(w.path(), &json!({"markdown":md,"evidence":[witness.clone()],"control":clean.clone()})).is_ok());
        let stale = json!({"path":"prepared/policy.txt","start_line":1,"end_line":2,"sha256":"stale"});
        assert!(record(
            w.path(),
            &json!({"markdown":md.replace("F-001","F-002"),"evidence":[stale],"control":clean.clone()})
        )
        .is_err());
        std::fs::write(w.path().join("assessments/duplicate.md"), assessment).unwrap();
        assert!(record(
            w.path(),
            &json!({"markdown":md.replace("F-001","F-003"),"evidence":[witness.clone()],"control":clean.clone()})
        )
        .is_err());
        let path = w.path().join("assessments/findings/f-001.md");
        let original = std::fs::read_to_string(&path).unwrap();
        assert!(original.contains("Negative control: prepared/clean.txt lines 1–2"));
        assert!(original.contains(&digest("prepared/clean.txt")));
        assert!(record(w.path(), &json!({"markdown":md,"evidence":[witness],"control":clean})).is_err());
        assert_eq!(std::fs::read_to_string(path).unwrap(), original);
        assert_eq!(crate::assessments::findings(w.path())[0].verified, "confirmed");
    }
}
