//! Mechanics shared by small model-assisted helpers. Prompts, output budgets, parsing and permission decisions
//! remain with each caller.

use crate::item::Item;
use crate::provider::{Provider, ProviderError, Request, Usage};

pub(crate) struct TextReply {
    pub text: String,
    pub usage: Usage,
    pub incomplete: Option<String>,
}

/// Make one non-streaming call with no tools, capped at the caller's budget (or the person's lower limit).
/// Preserve completion metadata; a caller such as the permission check must decide how to handle incomplete output.
pub(crate) fn complete(
    provider: &dyn Provider,
    config: &crate::Config,
    system: &str,
    prompt: String,
    max_tokens: u64,
    session_id: &str,
) -> Result<TextReply, ProviderError> {
    let mut cfg = config.clone();
    cfg.stream = false;
    cfg.max_output_tokens = Some(cfg.max_output_tokens.map_or(max_tokens, |m| m.min(max_tokens)));
    let ask = [Item::user_text(prompt)];
    let req = Request { system, items: &ask, tools: &[], config: &cfg, session_id };
    let resp = provider.complete(&req)?;
    let text = resp.items.iter().filter_map(|i| match i {
        Item::Assistant { text } => Some(text.as_str()),
        _ => None,
    }).collect::<Vec<_>>().join("\n");
    Ok(TextReply { text, usage: resp.usage, incomplete: resp.incomplete })
}

/// Index of the first item in the suffix, walking back until the text character count strictly exceeds the budget.
/// Includes the boundary item whole, regardless of its role; empty transcripts return 0.
pub(crate) fn tail_start(items: &[Item], chars: usize) -> usize {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::Response;

    struct Inspect {
        limit: u64,
    }

    impl Provider for Inspect {
        fn name(&self) -> &str { "inspect" }

        fn complete(&self, req: &Request<'_>) -> Result<Response, ProviderError> {
            assert!(!req.config.stream);
            assert_eq!(req.config.max_output_tokens, Some(self.limit));
            assert_eq!(req.config.model, "model");
            assert!(req.tools.is_empty());
            assert_eq!(req.system, "system");
            assert_eq!(req.session_id, "session");
            assert_eq!(req.items.len(), 1);
            assert_eq!(req.items[0].text(), "prompt");
            Ok(Response {
                items: vec![
                    Item::Assistant { text: "first".into() },
                    Item::Reasoning { provider: "inspect".into(), data: serde_json::json!({"text": "ignored"}) },
                    Item::ToolCall { call_id: "c".into(), name: "ignored".into(), arguments: "{}".into() },
                    Item::Assistant { text: "世界".into() },
                ],
                usage: Usage { input_tokens: 12, cached_tokens: 2, cache_write_tokens: 3, output_tokens: 4, cost_usd: Some(0.1) },
                incomplete: Some("max_output_tokens".into()),
            })
        }
    }

    #[test]
    fn one_bounded_request_preserves_metadata_and_aggregates_only_assistant_text() {
        for (person_limit, expected) in [(None, 1024), (Some(32), 32), (Some(4096), 1024)] {
            let cfg = crate::Config { model: "model".into(), stream: true, max_output_tokens: person_limit, ..Default::default() };
            let answer = complete(&Inspect { limit: expected }, &cfg, "system", "prompt".into(), 1024, "session").unwrap();
            assert_eq!(answer.text, "first\n世界");
            assert_eq!(answer.usage, Usage { input_tokens: 12, cached_tokens: 2, cache_write_tokens: 3, output_tokens: 4, cost_usd: Some(0.1) });
            assert_eq!(answer.incomplete.as_deref(), Some("max_output_tokens"));
            assert!(cfg.stream);
            assert_eq!(cfg.max_output_tokens, person_limit);
        }
    }

    #[test]
    fn empty_output_and_provider_error_are_not_transformed_into_decisions() {
        use crate::testing::ScriptedProvider;
        let p = ScriptedProvider::new(vec![Ok(Response::default()), Err(ProviderError::Network("offline".into()))]);
        let cfg = crate::Config::default();
        let answer = complete(&p, &cfg, "system", "prompt".into(), 1, "session").unwrap();
        assert!(answer.text.is_empty());
        assert_eq!(answer.usage, Usage::default());
        assert!(matches!(complete(&p, &cfg, "system", "prompt".into(), 1, "session"), Err(ProviderError::Network(s)) if s == "offline"));
        assert_eq!(p.requests().len(), 2);
    }

    #[test]
    fn tail_counts_unicode_characters_includes_boundary_and_handles_empty() {
        assert_eq!(tail_start(&[], 100), 0);
        let items = vec![Item::user_text("a"), Item::Assistant { text: "你好".into() }, Item::user_text("🙂")];
        assert_eq!(tail_start(&items, 0), 2);
        assert_eq!(tail_start(&items, 1), 1); // strict greater-than, not >=
        assert_eq!(tail_start(&items, 2), 1);
        assert_eq!(tail_start(&items, 3), 0); // no special user/assistant boundary
        assert_eq!(tail_start(&items, 100), 0);
    }
}
