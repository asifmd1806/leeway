//! Which hooks a moment runs: matchers, tool names as hooks know them, and `if` rules.

use super::*;

/// Whether `matcher` picks `name`. Empty or `*` picks everything; a list of plain names (`Edit|Write`, `a, b`)
/// picks those exactly; anything else is a regular expression that may match anywhere in the name.
pub fn matches(matcher: Option<&str>, name: &str) -> bool {
    matches_on("", matcher, name)
}

/// [`matches`] for `event`: on `FileChanged` and `StopFailure` a plain list takes only letters, digits, `_` and `|`,
/// so a `-`, `,` or space there makes it a regular expression.
pub fn matches_on(event: &str, matcher: Option<&str>, name: &str) -> bool {
    let m = matcher.unwrap_or("").trim();
    if m.is_empty() || m == "*" {
        return true;
    }
    let narrow = matches!(event, "FileChanged" | "StopFailure");
    let plain = |c: char| {
        c.is_alphanumeric() || c == '_' || c == '|' || (!narrow && (c == '-' || c == ',' || c.is_whitespace()))
    };
    if m.chars().all(plain) {
        let seps: &[char] = if narrow { &['|'] } else { &['|', ','] };
        return m.split(seps).map(str::trim).any(|n| n == name);
    }
    Regex::new(m).map(|r| r.is_match(name)).unwrap_or(false)
}

/// MCP servers that came with a plugin: the server's name in tool names, and the plugin's name.
static PLUGIN_SERVERS: std::sync::Mutex<Vec<(String, String)>> = std::sync::Mutex::new(Vec::new());

/// Note that the MCP server `server` came with the plugin `plugin`, so hooks know its tools by plugin MCP names:
/// `mcp__plugin_PLUGIN_SERVER__TOOL`.
pub fn plugin_server(server: &str, plugin: &str) {
    let server = server.to_string();
    let mut all = PLUGIN_SERVERS.lock().unwrap_or_else(|e| e.into_inner());
    all.retain(|(s, _)| *s != server);
    all.push((server, plugin.to_string()));
}

/// A name as it appears in a tool's name (see `leeway_mcp::tool::tool_name`).
fn clean_name(s: &str) -> String {
    s.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' }).collect()
}

/// The name a hook knows a Leeway tool by: `Bash` for `bash`, `mcp__SERVER__TOOL` for an MCP tool, and
/// `mcp__plugin_PLUGIN_SERVER__TOOL` for a tool of a plugin's MCP server.
pub fn their_tool_name(tool: &str) -> String {
    if tool == "bash" {
        return "Bash".into();
    }
    if tool.contains("__") && !tool.starts_with("mcp__") {
        let server = tool.split("__").next().unwrap_or("");
        let plugins = PLUGIN_SERVERS.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, plugin)) = plugins.iter().find(|(s, _)| clean_name(s) == server) {
            return format!("mcp__plugin_{}_{tool}", clean_name(plugin));
        }
        return format!("mcp__{tool}");
    }
    tool.to_string()
}

/// With an original identity from the registry, always recognize the MCP tool even
/// if a compatibility hook name was shortened or contains an ambiguous separator.
/// Match existing hook names, using the original server for plugin provenance.
pub fn their_tool_name_in(tool: &str, info: &HookInfo) -> String {
    let Some(identity) = &info.mcp_tool else { return their_tool_name(tool) };
    let plugins = PLUGIN_SERVERS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, plugin)) = plugins.iter().find(|(s, _)| s == &identity.server) {
        return format!("mcp__plugin_{}_{tool}", clean_name(plugin));
    }
    if tool.starts_with("mcp__") {
        tool.to_string()
    } else {
        format!("mcp__{tool}")
    }
}

/// The name a model-switch matcher is tried on: an Anthropic model's own id (`claude-opus-5-5`), without a provider's
/// prefix, a date or version suffix, or `[1m]`. None for any other model, whose switch runs every hook whatever its matcher.
pub fn canonical_model(model: &str) -> Option<String> {
    let mut m = model.trim().trim_end_matches("[1m]").to_ascii_lowercase();
    let at = m.find("claude-")?;
    m = m[at..].to_string();
    for cut in ["@", ":"] {
        if let Some(i) = m.find(cut) {
            m.truncate(i);
        }
    }
    let re = Regex::new(r"(-v\d+)$").expect("pattern");
    m = re.replace(&m, "").into_owned();
    let date = Regex::new(r"-\d{8}$").expect("pattern");
    m = date.replace(&m, "").into_owned();
    Some(m)
}

/// Whether a tool call fits a hook's `if` rule, read as a permission rule: `Tool` or `Tool(pattern)`.
/// For `Bash` the pattern is tried on each command of the line (`a && b`, `$(...)`, backquotes), after leading
/// `NAME=value`s; a pattern that names more than the program fits anything with `$(...)`, backquotes or `$NAME`, and
/// a line that can't be split always fits. For a file path the pattern is a glob from the working folder (`src/**`).
pub fn fits_if(rule: &str, tool: &str, input: &Value, cwd: &Path) -> bool {
    let rule = rule.trim();
    let (name, pattern) = match rule.find('(') {
        Some(i) if rule.ends_with(')') => (rule[..i].trim(), Some(&rule[i + 1..rule.len() - 1])),
        _ => (rule, None),
    };
    if name != tool {
        return false;
    }
    let Some(pattern) = pattern.map(str::trim).filter(|p| !p.is_empty() && *p != "*") else {
        return true;
    };
    if tool == "Bash" {
        let Some(command) = input.get("command").and_then(Value::as_str) else {
            return true;
        };
        return fits_bash(pattern, command);
    }
    let path = ["file_path", "path", "notebook_path"].iter().find_map(|k| input.get(*k).and_then(Value::as_str));
    match path {
        Some(p) => fits_path(pattern, p, cwd),
        None => true,
    }
}

/// `pattern` (`git *`, `npm run test:*`) against a bash line.
fn fits_bash(pattern: &str, command: &str) -> bool {
    let Some(commands) = leeway_core::shell_check::commands(command) else {
        return true;
    };
    let pattern = match pattern.strip_suffix(":*") {
        Some(p) => format!("{p}*"),
        None => pattern.to_string(),
    };
    let more_than_program = pattern.trim_end_matches('*').trim().contains(' ');
    if more_than_program && (command.contains("$(") || command.contains('`') || has_variable(command)) {
        return true;
    }
    // `git *` also fits a bare `git`.
    let re = match pattern.strip_suffix(" *") {
        Some(program) => {
            let head = glob_regex(program, false);
            let head = head.as_str().trim_end_matches('$');
            Regex::new(&format!("{head}(?: .*)?$")).unwrap_or(head_never())
        }
        None => glob_regex(&pattern, false),
    };
    commands.iter().any(|words| {
        let words: Vec<&String> = words.iter().skip_while(|w| is_assignment(w)).collect();
        if words.is_empty() {
            return false;
        }
        let line = words.iter().map(|w| w.as_str()).collect::<Vec<_>>().join(" ");
        re.is_match(&line)
    })
}

fn head_never() -> Regex {
    Regex::new("^$").expect("pattern")
}

fn is_assignment(word: &str) -> bool {
    match word.split_once('=') {
        Some((name, _)) => {
            !name.is_empty()
                && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                && !name.starts_with(|c: char| c.is_ascii_digit())
        }
        None => false,
    }
}

fn has_variable(command: &str) -> bool {
    let b = command.as_bytes();
    b.windows(2).any(|w| w[0] == b'$' && (w[1].is_ascii_alphabetic() || w[1] == b'_' || w[1] == b'{'))
}

/// A file path against a glob from the working folder: `src/**` is `src` in `cwd` and everything under it, and
/// `**/src/**` a `src` at any depth.
fn fits_path(pattern: &str, path: &str, cwd: &Path) -> bool {
    let p = Path::new(path);
    let rel = p.strip_prefix(cwd).unwrap_or(p).to_string_lossy().replace('\\', "/");
    let rel = rel.trim_start_matches("./");
    let pattern = pattern.trim_start_matches("./");
    let re = glob_regex(pattern, true);
    re.is_match(rel) || pattern.strip_suffix("/**").is_some_and(|dir| glob_regex(dir, true).is_match(rel))
}

/// A glob as a whole-string regular expression. In a path `*` stays within a folder and `**` crosses folders; in a
/// command `*` matches anything.
fn glob_regex(glob: &str, path: bool) -> Regex {
    let mut re = String::from("^");
    let chars: Vec<char> = glob.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '*' if path && chars.get(i + 1) == Some(&'*') => {
                i += 1;
                if chars.get(i + 1) == Some(&'/') {
                    i += 1;
                    re.push_str("(?:.*/)?");
                } else {
                    re.push_str(".*");
                }
            }
            '*' if path => re.push_str("[^/]*"),
            '*' => re.push_str(".*"),
            '?' => re.push_str(if path { "[^/]" } else { "." }),
            c => re.push_str(&regex::escape(&c.to_string())),
        }
        i += 1;
    }
    re.push('$');
    Regex::new(&re).unwrap_or_else(|_| head_never())
}
