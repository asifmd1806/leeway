# Plugins from other harnesses

On this page: [marketplaces](#marketplaces) · [installing](#installing) · [what Leeway uses](#what-leeway-uses) ·
[commands and agents](#commands-and-agents) · [hooks](#hooks) · [MCP servers](#mcp-servers) ·
[OpenCode plugins](#opencode-plugins) · [what is kept where](#what-is-kept-where) · [the formats](#the-formats)

Leeway installs plugins written for **Claude Code**, **Codex**, **OpenCode**, **Cursor**, the open **Agent Plugins**
format, and Leeway's own [plugin folders](extending.md#plugin-folders), from the marketplaces those harnesses use.
A plugin's skills, slash commands, agents, MCP servers and instructions go to new sessions; its hooks run once you
allow them. Whatever Leeway has no place for is listed with the plugin, so you see what it leaves out instead of an
install that fails.

From the command line it is `leeway plugin …` (see the [CLI reference](cli.md#commands)); in the desktop and web
apps it is **Settings > Plugins**, or a project's settings for a plugin only that project's sessions load (kept in
`~/.leeway/projects.json` as the project's `plugins`). The code is the `leeway-market` crate.

```sh
leeway plugin marketplace add anthropics/claude-code     # a marketplace on GitHub
leeway plugin browse                                     # what the added marketplaces offer
leeway plugin install commit-commands                    # NAME, or NAME@MARKETPLACE when two offer it
leeway plugin hooks hookify                              # read a plugin's hooks (--deny turns them off)
leeway plugin                                            # what is installed
```

## Marketplaces

A marketplace is a list of plugins in one file. `leeway plugin marketplace add SOURCE` takes:

| Source | Example | Kept as |
|--------|---------|---------|
| GitHub `owner/repo`, with `@ref` or `#ref` for a branch or tag | `anthropics/claude-code` | a clone in `~/.leeway/marketplaces/NAME/` |
| a git address | `https://gitlab.com/team/plugins.git`, `git@host:team/plugins.git` | a clone |
| a folder on this computer | `~/work/our-plugins` | read where it is |
| a `marketplace.json` file | `./marketplace.json` | read where it is |
| the https address of a `marketplace.json` | `https://example.com/marketplace.json` | a downloaded copy |

In a folder or repository Leeway reads `.claude-plugin/marketplace.json` (Claude Code), `.agents/plugins/marketplace.json`
(Codex) or `.cursor-plugin/marketplace.json` (Cursor). The marketplace's own `name` is the name you use after `@`.
`leeway plugin marketplace update [NAME]` fetches a fresh copy; `remove NAME` forgets it, and the plugins you
installed from it stay installed (they can't be updated until it is added again).

Each entry's `source` says where the plugin's files are. Leeway fetches:

- a folder inside the marketplace (`"./plugins/x"`, or Codex's `{"source": "local", "path": …}`);
- `{"source": "github", "repo", "ref", "sha"}`, `{"source": "url", "url", "ref", "sha"}` and
  `{"source": "git-subdir", "url", "path", "ref", "sha"}`, by `git clone` (a `sha` is checked out exactly);
- `{"source": "npm", "package", "version", "registry"}`, by `npm pack --ignore-scripts`, which runs none of the
  package's scripts;
- `{"source": "archive", "url", "sha256"}`, a zip or tarball over https, checked against `sha256` when given.

An entry Leeway can't fetch (a `pip` source, or a `command` source that would run a program to produce the plugin)
is listed with the reason and can't be installed; neither can a Codex entry whose `policy.installation` is
`NOT_AVAILABLE`.

## Installing

`leeway plugin install SPEC` takes `NAME@MARKETPLACE`, a `NAME` only one added marketplace offers, or, with no
marketplace, a folder, `owner/repo`, a git address or `npm:PACKAGE[@VERSION]`. Those go under the marketplace name
`local`.

**Installing runs nothing.** Leeway copies the plugin's files (without `.git`) into
`~/.leeway/installed-plugins/MARKETPLACE/NAME/` and records it. No install script, `postinstall` or hook runs, and the
plugin's MCP servers start only when a session starts, like your own `mcp_servers`. A plugin is on for new sessions
once installed; `leeway plugin disable NAME` (or **Turn off**) leaves it installed but unused. Open sessions keep the
plugins they started with.

`leeway plugin update [NAME]` refreshes the plugin's marketplace and installs the newest copy, keeping whether it was
on. `leeway plugin uninstall NAME` deletes its files and its data folder. `leeway plugin show NAME` prints what it
offers and what Leeway leaves out.

## What Leeway uses

| In the plugin | In Leeway |
|---------------|-----------|
| Skills (`skills/NAME/SKILL.md`) | skills, named `PLUGIN:NAME` |
| Slash commands (`commands/*.md`, OpenCode's `command` folder and `command` config) | skills named `PLUGIN:NAME`, which you type as `/PLUGIN:NAME args` |
| Agents (`agents/*.md`, OpenCode's `agent` and `mode` folders and `agent` config) | skills named `PLUGIN:NAME` that ask the model to take on that role |
| Hooks (`hooks/hooks.json`, or `hooks` in the manifest) | command hooks: see [hooks](#hooks) |
| MCP servers (`.mcp.json`, `mcp.json`, `mcpServers` in the manifest, OpenCode's `mcp`) | entries in `mcp_servers`: see [MCP servers](#mcp-servers) |
| OpenCode's `instructions` files | instructions sent at the start of a session |
| Leeway's own `plugin.json` | everything a [plugin folder](extending.md#plugin-folders) has: tools, skills, hooks, MCP servers, instructions |

Left out, and listed with the plugin: language servers (`lspServers`), output styles, themes, monitors, workflows,
Codex apps (`.app.json`, ChatGPT connectors), `.mcpb` bundles, settings a plugin asks for at install (`userConfig`;
`${user_config.*}` stays unfilled), the plugins it depends on (install those yourself), channels, OpenCode permission
rules, and OpenCode's JavaScript and TypeScript code (see [below](#opencode-plugins)). Programs in a plugin's `bin/`
are not put on the PATH; the model can run them by their full path.

A skill, command or agent of the same name: the skill wins, then the command.

## Commands and agents

Leeway has no slash commands of its own beyond the interactive ones (`/undo`, `/compact` and so on), so a plugin's
command becomes a skill. Typing `/PLUGIN:NAME some arguments` in the TUI, the apps, `-p` or an editor (ACP) sends the
model `Use the skill "PLUGIN:NAME": read FILE and follow it.` with your arguments after it, and the model reads the
command's Markdown, `$ARGUMENTS` and all. The same works for any skill (`/NAME`). A command's `argument-hint` is added
to its description. The model can also pick a command or agent itself, as it picks any skill, unless its front
matter has `disable-model-invocation: true`.

## Hooks

A plugin's hooks run in new sessions as soon as it is installed. `leeway plugin hooks NAME` (or the plugin's card in
Settings) shows each hook's event, matcher and command; `--deny` (or **Stop hooks**) turns them off, and `--allow`
(or **Allow hooks**) turns them back on. Hooks you turned off stay off when the plugin is updated.

Claude Code and Codex hooks run as those harnesses run them, so their scripts work unchanged:

| Their event | When Leeway runs it | What its answer can do |
|-------------|---------------------|------------------------|
| `SessionStart` | a session starts | add context for the model; set variables for later commands |
| `UserPromptSubmit` | you send a message, before the model is called | drop the message; add context |
| `PreToolUse` | before a tool call | allow, deny or ask about the call; change its input; add context |
| `PostToolUse` | after a tool call that succeeded | give the model feedback with the result; add context |
| `PostToolUseFailure` | after a tool call that failed | the same as `PostToolUse` |
| `UserPromptExpansion` | a `/command` you typed becomes the skill's prompt, after `UserPromptSubmit` | block the command; add context |
| `Stop` | the model ends its turn with a reply | keep the agent going |
| `StopFailure` | a turn ends because a model call failed | nothing; it only observes |
| `Interrupt` | you stop a turn, or a hook ends it | nothing; it only observes |
| `SubagentStart` | a subagent starts | add context for the subagent |
| `SubagentStop` | a subagent ends its turn with a reply | keep the subagent going |
| `PermissionRequest` | Leeway is about to ask you about a tool call | allow or deny the call for you; change its input; end the turn |
| `PermissionDenied` | you refuse a call that the Auto mode check flagged | tell the model it may try again |
| `Notification` | Leeway asks you about a tool call, or a turn ends waiting for you | nothing; it only observes |
| `PreCompact` | before the transcript is compacted | block the compaction; add instructions for the summary |
| `PostCompact` | after the transcript is compacted | nothing; it only observes |
| `PreModelSwitch` | you pick another model, before the switch | refuse the switch |
| `PostModelSwitch` | after the switch | add context for the new model |
| `SessionEnd` | the session ends | nothing; it only observes |

Inside a subagent, tool hooks (`PreToolUse`, `PermissionRequest` and the rest) run too, and their input names the
subagent; `SubagentStop` runs in place of `Stop`. A subagent's task doesn't send `SessionStart`,
`UserPromptSubmit`, `Stop` or `SessionEnd`, since you didn't type it.

These events have no equivalent in Leeway, so their hooks aren't run; `leeway hooks list` shows them under **Not
run** with the reason:

| Event | Why |
|-------|-----|
| `Setup` | Leeway has no separate setup run |
| `InstructionsLoaded` | Leeway reads its instruction files once, with no event of its own |
| `MessageDisplay` | Leeway shows replies as they stream, with no step that could change them |
| `TaskCreated`, `TaskCompleted` | Leeway has no task list for the model to fill in |
| `TeammateIdle` | Leeway has no agent teams |
| `ConfigChange` | Leeway reads its settings when a session starts and doesn't watch them |
| `CwdChanged`, `DirectoryAdded` | a Leeway session keeps one folder |
| `FileChanged` | Leeway doesn't watch files |
| `WorktreeCreate`, `WorktreeRemove` | Leeway doesn't make worktrees for its agents |
| `Elicitation`, `ElicitationResult` | Leeway doesn't take form requests from MCP servers |
| `PreSkillShellCommand` | Leeway skills don't run shell commands when they load |
| `PostToolBatch` | Leeway runs and reports each tool call on its own, with no batch step |

Hooks of type `prompt`, `agent` or `http` aren't run either, and are listed the same way.

### How Leeway's moments differ from Claude Code's

- `PermissionDenied`: Leeway's Auto mode check never refuses a call by itself; a call it flags is put to you. So
  the hook runs when you refuse a call the check flagged, and `reason` is what the check said. In Claude Code it runs
  only when the classifier refuses a call, never after a dialog.
- `PermissionRequest`: `updatedPermissions` is read but not applied, since Leeway doesn't keep permission rules from
  a hook. `permission_suggestions` is always an empty list.
- `Notification`: `idle_prompt` runs as soon as a turn ends with a reply waiting for you, not after a minute idle.
  `permission_prompt` runs each time Leeway asks you, including before running a command outside the sandbox.
  Leeway has no `auth_success` or `elicitation_*` notifications.
- `Interrupt`: `via` is always `client`. `reason` is `stop` when you stop the turn, `permission_denied` when a
  `PermissionRequest` hook ended it, and `other` when another hook did.
- `UserPromptExpansion`: `command_source` is `plugin` for a `/plugin:command` and `skill` for every other skill;
  Leeway has no separate custom commands, and has no `mcp_prompt` expansions.
- `PreModelSwitch`: `source` is `picker` in the apps and `sdk` from an ACP client. `prompt_cache_warm` means a model
  call was answered in the last five minutes, and `estimated_cache_write_usd` prices the last call's context at the
  new model's prompt cache write rate (`pricing` says where that rate came from: `configured`, `catalog` or
  `default`).
- `StopFailure` and `Interrupt` run for the main session only, not inside a subagent.

### What a hook gets

A hook gets one JSON object on stdin, and every event has every key below. A value Leeway doesn't know, or one that
doesn't apply to the event, is `null`; no key is left out.

| Key | Value |
|-----|-------|
| `session_id`, `cwd`, `hook_event_name`, `transcript_path` | the session, its folder, the event, its `transcript.json` |
| `permission_mode` | the chat's approval mode: Ask is `default`, Auto is `acceptEdits`, Bypass (or none) is `bypassPermissions` |
| `tool_name`, `tool_input`, `tool_use_id` | the tool call, on tool events |
| `tool_response` (`output`, `success`) or `error` | how the call ended, on `PostToolUse` and `PostToolUseFailure` |
| `duration_ms` | how long the call ran, on `PostToolUse` and `PostToolUseFailure` |
| `model`, `provider` | the session's model and provider |
| `context_input_tokens`, `cache_creation_input_tokens` | the last model call's input tokens, and those it wrote to the prompt cache |
| `tool_call_seq` | tool calls the session has made so far, the current one included |
| `leeway_version`, `plugin_version` | Leeway's version and the plugin's `version` |
| `effort` | `{"level": "high"}` with the session's reasoning effort, on `PreToolUse`, `PostToolUse`, `PostToolUseFailure`, `PermissionRequest`, `PermissionDenied`, `Stop` and `SubagentStop`; `null` on other events or when no effort is set |

Inside a subagent, `agent_id` (the subagent's own id) and `agent_type` (its definition's name, or
`general-purpose`) are set on every event, and `session_id` and `transcript_path` are those of the session that
started it; elsewhere they are `null`.

Events add their own keys too, and a matcher is tried on the value shown:

| Event | Its own keys | Matcher is tried on |
|-------|--------------|---------------------|
| `SessionStart` | `source` | `source` |
| `UserPromptSubmit` | `prompt` | (ignored) |
| `UserPromptExpansion` | `expansion_type` (`slash_command`), `command_name`, `command_args`, `command_source`, `prompt` | `command_name` |
| `PreToolUse`, `PostToolUse`, `PostToolUseFailure`, `PermissionRequest`, `PermissionDenied` | `tool_name`, `tool_input`, `tool_use_id`; `permission_suggestions` on `PermissionRequest`; `reason` on `PermissionDenied` | `tool_name` |
| `Stop` | `stop_hook_active`, `last_assistant_message` | (ignored) |
| `SubagentStart` | `agent_id`, `agent_type` | `agent_type` |
| `SubagentStop` | `stop_hook_active`, `agent_id`, `agent_type`, `agent_transcript_path`, `last_assistant_message` | `agent_type` |
| `StopFailure` | `error` (`rate_limit`, `authentication_failed`, `billing_error`, `invalid_request`, `server_error`, `model_not_found` or `unknown`), `error_details`, `last_assistant_message` | `error` |
| `Interrupt` | `source` (`user` or `system`), `reason`, `via` | `source` |
| `Notification` | `notification_type` (`permission_prompt` or `idle_prompt`), `title`, `message` | `notification_type` |
| `PreCompact` | `trigger` (`manual` or `auto`), `custom_instructions` | `trigger` |
| `PostCompact` | `trigger`, `compact_summary` | `trigger` |
| `PreModelSwitch`, `PostModelSwitch` | `from_model`, `to_model`, `requested_model`, `source`, `context_tokens`, `prompt_cache_warm`, `cache_ttl`, `estimated_cache_write_usd`, `pricing` | `to_model` |
| `SessionEnd` | `reason` | `reason` |

`stop_hook_active` is `true` when the agent is already going on because a `Stop` (or `SubagentStop`) hook asked it
to. Leeway's `bash` tool is named `Bash` with `tool_input.command`, an MCP tool `SERVER__TOOL` is
`mcp__SERVER__TOOL`, and a tool of an MCP server that came with a plugin is `mcp__plugin_PLUGIN_SERVER__TOOL`, so
matchers such as `Bash`, `mcp__github__.*` or `mcp__plugin_tracker_.*` match.

A matcher made only of letters, digits, `_`, `-`, spaces, `,` and `|` is an exact name or a list of names split by
`|` or `,` (`Edit|Write`, `Edit, Write`). Anything else is a regular expression that may match anywhere in the name,
so `mcp__memory__.*` matches every tool of that server and `mcp__memory` alone matches none. On `StopFailure` only
letters, digits, `_` and `|` make a plain list. An empty matcher, `*`, or no matcher picks everything, and the events
marked (ignored) above run every hook whatever its matcher. On `PreModelSwitch` and `PostModelSwitch` the matcher is
tried on the model's own name, without `[1m]`, a provider's prefix or a date (`anthropic.claude-opus-5-5-20261101-v1:0`
is `claude-opus-5-5`); a switch to a model that isn't a Claude model runs every hook.

The hook runs in the session's folder with `CLAUDE_PLUGIN_ROOT`, `CLAUDE_PLUGIN_DATA`, `PLUGIN_ROOT`, `PLUGIN_DATA`
and `CLAUDE_PROJECT_DIR` set, and with those filled in in its command. A `SessionStart` hook also gets
`CLAUDE_ENV_FILE`: `export NAME=value` lines it writes there are set for every later command the session runs.
`CLAUDE_EFFORT` is set to the session's reasoning effort when it has one.

### How hooks run

All the hooks that match an event run at the same time, and the event goes on once every one of them has answered.
A handler written the same way in more than one settings layer (your `config.json` and a session's) runs once; a
plugin's copy of it runs as well, separately. Each handler takes these keys:

| Key | Meaning |
|-----|---------|
| `type` | `command`. Other types are listed under **Not run**. |
| `command` | what to run. With `args`, the program, run directly with those arguments; without, a shell line. |
| `args` | a list of arguments; the command then runs without a shell. |
| `shell` | `bash` (the default) runs the line with `sh` on macOS and Linux and with Git Bash on Windows; `powershell` runs it with PowerShell (`pwsh` on macOS and Linux). On Windows without Git Bash, the line runs in PowerShell. Ignored with `args`. |
| `timeout` | seconds before the hook is stopped. The default is 600, and 30 on `UserPromptSubmit`, `Interrupt`, `PreModelSwitch` and `PostModelSwitch`. |
| `if` | one permission rule, such as `Bash(git *)` or `Edit(src/**)`; the hook runs only for tool calls it fits. Read only on `PreToolUse`, `PostToolUse`, `PostToolUseFailure`, `PermissionRequest` and `PermissionDenied`; on another event a hook with `if` doesn't run and is listed under **Not run**. |
| `async` | `true` runs the hook in the background: the event doesn't wait for it, and it has no time limit. |
| `asyncRewake` | `true` runs it in the background within its `timeout`; if it exits with code 2, its stderr (or stdout) goes to the model before its next call. |
| `statusMessage` | text shown while the hook runs: on the line under the chat in the apps, and as `[text]` in the terminal. |
| `onFailure` | `"block"` blocks the action when the hook fails or times out (see below). |
| `once` | read only in skills, so ignored here. |

A hook that times out is stopped and the action goes ahead with a notice, unless it has `"onFailure": "block"` or the
event is `PreModelSwitch`, whose hooks refuse the switch when they time out.

`SessionEnd` hooks share a short time: each has 1.5 seconds. A `timeout` on a `SessionEnd` hook in `config.json`
raises it, up to 60 seconds, for the hooks that set their own `timeout`; a hook without one keeps 1.5 seconds, and a
plugin's `timeout` doesn't raise it. `CLAUDE_CODE_SESSIONEND_HOOKS_TIMEOUT_MS` sets the time in milliseconds for all
of them.

What an `async` hook prints is read when it ends: JSON alone on stdout, or on a line of its own after other output.
Its `additionalContext` and `systemMessage` go to the model before its next call and aren't shown to you; its
decisions have no effect, since the action has already gone on. Hooks still running in the background are stopped
when the session ends, and logged as `cancelled`. On `Interrupt`, `async` is ignored and the hook is waited for.

`if` reads a `Bash` rule the way Claude Code does. A leading `NAME=value` is skipped, and each command of the line is
tried, those inside `$(...)` and backquotes included, so `Bash(git push *)` fits `npm test && git push origin`. A
rule with more than the program's name (`git push *`, not `git *`) also fits any line with `$(...)`, backquotes or
`$NAME`, since what runs can't be known, and a line with an unclosed quote fits every rule. For tools with a path, the
pattern is a glob from the session's folder, where `src/**` takes everything under `src`.

### What a hook answers

A hook answers with its exit code, and with JSON on stdout when it has more to say:

| Exit code | Meaning |
|-----------|---------|
| `0` | success. Stdout is read as JSON if it is exactly one JSON object; otherwise, on `SessionStart`, `UserPromptSubmit`, `UserPromptExpansion` and `PostModelSwitch`, the text is added as context for the model, on `PreCompact` it is added to the instructions for the summary, and elsewhere it is ignored. |
| `2` | block: stderr is the reason. It denies a `PreToolUse` call, drops a `UserPromptSubmit` message, blocks a `UserPromptExpansion` command, a `PreCompact` compaction or a `PreModelSwitch` switch, goes to the model with the result after `PostToolUse` and `PostToolUseFailure`, and keeps the agent going after `Stop` and `SubagentStop`. On `SessionStart`, `SessionEnd`, `SubagentStart`, `PostCompact`, `PostModelSwitch` and `PermissionRequest` it is shown as a failure, and on `PermissionRequest` you are asked as usual. |
| anything else | the hook failed: you see `<Event> hook failed: [command]: stderr`, and the session carries on. |

`Notification`, `StopFailure`, `Interrupt` and `PermissionDenied` ignore the exit code and stderr; only the run is
logged. `PermissionDenied` still reads its JSON for `retry`.

JSON stdout is used with any exit code. These keys work on every event:

| Key | Effect |
|-----|--------|
| `continue` | `false` ends the turn now and shows you `stopReason` |
| `stopReason` | the message shown with `"continue": false` |
| `systemMessage` | a message shown to you |
| `suppressOutput` | accepted; Leeway doesn't print hook stdout anyway |
| `decision`, `reason` | `"block"` with a reason, on `UserPromptSubmit`, `UserPromptExpansion`, `PostToolUse`, `PostToolUseFailure`, `Stop`, `SubagentStop`, `PreCompact` and `PreModelSwitch`, does what exit 2 does |
| `hookSpecificOutput` | the event's own answer, below. It must carry `hookEventName` equal to the event, or it is ignored. |

`Notification`, `PreCompact`, `PostCompact`, `StopFailure`, `Interrupt` and `PermissionDenied` ignore `continue`,
`stopReason` and `systemMessage`.

| Event | `hookSpecificOutput` keys |
|-------|---------------------------|
| `PreToolUse` | `permissionDecision`: `allow` skips the approval step, `deny` blocks the call even in Bypass, `ask` asks you, labelled with where the hook comes from (`[settings]`, `[plugin:NAME]`); `permissionDecisionReason`; `updatedInput` replaces the call's arguments; `additionalContext` |
| `PermissionRequest` | `decision`: `{"behavior": "allow"}` runs the call without asking you, with `updatedInput` replacing its arguments; `{"behavior": "deny", "message": "..."}` refuses it and tells the model why, and with `"interrupt": true` also ends the turn. `updatedPermissions` is read but not applied. |
| `PermissionDenied` | `retry`: `true` tells the model it may try the call again |
| `PreModelSwitch` | `permissionDecision`: `deny` or `ask` refuses the switch (Leeway's model picker has no prompt to ask in), with `permissionDecisionReason` shown to you; `allow` lets it go ahead |
| `UserPromptSubmit`, `UserPromptExpansion`, `SessionStart`, `SubagentStart`, `PostToolUse`, `PostToolUseFailure`, `Stop`, `SubagentStop`, `PostModelSwitch` | `additionalContext`: text for the model (the subagent's, on `SubagentStart`) before its next call |

When several hooks answer one event, all of them run and their answers are put together: `deny` wins over `ask`, and
`ask` over `allow`; any block blocks; every context and message is kept. A `Stop` hook can keep the agent going at
most 8 times in a row; a tool call starts the count again. Context, `systemMessage` and plain stdout longer than
10,000 characters are saved to a file in the session's folder, and the model gets the file's path and the first
2,000 characters. The older `decision` values on `PreToolUse` work too: `approve` is `allow` and `block` is `deny`.

A handler with `"onFailure": "block"` blocks when it fails or times out, instead of letting the action go ahead, on
`PreToolUse`, `UserPromptSubmit`, `UserPromptExpansion`, `PostToolUse`, `PostToolUseFailure`, `PreCompact` and
`PreModelSwitch`. A `PreModelSwitch` hook that times out refuses the switch even without it.

You don't need a plugin to run hooks like these: put them under `hooks` in `config.json`, beside Leeway's own keys,
and they get the same JSON (see [Configuration](configuration.md#hooks-in-claude-codes-format)).

### Checking your hooks run

- `leeway hooks list` shows every hook a session here would run, by event, with its matcher, command, source
  (`config.json` or `PLUGIN@VERSION`) and timeout, and the hooks that won't run, with the reason: an event Leeway
  has no moment for, a handler type other than `command`, an unknown `shell`, or `if` on an event without a tool.
- `leeway hooks test EVENT [--tool NAME] [--input JSON] [--text TEXT]` runs the hooks of one event with a sample
  input, without a model call, and prints what each returned and the answer they add up to. Every event in the table
  above can be tested. `leeway hooks test PreToolUse --tool Bash --input '{"command": "rm -rf build"}'` shows
  whether your policy hook blocks that command; `leeway hooks test Notification --text idle_prompt` runs your
  notification hooks as a finished turn would. `async` hooks are waited for here, so what they print is shown,
  marked "in the background".
- `leeway hooks log [SESSION]` lists every hook a session ran (the newest session here by default): event, command,
  time taken, exit code, result (`ok`, `blocked`, `failed`, `timeout`, or `cancelled` for a background hook stopped
  when the session ended) and what it decided.
- `--debug-hooks` (or `LEEWAY_DEBUG_HOOKS=1`) prints a line per hook as it runs, in Claude Code's form:
  `Hooks: PostToolUse:Bash [~/hooks/log.sh] finished with status 0 (31ms)`. The same lines go to the session's
  `log/hooks-debug.log`.
- `leeway -p --json` prints a `hook_response` event for each hook that runs.
- In the apps, a failure or a hook's message shows in the chat as it happens, and **Hook stats** under a reply lists
  each hook that ran in that turn with its result (see [Reply actions](desktop.md#reply-actions)).

Every run is kept in the session's `log/hooks.jsonl`, one line each, with the event, source, matcher, command, exit
code, `duration_ms`, outcome, decision and the first 500 characters of stderr; a hook that ran in the background has
`"background": true`.

## MCP servers

A plugin's MCP servers join `mcp_servers` for new sessions; a server of the same name in your `config.json`, or in a
plugin loaded earlier, wins. They take Leeway's [format](configuration.md#mcp-servers): `type: "http"`/`"sse"` and
`url` become a remote server, `command`, `args`, `env` and `cwd` a local one; Codex's `env_vars`, `http_headers`,
`env_http_headers`, `bearer_token_env_var`, `startup_timeout_sec`, `tool_timeout_sec` and `enabled_tools`, and
OpenCode's `command` list, `environment`, `enabled` and `headers`, are translated. `${CLAUDE_PLUGIN_ROOT}`,
`${CLAUDE_PLUGIN_DATA}`, `${VAR:-default}` and OpenCode's `{env:VAR}` are filled in. Each local server also gets the
plugin's folders in its environment, and an OpenCode server starts in the plugin's folder.

## OpenCode plugins

OpenCode's own plugins are JavaScript or TypeScript modules (`.opencode/plugin/*.ts`, or npm packages named in
`"plugin"`) that OpenCode loads into its Bun runtime, where they hook into its events and add tools in-process.
Leeway is a Rust program with no JavaScript runtime, and running that code would mean running a plugin's program
inside your session without a way to see what it does first, so **Leeway does not run them**. It lists them as left
out. Everything else an OpenCode folder or package holds is used: its `opencode.json(c)` commands, agents, MCP
servers and instructions, and the `command`, `agent`, `mode` and `skill` folders under `.opencode/`. An npm package
written as an OpenCode plugin (it depends on `@opencode-ai/plugin`) installs too, and when it is only code, its card
says that nothing in it is used.

## What is kept where

```
~/.leeway/marketplaces.json                  the marketplaces added, and where each came from
~/.leeway/marketplaces/NAME/                 a fetched marketplace (a clone or the downloaded file)
~/.leeway/installed-plugins.json             what is installed: version, source, on or off, hooks allowed
~/.leeway/installed-plugins/MARKET/NAME/     each plugin's files
~/.leeway/plugin-data/NAME-MARKET/           a folder each plugin may write to (CLAUDE_PLUGIN_DATA)
```

Commands and agents set in a config file (OpenCode's `command` and `agent`, a Claude Code manifest's inline
`content`) are written to `.leeway-generated/` in the plugin's folder, so the model has a file to read.

## The formats

What each harness's plugin and marketplace look like, and how much they share.

| | Claude Code | Codex | Agent Plugins | OpenCode |
|---|---|---|---|---|
| Plugin manifest | `.claude-plugin/plugin.json` (only `name` needed) | `.codex-plugin/plugin.json`; also reads the others | root `plugin.json` with an `agent-plugins.org` `$schema` | none: `opencode.json(c)` and `.opencode/` |
| Marketplace | `.claude-plugin/marketplace.json` | `.agents/plugins/marketplace.json` (or Claude Code's) | none of its own | none; plugins are npm packages or files |
| Skills | `skills/` | `skills/` | `skills/` | `.opencode/skill(s)/`, `skills` paths |
| Slash commands | `commands/*.md` | (skills) | `commands/` | `.opencode/command(s)/`, `command` in config |
| Agents | `agents/*.md` | (skills) | `agents/` | `.opencode/agent(s)/`, `mode(s)/`, `agent` in config |
| Hooks | `hooks/hooks.json`, command hooks with exit 2 to block | the same shape | the same shape | JavaScript event handlers |
| MCP servers | `.mcp.json`, `mcpServers` | `.mcp.json` / `mcp.json`, Codex keys | `.mcp.json` | `mcp` in config |
| Plugin folder variable | `${CLAUDE_PLUGIN_ROOT}`, `${CLAUDE_PLUGIN_DATA}` | `${PLUGIN_ROOT}` and Claude's | Claude's | `{env:VAR}`, `{file:…}` |

Claude Code's layout is the common ground: Codex and Cursor read Claude Code plugins and marketplaces, and the Agent
Plugins format writes down the same folders. OpenCode is the odd one out; its config-file commands, agents and MCP
servers map across, and its code does not.
