//! Keeping the transcript inside the model's context: its size, compacting it, and shortening a message that is too
//! large.

use super::*;

impl Agent {
    /// The most context this session may grow to, in tokens (see [`crate::compaction::cap`]): the config's
    /// `max_context_tokens` and the person's limit in the spend book, never above the model's window. Subagents and
    /// threads have the same book, so the same cap.
    pub fn context_cap(&self) -> Option<u64> {
        let limit = self.spend.as_ref().and_then(|b| b.limits().context_tokens);
        crate::compaction::cap(&self.config, limit)
    }

    /// The size to show the session's context against: its cap, or the model's window without one.
    pub fn context_limit(&self) -> Option<u64> {
        self.context_cap().or(self.config.context_window)
    }

    /// Replace the older part of the transcript with a summary the model writes, when the person asks. Returns (items
    /// before, after), or None when there is too little to compact. A `PreCompact` hook that blocks it is an error.
    pub fn compact(&mut self) -> anyhow::Result<Option<(usize, usize)>> {
        self.compact_as("manual")
    }

    /// [`Agent::compact`], for `trigger` (`manual` or `auto`, as hooks are told). A `PreCompact` hook can block it
    /// (an error when manual, nothing done when automatic) or add instructions for the summary.
    pub(super) fn compact_as(&mut self, trigger: &str) -> anyhow::Result<Option<(usize, usize)>> {
        self.load_transcript_if_edited("before compaction");
        let r = self.moment_quiet("PreCompact", trigger, json!({"trigger": trigger, "custom_instructions": null}));
        if let Some(why) = r.block.clone() {
            let shown = format!("PreCompact hook blocked compaction: {why}");
            self.hooks_said("PreCompact", &r, Some(shown.clone()));
            self.session.journal("compaction_blocked", json!({"trigger": trigger, "reason": why}));
            return match trigger {
                "manual" => Err(anyhow::anyhow!(shown)),
                _ => Ok(None),
            };
        }
        self.hooks_said("PreCompact", &r, None);
        let _running = self.session.mark_running();
        let t0 = now();
        let cap = self.context_cap();
        let done = crate::compaction::compact(
            self.provider.as_ref(),
            &self.config,
            &self.items,
            &self.meta.session_id,
            cap,
            &r.additional_context,
        );
        let attrs = match &done {
            Ok(Some(c)) => json!({"leeway.items_before": c.before, "leeway.items_after": c.after,
                                  "gen_ai.usage.input_tokens": c.usage.input_tokens, "gen_ai.usage.output_tokens": c.usage.output_tokens}),
            Ok(None) => json!({"leeway.compacted": false}),
            Err(e) => {
                json!({"leeway.error": crate::trace::redact(&e.to_string().chars().take(500).collect::<String>())})
            }
        };
        self.trace.done("compaction", t0, now(), attrs);
        let done = done.map_err(|e| anyhow::anyhow!("compaction failed: {e}"))?;
        let Some(c) = done else { return Ok(None) };
        let pricing = self.pricing.clone();
        self.charge(crate::meter::kind::COMPACTION, &c.usage, pricing.as_ref());
        self.items = c.items;
        self.edited_pending = false;
        self.save_transcript(true)?;
        // The next context size is unknown until the next call; don't trigger again on the old number.
        self.meta.meter.last_context_tokens = 0;
        self.sent_chars = 0;
        self.session.journal("compaction", json!({"items_before": c.before, "items_after": c.after}));
        // The summary may have lost where the threads stand: tell the model again with its next message.
        crate::thread::forget_status_note(&self.session.dir);
        self.plan_unseen = true;
        let text = format!("{COMPACTED_NOTE} into a summary ({} -> {} items).", c.before, c.after);
        self.observe(Event::Note { text });
        self.save_meta();
        self.moment("PostCompact", trigger, json!({"trigger": trigger, "compact_summary": c.summary}));
        Ok(Some((c.before, c.after)))
    }

    /// The estimated size of the next request, in tokens: the last request's, plus what the transcript grew by since
    /// (about four characters to a token). Before the first call and right after a compaction, the transcript alone.
    pub(super) fn context_estimate(&self) -> u64 {
        let now = self.request_chars();
        let last = self.meta.meter.last_context_tokens;
        match (self.sent_chars, last) {
            (0, 0) => now / 4,
            // Opened again: the last request's size, unless the transcript alone is bigger.
            (0, last) => last.max(now / 4),
            (sent, last) => (last as i64 + (now as i64 - sent as i64) / 4).max(0) as u64,
        }
    }

    /// Keep the next request under the context cap, and under automatic compaction's threshold when that is on:
    /// compact when it would reach either (see [`crate::compaction::compact_at`]). Under a cap, when compacting can't
    /// bring it under, older tool output is shortened; returns why the turn has to stop when even that isn't enough.
    pub(super) fn keep_context(&mut self) -> Option<String> {
        let cap = self.context_cap();
        let at = crate::compaction::compact_at(&self.config, cap)?;
        if self.context_estimate() < at {
            self.compacted_for_size = false;
            return None;
        }
        // Compacting again right after a compaction that didn't help would only spend more on the same summary.
        if !std::mem::take(&mut self.compacted_for_size) {
            match self.compact_as("auto") {
                Ok(Some(_)) => {
                    self.compacted_for_size = true;
                    return None;
                }
                Ok(None) => {}
                Err(e) => self.notes.push(format!("[harness] automatic compaction failed: {e}")),
            }
        }
        let cap = cap?;
        if self.context_estimate() < cap {
            return None;
        }
        let trim = crate::context::TrimOldToolOutput { threshold_tokens: 0, keep_recent: 4, keep_chars: 2_000 };
        if let Some(note) = crate::context::ContextManager::before_call(&trim, &mut self.items, &self.meta.meter) {
            // Measured afresh from what is left.
            self.meta.meter.last_context_tokens = 0;
            self.sent_chars = 0;
            self.notes.push(note);
            if self.save_transcript(true).is_ok() && self.context_estimate() < cap {
                return None;
            }
        }
        // Last, the person's messages are shortened in what is sent, so one message too big for the cap on its own
        // doesn't stop the session. The chat keeps every message whole.
        let budget = (cap as f64 * crate::compaction::CAP_SHARE) as u64;
        let prompt = self.prompt.chars().count() as u64 / 4;
        let longest =
            self.items.iter().filter(|i| i.is_message()).map(|i| message_chars(i, None)).max().unwrap_or(0) as usize;
        let mut limit = self.message_limit().unwrap_or(longest);
        while limit > MIN_MESSAGE_CHARS {
            limit = (limit / 2).max(MIN_MESSAGE_CHARS);
            if prompt + chars_within(&self.items, Some(limit)) / 4 < budget {
                self.clip = Some((cap, limit));
                self.meta.meter.last_context_tokens = 0;
                self.sent_chars = 0;
                self.notes.push(format!(
                    "[harness] A message in this conversation is too long for the session's context limit of {} \
                     tokens, so only its start and end are sent; the marker in it says where the whole message is \
                     saved, and you can read parts of that file.",
                    meter::group(cap)
                ));
                self.session.journal("context_clip", json!({"cap": cap, "message_chars": limit}));
                return None;
            }
        }
        self.session.journal("context_cap", json!({"cap": cap, "estimate": self.context_estimate()}));
        let why = format!(
            "This session's context is over its limit of {} tokens and could not be made smaller. Raise the limit in \
             Settings › Session, or start a new session.",
            meter::group(cap)
        );
        // Kept in the transcript, so the chat still says why when it is opened again.
        self.items.push(Item::Note { text: why.clone() });
        let _ = self.save_transcript(true);
        Some(why)
    }

    /// The longest a person's message may be in a request, while the cap it was worked out for still applies.
    pub(super) fn message_limit(&self) -> Option<usize> {
        let cap = self.context_cap()?;
        self.clip.filter(|(c, _)| *c == cap).map(|(_, limit)| limit)
    }

    /// Item `i`, a message of the person's, shortened to `limit` characters per text part for a request, or None
    /// when it fits. The whole message is saved beside the session's tool outputs, and the marker names that file.
    pub(super) fn clip_message(&self, i: usize, item: &Item, limit: usize) -> Option<Item> {
        let Item::User { content } = item else { return None };
        if !item.is_message()
            || !content.iter().any(|p| matches!(p, Part::Text { text } if text.chars().count() > limit))
        {
            return None;
        }
        let path = self.session.outputs_dir().join(format!("message_{i:04}.txt"));
        if !path.exists() {
            let _ = std::fs::create_dir_all(self.session.outputs_dir());
            let _ = std::fs::write(&path, item.text());
        }
        let shown = path.display().to_string();
        let content = content
            .iter()
            .map(|p| match p {
                Part::Text { text } => Part::Text { text: crate::util::truncate_middle(text, limit, Some(&shown)) },
                other => other.clone(),
            })
            .collect();
        Some(Item::User { content })
    }

    /// The transcript's size in characters as requests carry it.
    pub(super) fn request_chars(&self) -> u64 {
        chars_within(&self.items, self.message_limit())
    }
}
