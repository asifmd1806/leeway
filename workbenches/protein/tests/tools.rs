//! The Protein workbench's tools and panels, against local stand-ins for the public services.

use leeway_workbench_protein::{jobs_panel, structures_panel, tools, Services};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::Path;

/// A helix-ish chain of `n` alpha carbons with the given B-factors.
fn pdb(n: usize, chain: &str, b: impl Fn(usize) -> f64) -> String {
    let mut out = String::new();
    for i in 1..=n {
        let (x, y, z) = (2.3 * (i as f64 * 1.75).cos(), 2.3 * (i as f64 * 1.75).sin(), 1.5 * i as f64);
        out += &format!("ATOM  {i:5}  CA  ALA {chain}{i:4}    {x:8.3}{y:8.3}{z:8.3}  1.00{:6.2}           C\n", b(i));
    }
    out + "END\n"
}

const CIF: &str = "data_test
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

/// Serves the stand-ins on a free port and returns its address.
fn serve() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let host = base.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let host = host.clone();
            std::thread::spawn(move || {
                let mut r = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                r.read_line(&mut line).unwrap();
                let mut parts = line.split_whitespace();
                let (method, path) = (parts.next().unwrap_or("").to_string(), parts.next().unwrap_or("").to_string());
                let mut len = 0;
                loop {
                    let mut h = String::new();
                    r.read_line(&mut h).unwrap();
                    if h.trim().is_empty() {
                        break;
                    }
                    if let Some(v) = h.to_lowercase().strip_prefix("content-length:") {
                        len = v.trim().parse().unwrap();
                    }
                }
                let mut body = vec![0; len];
                r.read_exact(&mut body).unwrap();
                let (code, text) = answer(&method, &path, &String::from_utf8_lossy(&body), &host);
                let mut s = stream;
                let _ = write!(s, "HTTP/1.1 {code} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}", text.len());
            });
        }
    });
    base
}

fn answer(method: &str, path: &str, body: &str, host: &str) -> (u16, String) {
    if method == "POST" {
        // ESMFold gives pLDDT on a 0-1 scale; the tail is unsure.
        let n = body.len();
        return (200, pdb(n, "A", |i| if i + 6 <= n { 0.9 } else { 0.4 }));
    }
    match path {
        "/rcsb/1ABC.pdb" => (200, pdb(12, "B", |_| 25.0)),
        "/rcsb/9XYZ.pdb" => (404, "not found".into()),
        "/rcsb/9XYZ.cif" => (200, CIF.into()),
        "/afdb/P12345" => (200, json!([{"pdbUrl": format!("{host}/files/AF-P12345.pdb"), "uniprotDescription": "Test protein"}]).to_string()),
        "/afdb/Q00000" => (200, "[]".into()),
        "/files/AF-P12345.pdb" => (200, pdb(40, "A", |i| if i < 30 { 95.0 } else { 50.0 })),
        "/uniprot/P69905.json" => (
            200,
            json!({
                "proteinDescription": {"recommendedName": {"fullName": {"value": "Hemoglobin subunit alpha"}}},
                "organism": {"scientificName": "Homo sapiens"},
                "genes": [{"geneName": {"value": "HBA1"}}],
                "sequence": {"value": "MVLSPADKTNVKAAWGKVGAHAGEYGAEALERMFLSFPTTKTYFPHF"}
            })
            .to_string(),
        ),
        _ => (500, format!("unexpected {path}")),
    }
}

fn services(base: &str) -> Services {
    Services {
        esmfold: format!("{base}/fold"),
        rcsb: format!("{base}/rcsb/"),
        afdb: format!("{base}/afdb/"),
        uniprot: format!("{base}/uniprot/"),
    }
}

struct Here {
    _tmp: tempfile::TempDir,
    work: std::path::PathBuf,
    session: std::path::PathBuf,
}

fn here() -> Here {
    let tmp = tempfile::tempdir().unwrap();
    let (work, session) = (tmp.path().join("work"), tmp.path().join("session"));
    std::fs::create_dir_all(&work).unwrap();
    std::fs::create_dir_all(&session).unwrap();
    Here { _tmp: tmp, work, session }
}

fn jobs(h: &Here) -> Value {
    serde_json::to_value(jobs_panel(&h.work, Some(&h.session))).unwrap()["items"].clone()
}

fn structures(work: &Path) -> Vec<Value> {
    serde_json::to_value(structures_panel(work)).unwrap()["structures"].as_array().unwrap().clone()
}

#[test]
fn fold_writes_the_structure_and_a_job() {
    let (h, svc) = (here(), services(&serve()));
    let args = json!({"sequence": ">x\nMKTAYIAKQR QISFVKSHFS\nRQLEERLGLI", "name": "demo"});
    let out = tools::fold(&args, &h.work, Some(&h.session), &svc).unwrap();
    assert!(out.contains("structures/demo.pdb: 30 residues"), "{out}");
    assert!(out.contains("low-confidence stretches: A:25-30"), "{out}");
    assert!(h.work.join("structures/demo.pdb").is_file());
    let jobs = jobs(&h);
    assert_eq!(jobs.as_array().unwrap().len(), 1);
    assert_eq!((jobs[0]["status"].as_str(), jobs[0]["badge"].as_str()), (Some("ok"), Some("fold")));
    assert!(jobs[0]["detail"].as_str().unwrap().contains("30 residues"));
    let s = &structures(&h.work)[0];
    assert_eq!((s["name"].as_str(), s["source"].as_str(), s["confidence"].as_str()), (Some("demo.pdb"), Some("ESMFold"), Some("plddt")));
    assert_eq!(s["atoms"].as_array().unwrap().len(), 30);
    assert_eq!(s["atoms"][0][6], 90.0); // 0-1 put on 0-100
}

#[test]
fn bad_sequences_are_refused_without_a_call() {
    let (h, svc) = (here(), services("http://127.0.0.1:9"));
    assert!(tools::fold(&json!({"sequence": "MKTAYXJ1"}), &h.work, Some(&h.session), &svc).is_err());
    let e = tools::fold(&json!({"sequence": "MKT"}), &h.work, Some(&h.session), &svc).unwrap_err();
    assert!(e.contains("shorter than 10"), "{e}");
    let e = tools::fold(&json!({"sequence": "A".repeat(401)}), &h.work, Some(&h.session), &svc).unwrap_err();
    assert!(e.contains("up to 400"), "{e}");
    assert_eq!(jobs(&h), json!([]));
}

#[test]
fn fetch_pdb_and_cif_and_alphafold() {
    let (h, svc) = (here(), services(&serve()));
    let fetch = |id: &str| tools::fetch(&json!({"id": id}), &h.work, Some(&h.session), &svc);
    let out = fetch("1abc").unwrap();
    assert!(out.contains("12 residues in chain B"), "{out}");
    assert!(out.contains("not confidence scores"), "{out}");
    let out = fetch("9xyz").unwrap();
    assert!(out.contains("structures/9XYZ.cif: 3 residues"), "{out}");
    let out = fetch("P12345").unwrap();
    assert!(out.contains("mean pLDDT"), "{out}");
    assert!(out.contains("A:30-40"), "{out}");
    let e = fetch("Q00000").unwrap_err();
    assert!(e.contains("no model"), "{e}");
    let mut names: Vec<String> = structures(&h.work).iter().map(|s| s["name"].as_str().unwrap().to_string()).collect();
    names.sort();
    assert_eq!(names, ["1ABC.pdb", "9XYZ.cif", "AF-P12345.pdb"]);
    let jobs = jobs(&h);
    let statuses: Vec<&str> = jobs.as_array().unwrap().iter().map(|j| j["status"].as_str().unwrap()).collect();
    assert_eq!(statuses, ["fail", "ok", "ok", "ok"]);
    assert!(jobs[0]["body"].as_str().unwrap().contains("no model"));
}

#[test]
fn info_and_analyze() {
    let (h, svc) = (here(), services(&serve()));
    let out = tools::info(&json!({"accession": "p69905"}), Some(&h.session), &svc).unwrap();
    assert!(out.contains("Hemoglobin subunit alpha"), "{out}");
    assert!(out.contains("genes: HBA1"), "{out}");
    std::fs::write(h.work.join("mine.pdb"), pdb(10, "A", |_| 90.0)).unwrap();
    let out = tools::analyze(&json!({"path": "mine.pdb", "confidence": "plddt"}), &h.work).unwrap();
    assert!(out.contains("mean pLDDT 90.0"), "{out}");
    assert!(tools::analyze(&json!({"path": "missing.pdb"}), &h.work).is_err());
}

#[test]
fn unreachable_service_is_a_failed_job() {
    let (h, svc) = (here(), services("http://127.0.0.1:9"));
    let e = tools::fetch(&json!({"id": "1CRN"}), &h.work, Some(&h.session), &svc).unwrap_err();
    assert!(e.contains("could not reach"), "{e}");
    assert_eq!(jobs(&h)[0]["status"], "fail");
}

#[test]
fn panels_with_nothing() {
    let h = here();
    assert!(structures(&h.work).is_empty());
    assert!(serde_json::to_value(jobs_panel(&h.work, Some(&h.session))).unwrap().get("empty").is_some());
    assert!(serde_json::to_value(jobs_panel(&h.work, None)).unwrap()["items"].as_array().unwrap().is_empty());
}
