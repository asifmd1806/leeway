//! Spoken messages: what the agent is told when the person talks to it instead of typing.
//!
//! In talking mode the person is waiting to hear back, so a spoken message comes with a note (see [`note`]): answer
//! in a sentence or two of plain speech with no Markdown. Otherwise it is a message like any other, in the same
//! conversation.

/// The note that goes with a spoken message.
pub fn note() -> &'static str {
    NOTE
}

const NOTE: &str = "[harness] the person said their last message out loud and will hear your answer spoken, not \
read it. Answer the way a person talks: one or two short sentences, 30 words at most. Plain spoken words only: no \
Markdown, lists, headings, tables, code, links or emoji. Give the answer itself and leave out background, caveats and \
explanations unless they ask.";

/// How a speech-to-speech model in voice mode is told to talk: it hears the person and answers out loud itself.
pub fn voice_note() -> &'static str {
    VOICE_NOTE
}

const VOICE_NOTE: &str =
    "[harness] you are talking with the person out loud: they hear your answer spoken. Answer the \
way a person talks: one or two short sentences, 30 words at most. Plain spoken words only: no lists, headings, code, \
links or emoji. Give the answer itself and leave out background, caveats and explanations unless they ask.";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_note_asks_for_short_plain_speech() {
        assert!(note().contains("30 words at most") && note().contains("no Markdown"));
    }
}
