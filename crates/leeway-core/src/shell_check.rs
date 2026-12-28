//! A quick look at a bash command before it runs, without a model call: whether it only reads, is a routine build or
//! test, or plainly destroys something (deletes files, discards changes, rewrites history, wipes data). The permission
//! modes use it so that reading and building never wait on the person and a destructive step always does (see
//! [`crate::permission`]). Anything it can't place is [`Kind::Unclear`] and goes to the Auto mode's model check.

/// What a command does, as far as its words show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Only reads: listing, printing, searching, inspecting git state.
    Reads,
    /// Builds, checks or tests the project (it writes build output, nothing else).
    Routine,
    /// Destroys or discards something; the text says what, for the person.
    Destructive(String),
    /// Anything else: the words don't settle it.
    Unclear,
}

/// Classify `command`. A command made of several parts (`a && b | c`) is as risky as its riskiest part.
pub fn classify(command: &str) -> Kind {
    let parts = split(command);
    if parts.is_empty() {
        return Kind::Reads;
    }
    let mut kind = Kind::Reads;
    for part in &parts {
        if let Some(what) = destroys(&part.words) {
            return Kind::Destructive(what);
        }
        let quiet = quiet(&part.words);
        // A database client's statement is usually quoted, so it is looked for in the words (but not in a search
        // for that text, which only reads).
        if quiet != Kind::Reads {
            let lower = part.words.join(" ").to_ascii_lowercase();
            if let Some((_, what)) = SQL.iter().find(|(needle, _)| lower.contains(needle)) {
                return Kind::Destructive(what.to_string());
            }
        }
        let k = match part.writes_to_file {
            true => Kind::Unclear,
            false => quiet,
        };
        kind = match (kind, k) {
            (Kind::Unclear, _) | (_, Kind::Unclear) => Kind::Unclear,
            (Kind::Routine, _) | (_, Kind::Routine) => Kind::Routine,
            _ => Kind::Reads,
        };
    }
    kind
}

/// The simple commands of a bash line, each as its words (unquoted), commands inside `$(...)` and backquotes
/// included. None when the line can't be split, such as when a quote isn't closed.
pub fn commands(command: &str) -> Option<Vec<Vec<String>>> {
    let (mut single, mut double, mut escaped) = (false, false, false);
    for c in command.chars() {
        match c {
            _ if escaped => escaped = false,
            '\\' if !single => escaped = true,
            '\'' if !double => single = !single,
            '"' if !single => double = !double,
            _ => {}
        }
    }
    if single || double {
        return None;
    }
    Some(split(command).into_iter().map(|p| p.words).collect())
}

/// Whether a bash command line runs a git command that changes a repository (a commit, a branch, a checkout...).
/// Commands handed to `sh -c` and the like are looked at too.
pub fn changes_git(command: &str) -> bool {
    let Some(commands) = commands(command) else { return false };
    commands.iter().any(|w| {
        let w = program(w);
        let name = w.first().map(|p| base(p)).unwrap_or("");
        match name {
            "git" => git_writes(w),
            "sh" | "bash" | "zsh" | "dash" => w
                .iter()
                .position(|a| a == "-c" || a == "-lc")
                .and_then(|i| w.get(i + 1))
                .is_some_and(|c| changes_git(c)),
            _ => false,
        }
    })
}

/// Parse the same Git global options for inspection, mutation and destructive-operation checks.
fn git_subcommand_index(w: &[String]) -> usize {
    let mut i = 1;
    while let Some(x) = w.get(i) {
        if matches!(x.as_str(), "-C" | "-c" | "--git-dir" | "--work-tree" | "--namespace" | "--config-env") {
            i += 2;
        } else if x.starts_with('-') {
            i += 1;
        } else {
            break;
        }
    }
    i
}

fn git_writes(w: &[String]) -> bool {
    let i = git_subcommand_index(w);
    let Some(sub) = w.get(i) else { return false };
    let rest = &w[i + 1..];
    let any = |flags: &[&str]| rest.iter().any(|a| flags.contains(&a.as_str()));
    let named = rest.iter().any(|a| !a.starts_with('-'));
    match sub.as_str() {
        "commit" | "add" | "rm" | "mv" | "restore" | "reset" | "checkout" | "switch" | "merge" | "rebase"
        | "cherry-pick" | "revert" | "pull" | "push" | "am" | "clean" | "update-ref" | "filter-branch"
        | "filter-repo" | "replace" => true,
        "branch" => {
            let lists = any(&["--list", "-l", "--contains", "--no-contains", "--merged", "--no-merged", "--points-at"]);
            any(&[
                "-d",
                "-D",
                "--delete",
                "-m",
                "-M",
                "--move",
                "-c",
                "-C",
                "--copy",
                "-f",
                "--force",
                "-u",
                "--unset-upstream",
            ]) || rest.iter().any(|a| a.starts_with("--set-upstream-to") || a.starts_with("--edit-description"))
                || (named && !lists)
        }
        "tag" => {
            let lists = any(&[
                "-l",
                "--list",
                "--contains",
                "--no-contains",
                "--merged",
                "--no-merged",
                "--points-at",
                "-v",
                "--verify",
            ]);
            any(&["-d", "--delete"]) || (named && !lists)
        }
        "stash" => !matches!(rest.first().map(String::as_str), Some("list" | "show")),
        "worktree" => !matches!(rest.first().map(String::as_str), Some("list") | None),
        _ => false,
    }
}

/// A normal shell mutation in an independent coding session must go through its own worktree. Inspections
/// and conventional build/test/check commands can start in the original checkout, including a review of
/// uncommitted files. This is a conservative workflow gate, not a shell security boundary: programs and
/// custom build scripts can have effects beyond what their command line reveals.
pub fn needs_worktree(command: &str) -> bool {
    if changes_git(command) {
        return true;
    }
    match classify(command) {
        Kind::Reads => false,
        Kind::Destructive(_) | Kind::Unclear => true,
        Kind::Routine => {
            // Routine in the permission classifier includes commands that intentionally modify source/lockfiles.
            // Allow ordinary build or test invocations, not formatting, install, or arbitrary scripts.
            let Some(parts) = commands(command) else { return true };
            parts.iter().any(|words| {
                if quiet(words) == Kind::Reads {
                    return false;
                }
                let w = program(words);
                let name = w.first().map(|s| base(s)).unwrap_or("");
                let sub = w.get(1).map(String::as_str).unwrap_or("");
                if w.iter()
                    .any(|s| matches!(s.as_str(), "--fix" | "--write" | "--in-place" | "--update-snapshots" | "-u"))
                {
                    return true;
                }
                !match name {
                    "cargo" => matches!(
                        sub,
                        "test" | "t" | "check" | "c" | "build" | "b" | "clippy" | "nextest" | "tree" | "metadata"
                    ),
                    "npm" | "pnpm" | "yarn" | "bun" => {
                        matches!(sub, "test" | "t" | "build" | "lint" | "typecheck" | "ls" | "list")
                            || (matches!(sub, "run" | "run-script")
                                && w.get(2).is_some_and(|s| {
                                    matches!(
                                        s.as_str(),
                                        "test"
                                            | "build"
                                            | "lint"
                                            | "typecheck"
                                            | "check"
                                            | "format:check"
                                            | "fmt:check"
                                            | "tsc"
                                    ) || s.starts_with("test:")
                                }))
                    }
                    "go" => matches!(sub, "build" | "test" | "vet" | "list" | "doc" | "env"),
                    "python" | "python3" => {
                        sub == "-m" && w.get(2).is_some_and(|s| matches!(s.as_str(), "pytest" | "unittest" | "mypy"))
                    }
                    "pytest" | "jest" | "vitest" | "mocha" | "mypy" | "pyright" | "shellcheck" | "tsc" | "eslint" => {
                        true
                    }
                    "make" => operands(w).iter().all(|s| matches!(*s, "all" | "build" | "test" | "check" | "lint")),
                    "rustfmt" | "black" | "prettier" | "ruff" => has(w, &["--check"]),
                    "git" => w.get(git_subcommand_index(w)).is_some_and(|s| s == "fetch"),
                    _ => false,
                }
            })
        }
    }
}

/// SQL and key-value commands that wipe data, found anywhere in the command (they're usually quoted).
const SQL: [(&str, &str); 6] = [
    ("drop table", "It drops a database table."),
    ("drop database", "It drops a database."),
    ("drop schema", "It drops a database schema."),
    ("truncate table", "It empties a database table."),
    ("flushall", "It wipes a Redis store."),
    ("flushdb", "It wipes a Redis database."),
];

/// One simple command of a line: its words, and whether it writes its output over or onto a file.
#[derive(Debug, Default)]
struct Part {
    words: Vec<String>,
    writes_to_file: bool,
}

/// Split `command` into its simple commands, unquoting words. Command substitutions (`$(...)`, backticks) and
/// subshells count as parts of their own.
fn split(command: &str) -> Vec<Part> {
    let mut parts = Vec::new();
    let mut part = Part::default();
    let mut word = String::new();
    let mut in_word = false;
    let mut redirect = false;
    let chars: Vec<char> = command.chars().collect();
    let mut i = 0;
    let end_word = |word: &mut String, in_word: &mut bool, part: &mut Part, redirect: &mut bool| {
        if *in_word {
            if *redirect {
                if !matches!(word.as_str(), "/dev/null" | "/dev/stdout" | "/dev/stderr") && !word.starts_with('&') {
                    part.writes_to_file = true;
                }
                *redirect = false;
            } else {
                part.words.push(std::mem::take(word));
            }
            word.clear();
            *in_word = false;
        }
    };
    let end_part = |part: &mut Part, parts: &mut Vec<Part>| {
        if !part.words.is_empty() || part.writes_to_file {
            parts.push(std::mem::take(part));
        }
    };
    while i < chars.len() {
        let c = chars[i];
        match c {
            '\'' => {
                in_word = true;
                i += 1;
                while i < chars.len() && chars[i] != '\'' {
                    word.push(chars[i]);
                    i += 1;
                }
            }
            '"' => {
                in_word = true;
                i += 1;
                while i < chars.len() && chars[i] != '"' {
                    if chars[i] == '\\' && i + 1 < chars.len() {
                        i += 1;
                    }
                    word.push(chars[i]);
                    i += 1;
                }
            }
            '\\' if i + 1 < chars.len() => {
                if chars[i + 1] != '\n' {
                    in_word = true;
                    word.push(chars[i + 1]);
                }
                i += 1;
            }
            '#' if !in_word => {
                while i < chars.len() && chars[i] != '\n' {
                    i += 1;
                }
                continue;
            }
            ' ' | '\t' => end_word(&mut word, &mut in_word, &mut part, &mut redirect),
            '\n' | ';' | '|' | '&' | '(' | ')' | '`' | '{' | '}' => {
                // `2>&1`, `>&2`: a redirect to another stream, not a new command.
                if c == '&' && (word.ends_with('>') || redirect) && !in_word_digits_only(&word) {
                    in_word = true;
                    word.push(c);
                    i += 1;
                    continue;
                }
                if (c == '{' || c == '}') && in_word {
                    word.push(c);
                    i += 1;
                    continue;
                }
                end_word(&mut word, &mut in_word, &mut part, &mut redirect);
                end_part(&mut part, &mut parts);
            }
            '$' if chars.get(i + 1) == Some(&'(') => {
                end_word(&mut word, &mut in_word, &mut part, &mut redirect);
                end_part(&mut part, &mut parts);
                i += 1;
            }
            '>' => {
                // `2>&1` and `>&2` duplicate a stream; `>`, `>>`, `&>` and `2>` write to the file that follows.
                let fd_digits = in_word && word.chars().all(|d| d.is_ascii_digit());
                if in_word && !fd_digits {
                    end_word(&mut word, &mut in_word, &mut part, &mut redirect);
                }
                word.clear();
                in_word = false;
                while chars.get(i + 1) == Some(&'>') || chars.get(i + 1) == Some(&'|') {
                    i += 1;
                }
                if chars.get(i + 1) == Some(&'&') {
                    // A stream duplicate: skip `&N`.
                    i += 2;
                    while i < chars.len() && chars[i].is_ascii_digit() {
                        i += 1;
                    }
                    continue;
                }
                redirect = true;
            }
            '<' => {
                end_word(&mut word, &mut in_word, &mut part, &mut redirect);
                // A here-document or input file: its words aren't commands. Skip the rest of the line for `<<`.
                if chars.get(i + 1) == Some(&'<') {
                    let rest: String = chars[i..].iter().collect();
                    let line_end = rest.find('\n').map_or(chars.len(), |n| i + rest[..n].chars().count());
                    let marker: String = rest[..rest.find('\n').unwrap_or(rest.len())]
                        .trim_start_matches('<')
                        .trim_start_matches('-')
                        .trim()
                        .trim_matches(|c| c == '\'' || c == '"')
                        .split_whitespace()
                        .next()
                        .unwrap_or("")
                        .to_string();
                    // Skip the body up to the marker line.
                    let mut j = line_end + 1;
                    let mut body_end = chars.len();
                    while j < chars.len() {
                        let line: String = chars[j..].iter().take_while(|&&c| c != '\n').collect();
                        let n = line.chars().count();
                        if !marker.is_empty() && line.trim() == marker {
                            body_end = j + n;
                            break;
                        }
                        j += n + 1;
                    }
                    // The rest of the first line still belongs to the command (`cat <<EOF > file`).
                    let first: String = chars[i..line_end.min(chars.len())].iter().collect();
                    if first.contains('>') {
                        let after = first.split('>').next_back().unwrap_or("").trim();
                        if !after.is_empty() && after != "/dev/null" && !after.starts_with('&') {
                            part.writes_to_file = true;
                        }
                    }
                    end_part(&mut part, &mut parts);
                    i = body_end;
                    continue;
                }
                // `< file`: the next word is the input file.
                i += 1;
                while i < chars.len() && chars[i] == ' ' {
                    i += 1;
                }
                while i < chars.len() && !chars[i].is_whitespace() && !";|&)".contains(chars[i]) {
                    i += 1;
                }
                continue;
            }
            _ => {
                in_word = true;
                word.push(c);
            }
        }
        i += 1;
    }
    end_word(&mut word, &mut in_word, &mut part, &mut redirect);
    end_part(&mut part, &mut parts);
    parts
}

fn in_word_digits_only(word: &str) -> bool {
    !word.is_empty() && word.chars().all(|c| c.is_ascii_digit())
}

/// The command a part runs, past what only wraps it: `sudo`, `env`, `time`, variable assignments and the like.
fn program(words: &[String]) -> &[String] {
    let mut w = words;
    loop {
        let Some(first) = w.first() else { return w };
        let name = base(first);
        let is_assignment = first.contains('=')
            && !first.starts_with('-')
            && first
                .split('=')
                .next()
                .is_some_and(|k| !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'));
        if is_assignment {
            w = &w[1..];
            continue;
        }
        match name {
            "sudo" | "doas" | "env" | "time" | "nice" | "nohup" | "command" | "builtin" | "exec" | "timeout"
            | "xargs" | "stdbuf" | "ionice" => {
                w = &w[1..];
                // Their own flags and values (`timeout 30`, `nice -n 5`, `xargs -0`).
                while let Some(f) = w.first() {
                    let numeric = f.chars().next().is_some_and(|c| c.is_ascii_digit());
                    if f.starts_with('-')
                        || (numeric && matches!(name, "timeout" | "nice"))
                        || f.contains('=') && name == "env"
                    {
                        w = &w[1..];
                    } else {
                        break;
                    }
                }
            }
            _ => return w,
        }
    }
}

/// A path's last part: `/usr/bin/rm` is `rm`.
fn base(word: &str) -> &str {
    word.rsplit('/').next().unwrap_or(word)
}

fn has(words: &[String], flags: &[&str]) -> bool {
    words.iter().any(|w| flags.contains(&w.as_str()))
}

/// Whether a short flag cluster like `-fdx` holds `letter`.
fn has_short(words: &[String], letter: char) -> bool {
    words.iter().any(|w| w.starts_with('-') && !w.starts_with("--") && w[1..].contains(letter))
}

/// The arguments that aren't flags.
fn operands(words: &[String]) -> Vec<&str> {
    words.iter().skip(1).map(String::as_str).filter(|w| !w.starts_with('-')).collect()
}

/// What a part destroys, if it plainly does.
fn destroys(words: &[String]) -> Option<String> {
    let w = program(words);
    let name = base(w.first()?);
    let sub = w.get(1).map(String::as_str).unwrap_or("");
    let say = |s: &str| Some(s.to_string());
    match name {
        "rm" | "unlink" | "shred" | "srm" | "rmdir" => {
            let targets = operands(w);
            let scratch = |t: &&str| t.starts_with("/tmp/") || t.starts_with("$TMPDIR") || t.starts_with("${TMPDIR");
            if !targets.is_empty() && targets.iter().all(scratch) {
                return None;
            }
            let what = targets.iter().take(3).copied().collect::<Vec<_>>().join(" ");
            Some(if what.is_empty() { "It deletes files.".into() } else { format!("It deletes {what}.") })
        }
        "dd" | "wipefs" | "fdisk" | "sfdisk" | "parted" | "mkswap" | "diskutil" => say("It writes to a disk directly."),
        n if n.starts_with("mkfs") => say("It formats a disk."),
        "truncate" => say("It cuts a file short."),
        "shutdown" | "reboot" | "halt" | "poweroff" => say("It shuts the computer down."),
        "kill" | "killall" | "pkill" => say("It stops running programs."),
        "chown" => say("It changes who owns files."),
        "chmod" if has_short(w, 'R') || has(w, &["--recursive"]) => say("It changes permissions on a whole folder."),
        "crontab" if has_short(w, 'r') => say("It removes the scheduled jobs."),
        "userdel" | "deluser" | "groupdel" => say("It removes an account."),
        "find" => {
            if has(w, &["-delete"]) {
                return say("It deletes the files it finds.");
            }
            let i = w.iter().position(|x| matches!(x.as_str(), "-exec" | "-execdir" | "-ok" | "-okdir"))?;
            destroys(&w[i + 1..]).map(|_| "It deletes the files it finds.".into())
        }
        "git" => git(w),
        "systemctl" | "service"
            if w.iter().any(|x| matches!(x.as_str(), "stop" | "disable" | "mask" | "kill" | "poweroff" | "reboot")) =>
        {
            say("It stops a system service.")
        }
        "launchctl" if matches!(sub, "unload" | "remove" | "bootout" | "kill") => say("It stops a system service."),
        "docker" | "podman" => {
            let rest: Vec<&str> = w[1..].iter().map(String::as_str).filter(|x| !x.starts_with('-')).collect();
            let removes = rest.iter().take(2).any(|x| matches!(*x, "rm" | "rmi" | "prune" | "kill"))
                || (rest.first() == Some(&"compose") && rest.get(1) == Some(&"down") && has(w, &["-v", "--volumes"]));
            removes.then(|| "It removes containers, images or volumes.".into())
        }
        "kubectl" if matches!(sub, "delete" | "drain") => say("It deletes cluster resources."),
        "helm" if matches!(sub, "uninstall" | "delete") => say("It removes a deployed release."),
        "terraform" | "tofu" | "pulumi" if sub == "destroy" || has(w, &["-destroy"]) => {
            say("It destroys infrastructure.")
        }
        "aws" | "gcloud" | "az" | "gsutil" | "gh" | "doctl" | "flyctl" | "heroku" | "vercel" => {
            let verbs = ["delete", "rm", "rb", "destroy", "remove", "purge", "terminate-instances", "delete-bucket"];
            w[1..]
                .iter()
                .any(|x| verbs.contains(&x.as_str()) || x.ends_with(":destroy"))
                .then(|| "It deletes cloud resources.".into())
        }
        "apt" | "apt-get" | "yum" | "dnf" | "zypper" | "pacman" | "snap" => {
            let removes = w[1..].iter().any(|x| matches!(x.as_str(), "remove" | "purge" | "autoremove" | "erase"))
                || (name == "pacman" && has_short(w, 'R'));
            removes.then(|| "It removes installed software.".into())
        }
        "brew" if matches!(sub, "uninstall" | "remove" | "rm" | "zap") => say("It removes installed software."),
        "pip" | "pip3" | "pipx" | "uv" | "conda" | "gem" | "cargo" | "rustup" | "go" | "npm" | "pnpm" | "yarn"
        | "bun" => {
            let removes = w[1..].iter().take(3).any(|x| matches!(x.as_str(), "uninstall" | "remove" | "rm" | "un"));
            removes.then(|| "It removes installed software or packages.".into())
        }
        "redis-cli" if w.iter().any(|x| x.eq_ignore_ascii_case("flushall") || x.eq_ignore_ascii_case("flushdb")) => {
            say("It wipes a Redis store.")
        }
        _ => None,
    }
}

/// What a git command destroys: uncommitted work, history, branches or what others pulled.
fn git(w: &[String]) -> Option<String> {
    let i = git_subcommand_index(w);
    let sub = w.get(i)?.as_str();
    let args = &w[i..];
    let say = |s: &str| Some(s.to_string());
    match sub {
        "reset" if has(args, &["--hard", "--merge", "--keep"]) => {
            say("It discards uncommitted changes (git reset --hard).")
        }
        "clean" if has_short(args, 'f') || has(args, &["--force"]) => {
            say("It deletes files git doesn't track (git clean).")
        }
        "push" => {
            let forced = has(args, &["--force", "--force-with-lease", "--mirror", "--delete", "--prune"])
                || has_short(args, 'f')
                || has_short(args, 'd')
                || args
                    .iter()
                    .skip(1)
                    .any(|a| a.starts_with('+') || (a.starts_with(':') && a.len() > 1) || a.starts_with("--force"));
            forced.then(|| "It force-pushes or deletes a branch on the remote.".into())
        }
        "branch" if has(args, &["-D", "-d", "--delete"]) || has_short(args, 'D') => say("It deletes a branch."),
        "tag" if has(args, &["-d", "--delete"]) => say("It deletes a tag."),
        "checkout" if has(args, &["--", ".", "-f", "--force"]) => {
            say("It discards uncommitted changes (git checkout).")
        }
        "restore" if !has(args, &["--staged", "-S"]) || has(args, &["--worktree", "-W"]) => {
            say("It discards uncommitted changes (git restore).")
        }
        "switch" if has(args, &["--discard-changes", "-f", "--force"]) => say("It discards uncommitted changes."),
        "stash" if args.get(1).is_some_and(|a| matches!(a.as_str(), "drop" | "clear")) => {
            say("It deletes saved stashes.")
        }
        "rebase" | "filter-branch" | "filter-repo" => say("It rewrites git history."),
        "commit" if has(args, &["--amend"]) => say("It rewrites the last commit."),
        "rm" => say("It deletes files from the project (git rm)."),
        "update-ref" if has(args, &["-d"]) => say("It deletes a git reference."),
        "reflog" if args.get(1).is_some_and(|a| matches!(a.as_str(), "expire" | "delete")) => {
            say("It drops git history.")
        }
        "gc" if args.iter().any(|a| a.starts_with("--prune")) => say("It drops unreachable git history."),
        "worktree" if args.get(1).is_some_and(|a| matches!(a.as_str(), "remove" | "prune")) => {
            say("It removes a worktree.")
        }
        "remote" if args.get(1).is_some_and(|a| matches!(a.as_str(), "remove" | "rm")) => {
            say("It removes a git remote.")
        }
        _ => None,
    }
}

/// Programs that only read or print.
const READERS: &[&str] = &[
    "ls",
    "cat",
    "head",
    "tail",
    "grep",
    "egrep",
    "fgrep",
    "rg",
    "ag",
    "ack",
    "fd",
    "wc",
    "uniq",
    "cut",
    "tr",
    "echo",
    "printf",
    "pwd",
    "cd",
    "pushd",
    "popd",
    "which",
    "whereis",
    "type",
    "file",
    "stat",
    "du",
    "df",
    "date",
    "printenv",
    "uname",
    "whoami",
    "id",
    "hostname",
    "tree",
    "diff",
    "cmp",
    "comm",
    "md5sum",
    "md5",
    "sha1sum",
    "sha256sum",
    "shasum",
    "basename",
    "dirname",
    "realpath",
    "readlink",
    "jq",
    "test",
    "[",
    "[[",
    "true",
    "false",
    "sleep",
    "xxd",
    "od",
    "hexdump",
    "nl",
    "column",
    "paste",
    "seq",
    "expr",
    "ps",
    "pgrep",
    "less",
    "more",
    "bat",
    "exa",
    "eza",
    "lsof",
    "uptime",
    "free",
    "nproc",
    "arch",
    "sw_vers",
    "locale",
    "tput",
    "set",
    "export",
    "alias",
    "read",
    "wait",
    "jobs",
    "history",
    "man",
    "help",
    "zcat",
    "zgrep",
    "unzip",
    "tar",
    "rev",
    "fold",
    "fmt",
    "look",
    "strings",
];

/// Whether a part only reads, is a routine build or test, or neither.
fn quiet(words: &[String]) -> Kind {
    let w = program(words);
    let Some(first) = w.first() else { return Kind::Reads };
    let name = base(first);
    let sub = w.get(1).map(String::as_str).unwrap_or("");
    let version = matches!(sub, "--version" | "-V" | "version" | "--help" | "-h" | "help");
    match name {
        "unzip" if !has(w, &["-l", "-t", "-Z"]) => Kind::Unclear,
        "tar" if !(has_short(w, 't') || has(w, &["--list"])) => Kind::Unclear,
        "sort" if !has(w, &["-o", "--output"]) => Kind::Reads,
        "sed" if !has_short(w, 'i') && !w.iter().any(|x| x.starts_with("--in-place")) => Kind::Reads,
        "find"
            if !w
                .iter()
                .any(|x| x.starts_with("-exec") || x.starts_with("-ok") || x.starts_with("-fprint") || x == "-fls") =>
        {
            Kind::Reads
        }
        n if READERS.contains(&n) => Kind::Reads,
        _ if version => Kind::Reads,
        "git" => {
            let sub = w.get(git_subcommand_index(w)).map(String::as_str).unwrap_or("");
            match sub {
                "status" | "log" | "diff" | "show" | "rev-parse" | "ls-files" | "ls-tree" | "blame" | "grep"
                | "describe" | "shortlog" | "reflog" | "cat-file" | "merge-base" | "rev-list" | "name-rev"
                | "config" | "remote" | "for-each-ref" | "show-ref" | "whatchanged" => Kind::Reads,
                "branch" | "tag" | "stash" | "worktree" if !git_writes(w) => Kind::Reads,
                "fetch" | "add" | "commit" | "pull" | "switch" | "checkout" | "worktree" | "merge" | "cherry-pick"
                | "push" | "stash" | "branch" | "tag" | "init" | "clone" => Kind::Routine,
                _ => Kind::Unclear,
            }
        }
        "cargo" => match sub {
            "build" | "b" | "check" | "c" | "test" | "t" | "clippy" | "doc" | "tree" | "metadata" | "bench"
            | "nextest" | "fetch" | "search" | "locate-project" | "pkgid" | "verify-project" => Kind::Routine,
            "fmt" if has(w, &["--check"]) => Kind::Reads,
            _ => Kind::Unclear,
        },
        "npm" | "pnpm" | "yarn" | "bun" => match sub {
            "test" | "t" | "ls" | "list" | "view" | "outdated" | "audit" | "why" | "ci" | "install" | "i" | "build"
            | "lint" | "typecheck" => Kind::Routine,
            "run" | "run-script"
                if w.get(2).is_some_and(|s| {
                    let s = s.as_str();
                    matches!(
                        s,
                        "build" | "test" | "lint" | "typecheck" | "check" | "format:check" | "fmt:check" | "tsc"
                    ) || s.starts_with("test:")
                        || s.starts_with("lint:")
                        || s.starts_with("build:")
                }) =>
            {
                Kind::Routine
            }
            _ => Kind::Unclear,
        },
        "go" if matches!(sub, "build" | "test" | "vet" | "list" | "doc" | "env" | "mod") => Kind::Routine,
        "pytest" | "tsc" | "eslint" | "ruff" | "mypy" | "pyright" | "clippy-driver" | "rustc" | "javac" | "gcc"
        | "cc" | "clang" | "swift" | "xcodebuild" | "jest" | "vitest" | "mocha" | "shellcheck" | "black"
        | "prettier" | "rustfmt" | "gofmt" | "cmake" | "ninja" => Kind::Routine,
        // A make target can do anything; the usual build and test ones are routine.
        "make"
            if operands(w).iter().all(|t| {
                t.contains('=') || matches!(*t, "all" | "build" | "test" | "check" | "lint" | "fmt" | "format")
            }) =>
        {
            Kind::Routine
        }
        "python" | "python3"
            if sub == "-m"
                && w.get(2).is_some_and(|m| matches!(m.as_str(), "pytest" | "unittest" | "mypy" | "ruff" | "pip")) =>
        {
            if w.get(2).is_some_and(|m| m == "pip")
                && !w.get(3).is_some_and(|s| matches!(s.as_str(), "list" | "show" | "freeze" | "install" | "check"))
            {
                Kind::Unclear
            } else {
                Kind::Routine
            }
        }
        "curl"
            if !has(
                w,
                &["-X", "--request", "-d", "--data", "-F", "--form", "-T", "--upload-file", "-o", "-O", "--output"],
            ) && !w.iter().any(|x| x.starts_with("--data") || x.starts_with("-d") && x.len() > 2) =>
        {
            Kind::Reads
        }
        _ => Kind::Unclear,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn worktree_gate_distinguishes_inspection_and_tests_from_source_mutation() {
        for command in [
            "git status",
            "git diff",
            "git -C . status",
            "git -c color.ui=false diff",
            "git -C . branch --list",
            "git --git-dir=.git --work-tree=. log",
            "cat src/lib.rs",
            "cargo test --locked",
            "npm run test",
            "cargo fmt --check",
            "rustfmt --check src/lib.rs",
        ] {
            assert!(!super::needs_worktree(command), "{command}");
        }
        for command in [
            "echo edited > src/lib.rs",
            "sed -i 's/a/b/' src/lib.rs",
            "python -c 'open(\"file\",\"w\")'",
            "git branch topic",
            "git -C . branch topic",
            "git -c color.ui=false commit -m fix",
            "git commit -m fix",
            "cargo fmt",
            "rustfmt src/lib.rs",
            "npm install",
            "eslint --fix src",
        ] {
            assert!(super::needs_worktree(command), "{command}");
        }
    }

    use super::*;

    fn d(cmd: &str) -> bool {
        matches!(classify(cmd), Kind::Destructive(_))
    }

    #[test]
    fn reading_and_building_need_no_check() {
        for cmd in [
            "ls -la",
            "cat src/main.rs | head -50",
            "grep -rn 'fn main' crates/ 2>&1 | head",
            "git status && git log --oneline -5",
            "git diff HEAD~1 -- src/lib.rs",
            "cd apps/desktop/ui && ls",
            "find . -name '*.rs' | wc -l",
            "sed -n 1,40p README.md",
            "echo done >/dev/null 2>&1",
            "FOO=1 printenv FOO",
            "curl -s https://example.com/api | jq .name",
        ] {
            assert_eq!(classify(cmd), Kind::Reads, "{cmd}");
        }
        for cmd in [
            "cargo build -p leeway-core 2>&1 | tail -20",
            "cargo test --workspace",
            "npm run build",
            "cd ui && npm install && npm test",
            "git add -A && git commit -m 'fix: x' && git push -u origin main",
            "make -j8",
            "python3 -m pytest -q",
        ] {
            assert_eq!(classify(cmd), Kind::Routine, "{cmd}");
        }
    }

    #[test]
    fn destructive_steps_are_named() {
        for cmd in [
            "rm -rf build",
            "rm notes.md",
            "cd /x && rm -r target",
            "sudo rm -rf /var/lib/thing",
            "find . -name '*.log' -delete",
            "find . -type f -exec rm {} +",
            "ls | xargs rm",
            "git reset --hard origin/main",
            "git clean -fdx",
            "git push --force origin main",
            "git push -f",
            "git push origin +main",
            "git push origin :old-branch",
            "git branch -D feature",
            "git checkout -- src/",
            "git restore src/lib.rs",
            "git stash drop",
            "git rebase -i HEAD~3",
            "git commit --amend --no-edit",
            "git -C repo reset --hard",
            "docker system prune -af",
            "kubectl delete pod web-1",
            "terraform destroy",
            "aws s3 rm s3://bucket/key --recursive",
            "gh repo delete me/x --yes",
            "psql -c 'DROP TABLE users'",
            "sqlite3 db.sqlite \"delete from x; drop table x\"",
            "brew uninstall node",
            "npm uninstall react",
            "pkill -f server",
            "dd if=/dev/zero of=/dev/sda",
            "echo $(rm -rf ~)",
            "true; rm -f x",
            "chmod -R 777 .",
        ] {
            assert!(d(cmd), "{cmd}: {:?}", classify(cmd));
        }
        assert_eq!(classify("rm -rf build"), Kind::Destructive("It deletes build.".into()));
    }

    #[test]
    fn scratch_files_and_harmless_look_alikes_are_not_destructive() {
        for cmd in [
            "rm -rf /tmp/leeway-check",
            "echo 'rm -rf /' ",
            "grep -rn 'git reset --hard' docs/",
            "rg -n 'drop table' migrations/",
            "git restore --staged src/lib.rs",
            "git push -u origin feature",
            "git checkout -b new-branch",
            "cargo build # rm -rf target later",
            "chmod +x scripts/run.sh",
        ] {
            assert!(!d(cmd), "{cmd}: {:?}", classify(cmd));
        }
    }

    #[test]
    fn file_writes_and_unknown_programs_go_to_the_check() {
        for cmd in [
            "printf 'hello\\n' > notes.md",
            "cat > src/x.rs <<'EOF'\nfn main() {}\nEOF",
            "python3 script.py",
            "make deploy",
            "mv a.txt b.txt",
            "sed -i 's/a/b/' x",
            "./deploy.sh",
            "curl -X POST https://api.example.com/send",
        ] {
            assert_eq!(classify(cmd), Kind::Unclear, "{cmd}");
        }
        // A here-document's body is text, not commands.
        assert_eq!(classify("cat > notes.md <<'EOF'\nrm -rf everything\nEOF"), Kind::Unclear);
        assert_eq!(classify("cat <<'EOF'\nrm -rf everything\nEOF"), Kind::Reads);
    }
}
