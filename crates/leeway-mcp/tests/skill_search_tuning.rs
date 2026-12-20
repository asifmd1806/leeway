//! How well skill search (`find_skills`) does with the real embedding model, on tests/data/skill_search_set.json:
//! skills like those people keep, queries with the skill that should answer them, and queries no skill fits. Like
//! tests/search_tuning.rs, this runs only when LEEWAY_TOOL_SEARCH_MODEL names a folder holding the model:
//!
//!     LEEWAY_TOOL_SEARCH_MODEL=~/.leeway/models/minishlab--potion-base-8M cargo test -p leeway-mcp --test skill_search_tuning -- --nocapture
#![allow(clippy::unwrap_used)]

use leeway_core::skills::Skill;
use leeway_mcp::search::{embed::Embedder, skills, ModelState, Settings};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[test]
fn default_threshold_finds_skills_and_drops_unrelated_queries() {
    let Ok(dir) = std::env::var("LEEWAY_TOOL_SEARCH_MODEL") else {
        eprintln!("skipped: set LEEWAY_TOOL_SEARCH_MODEL to the model's folder");
        return;
    };
    let set: Value =
        serde_json::from_str(include_str!("data/skill_search_set.json")).expect("skill_search_set.json reads");
    let list: Vec<Skill> = set["skills"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| {
            let name = s["name"].as_str().unwrap().to_string();
            Skill {
                path: PathBuf::from(format!("/s/{name}/SKILL.md")),
                name,
                description: s["description"].as_str().unwrap().into(),
                model_invocation: true,
            }
        })
        .collect();
    let model = ModelState::Ready(Arc::new(Embedder::load(Path::new(&dir)).expect("the model loads")));
    let settings = Settings { limit: skills::DEFAULT_LIMIT, ..Settings::default() };
    let (mut found, mut first, mut wanted, mut stray) = (0, 0, 0, 0);
    for q in set["queries"].as_array().unwrap() {
        let query = q["query"].as_str().unwrap();
        let r = skills::search(&list, query, &settings, &model, Path::new("/h"), Path::new("/w"));
        let top: Vec<String> = r.hits.iter().map(|h| format!("{} {:.2}", h.name, h.score)).collect();
        match q["skill"].as_str() {
            Some(want) => {
                wanted += 1;
                let hit = r.hits.iter().any(|h| h.name == want);
                found += hit as usize;
                first += (r.hits.first().map(|h| h.name.as_str()) == Some(want)) as usize;
                eprintln!("{} {query:?} wants {want}: {top:?}", if hit { "found " } else { "MISSED" });
            }
            None => {
                stray += !r.hits.is_empty() as usize;
                eprintln!("{} {query:?} (nothing fits): {top:?}", if r.hits.is_empty() { "none  " } else { "STRAY " });
            }
        }
    }
    eprintln!(
        "found {found} of {wanted} ({first} ranked first) at threshold {}; {stray} unrelated queries returned a skill",
        settings.threshold
    );
    assert_eq!(stray, 0, "a query no skill fits returned skills");
    assert!(found * 10 >= wanted * 7, "only {found} of {wanted} queries found their skill");
}
