//! The Research workbench's paper library through the backend the windows share: papers are added with or without a
//! PDF, pinned per project (pinned ones listed first), carry their notes count, give their PDF and BibTeX back, and
//! go away with their PDF and notes.
#![allow(clippy::unwrap_used)]

use leeway_app::{Backend, BaseRegistry, PluginInfo, Sink};
use leeway_core::plugin::Registry;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

#[test]
fn the_library_keeps_papers_pins_and_notes() {
    use base64::Engine as _;
    let enc = |b: &[u8]| base64::engine::general_purpose::STANDARD.encode(b);
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::env::set_var("LEEWAY_HOME", &home);
    std::fs::create_dir_all(&home).unwrap();
    let registry: BaseRegistry = Arc::new(|config, cwd, _| Ok(Registry::core(config, cwd)));
    let tx = Mutex::new(std::sync::mpsc::channel::<Value>().0);
    let sink: Sink = Arc::new(move |v| {
        let _ = tx.lock().unwrap().send(v);
    });
    let b = Backend::new(registry, vec![PluginInfo { name: "none".into(), description: String::new() }], sink);
    let lib = |action: &str, args: Value| b.call("library", json!({"action": action, "args": args}));
    let titles = |project: &str| -> Vec<String> {
        lib("list", json!({"project": project})).unwrap()["papers"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["title"].as_str().unwrap().to_string())
            .collect()
    };

    assert_eq!(titles(""), Vec::<String>::new());

    // A paper with the person's own PDF, pinned in the project it was added from.
    let pdf = b"%PDF-1.7\n1 0 obj << >> endobj\n%%EOF\n";
    let first = lib("add", json!({"title": "Kinase panel notes", "authors": ["A. Person"], "year": 2024, "pdf": enc(pdf), "project": "p-1"})).unwrap();
    assert_eq!(first["added"], true);
    let kinase = first["paper"]["id"].as_str().unwrap().to_string();
    assert_eq!((first["paper"]["source"].as_str(), first["paper"]["pdf"].as_bool()), (Some("pdf"), Some(true)));

    // One without a PDF, added later.
    let second = lib("add", json!({"title": "Highly accurate protein structure prediction with AlphaFold", "authors": ["John Jumper", "Richard Evans"], "year": 2021, "venue": "Nature"})).unwrap();
    let alphafold = second["paper"]["id"].as_str().unwrap().to_string();
    assert!(lib("pdf", json!({"id": alphafold})).unwrap_err().contains("no PDF"));

    // Pinned ones first in their project; newest first elsewhere.
    assert_eq!(titles("p-1")[0], "Kinase panel notes");
    assert_eq!(titles("p-2")[0], "Highly accurate protein structure prediction with AlphaFold");
    lib("pin", json!({"id": alphafold, "project": "p-2", "pinned": true})).unwrap();
    lib("pin", json!({"id": kinase, "project": "p-1", "pinned": false})).unwrap();
    assert_eq!(titles("p-1")[0], "Highly accurate protein structure prediction with AlphaFold");
    assert!(lib("pin", json!({"id": kinase, "project": "", "pinned": true})).is_err());

    // Its PDF comes back whole; a file that isn't a PDF is refused.
    let got = lib("pdf", json!({"id": kinase})).unwrap();
    assert_eq!(base64::engine::general_purpose::STANDARD.decode(got["data"].as_str().unwrap()).unwrap(), pdf);
    assert!(lib("set_pdf", json!({"id": alphafold, "data": enc(b"hello")})).unwrap_err().contains("isn't a PDF"));
    assert_eq!(lib("set_pdf", json!({"id": alphafold, "data": enc(pdf)})).unwrap()["pdf"], true);

    // Notes are counted on the list.
    lib("add_note", json!({"id": alphafold, "page": 2, "quote": "pLDDT", "text": "Check the confidence cut-off"}))
        .unwrap();
    let note = lib("add_note", json!({"id": alphafold, "page": 3, "quote": "a highlight"})).unwrap();
    let listed = lib("list", json!({"project": "p-2"})).unwrap();
    assert_eq!(listed["papers"][0]["notes"], 2);
    lib("remove_note", json!({"id": alphafold, "note": note["id"]})).unwrap();
    assert_eq!(lib("notes", json!({"id": alphafold})).unwrap().as_array().unwrap().len(), 1);

    // Edited details and its BibTeX.
    let edited = lib("edit", json!({"id": alphafold, "title": "Highly accurate protein structure prediction with AlphaFold", "authors": ["John Jumper"], "year": 2021, "venue": "Nature"})).unwrap();
    assert_eq!(edited["authors"], json!(["John Jumper"]));
    let bib = lib("bibtex", json!({"id": alphafold})).unwrap();
    assert!(bib["text"].as_str().unwrap().starts_with("@article{jumper2021highly,"), "{bib}");

    // A reference that is neither arXiv nor a DOI is refused before anything is fetched.
    assert!(lib("lookup", json!({"ref": "protein folding"})).unwrap_err().contains("isn't an arXiv"));

    // Removed, with its PDF and notes.
    lib("remove", json!({"id": alphafold})).unwrap();
    assert_eq!(titles(""), vec!["Kinase panel notes"]);
    assert!(!home.join("library/pdfs").join(format!("{alphafold}.pdf")).exists());
    assert!(!home.join("library/notes").join(format!("{alphafold}.json")).exists());
    assert!(lib("remove", json!({"id": "../secrets"})).is_err());
}
