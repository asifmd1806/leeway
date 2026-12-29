//! Prompt suggestions: after a reply, one short call guesses the message the person is likely to send next, for the
//! app to offer in the empty message box. Off unless the app turns it on, because each guess is a model call.
//!
//! The guess is a small job, so it goes to the cheapest of the person's selected models (see [`choose`]). The
//! session's own model is the fallback.

use crate::catalog::HelperModel;
use crate::item::Item;
use crate::provider::{Provider, ProviderError, Usage};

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
    let recent = crate::compaction::render(&items[crate::helper_call::tail_start(items, 12_000)..], 16_000);
    let prompt = leeway_prompts::render("helpers/suggest-next.md.jinja", leeway_prompts::context! { recent });
    let system = leeway_prompts::render("helpers/suggest-next-system.md.jinja", ());
    let reply = crate::helper_call::complete(provider, config, &system, prompt, 1024, session_id)?;
    Ok((clean(&reply.text), reply.usage))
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
        assert_eq!(crate::helper_call::tail_start(&items, 250), 7);
        assert_eq!(crate::helper_call::tail_start(&items, 100_000), 0);
    }
    #[test]
    fn suggestion_keeps_its_cap_parser_and_empty_short_circuit() {
        use crate::testing::{ScriptedProvider, reply};
        let p = ScriptedProvider::new(vec![reply("“继续检查”"), reply("none.")]);
        let items = [Item::user_text("Fix login")];
        let cfg = crate::Config { stream: true, max_output_tokens: Some(2048), ..Default::default() };
        assert_eq!(suggest(&p, &cfg, &items, "suggest-session").unwrap().0.as_deref(), Some("继续检查"));
        let small = crate::Config { max_output_tokens: Some(20), ..cfg };
        assert_eq!(suggest(&p, &small, &items, "suggest-session").unwrap().0, None);
        assert_eq!(suggest(&p, &small, &[], "suggest-session").unwrap(), (None, Usage::default()));
        let calls = p.configs.lock().unwrap();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0].max_output_tokens, Some(1024));
        assert_eq!(calls[1].max_output_tokens, Some(20));
        assert!(calls.iter().all(|c| !c.stream));
    }

}
