//! `leeway skills search WORDS`: the skills that fit a job, ranked as the `find_skills` tool ranks them (see
//! leeway_mcp::search::skills).

use clap::Subcommand;
use leeway_core::skills::Skill;
use leeway_core::Config;
use leeway_mcp::search::{self, skills, Settings};
use std::path::Path;
use std::time::Duration;

#[derive(Subcommand, Debug)]
pub enum SkillsCmd {
    /// Find the skills that fit WORDS, by meaning and words. Only skills whose match score reaches the threshold
    /// are shown; with none, "No skill found".
    Search {
        /// The task.
        #[arg(required = true)]
        words: Vec<String>,
        /// The lowest match score shown, 0 to 1 (default: tool_search_threshold, 0.4).
        #[arg(long)]
        threshold: Option<f32>,
        /// The most skills shown.
        #[arg(long, default_value_t = skills::DEFAULT_LIMIT)]
        limit: usize,
        /// Show every skill with its scores, ignoring the threshold (to choose one).
        #[arg(long)]
        all: bool,
        /// Print JSON.
        #[arg(long)]
        json: bool,
    },
}

fn pct(x: f32) -> String {
    format!("{:>3}%", (x * 100.0).round() as i64)
}

/// Search `all` (every skill here, those hidden from the model included, as `leeway skills` lists them).
pub fn run(action: &SkillsCmd, all_skills: &[Skill], config: &Config, cwd: &Path) -> anyhow::Result<i32> {
    let SkillsCmd::Search { words, threshold, limit, all, json } = action;
    let mut s = Settings::from_config(config);
    if let Some(t) = threshold {
        s.threshold = t.clamp(0.0, 1.0);
    }
    s.limit = (*limit).max(1);
    let model = match search::model(&s.model) {
        search::ModelState::Downloading => {
            if !*json {
                eprintln!("Downloading the meaning model {} (about 30 MB, once)…", s.model);
            }
            search::model_waiting(&s.model, Duration::from_secs(180))
        }
        m => m,
    };
    let query = words.join(" ");
    let home = leeway_core::config::home();
    let res = if *all {
        skills::rank_all(all_skills, &query, &model, &home, cwd)
    } else {
        skills::search(all_skills, &query, &s, &model, &home, cwd)
    };
    if *json {
        println!("{}", serde_json::to_string_pretty(&res)?);
        return Ok(if res.hits.is_empty() { 1 } else { 0 });
    }
    if res.hits.is_empty() {
        println!("No skill found.");
    }
    for h in &res.hits {
        let detail = match h.meaning {
            Some(m) if *all => format!("  (meaning {}, words {})", pct(m).trim(), pct(h.words).trim()),
            _ => String::new(),
        };
        println!("{}  {}  {}{detail}", pct(h.score), h.name, h.source);
        println!("      {}", h.description);
        println!("      {}", h.path);
    }
    if let Some(n) = &res.note {
        println!("Note: {n}.");
    }
    Ok(if res.hits.is_empty() { 1 } else { 0 })
}
