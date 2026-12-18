//! What goes over a speech-to-speech model's live connection, and what comes back: OpenAI's Realtime API and
//! Google's Gemini Live API, both JSON over a WebSocket.
//!
//! Sound goes up as 16-bit little-endian mono PCM in base64 (24 kHz for OpenAI, 16 kHz for Gemini) and comes back
//! the same way at 24 kHz. The model hears when the person starts and stops talking itself, and answers on its own.
//! Both also send what was said in words: the person's (transcribed) and their own.

use base64::Engine;
use serde_json::{json, Value};

use crate::Kind;

/// The rate of the sound the models send back.
pub const OUT_RATE: u32 = 24_000;

/// The rate of the sound the model takes.
pub fn in_rate(kind: Kind) -> u32 {
    match kind {
        Kind::OpenAi => 24_000,
        Kind::Gemini => 16_000,
    }
}

/// A tool the model can call, as the session offers it.
#[derive(Clone, Debug)]
pub struct ToolDef {
    pub name: String,
    pub description: String,
    /// Its arguments, as a JSON Schema object.
    pub parameters: Value,
}

/// How a conversation starts.
#[derive(Clone, Debug)]
pub struct Setup {
    pub kind: Kind,
    pub model: String,
    /// One of the kind's voices (see [`Kind::voice`]).
    pub voice: String,
    pub instructions: String,
    pub tools: Vec<ToolDef>,
}

/// Where the connection goes, with the key where the API takes it in the address.
pub fn url(kind: Kind, model: &str, key: &str) -> String {
    match kind {
        Kind::OpenAi => format!("wss://api.openai.com/v1/realtime?model={}", escape(model)),
        Kind::Gemini => format!(
            "wss://generativelanguage.googleapis.com/ws/google.ai.generativelanguage.v1beta.GenerativeService.BidiGenerateContent?key={}",
            escape(key)
        ),
    }
}

/// The headers the connection opens with.
pub fn headers(kind: Kind, key: &str) -> Vec<(String, String)> {
    match kind {
        Kind::OpenAi => vec![("Authorization".into(), format!("Bearer {key}"))],
        Kind::Gemini => vec![],
    }
}

fn escape(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// The session's instructions with the conversation so far after them, so the model carries it on: the last
/// messages, oldest first, up to about 8000 characters. `history` is each message and whether the person said it.
pub fn with_history(instructions: &str, history: &[(bool, String)]) -> String {
    const MOST: usize = 8000;
    let mut kept: Vec<String> = vec![];
    let mut size = 0;
    for (person, text) in history.iter().rev() {
        let text = text.trim();
        if text.is_empty() {
            continue;
        }
        let line = format!("{}: {}", if *person { "Person" } else { "You" }, text);
        size += line.len() + 1;
        if size > MOST && !kept.is_empty() {
            break;
        }
        kept.push(line);
    }
    if kept.is_empty() {
        return instructions.to_string();
    }
    kept.reverse();
    format!("{instructions}\n\nThe conversation so far, oldest first:\n{}", kept.join("\n"))
}

/// What is sent first: the session's settings. Gemini answers it with `setupComplete`, after which sound can go.
pub fn start(setup: &Setup) -> Value {
    match setup.kind {
        Kind::OpenAi => {
            let tools: Vec<Value> = setup
                .tools
                .iter()
                .map(|t| json!({"type": "function", "name": t.name, "description": t.description, "parameters": t.parameters}))
                .collect();
            json!({
                "type": "session.update",
                "session": {
                    "type": "realtime",
                    "instructions": setup.instructions,
                    "output_modalities": ["audio"],
                    "audio": {
                        "input": {
                            "format": {"type": "audio/pcm", "rate": in_rate(Kind::OpenAi)},
                            "transcription": {"model": "gpt-4o-mini-transcribe"},
                            "turn_detection": {"type": "semantic_vad", "create_response": true, "interrupt_response": true},
                        },
                        "output": {"format": {"type": "audio/pcm", "rate": OUT_RATE}, "voice": setup.voice},
                    },
                    "tools": tools,
                    "tool_choice": "auto",
                },
            })
        }
        Kind::Gemini => {
            let decls: Vec<Value> = setup
                .tools
                .iter()
                .map(|t| {
                    let mut d = json!({"name": t.name, "description": t.description});
                    let params = gemini_schema(&t.parameters);
                    if params.get("properties").and_then(Value::as_object).is_some_and(|p| !p.is_empty()) {
                        d["parameters"] = params;
                    }
                    d
                })
                .collect();
            let model = if setup.model.starts_with("models/") { setup.model.clone() } else { format!("models/{}", setup.model) };
            let mut s = json!({
                "model": model,
                "generationConfig": {
                    "responseModalities": ["AUDIO"],
                    "speechConfig": {"voiceConfig": {"prebuiltVoiceConfig": {"voiceName": setup.voice}}},
                },
                "systemInstruction": {"parts": [{"text": setup.instructions}]},
                "inputAudioTranscription": {},
                "outputAudioTranscription": {},
                // Older parts of a long conversation are let go of, so it isn't cut off after a few minutes.
                "contextWindowCompression": {"slidingWindow": {}},
            });
            if !decls.is_empty() {
                s["tools"] = json!([{"functionDeclarations": decls}]);
            }
            json!({"setup": s})
        }
    }
}

/// A piece of what the microphone heard: 16-bit PCM at [`in_rate`].
pub fn audio(kind: Kind, pcm: &[i16]) -> Value {
    let bytes: Vec<u8> = pcm.iter().flat_map(|s| s.to_le_bytes()).collect();
    let data = base64::engine::general_purpose::STANDARD.encode(bytes);
    match kind {
        Kind::OpenAi => json!({"type": "input_audio_buffer.append", "audio": data}),
        Kind::Gemini => json!({"realtimeInput": {"audio": {"mimeType": format!("audio/pcm;rate={}", in_rate(kind)), "data": data}}}),
    }
}

/// A tool's result. For OpenAI the model then needs [`respond`] to go on.
pub fn tool_result(kind: Kind, call_id: &str, name: &str, output: &str) -> Value {
    match kind {
        Kind::OpenAi => json!({
            "type": "conversation.item.create",
            "item": {"type": "function_call_output", "call_id": call_id, "output": output},
        }),
        Kind::Gemini => json!({
            "toolResponse": {"functionResponses": [{"id": call_id, "name": name, "response": {"output": output}}]},
        }),
    }
}

/// Ask the model to answer now (OpenAI only: Gemini goes on by itself).
pub fn respond(kind: Kind) -> Option<Value> {
    (kind == Kind::OpenAi).then(|| json!({"type": "response.create"}))
}

/// A message typed into the conversation, which the model answers out loud.
pub fn typed(kind: Kind, text: &str) -> Vec<Value> {
    match kind {
        Kind::OpenAi => vec![
            json!({
                "type": "conversation.item.create",
                "item": {"type": "message", "role": "user", "content": [{"type": "input_text", "text": text}]},
            }),
            json!({"type": "response.create"}),
        ],
        Kind::Gemini => vec![json!({"realtimeInput": {"text": text}})],
    }
}

/// The person talked over the reply: OpenAI is told how much of `item` was heard, so it forgets the rest.
pub fn cut_short(kind: Kind, item: &str, heard_ms: u64) -> Option<Value> {
    (kind == Kind::OpenAi && !item.is_empty())
        .then(|| json!({"type": "conversation.item.truncate", "item_id": item, "content_index": 0, "audio_end_ms": heard_ms}))
}

/// What a message from the model means.
#[derive(Clone, Debug, PartialEq)]
pub enum Got {
    /// The settings were taken (Gemini): sound can go.
    Ready,
    /// The model's voice: 16-bit PCM at [`OUT_RATE`], part of reply `item` (empty for Gemini, which has no ids).
    Audio { item: String, pcm: Vec<i16> },
    /// The person started talking (OpenAI's own voice activity).
    Started,
    /// The person stopped talking; their words come after (OpenAI).
    Stopped,
    /// More of the person's words.
    Heard(String),
    /// All of the person's words for the turn (OpenAI); Gemini's end with the reply.
    HeardAll(String),
    /// More of the reply's words.
    Said(String),
    /// The reply's words are all in (with all of them, where the API sends them again).
    SaidAll(Option<String>),
    /// The person talked over the reply: what is left of it is dropped (Gemini).
    Interrupted,
    /// The model calls a tool.
    Tool { call_id: String, name: String, arguments: String },
    /// A response ended (OpenAI); `tools` says whether it called any.
    Done { tools: bool },
    /// The turn is over (Gemini).
    TurnDone,
    /// Something went wrong; the text says what.
    Error(String),
    /// The connection is ending soon (Gemini's time limit).
    Ending,
}

/// What `msg` from the model means (most messages mean nothing to voice mode).
pub fn read(kind: Kind, msg: &Value) -> Vec<Got> {
    match kind {
        Kind::OpenAi => read_openai(msg),
        Kind::Gemini => read_gemini(msg),
    }
}

fn s(v: &Value, key: &str) -> String {
    v.get(key).and_then(Value::as_str).unwrap_or_default().to_string()
}

fn pcm(b64: &str) -> Vec<i16> {
    base64::engine::general_purpose::STANDARD
        .decode(b64.trim())
        .unwrap_or_default()
        .chunks_exact(2)
        .map(|c| i16::from_le_bytes([c[0], c[1]]))
        .collect()
}

fn read_openai(msg: &Value) -> Vec<Got> {
    let got = match msg.get("type").and_then(Value::as_str).unwrap_or_default() {
        "session.updated" => Got::Ready,
        "response.output_audio.delta" | "response.audio.delta" => Got::Audio { item: s(msg, "item_id"), pcm: pcm(&s(msg, "delta")) },
        "input_audio_buffer.speech_started" => Got::Started,
        "input_audio_buffer.speech_stopped" => Got::Stopped,
        "conversation.item.input_audio_transcription.delta" => Got::Heard(s(msg, "delta")),
        "conversation.item.input_audio_transcription.completed" => Got::HeardAll(s(msg, "transcript")),
        "response.output_audio_transcript.delta" | "response.audio_transcript.delta" => Got::Said(s(msg, "delta")),
        "response.output_audio_transcript.done" | "response.audio_transcript.done" => Got::SaidAll(Some(s(msg, "transcript"))),
        "response.function_call_arguments.done" => {
            Got::Tool { call_id: s(msg, "call_id"), name: s(msg, "name"), arguments: s(msg, "arguments") }
        }
        "response.done" => {
            let r = &msg["response"];
            if r.get("status").and_then(Value::as_str) == Some("failed") {
                let why = r.pointer("/status_details/error/message").and_then(Value::as_str).unwrap_or("the answer failed");
                return vec![Got::Error(why.to_string())];
            }
            let tools = r
                .get("output")
                .and_then(Value::as_array)
                .is_some_and(|o| o.iter().any(|i| i.get("type").and_then(Value::as_str) == Some("function_call")));
            Got::Done { tools }
        }
        "error" => {
            let e = &msg["error"];
            // Asking to stop or start an answer at the wrong moment is harmless.
            let code = s(e, "code");
            if code == "response_cancel_not_active" || code == "conversation_already_has_active_response" {
                return vec![];
            }
            Got::Error(e.get("message").and_then(Value::as_str).unwrap_or("the model reported an error").to_string())
        }
        _ => return vec![],
    };
    vec![got]
}

fn read_gemini(msg: &Value) -> Vec<Got> {
    let mut out = vec![];
    if msg.get("setupComplete").is_some() {
        out.push(Got::Ready);
    }
    if let Some(c) = msg.get("serverContent") {
        if let Some(t) = c.pointer("/inputTranscription/text").and_then(Value::as_str) {
            out.push(Got::Heard(t.to_string()));
        }
        if c.get("interrupted").and_then(Value::as_bool) == Some(true) {
            out.push(Got::Interrupted);
        }
        if let Some(t) = c.pointer("/outputTranscription/text").and_then(Value::as_str) {
            out.push(Got::Said(t.to_string()));
        }
        for part in c.pointer("/modelTurn/parts").and_then(Value::as_array).into_iter().flatten() {
            if let Some(d) = part.pointer("/inlineData/data").and_then(Value::as_str) {
                out.push(Got::Audio { item: String::new(), pcm: pcm(d) });
            }
        }
        if c.get("turnComplete").and_then(Value::as_bool) == Some(true) {
            out.push(Got::SaidAll(None));
            out.push(Got::TurnDone);
        }
    }
    for call in msg.pointer("/toolCall/functionCalls").and_then(Value::as_array).into_iter().flatten() {
        let args = call.get("args").cloned().unwrap_or_else(|| json!({}));
        out.push(Got::Tool { call_id: s(call, "id"), name: s(call, "name"), arguments: args.to_string() });
    }
    if msg.get("goAway").is_some() {
        out.push(Got::Ending);
    }
    if let Some(e) = msg.get("error") {
        out.push(Got::Error(e.get("message").and_then(Value::as_str).unwrap_or("the model reported an error").to_string()));
    }
    out
}

/// A tool's JSON Schema in the subset Gemini's function declarations take: its types named in capitals, and only
/// the keys it reads.
pub fn gemini_schema(v: &Value) -> Value {
    let Some(o) = v.as_object() else { return json!({"type": "STRING"}) };
    let mut out = serde_json::Map::new();
    let mut ty = match o.get("type") {
        Some(Value::String(t)) => Some(t.clone()),
        // ["string", "null"]: the first that isn't null, and nullable.
        Some(Value::Array(ts)) => {
            if ts.iter().any(|t| t == "null") {
                out.insert("nullable".into(), true.into());
            }
            ts.iter().filter_map(Value::as_str).find(|t| *t != "null").map(str::to_string)
        }
        _ => None,
    };
    if ty.is_none() {
        ty = Some(if o.contains_key("properties") { "object" } else if o.contains_key("items") { "array" } else { "string" }.into());
    }
    let ty = ty.unwrap_or_default().to_uppercase();
    out.insert("type".into(), ty.clone().into());
    for key in ["description", "format", "enum", "minimum", "maximum", "minItems", "maxItems", "nullable"] {
        if let Some(x) = o.get(key) {
            out.insert(key.into(), x.clone());
        }
    }
    if ty == "OBJECT" {
        let props: serde_json::Map<String, Value> = o
            .get("properties")
            .and_then(Value::as_object)
            .map(|p| p.iter().map(|(k, x)| (k.clone(), gemini_schema(x))).collect())
            .unwrap_or_default();
        if let Some(req) = o.get("required").and_then(Value::as_array) {
            let req: Vec<Value> = req.iter().filter(|r| r.as_str().is_some_and(|r| props.contains_key(r))).cloned().collect();
            if !req.is_empty() {
                out.insert("required".into(), req.into());
            }
        }
        out.insert("properties".into(), props.into());
    }
    if ty == "ARRAY" {
        out.insert("items".into(), gemini_schema(o.get("items").unwrap_or(&json!({"type": "string"}))));
    }
    Value::Object(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup(kind: Kind) -> Setup {
        Setup {
            kind,
            model: "m".into(),
            voice: kind.voice("").to_string(),
            instructions: "Be brief.".into(),
            tools: vec![ToolDef {
                name: "read_file".into(),
                description: "Read a file".into(),
                parameters: json!({"type": "object", "properties": {"path": {"type": "string"}, "lines": {"type": ["integer", "null"]}}, "required": ["path"], "additionalProperties": false}),
            }],
        }
    }

    #[test]
    fn openai_starts_with_its_settings() {
        let m = start(&setup(Kind::OpenAi));
        assert_eq!(m["type"], "session.update");
        assert_eq!(m["session"]["audio"]["output"]["voice"], "marin");
        assert_eq!(m["session"]["audio"]["input"]["format"]["rate"], 24000);
        assert_eq!(m["session"]["tools"][0]["parameters"]["required"][0], "path");
        assert!(url(Kind::OpenAi, "gpt-realtime-2.1", "k").ends_with("?model=gpt-realtime-2.1"));
        assert_eq!(headers(Kind::OpenAi, "k")[0].1, "Bearer k");
    }

    #[test]
    fn gemini_starts_with_its_settings() {
        let m = start(&setup(Kind::Gemini));
        let s = &m["setup"];
        assert_eq!(s["model"], "models/m");
        assert_eq!(s["generationConfig"]["speechConfig"]["voiceConfig"]["prebuiltVoiceConfig"]["voiceName"], "Kore");
        let params = &s["tools"][0]["functionDeclarations"][0]["parameters"];
        assert_eq!(params["type"], "OBJECT");
        assert_eq!(params["properties"]["lines"], json!({"type": "INTEGER", "nullable": true}));
        assert!(params.get("additionalProperties").is_none());
        assert!(url(Kind::Gemini, "m", "a b").ends_with("?key=a%20b"));
        assert!(headers(Kind::Gemini, "k").is_empty());
    }

    #[test]
    fn sound_goes_as_base64_pcm() {
        let m = audio(Kind::Gemini, &[1, -1]);
        assert_eq!(m["realtimeInput"]["audio"]["mimeType"], "audio/pcm;rate=16000");
        assert_eq!(pcm(m["realtimeInput"]["audio"]["data"].as_str().unwrap()), vec![1, -1]);
        assert_eq!(audio(Kind::OpenAi, &[7])["type"], "input_audio_buffer.append");
    }

    #[test]
    fn openai_messages_are_read() {
        let got = read(Kind::OpenAi, &json!({"type": "response.output_audio.delta", "item_id": "i1", "delta": "AQA="}));
        assert_eq!(got, vec![Got::Audio { item: "i1".into(), pcm: vec![1] }]);
        let got = read(Kind::OpenAi, &json!({"type": "conversation.item.input_audio_transcription.completed", "transcript": "hi"}));
        assert_eq!(got, vec![Got::HeardAll("hi".into())]);
        let got = read(Kind::OpenAi, &json!({"type": "response.function_call_arguments.done", "call_id": "c", "name": "n", "arguments": "{}"}));
        assert_eq!(got, vec![Got::Tool { call_id: "c".into(), name: "n".into(), arguments: "{}".into() }]);
        let got = read(Kind::OpenAi, &json!({"type": "response.done", "response": {"status": "completed", "output": [{"type": "function_call"}]}}));
        assert_eq!(got, vec![Got::Done { tools: true }]);
        assert!(read(Kind::OpenAi, &json!({"type": "error", "error": {"code": "response_cancel_not_active"}})).is_empty());
    }

    #[test]
    fn gemini_messages_are_read() {
        let got = read(
            Kind::Gemini,
            &json!({"serverContent": {"inputTranscription": {"text": "hey"}, "modelTurn": {"parts": [{"inlineData": {"data": "AQA="}}]}, "turnComplete": true}}),
        );
        assert_eq!(
            got,
            vec![Got::Heard("hey".into()), Got::Audio { item: String::new(), pcm: vec![1] }, Got::SaidAll(None), Got::TurnDone]
        );
        let got = read(Kind::Gemini, &json!({"toolCall": {"functionCalls": [{"id": "1", "name": "n", "args": {"a": 1}}]}}));
        assert_eq!(got, vec![Got::Tool { call_id: "1".into(), name: "n".into(), arguments: r#"{"a":1}"#.into() }]);
        assert_eq!(read(Kind::Gemini, &json!({"setupComplete": {}})), vec![Got::Ready]);
    }

    #[test]
    fn history_follows_the_instructions() {
        let h = vec![(true, "What's on today?".to_string()), (false, "Two meetings.".to_string())];
        let text = with_history("Be brief.", &h);
        assert!(text.starts_with("Be brief.") && text.ends_with("Person: What's on today?\nYou: Two meetings."));
        assert_eq!(with_history("Be brief.", &[]), "Be brief.");
        let long: Vec<(bool, String)> = (0..500).map(|i| (i % 2 == 0, format!("message number {i}"))).collect();
        let text = with_history("x", &long);
        assert!(text.len() < 8200 && text.ends_with("You: message number 499"));
    }
}
