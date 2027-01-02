//! Voice mode: what a speech-to-speech model is told and hears of the chat, what was said and heard, and its tool calls.

use super::*;

impl Agent {
    /// Like [`Agent::submit`], for a message the person said out loud: the agent is told to answer in a sentence or
    /// two of plain speech (see [`crate::spoken`]).
    pub fn submit_spoken(&mut self, text: &str) -> anyhow::Result<(RunStatus, String)> {
        self.notes.push(crate::spoken::note());
        self.submit(text, vec![])
    }

    /// The instructions a speech-to-speech model gets: the session's own, the context a session starts with (its
    /// environment, instructions files, memory and skills, read now), then how to speak. The context is cut to keep
    /// room in the model's smaller window for the conversation.
    pub fn voice_instructions(&self) -> String {
        const MOST: usize = 24_000;
        let mut context = self.context_block();
        if context.chars().count() > MOST {
            context = context.chars().take(MOST).collect::<String>() + "\n…[cut short]";
        }
        render(
            "session/voice.md.jinja",
            context! { prompt => &self.prompt, context => context.trim(), spoken => crate::spoken::voice_note() },
        )
    }

    /// The conversation so far as a speech-to-speech model carries it on: each message's words, and whether the
    /// person wrote it. Tool calls, notes and the harness's own lines are left out.
    pub fn voice_history(&self) -> Vec<(bool, String)> {
        let mut out = vec![];
        for item in &self.items {
            match item {
                Item::User { content } => {
                    let text: Vec<&str> = content
                        .iter()
                        .filter_map(|p| match p {
                            Part::Text { text } => Some(text.as_str()),
                            _ => None,
                        })
                        .collect();
                    let text = text.join("\n");
                    // The first message carries the context block before the person's words.
                    let text = text.rsplit("</context>").next().unwrap_or(&text).trim();
                    if !text.is_empty() && !text.starts_with("[harness]") && !text.starts_with(&crate::bot::intro()) {
                        out.push((true, text.to_string()));
                    }
                }
                Item::Assistant { text } if !text.trim().is_empty() => out.push((false, text.trim().to_string())),
                _ => {}
            }
        }
        out
    }

    /// What the person said in voice mode, as the speech-to-speech model heard it.
    pub fn record_heard(&mut self, text: &str) -> anyhow::Result<()> {
        let text = text.trim();
        if text.is_empty() {
            return Ok(());
        }
        self.cancel.store(false, Ordering::SeqCst);
        if self.items.is_empty() {
            return self.begin(text, vec![]);
        }
        self.flush_notes();
        self.items.push(Item::user_text(text));
        self.session.journal("user", json!({"text": text, "spoken": true}));
        self.save_transcript(true)
    }

    /// What the speech-to-speech model said back.
    pub fn record_said(&mut self, text: &str) -> anyhow::Result<()> {
        let text = text.trim();
        if text.is_empty() {
            return Ok(());
        }
        self.observe(Event::Assistant { text: text.to_string() });
        self.items.push(Item::Assistant { text: text.to_string() });
        self.session.journal("assistant", json!({"text": text, "spoken": true}));
        self.save_transcript(true)
    }

    /// Run a tool the speech-to-speech model called, as any turn runs one (the permission check, hooks, events),
    /// and keep the call and its result in the session. Returns what goes back to the model.
    pub fn run_voice_tool(&mut self, call_id: &str, name: &str, arguments: &str) -> String {
        self.cancel.store(false, Ordering::SeqCst);
        self.items.push(Item::ToolCall {
            call_id: call_id.to_string(),
            name: name.to_string(),
            arguments: arguments.to_string(),
        });
        let k = self.items.len();
        let (output, outcome, duration_s) = self.run_tool(k, call_id, name, arguments);
        self.items.push(Item::ToolResult {
            call_id: call_id.to_string(),
            output: output.clone(),
            outcome: Some(outcome),
            duration_s,
        });
        if let Err(e) = self.save_transcript(true) {
            self.session.journal("error", json!({"error": format!("{e:#}")}));
        }
        output
    }
}
