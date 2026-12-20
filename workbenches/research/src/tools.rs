//! The Library's tools for the model: `library_search`, `library_add`, `library_read`, `library_pin` and
//! `library_cite`. They change the same library the app shows (see [`crate::library`]); pins go to the session's
//! project.

use crate::library::{self, Details, Paper};
use leeway_core::tool::{Tool, ToolContext, ToolSpec};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub fn all() -> Vec<Arc<dyn Tool>> {
    vec![Arc::new(Search), Arc::new(Add), Arc::new(Read), Arc::new(Pin), Arc::new(Cite)]
}

fn home() -> PathBuf {
    leeway_core::config::home()
}

/// The project of the session in `session_dir`, if it has one.
fn project(session_dir: &Path) -> Option<String> {
    leeway_core::session::Session { dir: session_dir.to_path_buf() }.load_meta().ok()?.project.filter(|p| !p.is_empty())
}

fn s<'a>(args: &'a Value, k: &str) -> &'a str {
    args.get(k).and_then(Value::as_str).map(str::trim).unwrap_or("")
}

/// One line for a paper, as the tools list them.
fn line(p: &Paper, project: Option<&str>, notes: usize) -> String {
    let mut parts = vec![p.id.clone(), format!("[{}]", p.key), p.title.clone()];
    let who = library::short_authors(&p.authors);
    if !who.is_empty() {
        parts.push(who);
    }
    if let Some(y) = p.year {
        parts.push(y.to_string());
    }
    if !p.venue.is_empty() {
        parts.push(p.venue.clone());
    }
    if project.is_some_and(|pr| p.pins.iter().any(|x| x == pr)) {
        parts.push("pinned".into());
    }
    if notes > 0 {
        parts.push(format!("{notes} note{}", if notes == 1 { "" } else { "s" }));
    }
    if p.pdf {
        parts.push("PDF".into());
    }
    parts.join(" · ")
}

pub struct Search;

impl Tool for Search {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "library_search".into(),
            description: "Search the person's paper library (one for all their projects) by words in the title, authors, venue, \
                          year, arXiv id, DOI or BibTeX key. Leave the query empty to list it. Papers pinned in this project come \
                          first. Each line: id · [BibTeX key] · title · authors · year · venue, then pinned, notes and PDF when so."
                .into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "query": {"type": "string"},
                    "pinned": {"type": "boolean", "description": "Only the papers pinned in this project."},
                    "limit": {"type": "integer", "description": "At most this many (default 30)."}
                }
            }),
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let home = home();
        let pr = project(ctx.session_dir);
        let mut list = library::search(&home, s(args, "query"), pr.as_deref());
        if args.get("pinned").and_then(Value::as_bool) == Some(true) {
            list.retain(|p| pr.as_deref().is_some_and(|pr| p.pins.iter().any(|x| x == pr)));
        }
        let total = list.len();
        let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(30).clamp(1, 500) as usize;
        if total == 0 {
            return Ok(if library::papers(&home).is_empty() {
                "The library is empty.".into()
            } else {
                "No paper in the library matches.".into()
            });
        }
        let counts = library::note_counts(&home);
        let mut out: Vec<String> =
            list.iter().take(limit).map(|p| line(p, pr.as_deref(), counts.get(&p.id).copied().unwrap_or(0))).collect();
        if total > limit {
            out.push(format!("…and {} more.", total - limit));
        }
        Ok(out.join("\n"))
    }
}

pub struct Add;

impl Tool for Add {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "library_add".into(),
            description: "Add a paper to the person's library. Give `ref` (an arXiv id or link, an alphaXiv link, or a DOI) and the \
                          title, authors, year and venue are looked up (arXiv's PDF is kept too); or give the details yourself, \
                          with `pdf` for a PDF in the working folder. A paper already there (same arXiv id or DOI) is not added \
                          twice. `pin` pins it in this project."
                .into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "ref": {"type": "string", "description": "arXiv id or link, alphaXiv link, or DOI."},
                    "title": {"type": "string"},
                    "authors": {"type": "array", "items": {"type": "string"}},
                    "year": {"type": "integer"},
                    "venue": {"type": "string", "description": "Journal, conference or preprint server."},
                    "pdf": {"type": "string", "description": "Path of a PDF, relative to the working folder."},
                    "pin": {"type": "boolean"}
                }
            }),
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let home = home();
        let r = s(args, "ref");
        let mut d = Details::default();
        let mut source = "manual";
        let mut looked = None;
        if !r.is_empty() {
            let parsed = library::parse_ref(r).ok_or_else(|| format!("{r:?} is not an arXiv id or link, or a DOI"))?;
            source = if matches!(parsed, library::Ref::Arxiv(_)) { "arxiv" } else { "doi" };
            d = library::lookup(&parsed)?;
            looked = Some(parsed);
        }
        if !s(args, "title").is_empty() {
            d.title = s(args, "title").into();
        }
        if let Some(a) = args.get("authors").and_then(Value::as_array) {
            let a: Vec<String> =
                a.iter().filter_map(Value::as_str).map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect();
            if !a.is_empty() {
                d.authors = a;
            }
        }
        if let Some(y) = args.get("year").and_then(Value::as_u64) {
            d.year = u32::try_from(y).ok();
        }
        if !s(args, "venue").is_empty() {
            d.venue = s(args, "venue").into();
        }
        let pdf_arg = s(args, "pdf");
        let pdf = if !pdf_arg.is_empty() {
            let path = ctx.workdir.join(pdf_arg);
            let len = std::fs::metadata(&path).map_err(|e| format!("can't read {pdf_arg}: {e}"))?.len();
            if len > library::PDF_LIMIT {
                return Err(format!("{pdf_arg} is over 64 MB"));
            }
            if source == "manual" {
                source = "pdf";
            }
            Some(std::fs::read(&path).map_err(|e| format!("can't read {pdf_arg}: {e}"))?)
        } else if let Some(library::Ref::Arxiv(id)) = &looked {
            library::fetch_arxiv_pdf(id).ok()
        } else {
            None
        };
        let pin = args.get("pin").and_then(Value::as_bool) == Some(true);
        let pr = project(ctx.session_dir);
        if pin && pr.is_none() {
            return Err("this chat is not in a project, so it can't pin papers".into());
        }
        let (p, fresh) = library::add(&home, d, source, pdf.as_deref(), if pin { pr.as_deref() } else { None })?;
        let counts = library::note_counts(&home);
        let what = if fresh { "Added" } else { "Already in the library" };
        let no_pdf = if p.pdf { "" } else { " It has no PDF yet; the person can add one in the Library." };
        Ok(format!("{what}: {}.{no_pdf}", line(&p, pr.as_deref(), counts.get(&p.id).copied().unwrap_or(0))))
    }
}

pub struct Read;

impl Tool for Read {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "library_read".into(),
            description:
                "A paper in the library: its details, BibTeX key, where its PDF is, and the person's own notes and \
                          highlights on it (with pages). Read the PDF's text from that path with your usual tools."
                    .into(),
            parameters: json!({"type": "object", "properties": {"id": {"type": "string"}}, "required": ["id"]}),
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let home = home();
        let p = library::get(&home, s(args, "id"))?;
        let pr = project(ctx.session_dir);
        let mut out = vec![format!("Title: {}", p.title)];
        if !p.authors.is_empty() {
            out.push(format!("Authors: {}", p.authors.join(", ")));
        }
        if let Some(y) = p.year {
            out.push(format!("Year: {y}"));
        }
        if !p.venue.is_empty() {
            out.push(format!("Venue: {}", p.venue));
        }
        if !p.arxiv.is_empty() {
            out.push(format!("arXiv: {}", p.arxiv));
        }
        if !p.doi.is_empty() {
            out.push(format!("DOI: {}", p.doi));
        }
        out.push(format!("BibTeX key: {}", p.key));
        out.push(format!(
            "Pinned in this project: {}",
            if pr.as_deref().is_some_and(|pr| p.pins.iter().any(|x| x == pr)) { "yes" } else { "no" }
        ));
        out.push(if p.pdf {
            format!("PDF: {}", library::pdf_path(&home, &p.id).display())
        } else {
            "PDF: none yet".into()
        });
        let notes = library::notes(&home, &p.id);
        if notes.is_empty() {
            out.push("Notes: none".into());
        } else {
            out.push(format!("Notes ({}), the person's own:", notes.len()));
            for n in notes {
                let at = if n.page > 0 { format!("p. {}", n.page) } else { "paper".into() };
                let q = if n.quote.is_empty() { String::new() } else { format!(" \"{}\"", n.quote) };
                let t = if n.text.is_empty() { String::new() } else { format!(" {}", n.text) };
                out.push(format!("- {at}:{q}{t}"));
            }
        }
        Ok(out.join("\n"))
    }
}

pub struct Pin;

impl Tool for Pin {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "library_pin".into(),
            description: "Pin a library paper in this project (it is listed first here), or unpin it.".into(),
            parameters: json!({
                "type": "object",
                "properties": {"id": {"type": "string"}, "pinned": {"type": "boolean", "description": "false unpins. Default true."}},
                "required": ["id"]
            }),
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let pr = project(ctx.session_dir).ok_or("this chat is not in a project, so it can't pin papers")?;
        let on = args.get("pinned").and_then(Value::as_bool).unwrap_or(true);
        let p = library::pin(&home(), s(args, "id"), &pr, on)?;
        Ok(format!("{} {}.", if on { "Pinned" } else { "Unpinned" }, p.title))
    }
}

pub struct Cite;

impl Tool for Cite {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "library_cite".into(),
            description:
                "BibTeX entries for library papers, by id, to put in a paper's .bib file. Cite them with their keys \
                          (\\cite{key})."
                    .into(),
            parameters: json!({
                "type": "object",
                "properties": {"ids": {"type": "array", "items": {"type": "string"}}},
                "required": ["ids"]
            }),
        }
    }

    fn call(&self, args: &Value, _ctx: &ToolContext<'_>) -> Result<String, String> {
        let home = home();
        let ids: Vec<&str> = args
            .get("ids")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        if ids.is_empty() {
            return Err("give the ids of the papers to cite".into());
        }
        let all = library::papers(&home);
        let mut out = vec![];
        for id in ids {
            let p = all
                .iter()
                .find(|p| p.id == id.trim())
                .ok_or_else(|| format!("{id:?} is not a paper in the library"))?;
            out.push(library::bibtex(p));
        }
        Ok(out.join("\n"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tools_have_unique_names_and_object_schemas() {
        let mut names: Vec<String> = all().iter().map(|t| t.spec().name).collect();
        assert!(names.iter().all(|n| n.starts_with("library_")));
        assert!(all().iter().all(|t| t.spec().parameters["type"] == "object"));
        names.dedup();
        assert_eq!(names.len(), 5);
    }
}
