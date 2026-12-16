//! Spoken messages: what the agent is told when the person talks to it instead of typing.
//!
//! In talking mode the person is waiting to hear back, so a spoken message comes with a note (see [`note`]): answer
//! at once, in a sentence or two of plain speech with no Markdown, and hand work that takes time to a thread (see
//! [`crate::thread`]) rather than keep the person waiting.

/// The note that goes with a spoken message. `threads` is whether the session can start threads.
pub fn note(threads: bool) -> &'static str {
    if threads { WITH_THREADS } else { WITHOUT_THREADS }
}

const WITH_THREADS: &str = "[harness] the person said their last message out loud and will hear your answer \
spoken, not read it. Answer the way a person talks: one or two short sentences, 30 words at most. Plain spoken words \
only: no Markdown, lists, headings, tables, code, links or emoji. Give the answer itself and leave out background, \
caveats and explanations unless they ask. If it needs tools or will take more than a moment, say in one short \
sentence what you'll do, hand the work to a thread with start_thread, and end your turn; when the thread reports \
back, tell them what came of it in a sentence. If they ask about something else meanwhile, answer that and leave the \
threads running.";

const WITHOUT_THREADS: &str = "[harness] the person said their last message out loud and will hear your answer \
spoken, not read it. Answer the way a person talks: one or two short sentences, 30 words at most. Plain spoken words \
only: no Markdown, lists, headings, tables, code, links or emoji. Give the answer itself and leave out background, \
caveats and explanations unless they ask.";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_notes_ask_for_short_plain_speech() {
        for n in [note(true), note(false)] {
            assert!(n.contains("30 words at most") && n.contains("no Markdown"));
        }
    }

    #[test]
    fn only_the_note_for_sessions_with_threads_names_the_thread_tool() {
        assert!(note(true).contains(crate::thread::START));
        assert!(!note(false).contains(crate::thread::START));
    }
}
