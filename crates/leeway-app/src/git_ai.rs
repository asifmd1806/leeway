//! AI help in the Changes view: a commit message written from the staged changes, an explanation of a commit, and
//! picking which unstaged changes match a description, to stage only those. Each is one model call, on the cheapest of
//! the person's selected models when there is one (see the backend's `git_ai`).

use leeway_core::git::ai_input::Change;
use leeway_core::item::Item;
use leeway_core::provider::{Provider, ProviderError, Request};

pub const MESSAGE_PROMPT: &str =
    "Write a git commit message for the staged changes below. First line: what the change \
does, in the imperative, under 72 characters, without a trailing full stop. Then, only when the change needs it, a \
blank line and a short body on why, wrapped at 72 characters. Follow the style of the repository's recent subjects. \
Reply with the message only: no quotes, no code fences, no preamble.";

pub const EXPLAIN_PROMPT: &str =
    "Explain the git commit below to a developer who knows the codebase a little: what it \
changes, why it most likely does, and anything a reviewer should look at. Be brief: a short paragraph, then a few \
bullet points if they help. Plain Markdown, no headings.";

pub const PICK_PROMPT: &str =
    "Below are the unstaged changes in a repository, each with a number, and a description of \
the changes the person wants to stage. Reply with a JSON array of the numbers of the changes that match the \
description, such as [1, 4], and nothing else. Reply [] when none match.";

fn ask(
    provider: &dyn Provider,
    config: &leeway_core::Config,
    system: &str,
    text: String,
) -> Result<String, ProviderError> {
    let items = vec![Item::user_text(text)];
    let mut cfg = config.clone();
    cfg.stream = false;
    cfg.max_output_tokens = Some(cfg.max_output_tokens.map_or(2048, |m| m.min(2048)));
    let req = Request { system, items: &items, tools: &[], config: &cfg, session_id: "git-help" };
    let resp = provider.complete(&req)?;
    Ok(resp
        .items
        .iter()
        .filter_map(|i| match i {
            Item::Assistant { text } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_string())
}

/// A model's commit message with any fences or quotes around it taken off.
pub fn clean_message(answer: &str) -> String {
    let t = answer.trim();
    let t = t.strip_prefix("```").map(|r| r.split_once('\n').map_or(r, |(_, b)| b)).unwrap_or(t);
    let t = t.strip_suffix("```").unwrap_or(t).trim();
    t.trim_matches(|c| c == '"' || c == '`').trim().to_string()
}

pub fn commit_message(
    provider: &dyn Provider,
    config: &leeway_core::Config,
    staged: &str,
    subjects: &[String],
) -> Result<String, ProviderError> {
    let recent = if subjects.is_empty() { "(none yet)".to_string() } else { subjects.join("\n") };
    let text =
        format!("{MESSAGE_PROMPT}\n\n<recent_subjects>\n{recent}\n</recent_subjects>\n\n<staged>\n{staged}\n</staged>");
    let m = clean_message(&ask(provider, config, "You write git commit messages.", text)?);
    if m.is_empty() {
        return Err(ProviderError::Other("the model wrote no message".into()));
    }
    Ok(m)
}

pub fn explain(
    provider: &dyn Provider,
    config: &leeway_core::Config,
    commit: &str,
    agents: Option<&str>,
) -> Result<String, ProviderError> {
    let notes = agents.map(|a| format!("\n\n<repository_notes>\n{a}\n</repository_notes>")).unwrap_or_default();
    let text = format!("{EXPLAIN_PROMPT}{notes}\n\n<commit>\n{commit}\n</commit>");
    ask(provider, config, "You explain git commits.", text)
}

/// The numbers (1-based, as the model saw them) in a reply such as `[1, 4]`, kept to those in range.
pub fn parse_picks(answer: &str, count: usize) -> Result<Vec<usize>, String> {
    let (Some(a), Some(b)) = (answer.find('['), answer.rfind(']')) else {
        return Err("the model's choice couldn't be read".into());
    };
    let v: Vec<serde_json::Value> =
        serde_json::from_str(&answer[a..=b]).map_err(|_| "the model's choice couldn't be read".to_string())?;
    let mut out: Vec<usize> =
        v.iter().filter_map(|n| n.as_u64()).map(|n| n as usize).filter(|n| (1..=count).contains(n)).collect();
    out.sort_unstable();
    out.dedup();
    Ok(out)
}

/// Which of `changes` match `description`: their places in the list.
pub fn pick(
    provider: &dyn Provider,
    config: &leeway_core::Config,
    description: &str,
    changes: &[Change],
) -> Result<Vec<usize>, ProviderError> {
    let mut listing = String::new();
    for (i, c) in changes.iter().enumerate() {
        let what = if c.hunk.is_some() { "" } else { " (new file)" };
        listing.push_str(&format!("#{} {}{what}\n{}\n", i + 1, c.path, c.text));
    }
    let text =
        format!("{PICK_PROMPT}\n\n<description>\n{description}\n</description>\n\n<changes>\n{listing}</changes>");
    let answer = ask(provider, config, "You pick changes to stage.", text)?;
    let picks = parse_picks(&answer, changes.len()).map_err(ProviderError::Other)?;
    Ok(picks.into_iter().map(|n| n - 1).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use leeway_core::testing::{reply, ScriptedProvider};

    #[test]
    fn a_message_comes_back_without_fences_or_quotes() {
        assert_eq!(clean_message("```\nFix the build\n```"), "Fix the build");
        assert_eq!(clean_message("\"Add tests\""), "Add tests");
        let p = ScriptedProvider::new(vec![reply("Speed up the parser\n\nIt read every line twice.")]);
        let m = commit_message(&p, &leeway_core::Config::default(), "+fast", &["Fix it".into()]).unwrap();
        assert_eq!(m, "Speed up the parser\n\nIt read every line twice.");
        let sent = p.requests()[0][0].text();
        assert!(sent.contains("<staged>\n+fast") && sent.contains("Fix it"));
    }

    #[test]
    fn picks_are_read_and_kept_in_range() {
        assert_eq!(parse_picks("Sure: [3, 1, 3, 9]", 4).unwrap(), [1, 3]);
        assert_eq!(parse_picks("[]", 4).unwrap(), Vec::<usize>::new());
        assert!(parse_picks("none", 4).is_err());
        let changes = vec![
            Change { path: "a.rs".into(), hunk: Some(0), text: "+x".into() },
            Change { path: "b.rs".into(), hunk: None, text: "+y".into() },
        ];
        let p = ScriptedProvider::new(vec![reply("[2]")]);
        assert_eq!(pick(&p, &leeway_core::Config::default(), "the new file", &changes).unwrap(), [1]);
        assert!(p.requests()[0][0].text().contains("#2 b.rs (new file)"));
    }

    #[test]
    fn an_explanation_reads_the_repository_notes() {
        let p = ScriptedProvider::new(vec![reply("It renames a function.")]);
        let e = explain(&p, &leeway_core::Config::default(), "commit abc", Some("Be brief.")).unwrap();
        assert_eq!(e, "It renames a function.");
        assert!(p.requests()[0][0].text().contains("<repository_notes>\nBe brief."));
    }
}
