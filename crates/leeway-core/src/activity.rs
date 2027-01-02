//! What a session has sent and kept, for a display such as the app's activity panel: the instruction files that
//! went into its first message, the memory files it changed, its folders, and how its context is spent.
//!
//! Token counts here are estimates (about four characters to a token, see [`estimate_tokens`]): the providers only
//! report the size of a whole request, never what each part of it cost. The one measured number is
//! [`ContextReport::last_request`], the size of the last request as the provider reported it.

use crate::agent::Agent;
use crate::config::Config;
use crate::item::{Item, Part};
use crate::memory::MemoryChange;
use crate::meter::Meter;
use crate::tool::ToolSpec;
use serde::Serialize;
use std::path::{Path, PathBuf};

/// Tokens an image is counted as. Providers bill images by their size; this is a typical screenshot.
pub const IMAGE_TOKENS: u64 = 1_600;

/// About how many tokens `text` takes: a quarter of its characters, rounded up. Close for English and code with
/// most tokenizers; other scripts take more.
pub fn estimate_tokens(text: &str) -> u64 {
    (text.chars().count() as u64).div_ceil(4)
}

/// Everything the panel shows for one session.
#[derive(Clone, Debug, Serialize)]
pub struct Activity {
    /// None for a new session that has no messages yet: then the report shows what its first message would hold.
    pub session_id: Option<String>,
    pub workdir: PathBuf,
    pub source_dirs: Vec<PathBuf>,
    /// The instruction files sent in the first message, in order.
    pub instructions: Vec<Instruction>,
    pub memory: MemoryReport,
    pub context: ContextReport,
    /// Anything the report leaves out, said in a sentence for the display.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// One instruction file (`AGENTS.md`) as it was sent.
#[derive(Clone, Debug, Serialize)]
pub struct Instruction {
    pub path: String,
    /// `user` (the person's own `~/.leeway/AGENTS.md`), `project` (the repository's, or a source folder's) or
    /// `workbench` (a workbench's or plugin's instructions file).
    pub kind: String,
    pub tokens: u64,
    pub text: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct MemoryReport {
    /// Memory is on for the session.
    pub enabled: bool,
    pub dir: Option<PathBuf>,
    /// `MEMORY.md` as it went into the first message, if it did.
    pub index: Option<Piece>,
    /// Files the session's tool calls created, changed or removed, latest first, each with its current size.
    pub changes: Vec<MemoryItem>,
    /// Every file in the memory folder now, by path inside it, with its size (see [`memory_files`]).
    pub files: Vec<MemoryFile>,
}

/// A file in the memory folder, as the panel lists it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MemoryFile {
    /// Path inside the memory folder, with `/` between parts.
    pub path: String,
    pub bytes: u64,
    /// Its size in tokens, estimated from its text (or from its bytes when it isn't text).
    pub tokens: u64,
    /// Its text, for the panel to show when the file is opened: only for text files up to [`PREVIEW_BYTES`], and
    /// only while the report holds less than [`PREVIEW_TOTAL`] of them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

/// The largest memory file whose text the report carries.
pub const PREVIEW_BYTES: u64 = 16 * 1024;
/// The most memory-file text one report carries.
pub const PREVIEW_TOTAL: usize = 128 * 1024;

/// Every file in the memory folder `dir`, in path order, `MEMORY.md` first. A missing folder has none.
pub fn memory_files(dir: &Path) -> Vec<MemoryFile> {
    let mut total = 0usize;
    let mut out: Vec<MemoryFile> = crate::memory::snapshot(dir)
        .into_iter()
        .map(|(path, (bytes, _))| {
            let text = (bytes <= PREVIEW_BYTES).then(|| read_memory_file(dir, &path).ok()).flatten();
            let tokens = text.as_deref().map(estimate_tokens).unwrap_or_else(|| bytes.div_ceil(4));
            let text = text.filter(|t| {
                total += t.len();
                total <= PREVIEW_TOTAL
            });
            MemoryFile { path, bytes, tokens, text }
        })
        .collect();
    out.sort_by_key(|f| (f.path != "MEMORY.md", f.path.clone()));
    out
}

/// The largest memory file [`read_memory_file`] reads.
pub const FULL_TEXT_BYTES: u64 = 4 * 1024 * 1024;

/// The whole text of the file `rel` (a path inside the memory folder `dir`, with `/` between parts, as
/// [`memory_files`] lists it), for a display that shows a file in full. The path may not leave the folder: absolute
/// paths, `..` and links that point outside are refused.
pub fn read_memory_file(dir: &Path, rel: &str) -> Result<String, String> {
    let (full, meta) = memory_file_path(dir, rel)?;
    if meta.len() > FULL_TEXT_BYTES {
        return Err(format!("{rel} is {} MB, too large to show here", meta.len().div_ceil(1024 * 1024)));
    }
    let bytes = std::fs::read(&full).map_err(|e| format!("{rel}: {e}"))?;
    String::from_utf8(bytes).map_err(|_| format!("{rel} is not a text file"))
}

/// Where the existing file `rel` in the memory folder `dir` is, resolved, with its metadata. The path may not leave
/// the folder: absolute paths, `..` and links that point outside are refused, and so is anything that isn't a file.
fn memory_file_path(dir: &Path, rel: &str) -> Result<(PathBuf, std::fs::Metadata), String> {
    let inner = Path::new(rel);
    let plain = !rel.is_empty() && inner.components().all(|c| matches!(c, std::path::Component::Normal(_)));
    if !plain {
        return Err(format!("{rel:?} is not a file in the memory folder"));
    }
    let root = std::fs::canonicalize(dir).map_err(|_| format!("the memory folder {} doesn't exist", dir.display()))?;
    let full =
        std::fs::canonicalize(root.join(inner)).map_err(|_| format!("{rel} is no longer in the memory folder"))?;
    if !full.starts_with(&root) {
        return Err(format!("{rel} is not a file in the memory folder"));
    }
    let meta = std::fs::metadata(&full).map_err(|e| format!("{rel}: {e}"))?;
    if !meta.is_file() {
        return Err(format!("{rel} is not a file"));
    }
    Ok((full, meta))
}

/// Replace the text of the file `rel` in the memory folder `dir`, for the activity panel's file view, where the user
/// edits a memory file by hand. Only a file that is already there may be written, by the same rules as
/// [`read_memory_file`]: nothing outside the folder, and no new files.
pub fn write_memory_file(dir: &Path, rel: &str, text: &str) -> Result<(), String> {
    save_memory_file(dir, rel, text, false)
}

/// Save a memory file. Project editors may create new files, but every existing ancestor must be
/// resolved and checked before a directory is created beneath it. The configured root itself is trusted.
pub fn save_memory_file(dir: &Path, rel: &str, text: &str, create: bool) -> Result<(), String> {
    use std::io::Write;
    let inner = Path::new(rel);
    if rel.is_empty() || !inner.components().all(|c| matches!(c, std::path::Component::Normal(_))) {
        return Err(format!("{rel:?} is not a file in the memory folder"));
    }
    if text.len() as u64 > FULL_TEXT_BYTES {
        return Err(format!("the new text of {rel} is too large to save here"));
    }
    let error = |e: std::io::Error| format!("{rel}: {e}");
    let (full, permissions) = if !create || dir.join(inner).symlink_metadata().is_ok() {
        let (full, meta) = memory_file_path(dir, rel)?;
        (full, Some(meta.permissions()))
    } else {
        std::fs::create_dir_all(dir).map_err(error)?;
        let root = dir.canonicalize().map_err(error)?;
        let mut parent = root.clone();
        for part in inner.parent().into_iter().flat_map(Path::components) {
            let next = parent.join(part.as_os_str());
            match next.symlink_metadata() {
                Ok(_) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => std::fs::create_dir(&next).map_err(error)?,
                Err(e) => return Err(error(e)),
            }
            parent = next.canonicalize().map_err(error)?;
            if !parent.starts_with(&root) || !parent.is_dir() {
                return Err(format!("{rel:?} is not a file in the memory folder"));
            }
        }
        let name = inner.file_name().ok_or_else(|| format!("{rel:?} is not a file"))?;
        (parent.join(name), None)
    };
    let parent = full.parent().ok_or_else(|| format!("{rel:?} is not a file"))?;
    let mut tmp = tempfile::NamedTempFile::new_in(parent).map_err(error)?;
    let existing = permissions.is_some();
    if let Some(permissions) = permissions {
        tmp.as_file().set_permissions(permissions).map_err(error)?;
    }
    tmp.write_all(text.as_bytes()).map_err(error)?;
    tmp.as_file().sync_all().map_err(error)?;
    if existing {
        tmp.persist(&full).map_err(|e| error(e.error))?;
    } else {
        // Do not overwrite a file another concurrent editor created since we checked.
        tmp.persist_noclobber(&full).map_err(|e| error(e.error))?;
    }
    Ok(())
}

#[derive(Clone, Debug, Serialize)]
pub struct MemoryItem {
    #[serde(flatten)]
    pub change: MemoryChange,
    /// The file's size now, in tokens; None when it is gone.
    pub tokens: Option<u64>,
}

/// A named part of the context with its size.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Piece {
    pub name: String,
    /// Where it comes from: the MCP server of a tool, the path of a file or skill.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    pub tokens: u64,
}

#[derive(Clone, Debug, Serialize)]
pub struct Category {
    /// `system_prompt`, `system_tools`, `mcp_tools`, `mcp_instructions`, `memory_files`, `skills`, `environment`
    /// or `messages`.
    pub key: &'static str,
    pub label: &'static str,
    pub tokens: u64,
}

#[derive(Clone, Debug, Serialize)]
pub struct ContextReport {
    /// The model's context window (`context_window`), when it is set.
    pub window: Option<u64>,
    /// The estimated size of the next request: the sum of the categories.
    pub used: u64,
    /// The part of the window that automatic compaction keeps free: compaction starts when the context reaches the
    /// rest. None when compaction is off or the window is unknown.
    pub autocompact_buffer: Option<u64>,
    /// What is left: the window less `used` and the buffer. None when the window is unknown.
    pub free: Option<u64>,
    /// The size of the last request, as the provider reported it (input and output tokens); None before the first
    /// call or right after a compaction.
    pub last_request: Option<u64>,
    pub compaction: bool,
    /// Categories in a fixed order; empty ones are included with 0.
    pub categories: Vec<Category>,
    pub system_tools: Vec<Piece>,
    pub mcp_tools: Vec<Piece>,
    pub memory_files: Vec<Piece>,
    pub skills: Vec<Piece>,
    /// The agents the `subagent` tool offers by name (see [`crate::agents`]), each with what its line in the tool's
    /// description takes.
    pub custom_agents: Vec<Piece>,
}

/// A tool as the model is offered it, with the MCP server it comes from.
pub struct ToolInfo {
    pub spec: ToolSpec,
    pub mcp_server: Option<String>,
    /// The plugin or workbench that added it, if one did.
    pub origin: Option<String>,
}

/// What a report is built from. [`report`] fills it from an open agent; a display can fill it by hand for a session
/// that has not started.
pub struct Inputs<'a> {
    pub session_id: Option<String>,
    pub config: &'a Config,
    pub workdir: &'a Path,
    /// The system prompt as sent.
    pub prompt: &'a str,
    pub tools: Vec<ToolInfo>,
    /// Text environments add to the `<environment>` block that is about MCP (code mode and server instructions).
    pub mcp_texts: Vec<String>,
    /// The context block of the first message: as sent, or as it would be for a new session.
    pub context_block: String,
    /// The transcript, first message included.
    pub items: &'a [Item],
    pub meter: &'a Meter,
    pub memory: &'a [MemoryChange],
    /// The context cap in force (see [`crate::compaction::cap`]): the report counts free space against it.
    pub cap: Option<u64>,
}

/// The report for an open agent: what it has sent, and what its next request would hold.
pub fn report(agent: &Agent) -> Activity {
    let first = agent.items.first().map(|i| i.text()).unwrap_or_default();
    let context_block = match split_first_message(&first) {
        Some((block, _)) => block.to_string(),
        // A new session, or a transcript whose first message the model rewrote: show what a start would send.
        None if agent.items.is_empty() => agent.context_block(),
        None => String::new(),
    };
    build(Inputs {
        session_id: (!agent.items.is_empty()).then(|| agent.meta.session_id.clone()),
        config: &agent.config,
        workdir: agent.workdir(),
        prompt: agent.prompt(),
        tools: tools_of(&agent.registry),
        mcp_texts: mcp_texts_of(&agent.registry),
        context_block,
        items: &agent.items,
        meter: &agent.meta.meter,
        memory: &agent.meta.memory,
        cap: agent.context_cap(),
    })
}

/// The tools a registry offers the model, with their MCP servers.
pub fn tools_of(registry: &crate::plugin::Registry) -> Vec<ToolInfo> {
    registry
        .tools()
        .iter()
        .map(|t| {
            let spec = t.spec();
            let origin = registry.tool_origin(&spec.name).map(str::to_string);
            ToolInfo { spec, mcp_server: t.mcp_server(), origin }
        })
        .collect()
}

/// What a registry's environments tell the model about MCP.
pub fn mcp_texts_of(registry: &crate::plugin::Registry) -> Vec<String> {
    registry.environments().iter().filter(|e| e.describes_mcp()).filter_map(|e| e.describe()).collect()
}

/// `(context block, rest)` of a first message that starts with one.
pub fn split_first_message(text: &str) -> Option<(&str, &str)> {
    if !text.starts_with("<context>") {
        return None;
    }
    let end = text.find("\n</context>")? + "\n</context>".len();
    let rest = &text[end..];
    let rest = rest.strip_prefix("\n\n").unwrap_or(rest);
    Some((&text[..end], rest))
}

/// The parts of a context block.
#[derive(Debug, Default, PartialEq)]
pub struct BlockParts {
    pub environment: String,
    /// `(tag, path, text)` for each instruction or memory file.
    pub files: Vec<(String, String, String)>,
    pub skills: String,
}

/// Take a context block apart into the environment, the files and the skills list.
pub fn parse_block(block: &str) -> BlockParts {
    let mut out = BlockParts::default();
    if let Some(env) = between(block, "<environment>\n", "\n</environment>") {
        out.environment = env.to_string();
    }
    if let Some(sk) = between(block, "<skills>\n", "\n</skills>") {
        out.skills = format!("<skills>\n{sk}\n</skills>");
    }
    for tag in ["user_instructions", "project_instructions", "workbench_instructions", "memory"] {
        let open = format!("<{tag} path=\"");
        let close = format!("\n</{tag}>");
        let mut from = 0;
        while let Some(i) = block[from..].find(&open) {
            let start = from + i + open.len();
            let Some(q) = block[start..].find("\">\n") else { break };
            let path = &block[start..start + q];
            let body = start + q + 3;
            let Some(e) = block[body..].find(&close) else { break };
            out.files.push((tag.to_string(), path.to_string(), block[body..body + e].to_string()));
            from = body + e + close.len();
        }
    }
    // Keep the order the files were sent in.
    out.files.sort_by_key(|(_, p, _)| block.find(&format!("path=\"{p}\"")).unwrap_or(usize::MAX));
    out
}

fn between<'a>(s: &'a str, open: &str, close: &str) -> Option<&'a str> {
    let i = s.find(open)? + open.len();
    let j = s[i..].find(close)?;
    Some(&s[i..i + j])
}

/// Tokens of an item as sent; the first message's context block is counted elsewhere.
fn item_tokens(item: &Item, skip_context: bool) -> u64 {
    match item {
        Item::User { content } => content
            .iter()
            .map(|p| match p {
                Part::Text { text } => {
                    let t = match (skip_context, split_first_message(text)) {
                        (true, Some((_, rest))) => rest,
                        _ => text.as_str(),
                    };
                    estimate_tokens(t)
                }
                Part::Image { .. } => IMAGE_TOKENS,
            })
            .sum(),
        Item::ToolCall { name, arguments, .. } => estimate_tokens(name) + estimate_tokens(arguments),
        Item::Reasoning { data, .. } => {
            // Only the readable summary is a fair guess; encrypted reasoning says nothing about its size in tokens.
            let summary = data.get("summary").map(|s| s.to_string()).unwrap_or_default();
            estimate_tokens(&summary)
        }
        other => estimate_tokens(&other.text()),
    }
}

fn tool_tokens(spec: &ToolSpec) -> u64 {
    let json = serde_json::json!({"name": spec.name, "description": spec.description, "parameters": spec.parameters});
    estimate_tokens(&json.to_string())
}

/// Build the report from its parts.
pub fn build(inp: Inputs<'_>) -> Activity {
    let parts = parse_block(&inp.context_block);

    let mut system_tools = vec![];
    let mut mcp_tools = vec![];
    for t in &inp.tools {
        let detail = t.mcp_server.clone().or_else(|| t.origin.clone());
        let s = Piece { name: t.spec.name.clone(), detail, tokens: tool_tokens(&t.spec) };
        if t.mcp_server.is_some() {
            mcp_tools.push(s);
        } else {
            system_tools.push(s);
        }
    }

    let mut instructions = vec![];
    let mut memory_files = vec![];
    let mut index = None;
    for (tag, path, text) in &parts.files {
        let tokens = estimate_tokens(text) + estimate_tokens(&format!("<{tag} path=\"{path}\">\n\n</{tag}>"));
        memory_files.push(Piece { name: file_name(path), detail: Some(path.clone()), tokens });
        if tag == "memory" {
            index = Some(Piece { name: file_name(path), detail: Some(path.clone()), tokens });
        } else {
            let kind = match tag.as_str() {
                "user_instructions" => "user",
                "workbench_instructions" => "workbench",
                _ => "project",
            };
            instructions.push(Instruction { path: path.clone(), kind: kind.into(), tokens, text: text.clone() });
        }
    }

    // Skills listed in the first message (sessions without skill search), then the ones `load_skill` brought in. A
    // loaded skill's text is counted as a skill, not as a message.
    let mut skills: Vec<Piece> = parts
        .skills
        .lines()
        .filter_map(|l| l.strip_prefix("- "))
        .map(|row| {
            let name = row.split(':').next().unwrap_or(row).to_string();
            let path = row.rsplit_once(" (").map(|(_, p)| p.trim_end_matches(')').to_string());
            Piece { name, detail: path, tokens: estimate_tokens(row) + 1 }
        })
        .collect();
    let loaded = loaded_skills(inp.items);
    let loaded_tokens: u64 = loaded.iter().map(|p| p.tokens).sum();
    skills.extend(loaded);
    let skills_total = estimate_tokens(&parts.skills) + loaded_tokens;

    // The MCP part of the environment is counted as MCP server instructions.
    let mut env_tokens = estimate_tokens(&parts.environment);
    let mut mcp_instructions = 0;
    if !parts.environment.is_empty() {
        for t in &inp.mcp_texts {
            if parts.environment.contains(t.as_str()) {
                let n = estimate_tokens(t);
                mcp_instructions += n;
                env_tokens = env_tokens.saturating_sub(n);
            }
        }
        env_tokens += estimate_tokens("<context>\n<environment>\n\n</environment>\n</context>\n\n");
    }

    let messages: u64 =
        inp.items.iter().enumerate().map(|(k, it)| item_tokens(it, k == 0)).sum::<u64>().saturating_sub(loaded_tokens);

    let sum = |v: &[Piece]| v.iter().map(|s| s.tokens).sum::<u64>();
    let categories = vec![
        Category { key: "system_prompt", label: "System prompt", tokens: estimate_tokens(inp.prompt) },
        Category { key: "system_tools", label: "System tools", tokens: sum(&system_tools) },
        Category { key: "mcp_tools", label: "MCP tools", tokens: sum(&mcp_tools) },
        Category { key: "mcp_instructions", label: "MCP server instructions", tokens: mcp_instructions },
        Category { key: "memory_files", label: "Memory files", tokens: sum(&memory_files) },
        Category { key: "skills", label: "Skills", tokens: skills_total },
        Category { key: "environment", label: "Environment", tokens: env_tokens },
        Category { key: "messages", label: "Messages", tokens: messages },
    ];
    let used: u64 = categories.iter().map(|c| c.tokens).sum();

    // Under a context cap, the cap is the space the session has, and compaction keeps it.
    let window = inp.cap.or(inp.config.context_window).filter(|w| *w > 0);
    let compaction = inp.config.compaction.is_some() || inp.cap.is_some();
    let autocompact_buffer = match (crate::compaction::compact_at(inp.config, inp.cap), window) {
        (Some(t), Some(w)) => Some(w.saturating_sub(t.min(w))),
        _ => None,
    };
    let free = window.map(|w| w.saturating_sub(used).saturating_sub(autocompact_buffer.unwrap_or(0)));
    let last_request = (inp.meter.last_context_tokens > 0).then_some(inp.meter.last_context_tokens);

    let mem_dir = inp.config.memory_folder();
    let mut changes: Vec<MemoryItem> = inp
        .memory
        .iter()
        .map(|c| MemoryItem {
            change: c.clone(),
            tokens: mem_dir.as_ref().and_then(|d| read_memory_file(d, &c.path).ok()).map(|t| estimate_tokens(&t)),
        })
        .collect();
    changes.sort_by(|a, b| b.change.at.total_cmp(&a.change.at));

    Activity {
        session_id: inp.session_id,
        workdir: inp.workdir.to_path_buf(),
        source_dirs: inp.config.source_dirs.clone(),
        instructions,
        memory: MemoryReport {
            enabled: inp.config.memory,
            files: match (&mem_dir, inp.config.memory) {
                (Some(d), true) => self::memory_files(d),
                _ => vec![],
            },
            dir: mem_dir,
            index,
            changes,
        },
        context: ContextReport {
            window,
            used,
            autocompact_buffer,
            free,
            last_request,
            compaction,
            categories,
            system_tools,
            mcp_tools,
            memory_files,
            skills,
            custom_agents: if inp.config.subagents {
                crate::agents::load(inp.workdir, inp.config.load_project_files)
                    .into_iter()
                    .map(|a| Piece {
                        tokens: estimate_tokens(&format!("{} ({})", a.name, a.description)),
                        name: a.name,
                        detail: Some(a.path.display().to_string()),
                    })
                    .collect()
            } else {
                vec![]
            },
        },
        note: None,
    }
}

/// The skills `load_skill` brought into the transcript, in the order first loaded, each with the size of what it
/// returned (summed when a skill was loaded more than once). Calls that found no skill are left out.
fn loaded_skills(items: &[Item]) -> Vec<Piece> {
    let calls: std::collections::HashSet<&str> = items
        .iter()
        .filter_map(|i| match i {
            Item::ToolCall { call_id, name, .. } if name == "load_skill" => Some(call_id.as_str()),
            _ => None,
        })
        .collect();
    let mut out: Vec<Piece> = vec![];
    for item in items {
        let Item::ToolResult { call_id, output, .. } = item else { continue };
        if !calls.contains(call_id.as_str()) {
            continue;
        }
        // "Skill NAME (SOURCE), file PATH" opens a loaded skill.
        let Some(head) = output.lines().next().and_then(|l| l.strip_prefix("Skill ")) else { continue };
        let Some((name, rest)) = head.split_once(" (") else { continue };
        let path = rest.rsplit_once("), file ").map(|(_, p)| p);
        let tokens = item_tokens(item, false);
        match out.iter_mut().find(|p| p.name == name) {
            Some(p) => p.tokens += tokens,
            None => out.push(Piece { name: name.to_string(), detail: path.map(str::to_string), tokens }),
        }
    }
    out
}

fn file_name(path: &str) -> String {
    Path::new(path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const BLOCK: &str = "<context>\n<environment>\nworking directory: /w\nMCP code mode: call them\n</environment>\n\
<user_instructions path=\"/h/AGENTS.md\">\nBe brief.\n</user_instructions>\n\
<project_instructions path=\"/w/AGENTS.md\">\nUse tabs.\n</project_instructions>\n\
<memory path=\"/h/memory/MEMORY.md\">\n- likes tests\n</memory>\n\
<skills>\nInstructions.\n- pdf: Fill PDF forms (/h/skills/pdf/SKILL.md)\n</skills>\n</context>";

    #[test]
    fn splits_the_first_message() {
        let msg = format!("{BLOCK}\n\nFix the bug");
        let (block, rest) = split_first_message(&msg).unwrap();
        assert_eq!(block, BLOCK);
        assert_eq!(rest, "Fix the bug");
        assert!(split_first_message("hello").is_none());
    }

    #[test]
    fn parses_a_context_block() {
        let p = parse_block(BLOCK);
        assert_eq!(p.environment, "working directory: /w\nMCP code mode: call them");
        let files: Vec<(&str, &str, &str)> =
            p.files.iter().map(|(a, b, c)| (a.as_str(), b.as_str(), c.as_str())).collect();
        assert_eq!(
            files,
            vec![
                ("user_instructions", "/h/AGENTS.md", "Be brief."),
                ("project_instructions", "/w/AGENTS.md", "Use tabs."),
                ("memory", "/h/memory/MEMORY.md", "- likes tests"),
            ]
        );
        assert!(p.skills.contains("- pdf:"));
    }

    #[test]
    fn builds_the_breakdown() {
        let cfg = Config::layered(&[json!({
            "context_window": 10_000,
            "compaction": {"ratio": 0.8},
            "memory_dir": "/nonexistent/memory"
        })])
        .unwrap();
        let items = vec![
            Item::user_text(format!("{BLOCK}\n\nFix the bug")),
            Item::ToolCall { call_id: "a".into(), name: "bash".into(), arguments: "{\"command\":\"ls\"}".into() },
            Item::ToolResult { call_id: "a".into(), output: "x".repeat(400), outcome: None, duration_s: None },
        ];
        let spec = |n: &str| ToolSpec { name: n.into(), description: "d".into(), parameters: json!({}) };
        let meter = Meter { last_context_tokens: 900, ..Default::default() };
        let a = build(Inputs {
            session_id: Some("s1".into()),
            config: &cfg,
            workdir: Path::new("/w"),
            prompt: "You are an agent.",
            tools: vec![
                ToolInfo { spec: spec("bash"), mcp_server: None, origin: None },
                ToolInfo { spec: spec("files__read"), mcp_server: Some("files".into()), origin: None },
            ],
            mcp_texts: vec!["MCP code mode: call them".into()],
            context_block: BLOCK.into(),
            items: &items,
            meter: &meter,
            memory: &[],
            cap: None,
        });
        let c = &a.context;
        assert_eq!(c.system_tools.len(), 1);
        assert_eq!(c.mcp_tools[0].detail.as_deref(), Some("files"));
        assert_eq!(a.instructions.len(), 2);
        assert_eq!(a.instructions[1].kind, "project");
        assert_eq!(a.memory.index.as_ref().unwrap().name, "MEMORY.md");
        assert_eq!(c.memory_files.len(), 3, "instruction files and MEMORY.md");
        assert_eq!(c.skills[0].name, "pdf");
        assert_eq!(c.skills[0].detail.as_deref(), Some("/h/skills/pdf/SKILL.md"));
        let cat = |k: &str| c.categories.iter().find(|x| x.key == k).unwrap().tokens;
        assert_eq!(cat("mcp_instructions"), estimate_tokens("MCP code mode: call them"));
        // the context block is not counted again as a message
        assert_eq!(
            cat("messages"),
            estimate_tokens("Fix the bug") + estimate_tokens("bash") + estimate_tokens("{\"command\":\"ls\"}") + 100
        );
        assert_eq!(c.used, c.categories.iter().map(|x| x.tokens).sum::<u64>());
        assert_eq!(c.autocompact_buffer, Some(2_000));
        assert_eq!(c.free, Some(10_000 - c.used - 2_000));
        assert_eq!(c.last_request, Some(900));
    }

    #[test]
    fn loaded_skills_are_listed() {
        let cfg = Config::default();
        let block = "<context>\n<skills>\n2 skills are available. Use find_skills to find one that fits your task, then load_skill to read it.\n</skills>\n</context>";
        let loaded = format!("Skill pdf (your skills), file /h/skills/pdf/SKILL.md\n\n{}", "x".repeat(400));
        let items = vec![
            Item::user_text(format!("{block}\n\nFill the form")),
            Item::ToolCall { call_id: "a".into(), name: "load_skill".into(), arguments: "{\"name\":\"pdf\"}".into() },
            Item::ToolResult { call_id: "a".into(), output: loaded.clone(), outcome: None, duration_s: None },
            Item::ToolCall { call_id: "b".into(), name: "load_skill".into(), arguments: "{\"name\":\"nope\"}".into() },
            Item::ToolResult {
                call_id: "b".into(),
                output: "No skill named nope. Use find_skills to search by task.".into(),
                outcome: None,
                duration_s: None,
            },
            Item::ToolCall { call_id: "c".into(), name: "bash".into(), arguments: "{}".into() },
            Item::ToolResult {
                call_id: "c".into(),
                output: "Skill pdf (x), file /not/a/skill".into(),
                outcome: None,
                duration_s: None,
            },
        ];
        let a = build(Inputs {
            session_id: None,
            config: &cfg,
            workdir: Path::new("/w"),
            prompt: "p",
            tools: vec![],
            mcp_texts: vec![],
            context_block: block.into(),
            items: &items,
            meter: &Meter::default(),
            memory: &[],
            cap: None,
        });
        let c = &a.context;
        assert_eq!(c.skills.len(), 1, "{:?}", c.skills);
        assert_eq!(c.skills[0].name, "pdf");
        assert_eq!(c.skills[0].detail.as_deref(), Some("/h/skills/pdf/SKILL.md"));
        assert_eq!(c.skills[0].tokens, estimate_tokens(&loaded));
        let cat = |k: &str| c.categories.iter().find(|x| x.key == k).unwrap().tokens;
        let note = "<skills>\n2 skills are available. Use find_skills to find one that fits your task, then load_skill to read it.\n</skills>";
        assert_eq!(cat("skills"), estimate_tokens(note) + estimate_tokens(&loaded));
        assert_eq!(c.used, c.categories.iter().map(|x| x.tokens).sum::<u64>());
    }

    #[test]
    fn no_window_no_free_space() {
        let cfg = Config::default();
        let a = build(Inputs {
            session_id: None,
            config: &cfg,
            workdir: Path::new("/w"),
            prompt: "p",
            tools: vec![],
            mcp_texts: vec![],
            context_block: String::new(),
            items: &[],
            meter: &Meter::default(),
            memory: &[],
            cap: None,
        });
        assert_eq!(a.context.window, None);
        assert_eq!(a.context.free, None);
        assert_eq!(a.context.last_request, None);
        assert!(a.memory.enabled);
    }

    #[test]
    fn every_memory_file_with_its_size() {
        let tmp = tempfile::tempdir().unwrap();
        let d = tmp.path();
        std::fs::create_dir_all(d.join("billing")).unwrap();
        std::fs::write(d.join("billing/postgres.md"), "uses postgres").unwrap();
        std::fs::write(d.join("MEMORY.md"), "# Memory").unwrap();
        std::fs::write(d.join("a.md"), "x".repeat(PREVIEW_BYTES as usize + 1)).unwrap();
        let files = memory_files(d);
        let paths: Vec<_> = files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(paths, ["MEMORY.md", "a.md", "billing/postgres.md"]);
        assert_eq!((files[0].bytes, files[0].tokens, files[0].text.as_deref()), (8, 2, Some("# Memory")));
        // Too big to carry: sized from its bytes, no text.
        assert_eq!((files[1].tokens, files[1].text.is_none()), ((PREVIEW_BYTES + 1).div_ceil(4), true));
        assert_eq!(files[2].tokens, 4);
        assert!(memory_files(&d.join("missing")).is_empty());
    }

    #[test]
    fn reads_a_memory_file_in_full_and_nothing_outside() {
        let tmp = tempfile::tempdir().unwrap();
        let d = tmp.path().join("memory");
        std::fs::create_dir_all(d.join("billing")).unwrap();
        let long = "y".repeat(PREVIEW_BYTES as usize * 3);
        std::fs::write(d.join("billing/long.md"), &long).unwrap();
        std::fs::write(tmp.path().join("secret.txt"), "no").unwrap();
        std::fs::write(d.join("bin.dat"), [0xff, 0xfe, 0x00]).unwrap();
        assert_eq!(read_memory_file(&d, "billing/long.md").unwrap(), long);
        for bad in ["", "../secret.txt", "/etc/passwd", "billing/../../secret.txt", "billing", "gone.md"] {
            assert!(read_memory_file(&d, bad).is_err(), "{bad} should be refused");
        }
        assert!(read_memory_file(&d, "bin.dat").unwrap_err().contains("not a text file"));
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(tmp.path().join("secret.txt"), d.join("link.md")).unwrap();
            assert!(read_memory_file(&d, "link.md").is_err());
        }
    }

    #[test]
    fn writes_a_memory_file_in_place_and_nothing_else() {
        let tmp = tempfile::tempdir().unwrap();
        let d = tmp.path().join("memory");
        std::fs::create_dir_all(d.join("notes")).unwrap();
        std::fs::write(d.join("notes/a.md"), "old").unwrap();
        std::fs::write(tmp.path().join("secret.txt"), "no").unwrap();
        write_memory_file(&d, "notes/a.md", "new text").unwrap();
        assert_eq!(std::fs::read_to_string(d.join("notes/a.md")).unwrap(), "new text");
        for bad in ["", "../secret.txt", "/etc/passwd", "notes/../../secret.txt", "notes", "new.md"] {
            assert!(write_memory_file(&d, bad, "x").is_err(), "{bad} should be refused");
        }
        assert_eq!(std::fs::read_to_string(tmp.path().join("secret.txt")).unwrap(), "no");
        assert!(!d.join("new.md").exists());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(tmp.path().join("secret.txt"), d.join("link.md")).unwrap();
            assert!(write_memory_file(&d, "link.md", "x").is_err());
            assert_eq!(std::fs::read_to_string(tmp.path().join("secret.txt")).unwrap(), "no");
        }
    }

    #[test]
    fn project_memory_save_creates_and_updates_valid_nested_files() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("memory");
        assert!(save_memory_file(&dir, "../outside.md", "no", true).is_err());
        assert!(!dir.exists());
        let oversized = "a".repeat(FULL_TEXT_BYTES as usize + 1);
        assert!(save_memory_file(&dir, "too/large.md", &oversized, true).is_err());
        assert!(!dir.exists());
        save_memory_file(&dir, "notes/deep/a.md", "first", true).unwrap();
        assert_eq!(read_memory_file(&dir, "notes/deep/a.md").unwrap(), "first");
        save_memory_file(&dir, "notes/deep/a.md", "edited", true).unwrap();
        assert_eq!(read_memory_file(&dir, "notes/deep/a.md").unwrap(), "edited");
    }

    #[cfg(unix)]
    #[test]
    fn project_memory_save_never_creates_descendants_outside_the_scope() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("memory");
        let outside = tmp.path().join("outside");
        std::fs::create_dir(&dir).unwrap();
        std::fs::create_dir(&outside).unwrap();
        std::fs::write(outside.join("secret.md"), "unchanged").unwrap();
        std::os::unix::fs::symlink(&outside, dir.join("escape")).unwrap();
        assert!(save_memory_file(&dir, "escape/new/child.md", "no", true).is_err());
        assert!(!outside.join("new").exists());
        assert!(save_memory_file(&dir, "escape/secret.md", "no", true).is_err());
        assert_eq!(std::fs::read_to_string(outside.join("secret.md")).unwrap(), "unchanged");
        std::os::unix::fs::symlink(outside.join("absent.md"), dir.join("dangling.md")).unwrap();
        assert!(save_memory_file(&dir, "dangling.md", "no", true).is_err());
        assert!(!outside.join("absent.md").exists());
    }

    #[test]
    fn estimates_round_up() {
        assert_eq!(estimate_tokens(""), 0);
        assert_eq!(estimate_tokens("abc"), 1);
        assert_eq!(estimate_tokens("abcde"), 2);
    }
}
