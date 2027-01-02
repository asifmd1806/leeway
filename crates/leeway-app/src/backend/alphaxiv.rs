//! Read-only alphaXiv browsing from the Library. Reuses the Research workbench's existing
//! MCP authentication, never exposes the token to the webview, and never writes to alphaXiv.
use super::*;
use serde::Serialize;
use std::time::Duration;

#[derive(Serialize)]
struct Paper {
    id: String,
    title: String,
    url: String,
    arxiv: Option<String>,
    year: Option<u32>,
}

#[derive(Serialize)]
struct Folder {
    id: String,
    name: String,
    paper_count: u64,
    papers_truncated: bool,
    papers: Vec<Paper>,
}

const BAD_RESPONSE: &str = "alphaXiv returned an unreadable response. Try again.";
const SIGN_IN: &str = "Connect alphaXiv in Settings > Research, then try again.";

// The provider's raw errors may include its own HTTP body or authentication challenge.
// No part of those strings should be returned to the webview or logged.
fn service_error(raw: &str) -> String {
    let lower = raw.to_ascii_lowercase();
    if lower.contains("401")
        || lower.contains("403")
        || lower.contains("sign-in")
        || lower.contains("sign in")
        || lower.contains("needs more access")
        || lower.contains("insufficient_scope")
        || lower.contains("invalid token")
        || lower.contains("api key")
        || lower.contains("unauthorized")
        || lower.contains("authentication")
        || lower.contains("forbidden")
    {
        SIGN_IN.into()
    } else if lower.contains("429") || lower.contains("rate limit") || lower.contains("quota") {
        "alphaXiv has limited this request. Try again later.".into()
    } else {
        "Could not reach alphaXiv or complete the request. Check the connection and retry.".into()
    }
}

impl Backend {
    pub(super) fn alphaxiv_read(&self, search: Option<&str>) -> Res<Value> {
        let (entry, url, _) = self.workbench_mcp_entry("research", "alphaxiv")?;
        let store = leeway_mcp::auth::Store::load(&leeway_mcp::auth_path()).map_err(|_| SIGN_IN.to_string())?;
        if !store.signed_in(&url) {
            return Err(SIGN_IN.into());
        }
        // Use the installed workbench's endpoint, not one supplied by the front end. This
        // client picks the stored API key ahead of OAuth and handles Streamable HTTP/SSE.
        let spec = leeway_mcp::ServerSpec::parse("alphaxiv", &entry)
            .map_err(|_| BAD_RESPONSE.to_string())?
            .ok_or("alphaXiv is disabled in Research settings.")?;
        let (name, arguments) = match search {
            Some(q) if !q.is_empty() && q.chars().count() <= 200 => ("lookup_paper", json!({"query": q})),
            Some(_) => return Err("Enter a paper title or method (up to 200 characters).".into()),
            None => ("list_library", json!({"include_papers": true})),
        };
        // This is an ephemeral read-only client, not the open agent's MCP connection.
        let mut spec = spec;
        spec.startup_timeout_s = 15;
        let client = leeway_mcp::Client::start(&spec, Path::new(".")).map_err(|e| service_error(&e.to_string()))?;
        let result = client
            .request("tools/call", json!({"name": name, "arguments": arguments}), Duration::from_secs(25), None)
            .map_err(|e| service_error(&e.to_string()))?;
        if result["isError"].as_bool() == Some(true) {
            return Err(service_error(&text_content(&result)));
        }
        if search.is_some() {
            Ok(json!({"papers": lookup_results(&result)?}))
        } else {
            Ok(json!({"folders": folders(&result)?}))
        }
    }
}

fn text_content(result: &Value) -> String {
    result["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|c| c["type"] == "text")
        .filter_map(|c| c["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

// MCP tools may return typed structuredContent or JSON in their text content.
fn object_content(result: &Value) -> Result<Value, String> {
    if result["structuredContent"].is_object() {
        return Ok(result["structuredContent"].clone());
    }
    let text = text_content(result);
    if text.len() > 8 * 1024 * 1024 {
        return Err(BAD_RESPONSE.into());
    }
    serde_json::from_str(&text).map_err(|_| BAD_RESPONSE.into())
}

fn field<'a>(v: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter().find_map(|key| v[*key].as_str()).filter(|s| !s.trim().is_empty())
}

/// A stable public arXiv identifier, not a URL or a relative path. The older archive
/// form may contain a slash, but never a traversal component.
pub(super) fn public_arxiv_id(id: &str) -> Option<String> {
    use leeway_workbench_research::library::{parse_ref, Ref};
    if id.contains("..") || !id.chars().next().is_some_and(|c| c.is_ascii_alphanumeric()) {
        return None;
    }
    match parse_ref(id) {
        Some(Ref::Arxiv(canonical)) if canonical == id => Some(canonical),
        _ => None,
    }
}

fn paper(id: &str, title: &str, date: Option<&str>, private: bool) -> Result<Paper, String> {
    // Only stable paper IDs are accepted, never returned URLs. Old arXiv IDs can include
    // one slash; other alphaXiv IDs are single path segments. No query/fragment/traversal.
    let arxiv = public_arxiv_id(id);
    if id.is_empty()
        || id.len() > 180
        || title.trim().is_empty()
        || title.len() > 4000
        || (arxiv.is_none()
            && (!id.chars().next().is_some_and(|c| c.is_ascii_alphanumeric())
                || !id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
                || id.contains("..")))
    {
        return Err(BAD_RESPONSE.into());
    }
    let year = date.and_then(|s| s.get(..4)).and_then(|s| s.parse::<u32>().ok()).filter(|y| *y >= 1000);
    Ok(Paper {
        id: id.into(),
        title: title.trim().into(),
        url: format!("https://www.alphaxiv.org/abs/{id}"),
        arxiv: arxiv.filter(|_| !private),
        year,
    })
}

fn paper_from_json(v: &Value) -> Result<Paper, String> {
    let id = field(v, &["universal_paper_id", "id"]).ok_or(BAD_RESPONSE)?;
    let title = field(v, &["title"]).ok_or(BAD_RESPONSE)?;
    let date = field(v, &["publication_date"]);
    let private = v["is_private"].as_bool() == Some(true)
        || v["is_uploaded"].as_bool() == Some(true)
        || v["is_public"].as_bool() == Some(false)
        || matches!(field(v, &["type", "paper_type"]), Some("private" | "uploaded"));
    paper(id, title, date, private)
}

fn folders(result: &Value) -> Res<Vec<Folder>> {
    let value = object_content(result)?;
    let list = value["folders"].as_array().or_else(|| value.as_array()).ok_or(BAD_RESPONSE)?;
    if list.len() > 1000 {
        return Err(BAD_RESPONSE.into());
    }
    let mut out = Vec::new();
    for f in list {
        let id = field(f, &["folder_id"]).ok_or(BAD_RESPONSE)?;
        let name = field(f, &["name"]).ok_or(BAD_RESPONSE)?;
        let count = f["paper_count"].as_u64().ok_or(BAD_RESPONSE)?;
        let rows = f["papers"].as_array().ok_or(BAD_RESPONSE)?;
        if id.len() > 200 || name.len() > 1000 || rows.len() > 50 {
            return Err(BAD_RESPONSE.into());
        }
        let papers = rows.iter().map(paper_from_json).collect::<Result<Vec<_>, _>>()?;
        out.push(Folder {
            id: id.into(),
            name: name.into(),
            paper_count: count,
            papers_truncated: f["papers_truncated"].as_bool().unwrap_or(false) || count > papers.len() as u64,
            papers,
        });
    }
    Ok(out)
}

fn lookup_results(result: &Value) -> Res<Vec<Paper>> {
    if let Some(rows) = result["structuredContent"]["papers"].as_array() {
        if rows.len() > 10 {
            return Err(BAD_RESPONSE.into());
        }
        return rows.iter().map(paper_from_json).collect();
    }
    // The documented title lookup returns up to ten rows with [ID=...] **Title** (link).
    // Never send the raw response through a Markdown renderer or follow its links.
    let raw = text_content(result);
    if raw.len() > 256 * 1024 {
        return Err(BAD_RESPONSE.into());
    }
    let mut papers = Vec::new();
    for line in raw.lines() {
        let Some((_, tail)) = line.split_once("[ID=") else { continue };
        let (id, rest) = tail.split_once(']').ok_or(BAD_RESPONSE)?;
        let (_, bold) = rest.split_once("**").ok_or(BAD_RESPONSE)?;
        let (title, _) = bold.split_once("**").ok_or(BAD_RESPONSE)?;
        let p = paper(id.trim(), title, None, false)?;
        if !papers.iter().any(|previous: &Paper| previous.id == p.id) {
            papers.push(p);
        }
        if papers.len() > 10 {
            return Err(BAD_RESPONSE.into());
        }
    }
    let lower = raw.trim().to_ascii_lowercase();
    if papers.is_empty()
        && !(lower.starts_with("no ")
            && (lower.contains("paper")
                || lower.contains("match")
                || lower.contains("result")
                || lower.contains("candidate")))
    {
        return Err(BAD_RESPONSE.into());
    }
    Ok(papers)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn parses_documented_mcp_results_and_rejects_unknown_shapes() {
        let data = json!({"folders": [{
            "folder_id": "opaque", "name": "Reading", "paper_count": 54,
            "papers_truncated": true, "papers": [
                {"id": "2412.09871", "title": "Byte Latent Transformer", "publication_date": "2024-12-13", "is_public": true},
                {"id": "001-private", "title": "Private notes", "type": "private"}
            ]
        }]});
        let f = folders(&json!({"content":[{"type":"text","text": data.to_string()}]})).unwrap();
        assert!(f[0].papers_truncated);
        assert_eq!(f[0].papers[0].arxiv.as_deref(), Some("2412.09871"));
        assert_eq!(f[0].papers[0].year, Some(2024));
        assert!(f[0].papers[1].arxiv.is_none());
        assert_eq!(folders(&json!({"structuredContent":{"folders":[]}})).unwrap().len(), 0);
        assert!(folders(&json!({"content":[{"type":"text","text":"Unexpected response"}]})).is_err());
        assert!(paper("evil/../path", "bad", None, false).is_err());
        assert!(public_arxiv_id("../1234567").is_none());
        assert_eq!(public_arxiv_id("hep-th/9901001").as_deref(), Some("hep-th/9901001"));
        assert!(paper("javascript:alert(1)", "bad", None, false).is_err());
    }

    #[test]
    fn title_search_uses_only_ids_and_title_not_returned_link() {
        let r = json!({"content": [{"type":"text","text":"1. [ID=2412.09871] **Byte Latent Transformer** (https://example.invalid/whatever)\n2. [ID=2412.09871] **Duplicate** (link)"}]});
        let p = lookup_results(&r).unwrap();
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].url, "https://www.alphaxiv.org/abs/2412.09871");
        assert!(lookup_results(&json!({"content":[{"type":"text","text":"No papers found."}]})).unwrap().is_empty());
        assert!(lookup_results(&json!({"content":[{"type":"text","text":"The service is not ready"}]})).is_err());
        assert_eq!(service_error("HTTP 401 token=fixture-key"), SIGN_IN);
        assert_eq!(service_error("alphaxiv needs more access (scope library): run leeway mcp login alphaxiv (or use Sign in under Settings)"), SIGN_IN);
        assert!(!service_error("secret fixture-key").contains("fixture-key"));
    }
}
