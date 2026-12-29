# CLI reference

```
leeway [OPTIONS] [COMMAND]
```

With no command, `leeway` starts or resumes a session: interactive by default, headless with `-p`. The commands
below print information, sign in, or start a server.

## Options

| Option | What it does |
|--------|--------------|
| `-p`, `--print <TASK>` | Run `TASK` without the interactive prompt. Activity goes to stderr, the final summary to stdout. |
| `--json` | With `-p`: print every event as one JSON object per line on stdout, with a `hook_response` event for each hook that runs. |
| `-c`, `--continue` | Continue the most recent session started in this directory. |
| `--resume <SESSION>` | Resume a session by id. A unique prefix of the id is enough. |
| `--fork <SESSION>` | Go on in a copy of a session (by id or a unique prefix), to try another approach; the original stays as it is. Can't be used with `--continue` or `--resume`. See [Sessions](sessions.md#forking). |
| `--fork-at <N>` | With `--fork`: keep only the session's first N messages and their replies. Interactively, message N+1 goes in the message box, to change and send again. |
| `--model <MODEL>` | Model name sent to the API. |
| `--provider <PROVIDER>` | `openai-responses`, `openai-chat`, `anthropic`, `chatgpt`, `bedrock`, `vertex`, `azure-openai`, or one a plugin adds. Without `--model`, the provider's default model is used. See [Providers](providers.md). |
| `--api-base <API_BASE>` | API base URL, for example `https://openrouter.ai/api/v1` with `--provider openai-chat`. |
| `--api-key-env <API_KEY_ENV>` | Environment variable that holds the API key. |
| `--effort <EFFORT>` | Reasoning effort: `low`, `medium` or `high`. |
| `-C`, `--workdir <WORKDIR>` | Working directory for commands. Default: the current directory. |
| `--project <PROJECT>` | Start a new session in a [project](desktop.md#projects), by name or id: in its working folder, told about its source folders. Can't be used with `--continue`, `--resume` or `--workdir`. |
| `--max-turns <MAX_TURNS>` | Stop after this many loop iterations per run or message. |
| `--max-cost <USD>` | Stop when the accumulated cost exceeds this many US dollars. |
| `--plugin <NAME>` | Enable a plugin, compiled in or from a plugin folder. Repeatable. `leeway plugins` lists them. |
| `--no-project-files` | Leave out the project's `AGENTS.md`, project skills and project plugin folders. |
| `--plain` | Use the line-by-line display instead of the full-screen one. |
| `--debug` | Write debug lines to the [app log](sessions.md#the-app-log) too, not only info, warnings and errors. Works with any command. |
| `--debug-hooks` | Print a line for each hook as it runs (`Hooks: PostToolUse:Bash [cmd] finished with status 0 (31ms)`), and write it to the session's `log/hooks-debug.log`. `LEEWAY_DEBUG_HOOKS=1` does the same. |
| `--no-hooks` | Run no hooks this time: `config.json`'s, plugins' and plugin folders'. The same as `"disable_all_hooks": true`; see [Turning hooks off](configuration.md#turning-hooks-off). Works with any command. |
| `-h`, `--help` | Print help. |
| `-V`, `--version` | Print the version. |

Each flag maps to a [configuration](configuration.md) key and overrides it for this run:

| Flag | Key |
|------|-----|
| `--model` | `model` |
| `--provider` | `provider` |
| `--api-base` | `api_base` |
| `--api-key-env` | `api_key_env` |
| `--effort` | `reasoning_effort` |
| `--workdir` | `workdir` |
| `--max-turns` | `max_turns` |
| `--max-cost` | `max_cost_usd` |
| `--max-context` | `max_context_tokens` |
| `--no-project-files` | `load_project_files: false` |

`--plugin` adds to the `plugins` list in `config.json` instead of replacing it.

## Commands

| Command | What it prints |
|---------|----------------|
| `leeway sessions [--all] [--limit N]` | Sessions started in this directory, newest first: id, status, turns, cost and title. `--all` lists every directory's sessions and shows each one's directory. `--limit` defaults to 30. |
| `leeway projects [--all]` | Projects made in the desktop or web app: name, id, pinned or archived, the number of chats, the working folder and the source folders, grouped by section. `--all` includes archived projects. |
| `leeway bot list` / `show BOT` / `add NAME --purpose TEXT` / `remove BOT` | Bots: list them, show one, make one or remove one (see [Bots](bots.md#in-the-cli)). `leeway projects` leaves bots out. |
| `leeway sections [list]` | The sidebar's sections, in order, with the projects in each. |
| `leeway sections add NAME` / `rename SECTION NAME` / `move SECTION POSITION` / `remove SECTION` | Make, rename, reorder (1 is the top) or remove a section, by name or id. Removing one keeps its projects, in no section. |
| `leeway sections file PROJECT [SECTION]` | File a project under a section, or take it out of its section when SECTION is left out. |
| `leeway security status\|update\|search\|get\|add\|edit` | Shared Security vulnerability reference catalog: inspect source freshness, explicitly refresh, search bounded metadata, read an id or add/edit local records from JSON. `--help` explains each action; `--json` returns structured output. See [Security workbench](workbenches.md#the-security-workbench). No target access or payload downloads. |
| `leeway sandbox` | Whether the [sandbox](security.md#the-sandbox) can start here (and how to fix it if not), the policy in force, and a quick check that a command in it can change its working folder but not your home folder. Exits 1 if the check fails. |
| `leeway skills` | The skills a session started here would be told about, or, if there are none, the directories searched. |
| `leeway skills search WORDS [--threshold N] [--limit N] [--all] [--json]` | Finds the skills that fit WORDS, ranked as the `find_skills` tool ranks them, with where each comes from, a match score, its description and its file; prints "No skill found." and exits 1 when none scores `tool_search_threshold` or more. `--all` shows every skill's score. See [Finding a skill](configuration.md#finding-a-skill). |
| `leeway plugins` | The plugins compiled into this binary, the plugin folders found, each marked when it is on, and the plugins installed from marketplaces. |
| `leeway plugin [list]` | The plugins installed from marketplaces or folders (see [Plugins and marketplaces](plugins.md)): on or off, version, and whether their hooks are on. |
| `leeway plugin marketplace add SOURCE` | Adds a marketplace: GitHub `owner/repo` (with `@ref`), a git address, a folder, a `marketplace.json` file or its https address. |
| `leeway plugin marketplace [list\|update [NAME]\|remove NAME]` | Lists the marketplaces added, fetches a fresh copy of one or all, or forgets one (its installed plugins stay). |
| `leeway plugin browse [MARKETPLACE]` | The plugins a marketplace offers, which are installed, and why any can't be. |
| `leeway plugin install SPEC` | Installs `NAME@MARKETPLACE`, a `NAME` one marketplace offers, or a folder, `owner/repo`, git address or `npm:PACKAGE` without a marketplace. Its hooks run in new sessions until turned off. |
| `leeway plugin show NAME` | What an installed plugin offers (skills, commands, agents, tools, MCP servers, hooks) and what Leeway leaves out. |
| `leeway plugin hooks NAME [--allow\|--deny]` | Shows a plugin's hook commands, and turns them off (`--deny`) or back on (`--allow`) for new sessions. |
| `leeway plugin update [NAME]` | Refreshes the plugin's marketplace and installs its newest copy (every installed plugin when no name is given). |
| `leeway plugin enable\|disable NAME` | Turns an installed plugin on or off for new sessions. |
| `leeway plugin uninstall NAME` | Removes an installed plugin, its files and its data folder. |
| `leeway hooks list [--json]` | Every hook a session here would run, by event, with its matcher, command, source (`config.json` or `PLUGIN@VERSION`) and timeout, then the hooks that won't run and why. See [Checking your hooks run](plugins.md#checking-your-hooks-run). |
| `leeway hooks test EVENT [--tool NAME] [--input JSON] [--text TEXT] [--json]` | Runs the hooks of one event (any event Leeway runs, such as `PreToolUse`, `Stop` or `PreCompact`, or Leeway's own `pre_tool` and the rest) with a sample input, without a model call, and prints what each hook returned and the answer they add up to. `--tool` and `--input` set the tool call (default `Bash` with `{"command": "echo hello"}`); `--text` sets the event's main value: the message for `UserPromptSubmit`, the reply for `Stop` and `SubagentStop`, the `/command` for `UserPromptExpansion`, the type for `Notification`, the trigger for `PreCompact` and `PostCompact`, the error for `StopFailure`, the source for `Interrupt`, the agent type for `SubagentStart`, the reason for `PermissionDenied`, the new model for `PreModelSwitch` and `PostModelSwitch`, the message for `PreCommit` and `PostCommit`, and the task's first message for `TaskCreated`, `TaskReadyForReview` and `TaskCompleted`. `async` hooks are waited for, so their output is shown too. |
| `leeway hooks log [SESSION] [--json]` | The hooks a session ran (the newest session here by default): time, event, source, command, how long it took, result and exit code, and what it decided. `--json` prints the rows of its `log/hooks.jsonl`. |
| `leeway workbench list` | The [workbenches](workbenches.md) that ship with Leeway and the installed ones, with what each one adds. |
| `leeway workbench install NAME\|FOLDER [--replace]` | Installs a workbench that ships with Leeway by name, or a workbench folder, into `~/.leeway/workbenches/`. `--replace` installs a folder again over its installed copy. |
| `leeway workbench uninstall NAME` | Removes an installed workbench. |
| `leeway providers` | Every provider: its service, whether its key is set, and its default model. See [Providers](providers.md). |
| `leeway models [PROVIDER] [MODEL] [--refresh] [--json]` | A provider's models with context size, output limit, price per million tokens and abilities, from its API (cached a day; `--refresh` fetches again) and Leeway's notes. With MODEL, that model in detail. See [Model lists](providers.md#model-lists). |
| `leeway mcp` | Starts each MCP server in `mcp_servers` (and in enabled plugin folders) and lists its tools, its mode and whether it is signed in, or why it failed. |
| `leeway mcp login NAME [--no-browser]` | Signs in to the remote MCP server NAME in your browser, with the MCP authorization flow. `--no-browser` prints the address. See [Signing in to remote servers](configuration.md#signing-in-to-remote-servers). |
| `leeway tools` | Lists every tool Leeway can reach (built in, plugins, workbenches and the tools of each MCP server), by where it comes from. |
| `leeway tools search WORDS [--threshold N] [--limit N] [--all] [--json]` | Finds the tools that fit WORDS, by meaning and words, with a match score; prints "No tool found." and exits 1 when none scores `tool_search_threshold` or more. `--all` shows every tool's score. Names servers it couldn't reach. See [Finding a tool](configuration.md#finding-a-tool). |
| `leeway tools model` | Downloads tool search's embedding model now. |
| `leeway mcp logout NAME` | Signs out of the MCP server NAME: revokes its tokens where the server supports it and forgets them, and forgets its API key. |
| `leeway mcp key NAME` | Keeps an API key for the remote MCP server NAME instead of a sign-in, read from standard input (it asks for it when run in a terminal). See [Signing in to remote servers](configuration.md#signing-in-to-remote-servers). |
| `leeway trace export SESSION [--to ADDRESS]` | Send a session's [trace](sessions.md#session-traces), its subagents included, to a trace service that takes OTLP over HTTP with JSON. `--to` is the service's address (`/v1/traces` is added unless it's there); without it, `OTEL_EXPORTER_OTLP_TRACES_ENDPOINT` or `OTEL_EXPORTER_OTLP_ENDPOINT`. Headers such as the service's key come from `OTEL_EXPORTER_OTLP_TRACES_HEADERS` or `OTEL_EXPORTER_OTLP_HEADERS` (`name=value,name=value`). |
| `leeway logs [-f] [--level LEVEL] [--from PART] [--session ID] [-n N] [--json]` | The [app log](sessions.md#the-app-log): what Leeway itself ran into, newest last. `-f` keeps printing new lines, `--level` shows that level and louder (default `info`), `--from` keeps one part (`mcp`, `scheduler`, `workbench`, `hook`, `ui`, `panic`), `--session` one session's lines. |
| `leeway secrets [status\|list\|set NAME\|rm NAME\|use keychain\|passphrase\|file\|reset]` | The API keys saved in Leeway and where the key that encrypts them is kept. `list` shows each name with its last four characters; `set` reads the key without showing it, or from standard input. See [Where keys are kept](security.md#where-keys-are-kept). |
| `leeway config` | The settings a new session here would get, as JSON, after `config.json` and flags are applied. |
| `leeway login [SERVICE]` | Signs in with a ChatGPT account (the default service). `--status` shows who is signed in, `--new` adds another account, `--account EMAIL` signs one back in, `--no-browser` prints the address. For `aws`, `gcloud`, `azure`, `anthropic`, `google` or `copilot` it explains how that service signs in, or why Leeway doesn't offer it. See [Providers](providers.md#signing-in-with-an-account). |
| `leeway logout` | Signs out of ChatGPT: revokes the sign-in and forgets its tokens. |
| `leeway schedule [list\|show\|add\|edit\|pause\|resume\|run\|stop\|runs\|remove]` | Makes and manages [scheduled sessions](scheduled.md): name, description, instructions, `--project` (without one it runs in your home folder), `--every` and `--at` (on the computer's clock), `--ends` (when it stops) and `--permissions auto\|bypass`. `run` starts one now and waits for it. |
| `leeway scheduler [status\|run\|install\|uninstall]` | Shows what is running schedules, runs them in the foreground, or sets that up to start when you log in. |
| `leeway serve [--port N] [--listen WHERE] [--allow-host NAME] [--new-key] [--no-browser]` | Starts the [web app](desktop.md#web-app) on port 4870 unless `--port` says otherwise (`0` for any free port; another one when 4870 is taken), and opens it in your browser. It listens on `127.0.0.1` unless `--listen` names `tailscale`, `mesh`, `localhost` or an address on Tailscale or Cloudflare Mesh (repeat it for several); `--allow-host` adds a name it answers to, such as a `tailscale serve` or Cloudflare tunnel name; `--new-key` replaces its key. See [Use it from other devices](desktop.md#use-it-from-other-devices). |
| `leeway remote HOST` | Puts this version of Leeway on another computer over SSH, for projects whose folder lives there: a script there downloads the matching build and checks its checksum. `--check` only reports, `--copy` sends this program over if the download fails, `--version` and `--url` pick another version or download place, and `-- ARGS` then starts Leeway there with ARGS in the same connection (`leeway remote box -- acp`). See [Hosts](hosts.md#leeway-on-the-other-computer). |
| `leeway acp [--allow-all]` | Serves the Agent Client Protocol on stdin and stdout, for editors that run Leeway as their agent (see [below](#editors-acp)). `--login` signs in with ChatGPT and exits, which is what an editor's sign-in runs. |

`skills`, `providers`, `models` and `config` apply the flags you pass, so `leeway --provider anthropic config` shows the
settings with that provider and its default model, and `leeway --plugin NAME skills` includes the skills
that plugin adds.

## Interactive mode

In a terminal, `leeway` with no `-p` opens a full-screen view: the conversation above, with replies appearing as
they stream, tool calls as one line each with the first lines of their output, and the meter and an input box
below. With `--plain`, `LEEWAY_PLAIN=1`, or when stdin or stdout is not a terminal, it uses the line-by-line display
instead: replies on stdout, each tool call on stderr as a `•` line followed by up to six lines of its output. Either
way, the full output of every command is kept in the session's `log/outputs/`.

| Input | What it does |
|-------|--------------|
| a message | Sent to the model; the loop runs until the model replies without calling a tool. |
| `/status` | The meter: turn, context size, tokens, cost and elapsed time. |
| `/context` | The path of the session's editable `transcript.json`. |
| `/undo` | Take back your last message and everything after it, and restore the files the agent changed since (see [Sessions](sessions.md#undo)). Repeat to go further back. |
| `/compact` | Replace the older part of the conversation with a summary now (see [Configuration](configuration.md#compaction)). |
| `/fork` | Go on in a copy of this session; the original stays as it is (see [Sessions](sessions.md#forking)). |
| `/fork N` | The same, keeping only your first N messages and their replies; your next message goes in the box. |
| `/clear` | Full-screen view only: clear the screen. The conversation is kept. |
| `/help` | The list of commands. |
| `/exit`, `/quit`, Ctrl-D | Quit. |

Keys in the full-screen view:

| Key | What it does |
|-----|--------------|
| Enter | Send. |
| Ctrl-J, Shift-Enter, Alt-Enter | New line. |
| Esc | Stop the current turn. |
| Ctrl-C | Stop the current turn; otherwise clear the input, or quit when it is empty. |
| Up, Down | Recall earlier messages. |
| PageUp, PageDown | Scroll the conversation. |
| Ctrl-A, Ctrl-E, Ctrl-U | Start of line, end of line, clear the input. |
| Tab | Put the greyed-out suggestion in the empty input, to send or edit. |

With prompt suggestions on (the desktop app's Settings > Session > Prompt suggestions, kept in
`~/.leeway/desktop.json`), a likely next message shows greyed out in the empty input after each reply. It is made by
the fast subagent model, or the session's own when none is set (see
[Desktop app](desktop.md#session-settings)). The line-by-line display has no suggestions.

In the line-by-line display, Ctrl-C stops the current turn and a second press quits.

## Headless mode

```sh
leeway -p "Add a --dry-run flag to the deploy script and test it"
```

The loop runs until the model replies without calling a tool, a limit is reached, or it is interrupted. The final
reply goes to stdout. A line with the status, session id and meter goes to stderr. Evaluators registered by plugins
run after a headless run, and their results go to `log/result.md` (see [Sessions](sessions.md)).

You can continue a headless session interactively with `leeway -c` or `leeway --resume <id>`.

### JSON output

With `-p --json`, stdout carries one JSON object per line:

| `event` | Fields |
|---------|--------|
| `model_call` | `turn` |
| `assistant` | `text` |
| `tool_start` | `tool`, `args` |
| `tool_end` | `tool`, `ok`, `output` |
| `note` | `text` |
| `retry` | `reason`, `wait_s`, `attempt` |
| `transcript_edit` | `when`, `before`, `after` (item counts before and after the model edited its transcript) |
| `finish` | `status`, `summary`, `session` (the last line) |

## Editors (ACP)

`leeway acp` speaks the [Agent Client Protocol](https://agentclientprotocol.com) (version 1) on stdin and stdout, so
an editor that supports ACP can run Leeway as its agent. In the editor's setting for a custom agent, give the
command `leeway` with the argument `acp` (and any flags, such as `--provider`).

Sessions are the same as the CLI's, so one started in the editor can be resumed with `leeway --resume`, and the
other way round. Flags such as `--provider`, `--model` and `--plugin` apply to every session; a session's own
settings fill in the rest when it is loaded again.

What the editor gets:

- **Sessions:** new, load (the conversation is replayed into the editor), resume (no replay), list (with titles,
  filtered by folder), fork (a copy to try something else in), close and delete. Loading, resuming or forking a
  session needs the folder it was started in. Extra folders the editor adds to the workspace are passed on to the
  model and kept with the session.
- **Prompts:** text, images (inline or as `file://` links), embedded files and file links. Other attached files are
  saved in the session directory, and the model is told where. Text marked for the person only stays out of the
  model's context.
- **Model, effort and mode pickers:** the model list has the current model, each provider's default model, and any
  `"provider/model"` strings in a `models` list in `config.json`. Effort sets `reasoning_effort` (`default` leaves it
  to the provider). A change made during a turn applies at the next prompt, and is saved with the session.
- **Modes:** "Ask" asks the editor before each tool call (allow once or always, reject once or always); "Allow all"
  runs them. Sessions start in "Ask" unless you pass `--allow-all`.
- **Tool calls** are reported as they wait, run and end, with the command, its folder and its output.
- **Slash commands:** `/compact`, `/undo`, and each skill as `/<skill name>` with optional words after it.
- **After each turn:** the tokens used, the context size against `context_window` and the cost when it is known,
  and the session's title. Retries while the API is busy are shown in the session's details.
- **Stopping and steering:** the editor can cancel a turn, and can send a message to a turn that is still running
  (`_session/steering`); the model sees it before its next step.
- **MCP servers** the editor passes (stdio and HTTP) are added to the session's own. SSE servers are refused with an
  error, as Leeway's MCP client doesn't speak SSE.
- **Signing in:** Leeway uses the API key or ChatGPT account your settings name. An editor that can run a terminal
  offers "Sign in with ChatGPT", which runs `leeway acp --login`. When the API rejects the key, the prompt fails with
  ACP's "authentication required" error.

Leeway doesn't use the editor's file and terminal methods: the model works with its own tools in the session's
folder, as in the CLI.

## Statuses and exit codes

A run ends with one of these statuses, shown in headless output and in `leeway sessions`:

| Status | Meaning |
|--------|---------|
| `done` | Headless: the model replied without a tool call. |
| `replied` | Interactive: the model replied and is waiting for you. |
| `stopped_max_turns` | `max_turns` was reached. |
| `stopped_max_cost` | `max_cost_usd` was reached. |
| `context_full` | The API rejected the request because the context is too long. |
| `interrupted` | Stopped with Ctrl-C. |
| `error` | The run failed. |

Exit codes: `0` when a headless run ends `done` (and when an interactive session or a command ends normally), `1`
when a headless run ends with any other status, `2` when `leeway` can't do what was asked (a bad flag, an unknown
plugin, a session that can't be found, an unreadable `config.json`), and `130` when you press Ctrl-C twice.

## Environment variables

| Variable | Use |
|----------|-----|
| `LEEWAY_HOME` | Leeway's directory. Default: `~/.leeway`. |
| `LEEWAY_PLAIN` | Set to use the line-by-line display. |
| `OPENAI_API_KEY`, `ANTHROPIC_API_KEY` | Default key variables (see [Providers](providers.md)). |
| `AWS_*`, `GOOGLE_*`, `AZURE_*` | Cloud sign-in and settings for `bedrock`, `vertex` and `azure-openai` (see [Providers](providers.md#cloud-providers)). |
| `HTTPS_PROXY`, `HTTP_PROXY`, `ALL_PROXY`, `NO_PROXY` | Proxy for API requests. |

Commands the model runs get `LEEWAY_SESSION`, the path of the session directory.
