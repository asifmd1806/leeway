//! Context policies. By default the harness changes nothing in the context: the model manages it by editing its
//! transcript file. A [`ContextManager`] can still be registered for people who want automatic policies, such as
//! threshold compaction or dropping old tool output.

use crate::item::Item;
use crate::meter::Meter;

pub trait ContextManager: Send + Sync {
    /// Called before every model call. May rewrite `items`; returns a note for the model when it changed them.
    fn before_call(&self, items: &mut Vec<Item>, meter: &Meter) -> Option<String>;
}

/// An example policy: when the last context exceeded `threshold_tokens`, shorten tool results older than the last
/// `keep_recent` items to `keep_chars` characters each.
pub struct TrimOldToolOutput {
    pub threshold_tokens: u64,
    pub keep_recent: usize,
    pub keep_chars: usize,
}

impl ContextManager for TrimOldToolOutput {
    fn before_call(&self, items: &mut Vec<Item>, meter: &Meter) -> Option<String> {
        if meter.last_context_tokens < self.threshold_tokens || items.len() <= self.keep_recent {
            return None;
        }
        let cut = items.len() - self.keep_recent;
        let mut trimmed = 0;
        for it in items[..cut].iter_mut() {
            if let Item::ToolResult { output, .. } = it {
                if output.chars().count() > self.keep_chars {
                    *output = crate::util::truncate_middle(output, self.keep_chars, None);
                    trimmed += 1;
                }
            }
        }
        (trimmed > 0).then(|| format!("[harness] shortened {trimmed} older tool result(s) to keep the context small."))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trims_only_old_results_over_threshold() {
        let mut items = vec![
            Item::ToolResult { call_id: "a".into(), output: "x".repeat(100) },
            Item::ToolResult { call_id: "b".into(), output: "y".repeat(100) },
        ];
        let p = TrimOldToolOutput { threshold_tokens: 10, keep_recent: 1, keep_chars: 10 };
        let quiet = Meter { last_context_tokens: 5, ..Default::default() };
        assert!(p.before_call(&mut items, &quiet).is_none());
        let busy = Meter { last_context_tokens: 50, ..Default::default() };
        assert!(p.before_call(&mut items, &busy).is_some());
        assert!(items[0].text().len() < 100);
        assert_eq!(items[1].text().len(), 100);
    }
}
