//! The Research workbench: find and read papers with alphaXiv, keep experiments, and write papers beside the chat.
//!
//! * MCP server: alphaXiv (`https://api.alphaxiv.org/mcp/v1`), reached with an API key the person enters once under
//!   Settings > Research (`leeway mcp login alphaxiv` still signs in instead). Its tools reach the model as
//!   `alphaxiv__...`.
//! * Panels: Library (the person's papers, one library for all projects, drawn by the app; see [`library`]),
//!   Experiments (the project's experiments, drawn by the app; see [`experiments`]) and Papers (the `.tex` papers in
//!   the working folder).
//! * Tools: `library_search`, `library_add`, `library_read`, `library_pin` and `library_cite` (see [`tools`]), and
//!   `experiment_list`, `experiment_create`, `experiment_read`, `experiment_edit` and `experiment_set_status` (see
//!   [`experiments`]).
//!
//! alphaXiv's `publish_paper` is left out: it posts a paper in public. The server's address can be changed with
//! `LEEWAY_ALPHAXIV_URL`.

pub mod experiments;
pub mod library;
pub mod paper;
pub mod tools;

use leeway_core::tool::Tool;
use leeway_workbench::view::{Action, Item, List};
use leeway_workbench::{About, Panel, PanelContext, View, ViewKind, Workbench};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub const NAME: &str = "research";

/// alphaXiv's MCP server.
pub const ALPHAXIV_URL: &str = "https://api.alphaxiv.org/mcp/v1";

/// alphaXiv's page on its MCP server, which says where an API key is made (Settings > MCP/API on alphaXiv).
pub const ALPHAXIV_KEY_DOCS: &str = "https://alphaxiv.org/docs/mcp";

/// The alphaXiv address sessions use: [`ALPHAXIV_URL`], or `LEEWAY_ALPHAXIV_URL` when set.
pub fn alphaxiv_url() -> String {
    std::env::var("LEEWAY_ALPHAXIV_URL")
        .ok()
        .map(|u| u.trim().to_string())
        .filter(|u| !u.is_empty())
        .unwrap_or_else(|| ALPHAXIV_URL.into())
}

/// The alphaXiv tools sessions get: all of them but `publish_paper`, which posts a paper in public.
pub const ALPHAXIV_TOOLS: [&str; 25] = [
    "get_for_you_feed",
    "get_hot_feed",
    "discover_papers",
    "get_paper_content",
    "answer_pdf_queries",
    "read_files_from_github_repository",
    "find_researchers",
    "get_researcher",
    "get_researcher_papers",
    "resolve_researchers",
    "list_followed_researchers",
    "follow_researcher",
    "unfollow_researcher",
    "list_library",
    "save_papers_to_folder",
    "remove_papers_from_folder",
    "move_papers_between_folders",
    "create_folder",
    "rename_folder",
    "delete_folder",
    "get_paper_notes",
    "list_annotated_papers",
    "save_private_paper",
    "edit_private_paper_metadata",
    "get_upload_instructions",
];

/// The Research workbench.
pub struct Research;

impl Workbench for Research {
    fn about(&self) -> About {
        About::new(NAME, "Research")
            .description("Find and read papers, keep experiments and write papers")
            .summary(
                "Find and read papers with alphaXiv, keep a library of them, track experiments and write papers, \
                 beside the chat.",
            )
            .version("0.3.0")
            .network(&[
                "api.alphaxiv.org",
                "export.arxiv.org",
                "arxiv.org",
                "api.crossref.org",
                // Tectonic: its release download, and the TeX files it fetches as papers need them.
                "github.com",
                "objects.githubusercontent.com",
                "release-assets.githubusercontent.com",
                "relay.fullyjustified.net",
                "data1.fullyjustified.net",
            ])
            .starters(&[
                "Find the most cited recent papers on ",
                "Read this paper and tell me how they measured their results: ",
                "What's new on alphaXiv this week in my area?",
            ])
    }

    fn panels(&self) -> Vec<Panel> {
        vec![
            Panel::new("library", "Library", ViewKind::Library),
            Panel::new("experiments", "Experiments", ViewKind::Experiments),
            Panel::new("papers", "Papers", ViewKind::List),
        ]
    }

    fn tools(&self) -> Vec<Arc<dyn Tool>> {
        let mut all = tools::all();
        all.extend(experiments::tools());
        all.extend(paper::tools());
        all
    }

    fn files(&self) -> Vec<(&'static str, &'static str)> {
        vec![
            ("INSTRUCTIONS.md", include_str!("../INSTRUCTIONS.md")),
            ("skills/find-papers/SKILL.md", include_str!("../skills/find-papers/SKILL.md")),
        ]
    }

    fn panel(&self, id: &str, ctx: &PanelContext) -> Result<View, String> {
        match id {
            "papers" => Ok(papers_panel(ctx.workdir).into()),
            _ => Err(format!("Research has no panel {id:?}")),
        }
    }

    fn mcp_servers(&self, _dir: &Path) -> Map<String, Value> {
        let mut m = Map::new();
        m.insert("alphaxiv".into(), json!({"title": "alphaXiv", "url": alphaxiv_url(), "tools": ALPHAXIV_TOOLS, "api_key_url": ALPHAXIV_KEY_DOCS}));
        m
    }
}

/// Folders a search for papers never goes into.
const SKIP: [&str; 5] = ["node_modules", "target", "build", "dist", "venv"];

/// The `.tex` files under `workdir` (three folders deep) that start a document, newest first.
pub fn paper_roots(workdir: &Path) -> Vec<PathBuf> {
    fn walk(dir: &Path, depth: usize, out: &mut Vec<(std::time::SystemTime, PathBuf)>) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        for e in rd.filter_map(Result::ok) {
            let name = e.file_name().to_string_lossy().to_string();
            if name.starts_with('.') {
                continue;
            }
            let Ok(ty) = e.file_type() else { continue };
            let p = e.path();
            if ty.is_dir() {
                if depth < 3 && !SKIP.contains(&name.as_str()) {
                    walk(&p, depth + 1, out);
                }
            } else if ty.is_file() && name.to_lowercase().ends_with(".tex") && starts_document(&p) {
                let t = e.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH);
                out.push((t, p));
            }
        }
    }
    let mut out = vec![];
    walk(workdir, 0, &mut out);
    out.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    out.into_iter().map(|(_, p)| p).collect()
}

/// Whether the LaTeX file at `p` has `\documentclass` (in its first 64 KB, outside comments).
fn starts_document(p: &Path) -> bool {
    use std::io::Read;
    let mut buf = vec![];
    let Ok(f) = std::fs::File::open(p) else { return false };
    if f.take(64 * 1024).read_to_end(&mut buf).is_err() {
        return false;
    }
    String::from_utf8_lossy(&buf).lines().any(|l| l.split('%').next().unwrap_or("").contains("\\documentclass"))
}

/// The title a LaTeX file gives itself in `\title{...}`, if it gives one on one line.
fn tex_title(p: &Path) -> Option<String> {
    let text = std::fs::read_to_string(p).ok()?;
    let line = text.lines().find(|l| !l.trim_start().starts_with('%') && l.contains("\\title{"))?;
    let rest = &line[line.find("\\title{")? + 7..];
    let mut depth = 1;
    let mut out = String::new();
    for c in rest.chars() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            _ => {}
        }
        out.push(c);
    }
    let t = out.replace("\\\\", " ").split_whitespace().collect::<Vec<_>>().join(" ");
    (!t.is_empty()).then_some(t)
}

/// The Papers panel: each LaTeX paper in the working folder.
pub fn papers_panel(workdir: &Path) -> List {
    let items = paper_roots(workdir)
        .into_iter()
        .map(|p| {
            let rel = p.strip_prefix(workdir).unwrap_or(&p).display().to_string();
            let when = |f: &Path| {
                std::fs::metadata(f)
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| leeway_workbench::ago(d.as_secs_f64()))
            };
            let changed = when(&p).map(|t| format!("changed {t}"));
            let built = when(&p.with_extension("pdf")).map(|t| format!("PDF built {t}"));
            Item {
                title: tex_title(&p).unwrap_or_else(|| rel.clone()),
                detail: Some([Some(rel), changed, built].into_iter().flatten().collect::<Vec<_>>().join(" · ")),
                badge: Some("LaTeX".into()),
                path: Some(p.display().to_string()),
                ..Item::default()
            }
        })
        .collect();
    List {
        items,
        empty: Some("Papers you write in this project show here.".into()),
        actions: vec![Action::prompt("Start a paper", "Start a LaTeX paper in paper/main.tex on ")],
        ..List::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alphaxiv_ships_without_publishing() {
        let m = Research.mcp_servers(Path::new("."));
        let a = &m["alphaxiv"];
        assert!(a["url"].as_str().unwrap().starts_with("http"));
        let tools: Vec<&str> = a["tools"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
        assert_eq!(tools.len(), 25);
        assert!(!tools.contains(&"publish_paper"));
        assert!(tools.contains(&"discover_papers"));
    }

    #[test]
    fn papers_are_tex_files_that_start_a_document() {
        let d = tempfile::tempdir().unwrap();
        let w = d.path();
        std::fs::create_dir_all(w.join("paper/sections")).unwrap();
        std::fs::create_dir_all(w.join("node_modules/x")).unwrap();
        std::fs::write(
            w.join("paper/main.tex"),
            "% a comment\n\\documentclass{article}\n\\title{Open models \\\\ on one GPU}\n",
        )
        .unwrap();
        std::fs::write(w.join("paper/sections/setup.tex"), "\\section{Setup}\n").unwrap();
        std::fs::write(w.join("paper/old.tex"), "% \\documentclass{article}\n").unwrap();
        std::fs::write(w.join("node_modules/x/doc.tex"), "\\documentclass{article}\n").unwrap();
        let roots = paper_roots(w);
        assert_eq!(roots, vec![w.join("paper/main.tex")]);
        let list = papers_panel(w);
        assert_eq!(list.items.len(), 1);
        assert_eq!(list.items[0].title, "Open models on one GPU");
        assert!(list.items[0].detail.as_deref().unwrap().starts_with("paper/main.tex"));
    }

    #[test]
    fn empty_panels_say_what_goes_there() {
        let d = tempfile::tempdir().unwrap();
        let ctx = PanelContext { workdir: d.path(), session_dir: None, dir: d.path() };
        let v = serde_json::to_value(Research.panel("papers", &ctx).unwrap()).unwrap();
        assert!(v["items"].as_array().unwrap().is_empty() && v["empty"].is_string());
    }

    #[test]
    fn tool_names_are_unique() {
        let names: Vec<String> = Research.tools().iter().map(|t| t.spec().name).collect();
        let set: std::collections::HashSet<&String> = names.iter().collect();
        assert_eq!((names.len(), set.len()), (11, 11));
    }
}
