//! The Protein workbench: fold sequences with ESMFold, fetch structures from the RCSB PDB and AlphaFold DB, look
//! proteins up in UniProt, and see structures beside the chat.
//!
//! * Tools: `protein_fold`, `protein_fetch`, `protein_info` and `protein_analyze`.
//! * Panels: Structure (the newest structures in `structures/`, drawn in 3D) and Jobs (what this session ran).
//!
//! Structures are written to `structures/` in the working folder. Jobs are kept in the session's folder
//! (`SESSION/workbench/protein/jobs.json`). The services' addresses can be changed with `LEEWAY_ESMFOLD_URL`,
//! `LEEWAY_RCSB_URL`, `LEEWAY_AFDB_URL` and `LEEWAY_UNIPROT_URL`.

pub mod structure;
pub mod tools;

use leeway_core::tool::Tool;
use leeway_workbench::view::{Item, List, Status, Structure, Structures};
use leeway_workbench::{About, Panel, PanelContext, View, ViewKind, Workbench};
use serde_json::Value;
use std::path::Path;
use std::sync::Arc;
use structure::{plddt_scale, read_structure, summary};

pub use tools::{Analyze, Fetch, Fold, Info, Services};

pub const NAME: &str = "protein";

/// The Protein workbench.
pub struct Protein;

impl Workbench for Protein {
    fn about(&self) -> About {
        About::new(NAME, "Protein")
            .description("Fold sequences, fetch structures and look at them")
            .summary(
                "Fold sequences with ESMFold, fetch structures from the PDB and AlphaFold DB, look proteins up in UniProt, \
                 and see structures beside the chat.",
            )
            .version("0.2.0")
            .network(&["api.esmatlas.com", "files.rcsb.org", "alphafold.ebi.ac.uk", "rest.uniprot.org"])
            .starters(&[
                "Fold this sequence and tell me which parts the model is unsure about: ",
                "Fetch PDB 1UBQ and describe its structure.",
                "Get the AlphaFold model for UniProt P69905 and compare it with the experimental structure 2HHB.",
            ])
    }

    fn panels(&self) -> Vec<Panel> {
        vec![Panel::new("structure", "Structure", ViewKind::Structure).left(), Panel::new("jobs", "Jobs", ViewKind::List).poll(3.0)]
    }

    fn tools(&self) -> Vec<Arc<dyn Tool>> {
        vec![Arc::new(Fold), Arc::new(Fetch), Arc::new(Info), Arc::new(Analyze)]
    }

    fn files(&self) -> Vec<(&'static str, &'static str)> {
        vec![
            ("INSTRUCTIONS.md", include_str!("../INSTRUCTIONS.md")),
            ("skills/assess-structure/SKILL.md", include_str!("../skills/assess-structure/SKILL.md")),
        ]
    }

    fn panel(&self, id: &str, ctx: &PanelContext) -> Result<View, String> {
        match id {
            "structure" => Ok(structures_panel(ctx.workdir).into()),
            "jobs" => Ok(jobs_panel(ctx.workdir, ctx.session_dir).into()),
            _ => Err(format!("Protein has no panel {id:?}")),
        }
    }
}

fn round(x: f64, places: i32) -> f64 {
    let f = 10f64.powi(places);
    (x * f).round() / f
}

/// The Structure panel: the twelve newest structure files in `structures/`.
pub fn structures_panel(workdir: &Path) -> Structures {
    let dir = workdir.join("structures");
    let meta = tools::structure_meta(workdir);
    let mut files: Vec<(std::time::SystemTime, String)> = std::fs::read_dir(&dir)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter_map(|e| {
            let n = e.file_name().to_string_lossy().to_string();
            let l = n.to_lowercase();
            let ok = l.ends_with(".pdb") || l.ends_with(".cif") || l.ends_with(".mmcif");
            ok.then(|| (e.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH), n))
        })
        .collect();
    files.sort_by(|a, b| b.cmp(a));
    let mut out = vec![];
    for (_, n) in files.into_iter().take(12) {
        let m = meta.get(&n).cloned().unwrap_or(Value::Null);
        let field = |k: &str| m.get(k).and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string);
        let guess = if n.starts_with("AF-") || n.starts_with("esmfold") { "plddt" } else { "bfactor" };
        let confidence = field("confidence").unwrap_or_else(|| guess.into());
        let p = dir.join(&n);
        let Ok(atoms) = read_structure(&p) else { continue };
        let atoms = plddt_scale(atoms, &confidence);
        if atoms.is_empty() {
            continue;
        }
        out.push(Structure {
            summary: summary(&atoms, &confidence),
            atoms: atoms.into_iter().map(|a| (a.0, a.1, a.2, round(a.3, 2), round(a.4, 2), round(a.5, 2), round(a.6, 1))).collect(),
            path: p.display().to_string(),
            title: field("title").unwrap_or_else(|| n.clone()),
            source: field("source").unwrap_or_else(|| "file".into()),
            confidence,
            name: n,
        });
    }
    Structures {
        structures: out,
        empty: Some(
            "No structures yet. Ask me to fold a sequence or fetch a PDB id or UniProt entry, or put .pdb or .cif files in structures/."
                .into(),
        ),
    }
}

/// The Jobs panel: every job this session ran, newest first.
pub fn jobs_panel(workdir: &Path, session: Option<&Path>) -> List {
    let jobs = session.map(tools::load_jobs).unwrap_or_default();
    let items = jobs
        .iter()
        .rev()
        .map(|j| {
            let mut bits = vec![leeway_workbench::ago(j.started)];
            if let Some(f) = j.finished.filter(|_| j.started > 0.0) {
                bits.push(format!("{:.1} s", f - j.started));
            }
            if let Some(r) = j.residues.filter(|r| *r > 0) {
                bits.push(format!("{r} residues"));
            }
            if let Some(p) = j.mean_plddt {
                bits.push(format!("pLDDT {p:.1}"));
            }
            Item {
                title: if j.title.is_empty() { j.kind.clone() } else { j.title.clone() },
                detail: Some(bits.join(" · ")),
                status: Some(match j.status.as_str() {
                    "done" => Status::Ok,
                    "failed" => Status::Fail,
                    _ => Status::Running,
                }),
                badge: Some(j.kind.clone()).filter(|k| !k.is_empty()),
                body: j.error.clone(),
                path: j.path.as_ref().map(|p| workdir.join(p).display().to_string()),
                ..Item::default()
            }
        })
        .collect();
    List { items, empty: Some("Folds, downloads and look-ups this session runs show here.".into()), ..List::default() }
}
