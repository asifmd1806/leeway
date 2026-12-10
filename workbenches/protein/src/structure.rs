//! Reading structure files: alpha carbons from PDB and mmCIF text, confidence, and a summary.

use leeway_workbench::view::{Atom, StructureSummary};
use std::path::Path;

/// Below this pLDDT a region is usually not to be trusted.
pub const LOW: f64 = 70.0;

fn col(line: &str, a: usize, b: usize) -> &str {
    line.get(a..b.min(line.len())).unwrap_or("")
}

/// Alpha carbons from PDB text, first model only.
pub fn parse_pdb(text: &str) -> Vec<Atom> {
    let mut out = vec![];
    for line in text.lines() {
        let hetatm = line.starts_with("HETATM");
        if line.starts_with("ATOM  ") || hetatm {
            let resn = col(line, 17, 20).trim();
            if col(line, 12, 16).trim() != "CA" || resn == "HOH" {
                continue;
            }
            if hetatm && !["MSE", "SEP", "TPO", "PTR"].contains(&resn) {
                continue;
            }
            if !matches!(col(line, 16, 17), " " | "A" | "") {
                continue; // keep the first alternate location only
            }
            let f = |a, b| col(line, a, b).trim().parse::<f64>();
            let chain = col(line, 21, 22).trim();
            let (Ok(seq), Ok(x), Ok(y), Ok(z)) = (col(line, 22, 26).trim().parse::<i64>(), f(30, 38), f(38, 46), f(46, 54)) else {
                continue;
            };
            let b = if col(line, 60, 66).trim().is_empty() {
                0.0
            } else {
                match f(60, 66) {
                    Ok(b) => b,
                    Err(_) => continue,
                }
            };
            out.push((if chain.is_empty() { "A" } else { chain }.to_string(), seq, resn.to_string(), x, y, z, b));
        } else if line.starts_with("ENDMDL") {
            break;
        }
    }
    out
}

/// Alpha carbons from mmCIF text (the atom_site loop), first model only.
pub fn parse_cif(text: &str) -> Vec<Atom> {
    let mut cols: Vec<String> = vec![];
    let mut rows: Vec<Vec<&str>> = vec![];
    let mut in_loop = false;
    for line in text.lines() {
        let s = line.trim();
        if let Some(rest) = s.strip_prefix("_atom_site.") {
            cols.push(rest.split_whitespace().next().unwrap_or("").to_string());
            in_loop = true;
            continue;
        }
        if in_loop && !cols.is_empty() {
            if s.is_empty() || s.starts_with('#') || s.starts_with("loop_") || s.starts_with('_') {
                if !rows.is_empty() {
                    break;
                }
                continue;
            }
            rows.push(s.split_whitespace().collect());
        }
    }
    let ix = |name: &str| cols.iter().position(|c| c == name);
    let (Some(atom), Some(cx), Some(cy), Some(cz)) = (ix("label_atom_id"), ix("Cartn_x"), ix("Cartn_y"), ix("Cartn_z")) else {
        return vec![];
    };
    let comp = ix("label_comp_id");
    let chain = ix("auth_asym_id").or(ix("label_asym_id")).unwrap_or(0);
    let seq = ix("auth_seq_id").or(ix("label_seq_id")).unwrap_or(0);
    let bcol = ix("B_iso_or_equiv");
    let modelcol = ix("pdbx_PDB_model_num");
    let mut out = vec![];
    let mut model: Option<&str> = None;
    for r in &rows {
        if r.len() < cols.len() {
            continue;
        }
        if let Some(m) = modelcol {
            let first = *model.get_or_insert(r[m]);
            if r[m] != first {
                break;
            }
        }
        if r[atom].trim_matches('"') != "CA" {
            continue;
        }
        let resn = comp.map(|c| r[c]).unwrap_or("UNK");
        if resn == "HOH" {
            continue;
        }
        let num = |i: usize| r[i].parse::<f64>();
        let b = match bcol {
            Some(c) => match num(c) {
                Ok(b) => b,
                Err(_) => continue,
            },
            None => 0.0,
        };
        let (Ok(n), Ok(x), Ok(y), Ok(z)) = (r[seq].parse::<i64>(), num(cx), num(cy), num(cz)) else { continue };
        out.push((r[chain].to_string(), n, resn.to_string(), x, y, z, b));
    }
    out
}

pub fn is_cif(path: &Path) -> bool {
    let n = path.to_string_lossy().to_lowercase();
    n.ends_with(".cif") || n.ends_with(".mmcif")
}

/// The alpha carbons in a structure file.
pub fn read_structure(path: &Path) -> std::io::Result<Vec<Atom>> {
    let text = String::from_utf8_lossy(&std::fs::read(path)?).into_owned();
    Ok(if is_cif(path) { parse_cif(&text) } else { parse_pdb(&text) })
}

fn round(x: f64, places: i32) -> f64 {
    let f = 10f64.powi(places);
    (x * f).round() / f
}

/// pLDDT is 0-100 in AlphaFold DB files and 0-1 in some ESMFold ones; put both on 0-100.
pub fn plddt_scale(atoms: Vec<Atom>, confidence: &str) -> Vec<Atom> {
    if confidence != "plddt" || atoms.is_empty() || atoms.iter().any(|a| a.6 > 1.0) {
        return atoms;
    }
    atoms.into_iter().map(|mut a| {
        a.6 = round(a.6 * 100.0, 1);
        a
    }).collect()
}

/// Stretches of at least `min_len` residues below `cutoff`, as (chain, first, last).
pub fn low_regions(atoms: &[Atom], cutoff: f64, min_len: usize) -> Vec<(String, i64, i64)> {
    let mut out = vec![];
    let mut run: Vec<&Atom> = vec![];
    let close = |run: &[&Atom], out: &mut Vec<(String, i64, i64)>| {
        if run.len() >= min_len {
            out.push((run[0].0.clone(), run[0].1, run[run.len() - 1].1));
        }
    };
    for a in atoms {
        if a.6 < cutoff {
            if let Some(last) = run.last() {
                if last.0 != a.0 || a.1 - last.1 > 1 {
                    close(&run, &mut out);
                    run.clear();
                }
            }
            run.push(a);
        } else {
            close(&run, &mut out);
            run.clear();
        }
    }
    close(&run, &mut out);
    out
}

pub fn summary(atoms: &[Atom], confidence: &str) -> StructureSummary {
    if atoms.is_empty() {
        return StructureSummary::default();
    }
    let mut chains: Vec<String> = vec![];
    for a in atoms {
        if !chains.contains(&a.0) {
            chains.push(a.0.clone());
        }
    }
    let n = atoms.len() as f64;
    let (cx, cy, cz) = (atoms.iter().map(|a| a.3).sum::<f64>() / n, atoms.iter().map(|a| a.4).sum::<f64>() / n, atoms.iter().map(|a| a.5).sum::<f64>() / n);
    let rg = (atoms.iter().map(|a| (a.3 - cx).powi(2) + (a.4 - cy).powi(2) + (a.5 - cz).powi(2)).sum::<f64>() / n).sqrt();
    let mut s = StructureSummary {
        residues: atoms.len(),
        chains,
        radius_of_gyration: Some(round(rg, 1)),
        confidence: Some(confidence.to_string()),
        ..StructureSummary::default()
    };
    if confidence == "plddt" {
        s.mean_plddt = Some(round(atoms.iter().map(|a| a.6).sum::<f64>() / n, 1));
        s.share_below_70 = Some(round(atoms.iter().filter(|a| a.6 < LOW).count() as f64 / n, 3));
        s.low_confidence = Some(low_regions(atoms, LOW, 3).into_iter().map(|(c, a, b)| format!("{c}:{a}-{b}")).collect());
    }
    s
}

/// A few lines about a structure, for the model.
pub fn describe(path: &str, s: &StructureSummary) -> String {
    let chains = if s.chains.is_empty() { "-".to_string() } else { s.chains.join(", ") };
    let mut lines = vec![format!("{path}: {} residues in chain{} {chains}", s.residues, if s.chains.len() == 1 { "" } else { "s" })];
    if let Some(rg) = s.radius_of_gyration {
        lines.push(format!("radius of gyration {rg:.1} Å"));
    }
    if let (Some(m), Some(share)) = (s.mean_plddt, s.share_below_70) {
        lines.push(format!("mean pLDDT {m:.1} ({}% of residues below 70)", (100.0 * share).round()));
        let low = s.low_confidence.clone().unwrap_or_default();
        lines.push(format!("low-confidence stretches: {}", if low.is_empty() { "none".into() } else { low.join(", ") }));
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    pub const CIF: &str = "data_test
loop_
_atom_site.group_PDB
_atom_site.id
_atom_site.label_atom_id
_atom_site.label_comp_id
_atom_site.label_asym_id
_atom_site.label_seq_id
_atom_site.Cartn_x
_atom_site.Cartn_y
_atom_site.Cartn_z
_atom_site.B_iso_or_equiv
_atom_site.auth_seq_id
_atom_site.auth_asym_id
_atom_site.pdbx_PDB_model_num
ATOM 1 N GLY A 1 0.0 0.0 0.0 10.0 1 A 1
ATOM 2 CA GLY A 1 1.0 0.0 0.0 11.0 1 A 1
ATOM 3 CA ALA A 2 4.8 0.0 0.0 12.0 2 A 1
ATOM 4 CA SER A 3 8.6 0.0 0.0 13.0 3 A 1
ATOM 5 CA SER A 3 9.6 0.0 0.0 13.0 3 A 2
#
";

    #[test]
    fn reads_pdb_and_cif() {
        let pdb = "ATOM      1  N   ALA A   1      0.000   0.000   0.000  1.00 50.00           N\n\
                   ATOM      2  CA  ALA A   1      1.000   2.000   3.000  1.00 50.00           C\n\
                   ATOM      3  CA BALA A   1      9.000   9.000   9.000  1.00 50.00           C\n\
                   HETATM    4  CA  HOH A   2      0.000   0.000   0.000  1.00  0.00           O\n\
                   HETATM    5  CA  MSE A   3      4.000   0.000   0.000  1.00 40.00           C\n\
                   ENDMDL\n\
                   ATOM      6  CA  ALA A   4      0.000   0.000   0.000  1.00 50.00           C\n";
        let atoms = parse_pdb(pdb);
        assert_eq!(atoms.len(), 2);
        assert_eq!(atoms[0], ("A".to_string(), 1, "ALA".to_string(), 1.0, 2.0, 3.0, 50.0));
        assert_eq!(atoms[1].2, "MSE");
        let cif = parse_cif(CIF);
        assert_eq!(cif.iter().map(|a| a.1).collect::<Vec<_>>(), [1, 2, 3]);
        assert_eq!(cif[0].6, 11.0);
    }

    #[test]
    fn confidence_and_regions() {
        let atoms: Vec<Atom> = (1..=10).map(|i| ("A".to_string(), i, "ALA".to_string(), i as f64, 0.0, 0.0, if i > 6 { 0.4 } else { 0.9 })).collect();
        let atoms = plddt_scale(atoms, "plddt");
        assert_eq!(atoms[0].6, 90.0);
        let s = summary(&atoms, "plddt");
        assert_eq!(s.low_confidence, Some(vec!["A:7-10".to_string()]));
        assert_eq!(s.mean_plddt, Some(70.0));
        let d = describe("x.pdb", &s);
        assert!(d.starts_with("x.pdb: 10 residues in chain A"), "{d}");
        assert!(d.contains("mean pLDDT 70.0 (40% of residues below 70)"), "{d}");
        assert_eq!(summary(&[], "plddt"), StructureSummary::default());
    }
}
