//! Prompt suggestions: after a reply, one short call guesses the message the person is likely to send next, for the
//! app to offer in the empty message box. Off unless the app turns it on, because each guess is a model call.
//!
//! The guess is a small job, so it goes to the cheapest of the person's selected models (see [`choose`]). The
//! session's own model is the fallback.

use crate::catalog::HelperModel;
use crate::item::Item;
use crate::provider::{Provider, ProviderError, Request, Usage};

pub const SUGGEST_PROMPT: &str = "Below is the end of a session between a person and a coding agent. Guess the next \
message the person is most likely to type, in their voice: a short, concrete instruction or question that follows \
from the agent's last reply (for example \"run the tests\" or \"commit this\"). Reply with that message only, under \
15 words, without quotes. If there is no clear next step, reply NONE.";

/// The cheapest of the person's selected models (see [`crate::models_file`]) when it costs less than the session's
/// own, with its lowest effort level; the faster one on a tie. None means the session's model.
pub fn choose(config: &crate::Config, registry: &crate::plugin::Registry) -> Option<HelperModel> {
    let entries = crate::models_file::selected(config, &crate::catalog::providers(registry));
    pick(config, &entries)
}

fn pick(config: &crate::Config, entries: &[crate::models_file::Entry]) -> Option<HelperModel> {
    let own = entries
        .iter()
        .find(|e| e.provider == config.provider && e.model == config.model)
        .and_then(|e| e.blended_price())
        .or_else(|| crate::meter::builtin_pricing(&config.model).map(|p| (3.0 * p.input + p.output) / 4.0 * 1e6));
    let best = entries
        .iter()
        .filter(|e| !(e.provider == config.provider && e.model == config.model))
        .filter_map(|e| e.blended_price().map(|p| (p, e)))
        .filter(|(p, _)| own.is_none_or(|o| *p < o))
        .min_by(|(pa, a), (pb, b)| {
            pa.partial_cmp(pb).unwrap_or(std::cmp::Ordering::Equal).then_with(|| {
                b.speed.unwrap_or(0.0).partial_cmp(&a.speed.unwrap_or(0.0)).unwrap_or(std::cmp::Ordering::Equal)
            })
        })?
        .1;
    Some(HelperModel {
        provider: best.provider.clone(),
        model: best.model.clone(),
        reasoning_effort: best.efforts.first().cloned(),
    })
}

/// Where the recent part of `items` starts: about `chars` characters from the end, at a message from the person if
/// one is that close.
fn tail_start(items: &[Item], chars: usize) -> usize {
    let mut total = 0;
    let mut start = items.len();
    for (i, it) in items.iter().enumerate().rev() {
        total += it.text().chars().count();
        start = i;
        if total > chars {
            break;
        }
    }
    start
}

/// Clean the model's answer into one suggestion, or None.
pub fn clean(answer: &str) -> Option<String> {
    let line = answer.lines().map(str::trim).find(|l| !l.is_empty())?;
    let line = line.trim_matches(|c| matches!(c, '"' | '\'' | '`' | '“' | '”')).trim();
    if line.is_empty() || line.eq_ignore_ascii_case("none") || line.eq_ignore_ascii_case("none.") {
        return None;
    }
    let mut s: String = line.chars().take(160).collect();
    if line.chars().count() > 160 {
        s.push('…');
    }
    Some(s)
}

/// Ask for a suggestion. Returns it (if any) and the call's usage, so the caller can count its cost.
pub fn suggest(
    provider: &dyn Provider,
    config: &crate::Config,
    items: &[Item],
    session_id: &str,
) -> Result<(Option<String>, Usage), ProviderError> {
    if items.is_empty() {
        return Ok((None, Usage::default()));
    }
    let recent = crate::compaction::render(&items[tail_start(items, 12_000)..], 16_000);
    let ask = vec![Item::user_text(format!("{SUGGEST_PROMPT}\n\n<session_end>\n{recent}\n</session_end>"))];
    let mut cfg = config.clone();
    cfg.stream = false;
    cfg.max_output_tokens = Some(cfg.max_output_tokens.map_or(1024, |m| m.min(1024)));
    let req = Request {
        system: "You predict the next message a person sends to their coding agent.",
        items: &ask,
        tools: &[],
        config: &cfg,
        session_id,
    };
    let resp = provider.complete(&req)?;
    let text: String = resp
        .items
        .iter()
        .filter_map(|i| match i {
            Item::Assistant { text } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n");
    Ok((clean(&text), resp.usage))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cheapest_selected_model_is_asked_before_the_session_s_model() {
        use crate::models_file::Entry;
        let priced = |provider: &str, model: &str, per_m: f64, efforts: &[&str]| Entry {
            provider: provider.into(),
            model: model.into(),
            efforts: efforts.iter().map(|e| e.to_string()).collect(),
            default_effort: None,
            context_window: None,
            pricing: Some(crate::meter::Pricing {
                input: per_m / 1e6,
                cached_input: 0.0,
                cache_write: None,
                output: per_m / 1e6,
                long: None,
                long_above: None,
            }),
            local: false,
            speed: None,
        };
        let cfg = crate::Config { provider: "openai".into(), model: "big".into(), ..Default::default() };
        let big = priced("openai", "big", 10.0, &["low", "high"]);
        // Only the session's model: it makes the guess.
        assert_eq!(pick(&cfg, std::slice::from_ref(&big)), None);
        let c = pick(
            &cfg,
            &[big.clone(), priced("groq", "small", 0.2, &["minimal", "low"]), priced("groq", "mid", 1.0, &[])],
        )
        .unwrap();
        assert_eq!(
            (c.provider.as_str(), c.model.as_str(), c.reasoning_effort.as_deref()),
            ("groq", "small", Some("minimal"))
        );
        // Nothing cheaper than the session's model: the session's model.
        assert_eq!(pick(&cfg, &[big, priced("x", "dear", 20.0, &[])]), None);
    }

    #[test]
    fn answers_are_cleaned() {
        assert_eq!(clean("\n  \"Run the tests\"\nextra"), Some("Run the tests".into()));
        assert_eq!(clean("NONE"), None);
        assert_eq!(clean("none."), None);
        assert_eq!(clean("   "), None);
        let long = "x".repeat(200);
        assert_eq!(clean(&long).unwrap().chars().count(), 161);
    }

    #[test]
    fn a_call_returns_the_suggestion_and_its_usage() {
        use crate::testing::{reply, ScriptedProvider};
        let p = ScriptedProvider::new(vec![reply("\"Commit this\""), reply("NONE")]);
        let items = vec![Item::user_text("Fix the build"), Item::Assistant { text: "Fixed; tests pass.".into() }];
        let cfg = crate::Config::default();
        let (s, usage) = suggest(&p, &cfg, &items, "s").unwrap();
        assert_eq!(s.as_deref(), Some("Commit this"));
        assert_eq!(usage.output_tokens, 100);
        let sent = p.requests();
        assert_eq!(sent[0].len(), 1);
        assert!(sent[0][0].text().contains("Fixed; tests pass."));
        assert_eq!(suggest(&p, &cfg, &items, "s").unwrap().0, None);
        assert_eq!(suggest(&p, &cfg, &[], "s").unwrap().0, None);
    }

    #[test]
    fn the_tail_starts_near_the_end() {
        let items: Vec<Item> = (0..10).map(|i| Item::Assistant { text: format!("{i}{}", "a".repeat(99)) }).collect();
        assert_eq!(tail_start(&items, 250), 7);
        assert_eq!(tail_start(&items, 100_000), 0);
    }
}
