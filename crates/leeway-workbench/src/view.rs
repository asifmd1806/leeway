//! What a panel hands the app: data for one of the views the app already draws. A workbench never runs code in the
//! window; it fills these and the app renders them. Each serializes to the JSON the app's view reads (see
//! docs/workbenches.md).

use serde::Serialize;
use serde_json::Value;

/// The views a panel can use.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ViewKind {
    /// Rows with a title, detail, status, badge and an expandable body: [`List`].
    List,
    /// A document: [`Markdown`].
    Markdown,
    /// Molecular structures (alpha-carbon traces) drawn in 3D: [`Structures`].
    Structure,
    /// The app's review of a repository's changes. The app fills it itself.
    Review,
    /// The person's paper library (the Research workbench's), which the app fills itself.
    Library,
    /// The project's experiments (the Research workbench's), which the app fills itself.
    Experiments,
    /// The project's engagement: targets, scope and rules of engagement (the Security workbench's), which the app
    /// fills itself.
    Engagement,
    /// The project's assessments and findings, as a table or an area-by-target grid (the Security workbench's), which
    /// the app fills itself from the files in `assessments/`.
    Assessments,
    /// A security project's reports: pages of blocks, some live from the assessment files.
    Reports,
    /// The Security workbench's vulnerability database: known vulnerabilities and public exploits by product and
    /// version or CVE, shared by every security project.
    Vulns,
    /// A Studio edit: its frame, played with sound, and its timeline to arrange (the Studio workbench's), which the
    /// app fills itself.
    Edit,
    /// A Studio project's footage, sound and pictures, with which the open edit has.
    Media,
    /// A Studio project's exports, the newest first, with one being written and a player.
    Exports,
}

impl ViewKind {
    pub const ALL: [ViewKind; 13] = [
        ViewKind::List,
        ViewKind::Markdown,
        ViewKind::Structure,
        ViewKind::Review,
        ViewKind::Library,
        ViewKind::Experiments,
        ViewKind::Engagement,
        ViewKind::Assessments,
        ViewKind::Reports,
        ViewKind::Vulns,
        ViewKind::Edit,
        ViewKind::Media,
        ViewKind::Exports,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            ViewKind::List => "list",
            ViewKind::Markdown => "markdown",
            ViewKind::Structure => "structure",
            ViewKind::Review => "review",
            ViewKind::Library => "library",
            ViewKind::Experiments => "experiments",
            ViewKind::Engagement => "engagement",
            ViewKind::Assessments => "assessments",
            ViewKind::Reports => "reports",
            ViewKind::Vulns => "vulns",
            ViewKind::Edit => "edit",
            ViewKind::Media => "media",
            ViewKind::Exports => "exports",
        }
    }

    pub fn parse(s: &str) -> Option<ViewKind> {
        ViewKind::ALL.into_iter().find(|v| v.as_str() == s)
    }

    /// Views the app fills from its own commands, so their panels have no data to give. (Files and terminals are
    /// not views a workbench names: every session's panel has them.)
    pub fn app_drawn(self) -> bool {
        matches!(
            self,
            ViewKind::Review
                | ViewKind::Library
                | ViewKind::Experiments
                | ViewKind::Engagement
                | ViewKind::Assessments
                | ViewKind::Reports
                | ViewKind::Vulns
                | ViewKind::Edit
                | ViewKind::Media
                | ViewKind::Exports
        )
    }
}

/// A panel's data.
#[derive(Clone, Debug, Serialize)]
#[serde(untagged)]
pub enum View {
    List(List),
    Markdown(Markdown),
    Structures(Structures),
    /// JSON made elsewhere, such as a folder workbench's command.
    Json(Value),
}

impl From<List> for View {
    fn from(v: List) -> View {
        View::List(v)
    }
}

impl From<Markdown> for View {
    fn from(v: Markdown) -> View {
        View::Markdown(v)
    }
}

impl From<Structures> for View {
    fn from(v: Structures) -> View {
        View::Structures(v)
    }
}

/// The `list` view.
#[derive(Clone, Debug, Default, Serialize)]
pub struct List {
    pub items: Vec<Item>,
    /// A line above the items.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Shown when there are no items.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub empty: Option<String>,
    /// Buttons under the list.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<Action>,
    /// The diff the items show, which turns on review comments (docs/review-comments.md).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub review: Option<ReviewTarget>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Ok,
    Fail,
    Running,
}

/// One row of a [`List`]. Every field but the title is optional.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Item {
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// Draws a dot.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<Status>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub badge: Option<String>,
    /// Shown when the row is opened.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    /// `diff` styles the body's added and removed lines.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
    /// A file the row is about; adds a copy button.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// On a diff row: the file in the repository, for review comments on its lines.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub review: Option<ItemReview>,
}

/// A button under a list: it puts `prompt` in the message box, or opens one of the app's pages (`open: "review"`).
#[derive(Clone, Debug, Default, Serialize)]
pub struct Action {
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub open: Option<String>,
}

impl Action {
    pub fn prompt(label: &str, prompt: &str) -> Action {
        Action { label: label.into(), prompt: Some(prompt.into()), open: None }
    }

    pub fn open(label: &str, page: &str) -> Action {
        Action { label: label.into(), prompt: None, open: Some(page.into()) }
    }
}

/// The two sides of the diff a list shows. `head` None is the working tree.
#[derive(Clone, Debug, Serialize)]
pub struct ReviewTarget {
    pub base: String,
    pub head: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct ItemReview {
    /// Relative to the repository's root.
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub old_path: Option<String>,
}

/// The `markdown` view.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Markdown {
    pub markdown: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub empty: Option<String>,
}

/// The `structure` view: structures to draw, newest first; a menu picks one when there are several.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Structures {
    pub structures: Vec<Structure>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub empty: Option<String>,
}

/// One alpha carbon: chain, residue number, residue name, x, y and z in ångström, and the B-factor column.
pub type Atom = (String, i64, String, f64, f64, f64, f64);

#[derive(Clone, Debug, Serialize)]
pub struct Structure {
    pub name: String,
    pub title: String,
    pub path: String,
    /// Where it came from, such as `ESMFold` or `RCSB PDB`.
    pub source: String,
    /// What the B-factor column holds: `plddt` colours by confidence, anything else by chain.
    pub confidence: String,
    pub summary: StructureSummary,
    pub atoms: Vec<Atom>,
}

/// Figures about a structure, shown under it.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct StructureSummary {
    pub residues: usize,
    pub chains: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub radius_of_gyration: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub confidence: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mean_plddt: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub share_below_70: Option<f64>,
    /// Stretches below pLDDT 70, as `CHAIN:FIRST-LAST`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub low_confidence: Option<Vec<String>>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn views_serialize_to_the_apps_json() {
        let list = List {
            items: vec![Item { title: "a.txt".into(), status: Some(Status::Ok), ..Item::default() }],
            empty: Some("Nothing.".into()),
            actions: vec![Action::open("Review changes", "review")],
            review: Some(ReviewTarget { base: "HEAD".into(), head: None }),
            ..List::default()
        };
        assert_eq!(
            serde_json::to_value(View::from(list)).unwrap(),
            json!({"items": [{"title": "a.txt", "status": "ok"}], "empty": "Nothing.",
                   "actions": [{"label": "Review changes", "open": "review"}], "review": {"base": "HEAD", "head": null}})
        );
        let md = View::from(Markdown { markdown: "# hi".into(), empty: None });
        assert_eq!(serde_json::to_value(md).unwrap(), json!({"markdown": "# hi"}));
        let s = Structure {
            name: "x.pdb".into(),
            title: "x".into(),
            path: "/x.pdb".into(),
            source: "file".into(),
            confidence: "bfactor".into(),
            summary: StructureSummary { residues: 1, chains: vec!["A".into()], ..Default::default() },
            atoms: vec![("A".into(), 1, "ALA".into(), 1.0, 2.0, 3.0, 4.5)],
        };
        let v = serde_json::to_value(View::from(Structures { structures: vec![s], empty: None })).unwrap();
        assert_eq!(v["structures"][0]["atoms"], json!([["A", 1, "ALA", 1.0, 2.0, 3.0, 4.5]]));
        assert_eq!(v["structures"][0]["summary"], json!({"residues": 1, "chains": ["A"]}));
        assert_eq!(ViewKind::parse("structure"), Some(ViewKind::Structure));
        assert!(ViewKind::Review.app_drawn() && !ViewKind::List.app_drawn());
    }
}
