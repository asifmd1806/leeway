//! Tidying what was written down: filler sounds out, and nothing left when no word was said.
//!
//! The transcription models write down hesitations ("Um, so I, uh, think") and, on a burst of noise, often only
//! punctuation (".") or a hum ("Hmm."). [`tidy`] takes out the fillers (um, uh, uhm, hmm, mm, er, erm, however long they are drawn out), mends
//! the commas, full stops and capitals around them, and gives back nothing when no letter or digit is left. Words that
//! answer, like "uh-huh" and "mm-hmm", stay, and so does a filler written in capitals ("UM"), which is a name.

/// `text` without filler sounds, or empty when it holds no word.
pub fn tidy(text: &str) -> String {
    let mut kept: Vec<String> = vec![];
    // The next kept word starts a sentence: at the start, or after a full stop that a filler took with it.
    let mut capitalise = false;
    for token in text.split_whitespace() {
        let core = token.trim_matches(|c: char| !c.is_alphanumeric());
        if !is_filler(core) {
            let mut word = token.to_string();
            if capitalise {
                word = capitalised(&word);
                capitalise = false;
            }
            kept.push(word);
            continue;
        }
        let after = &token[token.trim_end_matches(|c: char| !c.is_alphanumeric()).len()..];
        let starts_sentence = kept.last().is_none_or(|w| ends_sentence(w));
        if let Some(end) = after.chars().find(|c| matches!(c, '.' | '?' | '!')) {
            // "Yes, um." keeps its full stop: "Yes."
            if let Some(last) = kept.last_mut().filter(|w| !ends_sentence(w)) {
                let trimmed = last.trim_end_matches([',', ';', ':']).len();
                last.truncate(trimmed);
                last.push(end);
            }
            capitalise = true;
        } else {
            // "I, uh, want" reads "I want"; "Um, so" reads "So".
            if after.starts_with(',') {
                if let Some(last) = kept.last_mut().filter(|w| w.ends_with(',')) {
                    last.pop();
                }
            }
            capitalise = capitalise || starts_sentence;
        }
    }
    if let Some(last) = kept.last_mut() {
        let trimmed = last.trim_end_matches([',', ';', ':']).len();
        last.truncate(trimmed);
    }
    let text = kept.join(" ");
    if text.chars().any(char::is_alphanumeric) {
        text
    } else {
        String::new()
    }
}

/// Whether `word` (without punctuation) is a filler sound: um, uh, uhm, hm, mm, er or erm, with any letter drawn out.
fn is_filler(word: &str) -> bool {
    if word.is_empty() || !word.chars().all(|c| c.is_ascii_alphabetic()) {
        return false;
    }
    // Capitals are a name or a short form ("UM", "ER"), not a sound.
    if word.len() >= 2 && word.chars().all(|c| c.is_ascii_uppercase()) {
        return false;
    }
    let lower = word.to_ascii_lowercase();
    let mut squeezed = String::new();
    for c in lower.chars() {
        if !squeezed.ends_with(c) {
            squeezed.push(c);
        }
    }
    match squeezed.as_str() {
        "um" | "uh" | "uhm" | "hm" | "erm" => true,
        // "mm", but not a lone "m".
        "m" => lower.len() >= 2,
        // "er", but not the verb "err".
        "er" => lower == "er",
        _ => false,
    }
}

fn ends_sentence(word: &str) -> bool {
    word.ends_with(['.', '?', '!'])
}

fn capitalised(word: &str) -> String {
    match word.char_indices().find(|(_, c)| c.is_alphabetic()) {
        Some((i, c)) => format!("{}{}{}", &word[..i], c.to_uppercase(), &word[i + c.len_utf8()..]),
        None => word.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::tidy;

    #[test]
    fn noise_is_nothing() {
        for heard in ["", ".", "...", "?", " . ", "Hmm.", "Um.", "Uh?", "Mm.", "Mmm...", "Uh, um.", "Hmm. Hmm."] {
            assert_eq!(tidy(heard), "", "{heard:?}");
        }
    }

    #[test]
    fn fillers_go_and_the_rest_reads_right() {
        let cases = [
            ("Um, so what is this?", "So what is this?"),
            ("I, uh, want to go.", "I want to go."),
            ("I uh want to go", "I want to go"),
            ("Yes, um.", "Yes."),
            ("Okay. Uh, let's go.", "Okay. Let's go."),
            ("Can you, hmm, check the build?", "Can you check the build?"),
            ("Ummm, erm, the second one", "The second one"),
            ("Open it, uhh", "Open it"),
            ("It's done. Uh. Next one.", "It's done. Next one."),
            ("Fix the bug um. Then ship it", "Fix the bug. Then ship it"),
        ];
        for (heard, want) in cases {
            assert_eq!(tidy(heard), want, "{heard:?}");
        }
    }

    #[test]
    fn real_words_stay() {
        for heard in [
            "Uh-huh.",
            "Mm-hmm, that's right.",
            "Take him to the ER.",
            "To err is human.",
            "The UM office.",
            "Umbrella and hummus.",
            "M is a letter.",
            "Ah, I see.",
        ] {
            assert_eq!(tidy(heard), heard, "{heard:?}");
        }
    }
}
