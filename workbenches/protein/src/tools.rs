//! The Protein workbench's tools, its jobs file and the services it calls.

use crate::structure::{describe, plddt_scale, read_structure, summary};
use leeway_core::tool::{Tool, ToolContext, ToolSpec};
use leeway_core::util::now;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The public ESMFold service turns longer sequences away.
pub const MAX_FOLD: usize = 400;
const AMINO: &str = "ACDEFGHIKLMNPQRSTVWY";
const USER_AGENT: &str = concat!("leeway-protein-workbench/", env!("CARGO_PKG_VERSION"));
/// Larger answers are cut off; the biggest mmCIF files in the PDB are a few hundred megabytes.
const MAX_BODY: u64 = 512 * 1024 * 1024;

/// Where the services are. [`Services::from_env`] reads `LEEWAY_ESMFOLD_URL`, `LEEWAY_RCSB_URL`, `LEEWAY_AFDB_URL`
/// and `LEEWAY_UNIPROT_URL`, falling back to the public ones.
#[derive(Clone, Debug)]
pub struct Services {
    pub esmfold: String,
    pub rcsb: String,
    pub afdb: String,
    pub uniprot: String,
}

impl Services {
    pub fn from_env() -> Services {
        let get = |k: &str, d: &str| std::env::var(k).ok().filter(|v| !v.trim().is_empty()).unwrap_or_else(|| d.into());
        Services {
            esmfold: get("LEEWAY_ESMFOLD_URL", "https://api.esmatlas.com/foldSequence/v1/pdb/"),
            rcsb: get("LEEWAY_RCSB_URL", "https://files.rcsb.org/download/"),
            afdb: get("LEEWAY_AFDB_URL", "https://alphafold.ebi.ac.uk/api/prediction/"),
            uniprot: get("LEEWAY_UNIPROT_URL", "https://rest.uniprot.org/uniprotkb/"),
        }
    }
}

// ---- jobs ---------------------------------------------------------------------------------------------------------

/// One thing a tool did, for the Jobs panel. The file is the same `jobs.json` the earlier workbench wrote.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Job {
    pub id: String,
    pub kind: String,
    pub title: String,
    /// `running`, `done` or `failed`.
    pub status: String,
    pub started: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub finished: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Relative to the working folder.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub residues: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mean_plddt: Option<f64>,
}

fn jobs_file(session: &Path) -> PathBuf {
    leeway_workbench::state_dir(session, crate::NAME).join("jobs.json")
}

/// The session's jobs, oldest first.
pub fn load_jobs(session: &Path) -> Vec<Job> {
    let Ok(text) = std::fs::read_to_string(jobs_file(session)) else { return vec![] };
    serde_json::from_str::<Value>(&text)
        .ok()
        .and_then(|v| v.get("jobs").cloned())
        .and_then(|j| serde_json::from_value(j).ok())
        .unwrap_or_default()
}

fn save_jobs(session: &Path, mut jobs: Vec<Job>) {
    let p = jobs_file(session);
    let Some(dir) = p.parent() else { return };
    if std::fs::create_dir_all(dir).is_err() {
        return;
    }
    let keep = jobs.len().saturating_sub(200);
    jobs.drain(..keep);
    let tmp = p.with_extension(format!("{}.tmp", std::process::id()));
    if let Ok(text) = serde_json::to_string_pretty(&json!({ "jobs": jobs })) {
        if std::fs::write(&tmp, text).is_ok() {
            let _ = std::fs::rename(&tmp, &p);
        }
    }
}

/// A job row written as running when it starts, so the panel shows it, and again when it ends.
struct Running<'a> {
    session: Option<&'a Path>,
    row: Job,
}

impl<'a> Running<'a> {
    fn start(session: Option<&'a Path>, kind: &str, title: String) -> Running<'a> {
        let started = now();
        let row = Job {
            id: format!("{}-{}", (started * 1000.0) as u64, std::process::id()),
            kind: kind.into(),
            title,
            status: "running".into(),
            started,
            ..Job::default()
        };
        let r = Running { session, row };
        r.write();
        r
    }

    fn write(&self) {
        let Some(s) = self.session else { return };
        let mut jobs: Vec<Job> = load_jobs(s).into_iter().filter(|j| j.id != self.row.id).collect();
        jobs.push(self.row.clone());
        save_jobs(s, jobs);
    }

    /// Records how `work` ended and passes its result on.
    fn run<T>(mut self, work: impl FnOnce(&mut Job) -> Result<T, String>) -> Result<T, String> {
        let out = work(&mut self.row);
        self.row.finished = Some(now());
        match &out {
            Ok(_) => self.row.status = "done".into(),
            Err(e) => {
                self.row.status = "failed".into();
                self.row.error = Some(e.clone());
            }
        }
        self.write();
        out
    }
}

// ---- network ------------------------------------------------------------------------------------------------------

fn agent(url: &str, timeout_s: u64) -> ureq::Agent {
    let local = ["http://127.0.0.1", "http://localhost", "http://[::1]"].iter().any(|p| url.starts_with(p));
    if local {
        ureq::AgentBuilder::new().timeout(Duration::from_secs(timeout_s)).build()
    } else {
        leeway_providers::http::agent_for(url, Some(timeout_s), None)
    }
}

fn read_body(r: ureq::Response) -> Result<String, String> {
    let mut bytes = vec![];
    r.into_reader().take(MAX_BODY).read_to_end(&mut bytes).map_err(|e| format!("the answer broke off: {e}"))?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

fn answer(url: &str, r: Result<ureq::Response, ureq::Error>) -> Result<String, String> {
    match r {
        Ok(r) => read_body(r),
        Err(ureq::Error::Status(code, r)) => {
            let body: String = read_body(r).unwrap_or_default().chars().take(300).collect();
            let body = body.trim();
            Err(if body.is_empty() { format!("{url} answered {code}") } else { format!("{url} answered {code}: {body}") })
        }
        Err(ureq::Error::Transport(t)) => Err(format!("could not reach {url}: {t}")),
    }
}

fn get(url: &str, timeout_s: u64) -> Result<String, String> {
    answer(url, agent(url, timeout_s).get(url).set("User-Agent", USER_AGENT).call())
}

fn post(url: &str, body: &str, timeout_s: u64) -> Result<String, String> {
    let req = agent(url, timeout_s).post(url).set("User-Agent", USER_AGENT).set("Content-Type", "text/plain");
    answer(url, req.send_string(body))
}

// ---- structure files ----------------------------------------------------------------------------------------------

const META: &str = ".leeway-structures.json";

/// What is known about the structures in `structures/`: where each came from and what its B-factors mean.
pub fn structure_meta(workdir: &Path) -> Map<String, Value> {
    std::fs::read_to_string(workdir.join("structures").join(META))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn remember(workdir: &Path, rel: &str, source: &str, confidence: &str, title: &str) {
    let mut m = structure_meta(workdir);
    let name = Path::new(rel).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    m.insert(name, json!({"source": source, "confidence": confidence, "title": title, "at": now()}));
    if let Ok(text) = serde_json::to_string_pretty(&m) {
        let _ = std::fs::write(workdir.join("structures").join(META), text);
    }
}

/// A name safe to use as a file name: runs of other characters become `_`.
fn safe_name(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-') {
            out.push(c);
        } else if !out.ends_with('_') {
            out.push('_');
        }
    }
    let out = out.trim_matches(|c| c == '.' || c == '_');
    if out.is_empty() {
        "structure".into()
    } else {
        out.into()
    }
}

/// Writes `structures/NAME` in the working folder and returns that relative path.
fn write_structure(workdir: &Path, name: &str, text: &str) -> Result<String, String> {
    let dir = workdir.join("structures");
    std::fs::create_dir_all(&dir).map_err(|e| format!("could not make {}: {e}", dir.display()))?;
    let name = safe_name(name);
    std::fs::write(dir.join(&name), text).map_err(|e| format!("could not write structures/{name}: {e}"))?;
    Ok(format!("structures/{name}"))
}

// ---- the tools ----------------------------------------------------------------------------------------------------

/// The sequence without FASTA headers, spaces, digits and stop marks, or why it can't be folded.
pub fn clean_sequence(raw: &str) -> Result<String, String> {
    let seq: String = raw
        .lines()
        .filter(|l| !l.starts_with('>'))
        .flat_map(str::chars)
        .filter(|c| !c.is_whitespace() && !c.is_ascii_digit() && *c != '*')
        .collect::<String>()
        .to_uppercase();
    let mut bad: Vec<char> = seq.chars().filter(|c| !AMINO.contains(*c)).collect();
    bad.sort_unstable();
    bad.dedup();
    if !bad.is_empty() {
        return Err(format!(
            "the sequence has letters that are not standard amino acids: {}",
            bad.into_iter().collect::<String>()
        ));
    }
    let n = seq.chars().count();
    if n < 10 {
        return Err("the sequence is shorter than 10 residues".into());
    }
    if n > MAX_FOLD {
        return Err(format!("the sequence is {n} residues; the public ESMFold service folds up to {MAX_FOLD}"));
    }
    Ok(seq)
}

fn arg<'a>(args: &'a Value, key: &str) -> &'a str {
    args.get(key).and_then(Value::as_str).map(str::trim).unwrap_or("")
}

fn session_of<'a>(ctx: &ToolContext<'a>) -> Option<&'a Path> {
    Some(ctx.session_dir).filter(|p| !p.as_os_str().is_empty())
}

/// `protein_fold`.
pub fn fold(args: &Value, workdir: &Path, session: Option<&Path>, svc: &Services) -> Result<String, String> {
    let seq = clean_sequence(args.get("sequence").and_then(Value::as_str).unwrap_or(""))?;
    let name = Some(arg(args, "name").to_string()).filter(|n| !n.is_empty()).unwrap_or_else(|| {
        let (y, mo, d, h, mi, s) = leeway_core::util::civil(now() as u64);
        format!("esmfold-{y:04}{mo:02}{d:02}-{h:02}{mi:02}{s:02}")
    });
    let job = Running::start(session, "fold", format!("Fold {name} ({} aa)", seq.len()));
    let (path, s) = job.run(|row| {
        let pdb = post(&svc.esmfold, &seq, 180)?;
        let atoms = plddt_scale(crate::structure::parse_pdb(&pdb), "plddt");
        if atoms.is_empty() {
            return Err("ESMFold answered without a structure".into());
        }
        let file = if name.ends_with(".pdb") { name.clone() } else { format!("{name}.pdb") };
        let path = write_structure(workdir, &file, &pdb)?;
        remember(workdir, &path, "ESMFold", "plddt", &name);
        let s = summary(&atoms, "plddt");
        row.path = Some(path.clone());
        row.residues = Some(s.residues);
        row.mean_plddt = s.mean_plddt;
        Ok((path, s))
    })?;
    Ok(describe(&path, &s) + "\nThe structure is in the workbench's Structure panel.")
}

fn is_pdb_id(s: &str) -> bool {
    s.len() == 4 && s.starts_with(|c: char| c.is_ascii_digit()) && s.chars().all(|c| c.is_ascii_alphanumeric())
}

fn is_accession(s: &str) -> bool {
    (6..=10).contains(&s.len()) && s.chars().all(|c| c.is_ascii_alphanumeric())
}

/// `protein_fetch`.
pub fn fetch(args: &Value, workdir: &Path, session: Option<&Path>, svc: &Services) -> Result<String, String> {
    let ident = arg(args, "id");
    if is_pdb_id(ident) {
        let id = ident.to_uppercase();
        let job = Running::start(session, "fetch", format!("Fetch PDB {id}"));
        let (path, s) = job.run(|row| {
            let (text, ext) = match get(&format!("{}{id}.pdb", svc.rcsb), 60) {
                Ok(t) => (t, "pdb"),
                Err(_) => (get(&format!("{}{id}.cif", svc.rcsb), 60)?, "cif"),
            };
            let path = write_structure(workdir, &format!("{id}.{ext}"), &text)?;
            remember(workdir, &path, "RCSB PDB", "bfactor", &format!("PDB {id}"));
            let atoms = read_structure(&workdir.join(&path)).map_err(|e| e.to_string())?;
            let s = summary(&atoms, "bfactor");
            row.path = Some(path.clone());
            row.residues = Some(s.residues);
            Ok((path, s))
        })?;
        return Ok(describe(&path, &s) + "\nAn experimental structure: its B-factors are not confidence scores.");
    }
    if is_accession(ident) {
        let acc = ident.to_uppercase();
        let job = Running::start(session, "fetch", format!("Fetch AlphaFold model of {acc}"));
        let (path, s) = job.run(|row| {
            let entries: Value = serde_json::from_str(&get(&format!("{}{acc}", svc.afdb), 60)?)
                .map_err(|e| format!("AlphaFold DB's answer for {acc} was not JSON: {e}"))?;
            let Some(e0) = entries.as_array().and_then(|a| a.first()) else {
                return Err(format!("AlphaFold DB has no model for {acc}"));
            };
            let field = |k: &str| e0.get(k).and_then(Value::as_str).filter(|s| !s.is_empty());
            let Some(url) = field("pdbUrl").or_else(|| field("cifUrl")) else {
                return Err(format!("AlphaFold DB's entry for {acc} has no file"));
            };
            let text = get(url, 120)?;
            let ext = if url.ends_with(".pdb") { "pdb" } else { "cif" };
            let path = write_structure(workdir, &format!("AF-{acc}.{ext}"), &text)?;
            remember(workdir, &path, "AlphaFold DB", "plddt", field("uniprotDescription").unwrap_or(&acc));
            let atoms = read_structure(&workdir.join(&path)).map_err(|e| e.to_string())?;
            let s = summary(&plddt_scale(atoms, "plddt"), "plddt");
            row.path = Some(path.clone());
            row.residues = Some(s.residues);
            row.mean_plddt = s.mean_plddt;
            Ok((path, s))
        })?;
        return Ok(describe(&path, &s));
    }
    Err("give a four-character PDB id (such as 1CRN) or a UniProt accession (such as P69905)".into())
}

/// `protein_info`.
pub fn info(args: &Value, session: Option<&Path>, svc: &Services) -> Result<String, String> {
    let acc = arg(args, "accession").to_uppercase();
    if !is_accession(&acc) {
        return Err("give a UniProt accession, such as P69905".into());
    }
    let job = Running::start(session, "info", format!("Look up {acc} in UniProt"));
    let (name, org, seq, genes) = job.run(|row| {
        let d: Value = serde_json::from_str(&get(&format!("{}{acc}.json", svc.uniprot), 60)?)
            .map_err(|e| format!("UniProt's answer for {acc} was not JSON: {e}"))?;
        let desc = &d["proteinDescription"];
        let name = desc["recommendedName"]["fullName"]["value"]
            .as_str()
            .or_else(|| desc["submissionNames"].as_array().and_then(|a| a.first()).and_then(|n| n["fullName"]["value"].as_str()))
            .unwrap_or(&acc)
            .to_string();
        let org = d["organism"]["scientificName"].as_str().unwrap_or("?").to_string();
        let seq = d["sequence"]["value"].as_str().unwrap_or("").to_string();
        let genes: Vec<&str> = d["genes"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|g| g["geneName"]["value"].as_str())
            .collect();
        row.residues = Some(seq.len());
        Ok((name, org, seq, genes.join(", ")))
    })?;
    let mut out = vec![format!("{acc}: {name}"), format!("organism: {org}"), format!("length: {}", seq.len())];
    if !genes.is_empty() {
        out.push(format!("genes: {genes}"));
    }
    out.push(format!("sequence:\n{seq}"));
    Ok(out.join("\n"))
}

/// `protein_analyze`.
pub fn analyze(args: &Value, workdir: &Path) -> Result<String, String> {
    let given = arg(args, "path");
    let p = workdir.join(given);
    if given.is_empty() || !p.is_file() {
        return Err(format!("no structure file at {given:?}"));
    }
    let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let meta = structure_meta(workdir);
    let known = meta.get(&name).and_then(|m| m["confidence"].as_str()).filter(|s| !s.is_empty()).map(str::to_string);
    let confidence = Some(arg(args, "confidence").to_string()).filter(|s| !s.is_empty()).or(known).unwrap_or_else(|| "bfactor".into());
    let atoms = plddt_scale(read_structure(&p).map_err(|e| format!("could not read {given}: {e}"))?, &confidence);
    if atoms.is_empty() {
        return Err(format!("{given} has no protein alpha carbons"));
    }
    Ok(describe(given, &summary(&atoms, &confidence)))
}

// ---- the Tool impls -----------------------------------------------------------------------------------------------

fn spec(name: &str, description: &str, parameters: Value) -> ToolSpec {
    ToolSpec { name: name.into(), description: description.into(), parameters }
}

pub struct Fold;
pub struct Fetch;
pub struct Info;
pub struct Analyze;

impl Tool for Fold {
    fn spec(&self) -> ToolSpec {
        spec(
            "protein_fold",
            "Predict a protein's structure from its sequence with ESMFold (Meta's public ESM Atlas service; single sequence, \
             no MSA, up to 400 residues, usually under a minute). Writes structures/NAME.pdb in the working folder and shows it \
             in the Structure panel. pLDDT (0-100) is the model's per-residue confidence: above 90 high, 70-90 good, below 70 \
             unsure, below 50 usually disordered.",
            json!({
                "type": "object",
                "properties": {
                    "sequence": {"type": "string", "description": "Amino-acid sequence, one-letter codes; FASTA headers and spaces are dropped."},
                    "name": {"type": "string", "description": "File name for the structure, without extension."}
                },
                "required": ["sequence"]
            }),
        )
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        fold(args, ctx.workdir, session_of(ctx), &Services::from_env())
    }
}

impl Tool for Fetch {
    fn spec(&self) -> ToolSpec {
        spec(
            "protein_fetch",
            "Download a structure into structures/: a four-character PDB id (such as 1CRN) gets the experimental structure \
             from the RCSB PDB; a UniProt accession (such as P69905) gets AlphaFold DB's predicted model.",
            json!({
                "type": "object",
                "properties": {"id": {"type": "string", "description": "PDB id or UniProt accession."}},
                "required": ["id"]
            }),
        )
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        fetch(args, ctx.workdir, session_of(ctx), &Services::from_env())
    }
}

impl Tool for Info {
    fn spec(&self) -> ToolSpec {
        spec(
            "protein_info",
            "Look a protein up in UniProt by accession: its name, organism, genes, length and sequence.",
            json!({
                "type": "object",
                "properties": {"accession": {"type": "string", "description": "UniProt accession, such as P69905."}},
                "required": ["accession"]
            }),
        )
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        info(args, session_of(ctx), &Services::from_env())
    }
}

impl Tool for Analyze {
    fn spec(&self) -> ToolSpec {
        spec(
            "protein_analyze",
            "Summarise a structure file (.pdb or .cif) on this computer: chains, residue count, radius of gyration and, for \
             predicted models, mean pLDDT and the stretches below 70.",
            json!({
                "type": "object",
                "properties": {
                    "path": {"type": "string", "description": "Path to the file, relative to the working folder or absolute."},
                    "confidence": {"type": "string", "enum": ["plddt", "bfactor"], "description": "What the file's B-factor column holds; by default known from where the file came from."}
                },
                "required": ["path"]
            }),
        )
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        analyze(args, ctx.workdir)
    }
}
