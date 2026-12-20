//! Tool search: find the tools that fit a task among every tool Leeway can reach (built in, plugins, workbenches and
//! MCP servers), by meaning and by words, and keep only those that match well enough.
//!
//! Each tool gets two scores from 0 to 1:
//! - **words**: how much of the query's weight its name and description hold. Each query word counts by how rare it
//!   is among the tools (a word every tool has counts little); a word found only as the start of a longer one counts
//!   for less.
//! - **meaning**: the cosine similarity of the query's and the tool's vectors from a small local model
//!   ([`embed`]), so "open a bug" finds `create_issue`.
//!
//! The match score is `0.7 × meaning + 0.3 × words`, or the words score alone while the model is off or not yet
//! downloaded. Only tools whose score reaches the threshold (`tool_search_threshold`, 0.4 unless set) are returned;
//! with none, the answer is "No tool found".
//!
//! Skills are ranked the same way by `find_skills` ([`skills`]).
//!
//! In a session the model calls `search_tools`, which searches that session's own tools. `leeway tools search WORDS`
//! searches every configured server, and uses the saved list ([`index`]) of a server it can't reach.

pub mod embed;
pub mod index;
pub mod skills;

use crate::link::Link;
use embed::Embedder;
use leeway_core::config::Config;
use leeway_core::plugin::Registry;
use leeway_core::tool::{Tool, ToolContext, ToolSpec};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// The search tool's name.
pub const NAME: &str = "search_tools";
/// The default match threshold.
pub const DEFAULT_THRESHOLD: f32 = 0.4;
/// How much of the score is meaning when the model is in use; the rest is words.
const MEANING_WEIGHT: f32 = 0.7;

/// How searches are made.
#[derive(Clone, Debug)]
pub struct Settings {
    /// The lowest match score returned, 0 to 1.
    pub threshold: f32,
    /// The most tools returned.
    pub limit: usize,
    /// The `tool_search_model` setting: a Hugging Face repository, a folder, or `off`.
    pub model: String,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings { threshold: DEFAULT_THRESHOLD, limit: 5, model: embed::DEFAULT_MODEL.into() }
    }
}

impl Settings {
    pub fn from_config(c: &Config) -> Settings {
        Settings {
            threshold: (c.tool_search_threshold as f32).clamp(0.0, 1.0),
            limit: 5,
            model: c.tool_search_model.clone(),
        }
    }
}

fn defaults() -> &'static Mutex<Settings> {
    static S: OnceLock<Mutex<Settings>> = OnceLock::new();
    S.get_or_init(Default::default)
}

/// The settings that code mode's `mcp search` uses (the latest session's).
pub fn set_defaults(s: Settings) {
    if let Ok(mut d) = defaults().lock() {
        *d = s;
    }
}

pub fn current_defaults() -> Settings {
    defaults().lock().map(|d| d.clone()).unwrap_or_default()
}

/// A tool search can find.
#[derive(Clone, Debug, Serialize)]
pub struct Entry {
    /// The name to call it by: a tool's name, or for a code-mode MCP tool the server's own name for it.
    pub name: String,
    pub description: String,
    /// Where it comes from, in words: `built in`, `plugin dev`, `MCP server github`.
    pub source: String,
    /// The MCP server, for an MCP tool.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub server: Option<String>,
    /// JSON Schema of its arguments.
    pub parameters: Value,
    /// How to call it: `tool` (a tool of the session), `mcp` (the `mcp call SERVER TOOL` command in bash), or
    /// `saved` (from the saved list of a server that couldn't be reached).
    pub call: String,
}

impl Entry {
    /// A tool of a registry; `origin` is the plugin that added it.
    pub fn of_tool(t: &dyn Tool, origin: Option<&str>) -> Entry {
        let spec = t.spec();
        let server = t.mcp_server();
        let source = match (&server, origin) {
            (Some(s), _) => format!("MCP server {s}"),
            (None, Some(p)) if p != "mcp" => format!("plugin {p}"),
            _ => "built in".to_string(),
        };
        Entry {
            name: spec.name,
            description: strip_mcp_note(&spec.description),
            source,
            server,
            parameters: spec.parameters,
            call: "tool".into(),
        }
    }

    /// A tool as an MCP server lists it (`name`, `description`, `inputSchema`).
    pub fn of_definition(server: &str, def: &Value, call: &str) -> Option<Entry> {
        let name = def.get("name").and_then(Value::as_str)?.to_string();
        let description = def
            .get("description")
            .and_then(Value::as_str)
            .filter(|d| !d.trim().is_empty())
            .or_else(|| def.get("title").and_then(Value::as_str))
            .unwrap_or("")
            .trim()
            .to_string();
        let parameters = def.get("inputSchema").cloned().unwrap_or_else(|| json!({"type": "object", "properties": {}}));
        let name = if call == "tool" { crate::tool::tool_name(server, &name) } else { name };
        Some(Entry {
            name,
            description,
            source: format!("MCP server {server}"),
            server: Some(server.to_string()),
            parameters,
            call: call.into(),
        })
    }

    /// How the model or a person calls it, in a few words.
    pub fn how(&self) -> String {
        match (self.call.as_str(), &self.server) {
            ("mcp", Some(s)) => format!("mcp call {s} {} '{{...}}'", self.name),
            ("saved", Some(s)) => format!("{s} couldn't be reached; this is its last saved list"),
            _ => format!("call the {} tool", self.name),
        }
    }
}

/// McpTool adds where it comes from at the end of its description; the entry says that already.
fn strip_mcp_note(d: &str) -> String {
    match d.rfind("\n\n(Tool `") {
        Some(i) if d.ends_with("`.)") => d[..i].to_string(),
        _ => d.to_string(),
    }
}

/// A tool that matched.
#[derive(Clone, Debug, Serialize)]
pub struct Hit {
    #[serde(flatten)]
    pub entry: Entry,
    /// The match score, 0 to 1.
    pub score: f32,
    /// The meaning score, when the model was used.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub meaning: Option<f32>,
    pub words: f32,
}

/// A server whose tools couldn't be searched, or only from its saved list.
#[derive(Clone, Debug, Serialize)]
pub struct Unreachable {
    pub server: String,
    pub error: String,
    /// Whether its saved tools were searched instead.
    pub saved: bool,
}

/// What a search found.
#[derive(Clone, Debug, Serialize)]
pub struct Results {
    pub query: String,
    /// The tools at or above the threshold, best first.
    pub hits: Vec<Hit>,
    /// `meaning and words`, or `words` when the model wasn't used.
    pub method: String,
    pub threshold: f32,
    /// How many tools were searched.
    pub searched: usize,
    pub unreachable: Vec<Unreachable>,
    /// Why the model wasn't used, when it wasn't.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

// ---------------------------------------------------------------------------------------------------------------
// Words

const STOP: &[&str] = &[
    "a", "an", "and", "any", "are", "as", "at", "be", "by", "can", "could", "do", "does", "for", "from", "get", "give",
    "has", "have", "how", "i", "if", "in", "into", "is", "it", "its", "let", "me", "my", "need", "of", "on", "one",
    "or", "our", "please", "should", "so", "some", "that", "the", "their", "them", "then", "there", "these", "this",
    "to", "tool", "tools", "use", "using", "via", "want", "was", "we", "what", "when", "which", "who", "will", "with",
    "would", "you", "your",
];

/// Split into words: at anything not a letter or digit, and where a lower-case letter meets an upper-case one
/// (`createIssue`); lower-cased, crudely stemmed, without common words.
pub fn words(text: &str) -> Vec<String> {
    let mut out = vec![];
    let mut cur = String::new();
    let mut prev_lower = false;
    let flush = |cur: &mut String, out: &mut Vec<String>| {
        if !cur.is_empty() {
            let w = cur.to_lowercase();
            cur.clear();
            if !STOP.contains(&w.as_str()) {
                out.push(stem(&w));
            }
        }
    };
    for c in text.chars() {
        if c.is_alphanumeric() {
            if c.is_uppercase() && prev_lower {
                flush(&mut cur, &mut out);
            }
            prev_lower = c.is_lowercase() || c.is_ascii_digit();
            cur.push(c);
        } else {
            flush(&mut cur, &mut out);
            prev_lower = false;
        }
    }
    flush(&mut cur, &mut out);
    out
}

fn stem(w: &str) -> String {
    let n = w.chars().count();
    if !w.is_ascii() || n <= 3 {
        return w.to_string();
    }
    if let Some(s) = w.strip_suffix("ies") {
        return format!("{s}y");
    }
    for suf in ["sses", "shes", "ches", "xes"] {
        if let Some(s) = w.strip_suffix(suf) {
            return format!("{s}{}", &suf[..suf.len() - 2]);
        }
    }
    if n > 5 {
        if let Some(s) = w.strip_suffix("ing") {
            return s.to_string();
        }
    }
    if n > 4 {
        if let Some(s) = w.strip_suffix("ed") {
            return s.to_string();
        }
    }
    if w.ends_with('s') && !w.ends_with("ss") && !w.ends_with("us") && !w.ends_with("is") {
        return w[..w.len() - 1].to_string();
    }
    w.to_string()
}

/// What search reads of a tool: its name's words (twice, so a name counts more for meaning) and its description.
fn text_of(e: &Entry) -> String {
    let name = e.name.replace("__", " ").replace(['_', '-'], " ");
    let server = e.server.as_deref().unwrap_or("");
    format!("{name}. {server}. {}", e.description)
}

struct WordIndex {
    docs: Vec<HashSet<String>>,
    df: HashMap<String, usize>,
}

impl WordIndex {
    fn new(texts: &[String]) -> WordIndex {
        let docs: Vec<HashSet<String>> = texts.iter().map(|t| words(t).into_iter().collect()).collect();
        let mut df = HashMap::new();
        for d in &docs {
            for w in d {
                *df.entry(w.clone()).or_insert(0) += 1;
            }
        }
        WordIndex { docs, df }
    }

    fn idf(&self, w: &str) -> f32 {
        let n = self.docs.len() as f32;
        let df = *self.df.get(w).unwrap_or(&0) as f32;
        (1.0 + (n - df + 0.5) / (df + 0.5)).ln()
    }

    /// The share of the query's weight that document `i` holds.
    fn score(&self, i: usize, query: &[String]) -> f32 {
        let total: f32 = query.iter().map(|q| self.idf(q)).sum();
        if total <= 0.0 {
            return 0.0;
        }
        let doc = &self.docs[i];
        let mut got = 0.0;
        for q in query {
            let w = self.idf(q);
            if doc.contains(q) {
                got += w;
            } else if q.chars().count() >= 4
                && doc
                    .iter()
                    .any(|d| d.starts_with(q.as_str()) || (d.chars().count() >= 4 && q.starts_with(d.as_str())))
            {
                got += 0.6 * w;
            }
        }
        got / total
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The model

enum Slot {
    Ready(Arc<Embedder>),
    Downloading,
    Failed(String, Instant),
}

fn slots() -> &'static Mutex<HashMap<String, Slot>> {
    static S: OnceLock<Mutex<HashMap<String, Slot>>> = OnceLock::new();
    S.get_or_init(Default::default)
}

/// Whether the model can be used now.
pub enum ModelState {
    Ready(Arc<Embedder>),
    /// Turned off with `tool_search_model: "off"`.
    Off,
    /// Being downloaded in the background; searches match words until it is ready.
    Downloading,
    Failed(String),
}

/// The model the setting names: loaded once per program; when it isn't on disk, a download starts in the
/// background and this answers [`ModelState::Downloading`]. A failed download is tried again after ten minutes.
pub fn model(setting: &str) -> ModelState {
    let Some(dir) = embed::model_dir(setting) else { return ModelState::Off };
    let key = setting.trim().to_string();
    let mut held = match slots().lock() {
        Ok(s) => s,
        Err(e) => e.into_inner(),
    };
    match held.get(&key) {
        Some(Slot::Ready(e)) => return ModelState::Ready(e.clone()),
        Some(Slot::Downloading) => return ModelState::Downloading,
        Some(Slot::Failed(why, at)) if at.elapsed() < Duration::from_secs(600) => {
            return ModelState::Failed(why.clone())
        }
        _ => {}
    }
    if embed::is_downloaded(&dir) {
        return match Embedder::load(&dir) {
            Ok(e) => {
                let e = Arc::new(e);
                held.insert(key, Slot::Ready(e.clone()));
                ModelState::Ready(e)
            }
            Err(err) => {
                let why = format!("the model in {} could not be read: {err:#}", dir.display());
                held.insert(key, Slot::Failed(why.clone(), Instant::now()));
                ModelState::Failed(why)
            }
        };
    }
    held.insert(key.clone(), Slot::Downloading);
    drop(held);
    std::thread::spawn(move || {
        let r = embed::download(&key).and_then(|d| Embedder::load(&d));
        if let Ok(mut s) = slots().lock() {
            s.insert(
                key,
                match r {
                    Ok(e) => Slot::Ready(Arc::new(e)),
                    Err(e) => Slot::Failed(format!("the model could not be downloaded: {e:#}"), Instant::now()),
                },
            );
        }
    });
    ModelState::Downloading
}

/// Wait for the model (`leeway tools`), up to `wait`.
pub fn model_waiting(setting: &str, wait: Duration) -> ModelState {
    let end = Instant::now() + wait;
    loop {
        match model(setting) {
            ModelState::Downloading if Instant::now() < end => std::thread::sleep(Duration::from_millis(200)),
            s => return s,
        }
    }
}

/// Vectors by (model folder, text).
type Vectors = Mutex<HashMap<(String, String), Arc<Vec<f32>>>>;

fn vector_cache() -> &'static Vectors {
    static C: OnceLock<Vectors> = OnceLock::new();
    C.get_or_init(Default::default)
}

fn vector(e: &Embedder, text: &str) -> Arc<Vec<f32>> {
    let key = (e.name.clone(), text.to_string());
    if let Some(v) = vector_cache().lock().ok().and_then(|c| c.get(&key).cloned()) {
        return v;
    }
    let v = Arc::new(e.embed(text));
    if let Ok(mut c) = vector_cache().lock() {
        if c.len() > 20_000 {
            c.clear();
        }
        c.insert(key, v.clone());
    }
    v
}

// ---------------------------------------------------------------------------------------------------------------
// Searching

/// How well one text matched a query.
#[derive(Clone, Copy, Debug)]
pub struct Score {
    /// The match score, 0 to 1.
    pub score: f32,
    /// The meaning score, when the model was used.
    pub meaning: Option<f32>,
    pub words: f32,
}

/// Score each of `texts` against `query`: `0.7 × meaning + 0.3 × words`, or words alone without the model. Also
/// says whether the model was used. Tool search and skill search ([`skills`]) both rank this way.
pub fn score_texts(texts: &[String], query: &str, model: &ModelState) -> (Vec<Score>, bool) {
    let q = words(query);
    let index = WordIndex::new(texts);
    let embedder = match model {
        ModelState::Ready(e) => Some(e.clone()),
        _ => None,
    };
    let qv = embedder.as_ref().map(|e| e.embed(query)).filter(|v| v.iter().any(|x| *x != 0.0));
    let scores = texts
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let w = index.score(i, &q);
            let meaning = match (&embedder, &qv) {
                (Some(m), Some(qv)) => Some(embed::cosine(qv, &vector(m, t)).max(0.0)),
                _ => None,
            };
            let score = match meaning {
                Some(m) => MEANING_WEIGHT * m + (1.0 - MEANING_WEIGHT) * w,
                None => w,
            };
            Score { score, meaning, words: w }
        })
        .collect();
    (scores, qv.is_some())
}

/// Why only words were matched, when they were.
pub fn model_note(model: &ModelState, used: bool) -> Option<String> {
    match model {
        ModelState::Ready(_) if !used => {
            Some("the query has no word the model knows, so only words were matched".into())
        }
        ModelState::Ready(_) => None,
        ModelState::Off => Some("meaning match is off (tool_search_model is \"off\")".into()),
        ModelState::Downloading => {
            Some("the meaning model is still downloading (about 30 MB), so only words were matched".into())
        }
        ModelState::Failed(why) => Some(format!("only words were matched: {why}")),
    }
}

/// Score every entry against `query` and keep those at or above the threshold, best first.
pub fn search(entries: &[Entry], query: &str, settings: &Settings, model: &ModelState) -> Results {
    let texts: Vec<String> = entries.iter().map(text_of).collect();
    let (scores, used) = score_texts(&texts, query, model);
    let mut hits: Vec<Hit> = entries
        .iter()
        .zip(scores)
        .map(|(e, s)| Hit { entry: e.clone(), score: s.score, meaning: s.meaning, words: s.words })
        .collect();
    hits.sort_by(|a, b| b.score.total_cmp(&a.score).then_with(|| a.entry.name.cmp(&b.entry.name)));
    hits.retain(|h| h.score >= settings.threshold && h.score > 0.0);
    hits.truncate(settings.limit.max(1));
    Results {
        query: query.to_string(),
        hits,
        method: if used { "meaning and words".into() } else { "words".into() },
        threshold: settings.threshold,
        searched: entries.len(),
        unreachable: vec![],
        note: model_note(model, used),
    }
}

/// Every tool scored, best first, with no threshold (`leeway tools search --all`, for choosing a threshold).
pub fn rank_all(entries: &[Entry], query: &str, model: &ModelState) -> Results {
    let s = Settings { threshold: 0.0, limit: entries.len().max(1), model: String::new() };
    let mut r = search(entries, query, &s, model);
    r.threshold = 0.0;
    r
}

fn compact_schema(v: &Value) -> String {
    let s = serde_json::to_string(v).unwrap_or_default();
    if s.chars().count() > 1500 {
        format!("{}… (cut; the whole schema comes with the tool)", s.chars().take(1500).collect::<String>())
    } else {
        s
    }
}

fn pct(x: f32) -> String {
    format!("{}%", (x * 100.0).round() as i64)
}

/// The results as text for the model.
pub fn render(r: &Results) -> String {
    let mut out = String::new();
    if r.hits.is_empty() {
        out.push_str("No tool found.");
    } else {
        out.push_str(&format!(
            "{} tool{} match \"{}\" (matched by {}; showing a match of {} or more):\n",
            r.hits.len(),
            if r.hits.len() == 1 { "" } else { "s" },
            r.query,
            r.method,
            pct(r.threshold)
        ));
        for (i, h) in r.hits.iter().enumerate() {
            let e = &h.entry;
            let desc: String = e.description.lines().next().unwrap_or("").chars().take(300).collect();
            out.push_str(&format!("{}. {} ({}), match {}\n   {}\n", i + 1, e.name, e.source, pct(h.score), desc));
            out.push_str(&format!("   How: {}\n   Arguments: {}\n", e.how(), compact_schema(&e.parameters)));
        }
    }
    for u in &r.unreachable {
        out.push_str(&format!(
            "\nCouldn't reach the MCP server {}{}: {}",
            u.server,
            if u.saved { " (searched its last saved tool list)" } else { "" },
            u.error.lines().next().unwrap_or("")
        ));
    }
    if let Some(n) = &r.note {
        out.push_str(&format!("\nNote: {n}."));
    }
    out.trim_end().to_string()
}

// ---------------------------------------------------------------------------------------------------------------
// The session's tool

/// `search_tools`: searches the tools of the session it was added to.
pub struct SearchTool {
    entries: Vec<Entry>,
    /// Servers that didn't start for this session, and why.
    failed: Vec<(String, String)>,
    links: Vec<Arc<Link>>,
    settings: Settings,
}

impl Tool for SearchTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: NAME.into(),
            description: "Find the tools that fit a task among this session's tools (MCP servers, including those \
                          reached with the `mcp` command, plugins, the workbench and built-in tools), by meaning and \
                          by words. Returns each tool that matches well enough with where it comes from, a match \
                          score, how to call it and its arguments schema, or \"No tool found\". Use it when you don't \
                          know which tool does something."
                .into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "query": {"type": "string", "description": "What the tool should do, in a few words."},
                    "limit": {"type": "integer", "description": "The most tools to return (default 5)."}
                },
                "required": ["query"]
            }),
        }
    }

    fn call(&self, args: &Value, _ctx: &ToolContext<'_>) -> Result<String, String> {
        let query = args.get("query").and_then(Value::as_str).unwrap_or("").trim();
        if query.is_empty() {
            return Err("search_tools: say what the tool should do in query".into());
        }
        let mut s = self.settings.clone();
        if let Some(l) = args.get("limit").and_then(Value::as_u64) {
            s.limit = (l as usize).clamp(1, 50);
        }
        let mut r = search(&self.entries, query, &s, &model(&s.model));
        r.unreachable = self
            .failed
            .iter()
            .map(|(server, error)| Unreachable { server: server.clone(), error: error.clone(), saved: false })
            .collect();
        for l in &self.links {
            if l.is_down() {
                r.unreachable.push(Unreachable {
                    server: l.name().to_string(),
                    error: "disconnected; retried and gave up".into(),
                    saved: false,
                });
            }
        }
        Ok(render(&r))
    }
}

/// Add `search_tools` to a session's registry, once every other tool is in it. `mcp` is what connecting to the
/// session's servers gave (its code-mode tools are searched too, and its failures named). Sessions without MCP
/// servers get no search: every tool they have is already in front of the model.
pub fn add_search_tool(r: &mut Registry, mcp: Option<&crate::Connected>, config: &Config) {
    let Some(c) = mcp else { return };
    if c.tools.is_empty() && c.failures.is_empty() {
        return;
    }
    let settings = Settings::from_config(config);
    set_defaults(settings.clone());
    let mut entries: Vec<Entry> = r
        .tools()
        .iter()
        .filter(|t| t.spec().name != NAME)
        .map(|t| Entry::of_tool(t.as_ref(), r.tool_origin(&t.spec().name)))
        .collect();
    let direct: HashSet<String> = entries.iter().map(|e| e.name.clone()).collect();
    for t in &c.tools {
        if !direct.contains(&leeway_core::tool::Tool::spec(t.as_ref()).name) {
            if let Some(e) = Entry::of_definition(t.server(), t.definition(), "mcp") {
                entries.push(e);
            }
        }
    }
    r.add_tool(Arc::new(SearchTool {
        entries,
        failed: c.failures.iter().map(|f| (f.server.clone(), f.error.clone())).collect(),
        links: c.clients.clone(),
        settings,
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, server: &str, desc: &str) -> Entry {
        Entry::of_definition(server, &json!({"name": name, "description": desc}), "tool").unwrap()
    }

    fn sample() -> Vec<Entry> {
        vec![
            entry("create_issue", "github", "Create a new issue in a GitHub repository."),
            entry("list_pull_requests", "github", "List pull requests in a repository."),
            entry("send_message", "slack", "Post a message to a Slack channel."),
            entry("read_file", "files", "Read a file from disk."),
        ]
    }

    #[test]
    fn words_split_names_and_drop_common_words() {
        assert_eq!(words("createIssue for the repos"), vec!["create", "issue", "repo"]);
        assert_eq!(words("github__list_pull_requests"), vec!["github", "list", "pull", "request"]);
        assert_eq!(words("searching files"), vec!["search", "file"]);
    }

    #[test]
    fn words_alone_rank_and_keep_only_good_matches() {
        let s = Settings { model: "off".into(), ..Settings::default() };
        let r = search(&sample(), "create a github issue", &s, &ModelState::Off);
        assert_eq!(r.method, "words");
        assert_eq!(r.hits[0].entry.name, "github__create_issue");
        assert!(r.hits[0].score > 0.9, "{}", r.hits[0].score);
        assert!(r.hits.iter().all(|h| h.score >= s.threshold));
        let none = search(&sample(), "book a flight to Lisbon", &s, &ModelState::Off);
        assert!(none.hits.is_empty());
        assert!(render(&none).starts_with("No tool found."), "{}", render(&none));
    }

    #[test]
    fn meaning_finds_what_words_miss() {
        // A model where "bug" and "issue" share a direction.
        let tmp = tempfile::tempdir().unwrap();
        let vocab =
            ["[PAD]", "[UNK]", "bug", "issue", "open", "create", "message", "post", "file", "read", "slack", "channel"];
        let rows = vec![
            vec![0.0, 0.0, 0.0],
            vec![0.0, 0.0, 0.0],
            vec![1.0, 0.0, 0.0],
            vec![1.0, 0.1, 0.0],
            vec![0.3, 0.2, 0.0],
            vec![0.3, 0.2, 0.0],
            vec![0.0, 1.0, 0.0],
            vec![0.0, 0.9, 0.1],
            vec![0.0, 0.0, 1.0],
            vec![0.0, 0.1, 1.0],
            vec![0.0, 1.0, 0.0],
            vec![0.0, 1.0, 0.0],
        ];
        embed::write_test_model(tmp.path(), &vocab, &rows).unwrap();
        let m = ModelState::Ready(Arc::new(Embedder::load(tmp.path()).unwrap()));
        let s = Settings::default();
        let r = search(&sample(), "open a bug", &s, &m);
        assert_eq!(r.method, "meaning and words");
        assert_eq!(r.hits.first().map(|h| h.entry.name.as_str()), Some("github__create_issue"), "{}", render(&r));
        assert!(r.hits.iter().all(|h| h.entry.server.as_deref() == Some("github")), "{}", render(&r));
    }

    #[test]
    fn rendered_results_say_how_to_call_and_who_was_unreachable() {
        let mut e = sample();
        e[2].call = "mcp".into();
        e[2].name = "send_message".into();
        let s = Settings { model: "off".into(), ..Settings::default() };
        let mut r = search(&e, "post slack message", &s, &ModelState::Off);
        r.unreachable.push(Unreachable { server: "jira".into(), error: "connection refused".into(), saved: false });
        let text = render(&r);
        assert!(text.contains("send_message (MCP server slack), match "), "{text}");
        assert!(text.contains("How: mcp call slack send_message"), "{text}");
        assert!(text.contains("Couldn't reach the MCP server jira: connection refused"), "{text}");
        assert!(text.contains("Note: meaning match is off"), "{text}");
    }
}
