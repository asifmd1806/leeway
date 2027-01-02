//! Small shared mechanics for Anthropic Messages and Bedrock Converse.
//!
//! Their content blocks and wire field names differ; only role grouping, stable
//! tool-result ordering, and accounting of disjoint input counts are common.

use leeway_core::provider::Usage;
use serde_json::{json, Value};

#[derive(Default)]
pub(crate) struct RoleMessages(Vec<Value>);

impl RoleMessages {
    /// Merge consecutive blocks with the same role. Empty blocks must not create
    /// a message or split an existing run of the same role.
    pub(crate) fn push(&mut self, role: &str, blocks: Vec<Value>) {
        if blocks.is_empty() {
            return;
        }
        if let Some(last) = self.0.last_mut() {
            if last["role"] == role {
                last["content"].as_array_mut().expect("content list").extend(blocks);
                return;
            }
        }
        self.0.push(json!({"role": role, "content": blocks}));
    }

    /// Tool results open the user message answering a tool call. The predicate
    /// is deliberately provider-specific; the stable sort keeps all result
    /// blocks in their original order, and does the same for other user blocks.
    pub(crate) fn finish(mut self, is_tool_result: impl Fn(&Value) -> bool) -> Vec<Value> {
        for message in self.0.iter_mut().filter(|message| message["role"] == "user") {
            if let Some(blocks) = message["content"].as_array_mut() {
                blocks.sort_by_key(|block| !is_tool_result(block));
            }
        }
        self.0
    }
}

/// These APIs report fresh input, cache read, and cache write as disjoint
/// counts; Leeway's Usage has a total input count and the two cache subsets.
/// This must not be used for APIs that already report total input tokens.
pub(crate) fn disjoint_input_usage(fresh: u64, read: u64, write: u64, output: u64) -> Usage {
    Usage {
        input_tokens: fresh + read + write,
        cached_tokens: read,
        cache_write_tokens: write,
        output_tokens: output,
        cost_usd: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use leeway_core::item::Item;

    #[test]
    fn both_serializers_share_order_without_merging_their_wire_schemas() {
        let items = vec![
            Item::user_text("question"),
            Item::Assistant { text: String::new() },
            Item::user_text("continuation"),
            Item::Reasoning {
                provider: crate::anthropic::NAME.into(),
                data: json!({"type":"thinking","thinking":"a","signature":"s"}),
            },
            Item::Reasoning {
                provider: crate::bedrock::NAME.into(),
                data: json!({"reasoningContent":{"reasoningText":{"text":"b","signature":"s"}}}),
            },
            Item::ToolCall { call_id: "x".into(), name: "tool".into(), arguments: "{}".into() },
            Item::User { content: vec![] },
            Item::ToolCall { call_id: "y".into(), name: "tool".into(), arguments: "invalid".into() },
            Item::note("first"),
            Item::ToolResult { call_id: "x".into(), output: String::new(), outcome: None, duration_s: None },
            Item::user_text("middle"),
            Item::ToolResult { call_id: "y".into(), output: "second".into(), outcome: None, duration_s: None },
            Item::note("last"),
        ];
        let anthropic = crate::anthropic::to_messages(&items);
        let bedrock = crate::bedrock::to_messages(&items);
        assert_eq!(
            anthropic,
            vec![
                json!({"role":"user","content":[{"type":"text","text":"question"},{"type":"text","text":"continuation"}]}),
                json!({"role":"assistant","content":[
                    {"type":"thinking","thinking":"a","signature":"s"},
                    {"type":"tool_use","id":"x","name":"tool","input":{}},
                    {"type":"tool_use","id":"y","name":"tool","input":{}}
                ]}),
                json!({"role":"user","content":[
                    {"type":"tool_result","tool_use_id":"x","content":""},
                    {"type":"tool_result","tool_use_id":"y","content":"second"},
                    {"type":"text","text":"first"},
                    {"type":"text","text":"middle"},
                    {"type":"text","text":"last"}
                ]})
            ]
        );
        assert_eq!(
            bedrock,
            vec![
                json!({"role":"user","content":[{"text":"question"},{"text":"continuation"}]}),
                json!({"role":"assistant","content":[
                    {"reasoningContent":{"reasoningText":{"text":"b","signature":"s"}}},
                    {"toolUse":{"toolUseId":"x","name":"tool","input":{}}},
                    {"toolUse":{"toolUseId":"y","name":"tool","input":{}}}
                ]}),
                json!({"role":"user","content":[
                    {"toolResult":{"toolUseId":"x","content":[{"text":"(no output)"}]}},
                    {"toolResult":{"toolUseId":"y","content":[{"text":"second"}]}},
                    {"text":"first"},{"text":"middle"},{"text":"last"}
                ]})
            ]
        );
    }

    #[test]
    fn disjoint_usage_is_counted_once_and_openai_totals_remain_totals() {
        let anthropic = crate::anthropic::parse_response(&json!({
            "content": [],
            "usage":{"input_tokens":11,"cache_read_input_tokens":7,"cache_creation_input_tokens":3,"output_tokens":2}
        }))
        .unwrap();
        let bedrock = crate::bedrock::parse_response(&json!({
            "output":{"message":{"content":[]}},
            "usage":{"inputTokens":11,"cacheReadInputTokens":7,"cacheWriteInputTokens":3,"outputTokens":2}
        }))
        .unwrap();
        let expected =
            Usage { input_tokens: 21, cached_tokens: 7, cache_write_tokens: 3, output_tokens: 2, cost_usd: None };
        assert_eq!(anthropic.usage, expected);
        assert_eq!(bedrock.usage, expected);

        let no_cache = Usage { input_tokens: 11, output_tokens: 2, ..Usage::default() };
        assert_eq!(
            crate::anthropic::parse_response(&json!({"content":[],"usage":{"input_tokens":11,"output_tokens":2}}))
                .unwrap()
                .usage,
            no_cache
        );
        assert_eq!(
            crate::bedrock::parse_response(
                &json!({"output":{"message":{"content":[]}},"usage":{"inputTokens":11,"outputTokens":2}})
            )
            .unwrap()
            .usage,
            no_cache
        );

        let responses = crate::responses::parse_response(&json!({
            "output": [],
            "usage":{"input_tokens":21,"input_tokens_details":{"cached_tokens":7,"cache_write_tokens":3},"output_tokens":2}
        })).unwrap();
        assert_eq!(responses.usage, expected);
    }
}
