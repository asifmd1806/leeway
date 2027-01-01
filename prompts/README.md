# Prompts

Everything Leeway says to a model lives here: the system prompt, its included sections (bots, threads, worktrees), the notes Leeway puts into a running conversation, the prompts of its small model calls (titles, commit
messages, summaries, the permission check) and every built-in tool's description. Code reads nothing from these files
at run time: the `leeway-prompts` crate builds the `.md.jinja` source templates in and fills them in by path.
The suffix identifies template source; rendered or user-editable Markdown (including session `prompt.md`,
ordinary documentation and `SKILL.md`) stays `.md`.

## Folders

| Folder | What is in it |
| --- | --- |
| `session/` | The default system prompt (`system.md.jinja`) and the blocks added to it (interactive sessions, the environment, worktrees, models, MCP code mode, the browser, voice), the notes Leeway puts into a running conversation (each starts `[harness]`), and the messages that start a run (scheduled runs, routines, review comments). |
| `bots/` | What a bot's sessions add to their system prompt (`bot.md.jinja`, and `thread.md.jinja` for its tasks), and the message that opens a new bot's chat. |
| `threads/` | What a thread's system prompt says about the session that started it, and about another bot's work. |
| `skills/` | How the session's skills are offered in the system prompt. |
| `helpers/` | The prompts of the one-off model calls: session titles, the next-message guess, compaction summaries, the permission check, commit messages, picking changes, schedule suggestions. A call with a system message has it in a `-system.md.jinja` file beside it. |
| `tools/` | The description of each built-in tool, one file per tool, named after it. |
| `workbenches/NAME/tools/` | The description of each of a workbench's tools. |

A workbench's own `INSTRUCTIONS.md` and skills, and the browser skill, are files Leeway installs where the person can
read and change them, so they stay with their workbench (`workbenches/NAME/`) and in `crates/leeway-browser/skill/`.

## System prompt composition

[`session/system-prompt.md.jinja`](session/system-prompt.md.jinja) is the single top-level layout. The core
`system_prompt::SystemPrompt` struct supplies typed context, and the template decides inclusion, order and spacing.
The included Markdown files are partials, not separately rendered strings appended in Rust. The same layout creates
editable session sources, renders complete model requests, and previews new sessions in the activity panel.

A session's existing `prompt.md` remains editable source data. Its legacy single-brace variables
`{transcript_path}`, `{image_part}`, and `{tool_names}` are resolved only when rendering a model request; any
other braces, including MiniJinja syntax in a user's instructions, remain literal. Existing thread and agent
instructions stored in that source are not duplicated on resume. The runtime bot, Coordinator and worktree sections
are selected from current context, so a tracked worktree move replaces the relevant section instead of appending
again. Environment, AGENTS.md, memory and skills remain first-user-message context, not the system prompt.

## Writing a template

Templates use [MiniJinja](https://docs.rs/minijinja), Jinja's syntax:

- `{{ name }}` puts in a value the code passes.
- `{% if more %}…{% endif %}` and `{% for bot in bots %}…{% endfor %}` take the newline after their tag with them,
  so each tag can sit on a line of its own without adding blank lines.
- The newline that ends the file is not part of the text. A paragraph is one line: line breaks are kept as written.

Some prompts are themselves filled in later, by the person's own prompt file: `{transcript_path}` and `{image_part}`
in `session/system.md.jinja` are single braces, so the template leaves them as they are.

## Using one

```rust
use leeway_prompts::{context, render};

let description = render("tools/update_plan.md.jinja", context! { max_steps => MAX_STEPS });
let note = render("session/carry-on.md.jinja", ());
```

Pass the values a template uses by name. Names of tools, files and limits that the code also uses are passed in
rather than typed into the text, so the two can't drift apart.

## Adding one

1. Make a file in the folder it belongs to, named for what it is, ending in `.md.jinja`.
2. Call `render` with its path from this folder, such as `"tools/my_tool.md.jinja"`.

The crate finds new files on the next build. Its test renders every template, so `cargo test -p leeway-prompts` shows
a template that doesn't parse. A value a template uses that the code doesn't pass stops a debug build when that
template renders.
