//! How well tool search does with the real embedding model, on tests/data/tool_search_set.json: tools modelled on
//! popular MCP servers, queries with the tool that should answer them, and queries no tool fits. The model isn't
//! downloaded in tests, so this runs only when LEEWAY_TOOL_SEARCH_MODEL names a folder holding it (for instance
//! ~/.leeway/models/minishlab--potion-base-8M after `leeway tools model`):
//!
//!     LEEWAY_TOOL_SEARCH_MODEL=~/.leeway/models/minishlab--potion-base-8M cargo test -p leeway-mcp --test search_tuning -- --nocapture
//!
//! It prints each query's outcome. Use it when changing the default threshold, the weights or the model.
#![allow(clippy::unwrap_used)]

use leeway_mcp::search::{self, embed::Embedder, Entry, ModelState, Settings};
use serde_json::{json, Value};
use std::sync::Arc;

#[test]
fn default_threshold_keeps_good_matches_and_drops_unrelated_queries() {
    let Ok(dir) = std::env::var("LEEWAY_TOOL_SEARCH_MODEL") else {
        eprintln!("skipped: set LEEWAY_TOOL_SEARCH_MODEL to the model's folder");
        return;
    };
    let set: Value =
        serde_json::from_str(include_str!("data/tool_search_set.json")).expect("tool_search_set.json reads");
    let entries: Vec<Entry> = set["tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|t| {
            Entry::of_definition(
                t["server"].as_str().unwrap(),
                &json!({"name": t["name"], "description": t["description"]}),
                "tool",
            )
        })
        .collect();
    let model = ModelState::Ready(Arc::new(Embedder::load(std::path::Path::new(&dir)).expect("the model loads")));
    let settings = Settings::default();
    let (mut found, mut wanted, mut stray) = (0, 0, 0);
    for q in set["queries"].as_array().unwrap() {
        let query = q["query"].as_str().unwrap();
        let r = search::search(&entries, query, &settings, &model);
        let top: Vec<String> = r.hits.iter().map(|h| format!("{} {:.2}", h.entry.name, h.score)).collect();
        match q["tool"].as_str() {
            Some(tool) => {
                wanted += 1;
                let hit = r.hits.iter().any(|h| h.entry.name == tool);
                found += hit as usize;
                eprintln!("{} {query:?} wants {tool}: {top:?}", if hit { "found " } else { "MISSED" });
            }
            None => {
                stray += !r.hits.is_empty() as usize;
                eprintln!("{} {query:?} (nothing fits): {top:?}", if r.hits.is_empty() { "none  " } else { "STRAY " });
            }
        }
    }
    eprintln!(
        "found {found} of {wanted} at threshold {}; {stray} unrelated queries returned a tool",
        settings.threshold
    );
    assert_eq!(stray, 0, "a query no tool fits returned tools");
    assert!(found * 10 >= wanted * 7, "only {found} of {wanted} queries found their tool");
}
