//! Keys by name (`Enter`, `Control+a`) as each protocol wants them: CDP's key events and WebDriver's key values.

/// `Control+Shift+a` as its modifiers (in Chrome's names) and the key.
pub fn parse_combo(combo: &str) -> Result<(Vec<String>, String), String> {
    let combo = combo.trim();
    if combo.is_empty() {
        return Err("Which key? Give a name like Enter or a combination like Control+a.".into());
    }
    let (rest, last) = if combo == "+" {
        ("", "+")
    } else if let Some(r) = combo.strip_suffix("++") {
        (r, "+")
    } else {
        match combo.rsplit_once('+') {
            Some((r, k)) => (r, k),
            None => ("", combo),
        }
    };
    let mut mods = vec![];
    for m in rest.split('+').map(str::trim).filter(|m| !m.is_empty()) {
        let name = match m.to_lowercase().as_str() {
            "control" | "ctrl" => "Control",
            "alt" | "option" | "opt" => "Alt",
            "meta" | "cmd" | "command" | "super" | "win" => "Meta",
            "shift" => "Shift",
            "controlormeta" | "mod" => {
                if cfg!(target_os = "macos") {
                    "Meta"
                } else {
                    "Control"
                }
            }
            _ => return Err(format!("Unknown modifier {m:?}; use Control, Alt, Meta or Shift.")),
        };
        mods.push(name.to_string());
    }
    if key_def(last).is_none() {
        return Err(format!(
            "Unknown key {last:?}. Use names like Enter, Tab, Escape, ArrowDown, PageDown, F5, or one character."
        ));
    }
    Ok((mods, last.to_string()))
}

/// A key's name, code, Windows key code and the text it types.
pub fn key_def(name: &str) -> Option<(String, String, i64, String)> {
    let special =
        |key: &str, code: &str, vk: i64, text: &str| Some((key.to_string(), code.to_string(), vk, text.to_string()));
    let lower = name.to_lowercase();
    match lower.as_str() {
        "enter" | "return" => return special("Enter", "Enter", 13, "\r"),
        "tab" => return special("Tab", "Tab", 9, ""),
        "escape" | "esc" => return special("Escape", "Escape", 27, ""),
        "backspace" => return special("Backspace", "Backspace", 8, ""),
        "delete" | "del" => return special("Delete", "Delete", 46, ""),
        "space" => return special(" ", "Space", 32, " "),
        "arrowleft" | "left" => return special("ArrowLeft", "ArrowLeft", 37, ""),
        "arrowup" | "up" => return special("ArrowUp", "ArrowUp", 38, ""),
        "arrowright" | "right" => return special("ArrowRight", "ArrowRight", 39, ""),
        "arrowdown" | "down" => return special("ArrowDown", "ArrowDown", 40, ""),
        "home" => return special("Home", "Home", 36, ""),
        "end" => return special("End", "End", 35, ""),
        "pageup" => return special("PageUp", "PageUp", 33, ""),
        "pagedown" => return special("PageDown", "PageDown", 34, ""),
        "insert" => return special("Insert", "Insert", 45, ""),
        "control" | "ctrl" => return special("Control", "ControlLeft", 17, ""),
        "shift" => return special("Shift", "ShiftLeft", 16, ""),
        "alt" => return special("Alt", "AltLeft", 18, ""),
        "meta" => return special("Meta", "MetaLeft", 91, ""),
        _ => {}
    }
    if let Some(n) = lower.strip_prefix('f').and_then(|n| n.parse::<i64>().ok()).filter(|n| (1..=12).contains(n)) {
        let k = format!("F{n}");
        return Some((k.clone(), k, 111 + n, String::new()));
    }
    let mut chars = name.chars();
    let c = chars.next()?;
    if chars.next().is_some() {
        return None;
    }
    let (code, vk) = if c.is_ascii_alphabetic() {
        (format!("Key{}", c.to_ascii_uppercase()), c.to_ascii_uppercase() as i64)
    } else if c.is_ascii_digit() {
        (format!("Digit{c}"), c as i64)
    } else {
        let (code, vk) = match c {
            ' ' => ("Space", 32),
            '-' => ("Minus", 189),
            '=' => ("Equal", 187),
            ',' => ("Comma", 188),
            '.' => ("Period", 190),
            '/' => ("Slash", 191),
            ';' => ("Semicolon", 186),
            '\'' => ("Quote", 222),
            '[' => ("BracketLeft", 219),
            ']' => ("BracketRight", 221),
            '\\' => ("Backslash", 220),
            '`' => ("Backquote", 192),
            _ => ("", 0),
        };
        (code.to_string(), vk)
    };
    Some((c.to_string(), code, vk, c.to_string()))
}

/// A key's name (as [`key_def`] gives it) as WebDriver's key value.
pub fn key_value(name: &str) -> Option<String> {
    let special = match name {
        "Enter" => "\u{E007}",
        "Tab" => "\u{E004}",
        "Escape" => "\u{E00C}",
        "Backspace" => "\u{E003}",
        "Delete" => "\u{E017}",
        "Insert" => "\u{E016}",
        "Home" => "\u{E011}",
        "End" => "\u{E010}",
        "PageUp" => "\u{E00E}",
        "PageDown" => "\u{E00F}",
        "ArrowLeft" => "\u{E012}",
        "ArrowUp" => "\u{E013}",
        "ArrowRight" => "\u{E014}",
        "ArrowDown" => "\u{E015}",
        "Shift" => "\u{E008}",
        "Control" => "\u{E009}",
        "Alt" => "\u{E00A}",
        "Meta" => "\u{E03D}",
        _ => "",
    };
    if !special.is_empty() {
        return Some(special.to_string());
    }
    if let Some(n) = name.strip_prefix('F').and_then(|n| n.parse::<u32>().ok()).filter(|n| (1..=12).contains(n)) {
        return char::from_u32(0xE031 + n - 1).map(|c| c.to_string());
    }
    let mut chars = name.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) => Some(c.to_string()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn combinations_split_into_modifiers_and_a_key() {
        assert_eq!(parse_combo("Enter").unwrap(), (vec![], "Enter".into()));
        assert_eq!(parse_combo("Control+a").unwrap(), (vec!["Control".into()], "a".into()));
        assert_eq!(parse_combo("ctrl+shift+Tab").unwrap(), (vec!["Control".into(), "Shift".into()], "Tab".into()));
        assert_eq!(parse_combo("Shift++").unwrap(), (vec!["Shift".into()], "+".into()));
        assert_eq!(parse_combo("+").unwrap(), (vec![], "+".into()));
        assert!(parse_combo("Hyper+a").is_err());
        assert!(parse_combo("Banana").is_err());
    }

    #[test]
    fn keys_have_codes() {
        assert_eq!(key_def("enter").unwrap(), ("Enter".into(), "Enter".into(), 13, "\r".into()));
        assert_eq!(key_def("a").unwrap(), ("a".into(), "KeyA".into(), 65, "a".into()));
        assert_eq!(key_def("7").unwrap().1, "Digit7");
        assert_eq!(key_def("F5").unwrap(), ("F5".into(), "F5".into(), 116, String::new()));
        assert!(key_def("F13").is_none());
    }

    #[test]
    fn keys_become_webdriver_values() {
        assert_eq!(key_value("Enter").as_deref(), Some("\u{E007}"));
        assert_eq!(key_value("F2").as_deref(), Some("\u{E032}"));
        assert_eq!(key_value("a").as_deref(), Some("a"));
        assert_eq!(key_value("Banana"), None);
    }
}
