# Configuration

## Where settings come from

Settings are layered, and each layer overrides the one before it, key by key (event hooks
add up instead; see [Event hooks](#event-hooks)):

1. built-in defaults;
2. `~/.leeway/config.json`, your own defaults;
3. the session's `config.json`, when you resume a session (it records the settings the session started with);
4. command-line flags (see [CLI reference](cli.md#options)).

`leeway config` prints the settings a new session in the current directory would get. The desktop and web apps add
their own layer from the Settings panel, in place of flags (see [Desktop and web apps](desktop.md#settings-and-keys)).

Leeway's directory is `$LEEWAY_HOME` if it is set, otherwise `~/.leeway`. It holds `config.json`, `AGENTS.md`,
`skills/`, `plugins/`, `sessions/`, `auth/` (account sign-ins) and the desktop app's files.

## Example

```json
{
  "provider": "anthropic",
  "model": "claude-opus-5-5",
  "max_cost_usd": 5.0,
  "context_window": 200000,
  "bash_timeout_s": 300,
  "request_extra": {"temperature": 0.2},
  "shell_environment_policy": {"inherit": "core", "exclude": ["*_TOKEN"], "set": {"CI": "1"}},
  "plugins": ["example"],
  "example": {"audit_log": "~/.leeway/audit.jsonl"},
  "hooks": {
    "pre_tool":  [{"command": "~/.leeway/hooks/check.sh", "timeout_s": 10}],
    "post_turn": ["~/.leeway/hooks/notify.sh"]
  },
  "mcp_servers": {
    "github": {"command": "github-mcp-server", "args": ["stdio"], "env": {"GITHUB_TOKEN": "..."}}
  }
}
```

## Keys

| Key | Default | What it does |
|-----|---------|--------------|
| `model` | `"gpt-6-astra"` | Model name sent to the API. |
| `provider` | `"openai-responses"` | Which [provider](providers.md) to use. |
| `api_base` | provider's default | API base URL, including the version path. |
| `api_key_env` | provider's default | Environment variable that holds the API key. |
| `reasoning_effort` | `"high"` | `low`, `medium` or `high`, where the provider takes it. |
| `max_output_tokens` | none | Cap on output tokens per model call. |
| `keep_reasoning` | `true` | Keep the model's reasoning items in the transcript for the next call. |
| `request_extra` | none | Fields merged into every request body. |
| `headers` | none | Extra HTTP headers sent with every request to the session's provider; `$NAME` values are read from a saved key or the environment. A provider's own `headers` (see [Providers](providers.md#your-own-providers)) apply when this is empty. |
| `workdir` | session's start directory | Where commands run, and the base for relative paths. |
| `source_dirs` | `[]` | Folders where the project's code lives, besides the working directory. The model is told about each one, and their `AGENTS.md` files are read. A [project](desktop.md#projects) sets this for its sessions. |
| `bash_timeout_s` | `120` | Seconds before a command is killed, unless the model passes its own `timeout_s` (1 to 86,400). |
| `tool_output_max_chars` | `40000` | A longer tool result is cut in the middle; the full output stays in `log/outputs/`, and every result's first line names its file. |
| `image_max_bytes` | `4000000` | Largest image file the model can view. |
| `status_line` | `true` | Append the meter line after every turn. |
| `max_turns` | `1000` | Loop iterations per run or message; `null` for no limit. |
| `max_cost_usd` | none | Stop when the cost so far reaches this. Needs a known price. |
| `max_context_tokens` | none | The most context the session may grow to, in tokens; it compacts before passing it (see [Compaction](#compaction)). |
| `pricing_per_token` | the model's built-in price | US dollars per token: `input`, `cached_input`, `cache_write`, `output`. |
| `context_window` | none | The model's context window, shown in the meter. |
| `shell_environment_policy` | none (full environment) | Which environment variables commands get; see below. |
| `request_max_retries` | `4` | Retries for 408, 409, 429, 5xx and network errors. |
| `request_timeout_s` | `600` | Seconds before a request to the model times out. |
| `hooks` | none | Shell commands run on session and tool events; see below. |
| `disable_all_hooks` | `false` | Run no hooks: config.json's, plugins' and plugin folders'. `--no-hooks` sets it to `true` for one run. See [Turning hooks off](#turning-hooks-off). |
| `plugins` | `[]` | Plugins to enable, by name: compiled in, or [plugin folders](extending.md#plugin-folders). |
| `load_project_files` | `true` | Read the project's `AGENTS.md`, skills and plugin folders. `--no-project-files` sets it to `false`. |
| `stream` | `true` | Show replies as they arrive. |
| `undo_files` | `true` | Snapshot the working directory before every message, so undo restores files too (needs `git`). |
| `compaction` | none (off) | Automatic compaction; see below. |
| `mcp_servers` | none | MCP servers whose tools the model gets; see below. |
| `mcp_mode` | `"tools"` | How MCP tools reach the model: `tools`, `code` (the `mcp` command in bash) or `both`; see below. |
| `tool_search_threshold` | `0.4` | The lowest match score (0 to 1) a tool needs to be returned by tool search; see [Finding a tool](#finding-a-tool). |
| `tool_search_model` | `"minishlab/potion-base-8M"` | The embedding model tool search matches meaning with: a Hugging Face model name, a folder, or `"off"` for words only. |
| `memory` | `true` | Give the agent a memory folder that lasts across sessions; see below. |
| `memory_dir` | `~/.leeway/memory` | Where the memory folder is, for chats outside a project. |
| `workbenches` | none | The session's [workbench](workbenches.md), as a list of one name or none. Leeway writes it: a new session gets its [project](desktop.md#projects)'s workbench and saves it here, so a resumed session keeps it, and a session without a project gets none. A value in your own `config.json` is not used. |
| `bedrock`, `vertex`, `azure` | none | Settings for the cloud providers; see [Providers](providers.md#cloud-providers). |
| `providers` | none | Your own providers, and details of models (context size, price, abilities); see [Your own providers](providers.md#your-own-providers). |
| `subagents` | `true` | Give the agent the `subagent` tool, to hand self-contained jobs to a fresh session on a model from the [models file](subagents.md#the-models-file). |
| `threads` | `true` | Give the agent the thread tools in the desktop and web apps, to start background sessions that report back. See [Threads](threads.md). |
| `plan` | `true` | Give the agent the `update_plan` tool, to keep the steps of longer work where you can see them. See [Plans](plan.md). |
| `artifacts` | `true` | Give the agent `artifact_save`, `artifact_list` and `artifact_read`. See [Artifacts](artifacts.md). |
| `artifacts_auto` | `true` | Keep the images, videos, recordings and PDFs that tool calls make, without the agent saving them. |
| `artifact_copy_max_mb` | `100` | Copy artifact files up to this size into the session; bigger ones stay where they are. |
| `artifact_images` | `true` | Let `artifact_read` show images to the model. |
| `canvas` | `true` | Give the agent `canvas_write`, `canvas_edit` and `canvas_read`, to write pages you read beside the chat. Needs `artifacts`. See [Canvases](canvas.md). |
| `review_comments` | `true` | In a git repository, give the agent the `review_comments` tool, to answer and resolve [review comments](review-comments.md) on diffs. |
| `sandbox` | off | The sandbox the model's commands run in; see below. |

Any other key is kept and passed to plugins: a plugin reads its own settings under its name, such as `"example"`
above.

## Sandbox

`sandbox` keeps the programs the model starts (bash, plugin command tools, the Dev workbench's test runner) to the
files and network it allows; see [Security](security.md#the-sandbox) for what it covers. Settings › Sandbox in the
apps writes it to `~/.leeway/config.json`, and that copy is read before every command, so a change reaches running
sessions; a project's `config.json` can't loosen it. The pane shows the file lists and network only when Custom is picked, and the sites only for Allowed sites.
A project can have its own `network` (same keys as `sandbox.network`, kept in `projects.json`), set on the project
page's **Network** row; it takes the place of Settings' network for that project's commands while the sandbox is on.

```json
{"sandbox": {"enabled": true, "preset": "workspace"}}
```

| Key | Default | What it does |
|---|---|---|
| `enabled` | `false` | Run commands in the sandbox. |
| `preset` | `"workspace"` | `workspace` (change the project's folders, temporary folders, package caches and memory; network on), `read-only` (change only the session's temporary folder; network off) or `custom` (the lists below as written). |
| `filesystem.write` | the preset's | Folders commands may change. |
| `filesystem.deny_write` | the preset's | Paths kept read-only inside those, such as `{workdir}/.git/hooks`. |
| `filesystem.deny_read` | the preset's | Secrets hidden from commands, such as `~/.ssh`. |
| `network.mode` | `"all"` | `all`, `off`, or `allowlist` (only the sites in `network.allow`, over HTTP and HTTPS through Leeway's proxy). |
| `network.allow` | GitHub and the npm, PyPI, crates.io and Go registries | With `allowlist`: one host per entry; `*.example.com` is any host under it, `10.20.0.0/24` an IPv4 range, and `!entry` keeps out what it covers. |
| `escape` | `"ask"` | `ask`: the model may ask to run one command outside the sandbox, and you decide (never in Approve all, never with nobody to ask). `never`: it can't. |
| `if_unavailable` | `"ask"` | When the sandbox can't start here: `ask` once per session in the apps (refused in Approve all, the CLI and scheduled runs), or `refuse`. |

Paths may start with `~` and use `{workdir}`, `{source_dirs}`, `{session_tmp}` (the session's own temporary folder,
given to commands as `TMPDIR`), `{memory}`, `{tmp}` and `{leeway}` (Leeway's folder); a relative path is inside the
working folder. When paths in two lists overlap, the deeper one wins; `deny_read` wins over both.

## MCP servers

Each server in `mcp_servers` is started (a local program, over stdio) or reached (a URL, over Streamable HTTP) when
a session starts, and every valid tool it lists becomes a tool the model can call, named `SERVER__TOOL`.
Unsupported characters are normalized to underscores; names longer than 64 characters or empty/control-character names
are rejected. Leeway checks the complete selected inventory before registering any MCP routes, including code mode.
If two original identities normalize to the same name, or a name conflicts with an existing tool, registration reports
both identities and leaves the previous registry intact. No hash, truncation, or silent replacement is used.
Code-mode calls and hook metadata retain the original server and tool names. Malformed input schemas are skipped
individually without dropping unrelated valid definitions; ambiguous names reject the catalog. A project's own
servers (`mcp_servers` on the project in `~/.leeway/projects.json`, set in the app's project settings) join these for
that project's sessions, and win over a server of the same name here:

```json
{"mcp_servers": {
    "files":  {"command": "my-mcp-server", "args": ["--root", "."], "env": {"TOKEN": "${FILES_TOKEN}"}},
    "linear": {"url": "https://mcp.linear.app/mcp"},
    "docs":   {"url": "https://example.com/mcp", "headers": {"Authorization": "Bearer ${DOCS_TOKEN}"}},
    "off":    {"command": "x", "enabled": false}
}}
```

Optional per server: `cwd`, `startup_timeout_s` (default 30), `tool_timeout_s` (default 600), `tools` (only these
tool names), `mode` (see below) and `enabled`. A server that fails to start is reported and the session goes on
without it. `leeway mcp` starts each server and lists its tools, its mode and whether it is signed in, to check a
setup. Plugin folders can bring their own servers, and editors using `leeway acp` can pass theirs (stdio and HTTP).

`${NAME}` in `env`, `headers` and `oauth` values is replaced with the environment variable NAME when the session
starts, so secrets can stay out of `config.json` (`$${` is a literal `${`). An unset variable stops that server
with an error that names it.

### Signing in to remote servers

A remote server either takes credentials you give it, or a sign-in:

- **Credentials you give it.** An `Authorization` header in `headers`, or `"bearer_token_env_var": "NAME"`, which
  sends `Authorization: Bearer` with the value of the environment variable NAME. Leeway sends these as they are.
- **A sign-in.** Any other remote server is signed in to with the MCP authorization flow (OAuth 2.1): run
  `leeway mcp login NAME`, or press Sign in next to it under MCP servers in a project's settings in the desktop or
  web app.
  Your browser opens on the server's own sign-in page; nothing is asked for in Leeway itself.
- **An API key, instead of a sign-in.** For a server that also takes keys (such as alphaXiv), `leeway mcp key NAME`
  keeps one, read from standard input, or paste it under API key in the workbench's own section of Settings. It is
  kept, encrypted, with the sign-ins and sent as `Authorization: Bearer`; a kept key is used ahead of a sign-in, and signing in
  again forgets it.

What Leeway does for a sign-in, following the [MCP authorization spec](https://modelcontextprotocol.io/specification/2025-06-18/basic/authorization):
it reads the server's protected resource metadata (from the `WWW-Authenticate` challenge, or the well-known
addresses), then its authorization server's metadata (OAuth or OpenID Connect discovery) and checks its issuer. It
registers itself as a client (dynamic client registration) unless you give a `client_id`, then signs in with the
authorization code flow and PKCE (S256; a server that does not offer S256 is refused), naming the server in the
`resource` parameter and checking `state` and the `iss` it sends back. For older servers that publish no metadata,
it falls back to `/authorize`, `/token` and `/register` at the server's own address. The redirect goes to
`http://127.0.0.1:PORT/auth/callback` on this computer.

Sign-ins are kept in `~/.leeway/auth/mcp.json`, encrypted and readable only by you (see [security](security.md#where-keys-are-kept)), keyed by the server's URL. Leeway sends the
access token only to that server, renews it with the refresh token before it runs out or when the server rejects
it, and, if the server answers `403 insufficient_scope`, asks for the wider scope at the next sign-in.
`leeway mcp logout NAME` (or Sign out in the app) revokes the tokens where the server supports revocation and
forgets them, along with any API key.

`oauth` sets the sign-in by hand, for servers that need it; every field is optional:

```json
{"mcp_servers": {"corp": {"url": "https://mcp.corp.example/mcp",
    "oauth": {"client_id": "leeway", "client_secret": "${CORP_SECRET}", "scope": "read write", "redirect_port": 8765}}}}
```

`redirect_port` is for a client registered in advance with a fixed redirect address. `"auth": "none"` turns
sign-in off for a server that needs none; `"auth": "oauth"` uses it even with headers set.

### Code mode

With many tools, their descriptions take up much of the model's context, and each call's whole result comes back
into it. In code mode the model calls MCP tools from bash instead, with the `mcp` command, and can write one script
that makes several calls and prints only what it needs:

```
mcp servers                        the servers and their tool counts
mcp tools [SERVER]                 tool names and one-line descriptions
mcp schema SERVER TOOL             a tool's description and input schema
mcp search WORDS                   the tools that fit WORDS, with match scores
mcp call SERVER TOOL ['JSON'|-]    call a tool with a JSON object of arguments (- reads stdin)
```

`mcp call` prints the tool's text result and exits with status 1 when the tool reports an error, 2 for other
errors (with the message on stderr) and 3 when Leeway can't be reached; `--json` prints the whole result instead.
The model is told which servers there are, with a line from each server's own instructions, and how to use the
command. A program can call the same thing over HTTP: `POST $LEEWAY_MCP_URL/v1/call?server=SERVER&tool=TOOL` with
the header `Authorization: Bearer $LEEWAY_MCP_TOKEN` and the arguments as the JSON body.

Set `"mcp_mode": "code"` for every server, or `"mode": "code"` on one server. `"both"` offers a server's tools as
tools and in code mode. The `mcp` command needs `curl`. Calls made this way go through the bash tool, so hooks and
the desktop app's approval prompt see the bash command, not each MCP call.

### When a server goes away

If a server's process exits, or a remote server loses its connection or forgets its session, Leeway starts or reaches
it again in the background, up to 3 times with a growing wait (1, 2 and 4 seconds). It never automatically replays a
tool call whose result was lost: the external action might already have succeeded. Interrupted or timed-out calls
likewise report an unknown outcome; the cancellation notification is best effort and is not proof that the server
stopped. Check the tool's effects before repeating a call. A request made while reconnecting is reported as not sent.
When all 3 tries fail the server is reported disconnected: the project's MCP settings show a Retry button, and a later
explicit call can trigger another background reconnect without sending that call. A server that says its tool list
changed (`notifications/tools/list_changed`) is listed again.

### Finding a tool

A session with MCP servers gets a `search_tools` tool: the model gives a few words on what it needs, and gets the
session's tools that fit, each with where it comes from, a match score, how to call it and its arguments, or
"No tool found". It searches every tool of the session, including MCP tools offered only through code mode, and names
the servers that didn't start or are disconnected. In code mode, `mcp search WORDS` does the same from bash.
`leeway tools search WORDS` searches from the command line, across every configured server (see [CLI](cli.md)).

A tool's score is 0.7 times how close its name and description are in meaning to the words (cosine similarity of
embeddings) plus 0.3 times the share of the words found in them; only tools scoring at least
`tool_search_threshold` are returned. The default, 0.4, was set with `crates/leeway-mcp/tests/search_tuning.rs`: on 100 tools from
popular MCP servers, 35 of 47 everyday requests found their tool and none of 16 requests that no tool fits returned
one. Lower it to return more, at the cost of loose matches. The embeddings come from a small static model (Model2Vec, about 30 MB) that
runs in Leeway itself, with no service and no GPU. It is downloaded from Hugging Face the first time a search needs
it, at a fixed revision checked against its SHA-256, into `~/.leeway/models`; until then, or with
`"tool_search_model": "off"`, matching is by words alone and results say so. `leeway tools model` downloads it now.
`LEEWAY_MODELS_URL` replaces `https://huggingface.co` for a mirror. Another Model2Vec model works by its Hugging
Face name (not checksummed) or a folder holding its `config.json`, `tokenizer.json` and `model.safetensors`.

Every server's tools, as last listed, are kept in `~/.leeway/cache/tools.json`, with the error of a server that
could not be reached and when. It is updated whenever a server is started, restarted or says its tools changed;
`leeway tools search` uses it to still show a server's tools, marked as saved, while the server is down.

## Compaction

By default there is none: the model sees the meter and manages its context by editing its own transcript. To have
Leeway summarize instead, turn compaction on:

```json
{"context_window": 200000, "compaction": {"ratio": 0.8, "keep_recent_chars": 40000}}
```

When the last request's context reaches `threshold_tokens`, or `ratio` (default 0.8) of `context_window` if that is
not set, the older part of the transcript is replaced with a summary written by the same model, and about
`keep_recent_chars` (default 40,000) characters at the end stay as they were. `prompt` replaces the instructions for
the summary. `/compact` in the CLI and in the desktop and web apps' message box runs it once on demand whether or not
it is on.

### Context cap

`max_context_tokens`, or **Max context** in the desktop app's Settings > Session, caps how big a session's context may
grow, to keep each request's cost down. A capped session compacts before a request would take it past 90% of the cap,
whether or not `compaction` is on; the part kept as it was is at most about a quarter of the cap, and the summary
request stays under it too. When the app's setting and `max_context_tokens` both give one, the lower wins, and the
model's own window is the upper bound. If compacting and then shortening older tool output still leave the context
over the cap, your longest messages are shortened in what is sent: the model gets their start and end, and the path of
a file holding the whole message, which it can read in parts. The chat keeps every message whole. Only when even that
can't fit does the turn stop and say so. The cap applies to every session: chats with or without a project, bots and
their threads, scheduled runs, sessions on SSH hosts, and subagents.

## The shell environment

By default, commands the model runs get Leeway's whole environment, plus `LEEWAY_SESSION` (the session directory).
That includes any API key you exported. `shell_environment_policy` narrows it:

| Field | What it does |
|-------|--------------|
| `inherit` | `all` (default), `core` (only `HOME`, `LANG`, `LC_ALL`, `LC_CTYPE`, `LOGNAME`, `PATH`, `SHELL`, `TERM`, `TMPDIR`, `USER`, `TZ`, `LEEWAY_HOME`, `LEEWAY_SESSION`) or `none`. |
| `ignore_default_excludes` | Set to `false` to also drop every variable matching `*KEY*`, `*SECRET*` or `*TOKEN*`. |
| `exclude` | Glob patterns (`*` and `?`, case-insensitive) of variables to drop. |
| `include_only` | If set, keep only variables matching these patterns. |
| `set` | Variables to set, as an object. |

```json
{"shell_environment_policy": {"inherit": "all", "ignore_default_excludes": false}}
```

This keeps keys out of the model's view by accident; it is not a security boundary (see [Security](security.md)).

## Command hooks

Hooks run shell commands on events, for notifications, audit logs or policy checks. Each event is a list of
commands, given as a string or as `{"command": ..., "timeout_s": ...}`:

```json
{"hooks": {
    "on_session_start": ["~/.leeway/hooks/started.sh"],
    "pre_tool":  [{"command": "~/.leeway/hooks/check.sh", "timeout_s": 10}],
    "post_tool": ["~/.leeway/hooks/log.sh"],
    "post_turn": ["~/.leeway/hooks/notify.sh"]
}}
```

A hook runs with `sh -c` in the working directory and gets one JSON object on stdin:

| Event | Fields |
|-------|--------|
| `on_session_start` | `event`, `session`, `cwd` |
| `pre_tool` | `event`, `session`, `cwd`, `tool`, `args` |
| `post_tool` | `event`, `session`, `cwd`, `tool`, `args`, `ok`, `duration_s` |
| `post_turn` | `event`, `session`, `cwd`, `turn`, `status` (the meter line), `tool_calls` |

A `pre_tool` hook that exits non-zero, or times out, blocks the call, and its stderr (or stdout) is given to the
model as the reason. The other events only observe: a failure never stops a turn, but you see
`<event> hook failed: [command]: stderr`. `timeout_s` defaults to 15 and is capped at 120. Hooks never change the
model's tools or prompt. Every run is logged like an event hook's, so `leeway hooks list`, `leeway hooks test`
and `leeway hooks log` show these too (see [Checking your hooks run](plugins.md#checking-your-hooks-run)).

### Event hooks

The same `hooks` object also takes event hooks, under event names such as `PreToolUse` and `Stop`, next to Leeway's
own keys. They need no plugin:

```json
{"hooks": {
    "post_turn": ["~/.leeway/hooks/notify.sh"],
    "UserPromptSubmit": [{"hooks": [{"type": "command", "command": "~/.leeway/hooks/log.sh"}]}],
    "PreToolUse": [{"matcher": "Bash", "hooks": [{"type": "command", "command": "~/.leeway/hooks/check.sh", "timeout": 10}]}],
    "PostToolUse": [{"hooks": [{"type": "command", "command": "~/.leeway/hooks/log.sh"}]}],
    "SessionEnd": [{"hooks": [{"type": "command", "command": "~/.leeway/hooks/log.sh"}]}]
}}
```

These hooks get the same JSON and answer the same way as a plugin's [hooks](plugins.md#hooks), with the same events,
matchers, exit codes and JSON output: they can deny, allow or ask about a tool call, change its input, drop a message,
add context for the model, keep the agent going at the end of a turn or end the turn. Every payload has every key,
`null` where Leeway doesn't know the value, and `plugin_version` is always `null`. Handlers take the same keys
(`timeout`, `async`, `asyncRewake`, `if`, `shell`, `statusMessage`, `onFailure`), with the same defaults (see
[How hooks run](plugins.md#how-hooks-run)). They run in the session's folder with `LEEWAY_PROJECT_DIR` set (and
`LEEWAY_ENV_FILE` on `SessionStart`); there is no plugin folder, so `PLUGIN_ROOT` and `PLUGIN_DATA` aren't set.
Every event Leeway has a moment for runs, compaction, subagents, permission prompts, notifications, failed and
stopped turns, `/commands`, model switches, commits and tasks included (the full list is under
[Hooks](plugins.md#hooks)). An event
name Leeway has no moment for, such as `FileChanged`, is skipped, and `leeway hooks list` lists it under **Not run**
with the reason.

Unlike other settings, event hooks add up across layers: the event hooks in `~/.leeway/config.json` and in a resumed
session's `config.json` all run, and a handler written the same way in more than one runs once. Leeway's own keys
(`pre_tool`, `post_turn` and the rest) are taken from the last file that sets them.

A plugin can add hooks in Rust too; see [Extending](extending.md#hook).

### Turning hooks off

`"disable_all_hooks": true` turns off every hook you set up: the ones in `config.json`, Leeway's own keys and event
hooks alike, and every plugin's and plugin folder's hooks. Parts of Leeway that are built in, such as a workbench's
own checks, keep running.

```json
{"disable_all_hooks": true}
```

It is an ordinary setting, so the last layer that sets it wins: `true` in `~/.leeway/config.json` turns hooks off
everywhere, and `false` in a session's own `config.json` turns them back on for that session. `leeway --no-hooks`
turns them off for one run. While they are off, `leeway hooks list` and `leeway hooks test` print one line that says
so and where it was set.

## Memory

The agent has a folder for notes that should outlast a session. Each project has its own,
`~/.leeway/projects/ID/memory`, so a project's chats only see its notes; chats outside a project use
`~/.leeway/memory`, or `memory_dir`. The first message
of each session names the folder and includes its `MEMORY.md` (up to 20,000 characters), so the model can keep an
index there that points to other files. The folder is created by the agent when it first writes to it; Leeway doesn't
make it.

After each tool call Leeway looks for files in the folder that were created, changed or removed, and keeps a list of
them with the session (`memory` in `.state/meta.json`). The desktop and web apps show that list in the
[activity drawer](desktop.md#activity). Only the folder's first four levels and 2,000 files are looked at.

`"memory": false` leaves the folder out of the first message and stops the tracking. The notes are plain files: read,
edit or delete them as you like.

## AGENTS.md and skills

At the start of a session, the first message tells the model about:

- **Instructions:** `~/.leeway/AGENTS.md`, then `AGENTS.md` in the git root and in the working directory, if present,
  then `AGENTS.md` in the git root of each source folder in `source_dirs` (or the folder itself, outside a
  repository). Each file is included up to 40,000 characters.
- **Skills:** bundled `browser` and `computer-use`, then skills found in `~/.leeway/skills/`, and in
  `.agents/skills/` or `.leeway/skills/` in the git root and the working directory. The model is told only how many there are, and finds and loads one when its task needs
  it (see [Finding a skill](#finding-a-skill)). Nothing else is loaded up front.
- **Interaction skills:** [Browser](browser.md#the-browser-skill) and [Computer use](interaction-skills.md) are
  default guidance, not new tool access. The native browser command remains available only in owner-scoped desktop/web
  sessions; desktop input/screenshot tools must be provided by a configured authorized tool.

`--no-project-files` (or `"load_project_files": false`) leaves out the project's `AGENTS.md` and skills, and keeps
your own and bundled skills. Built-ins are materialized from the installed version into a separate generated
`~/.leeway/builtin-skills/` cache on the machine running the session. To customize one, create a skill with the same
name in your own or workspace skills folder; built-ins never overwrite those directories.

A skill is a directory with a `SKILL.md` that opens with front matter:

```markdown
---
name: release-notes
description: How to write release notes for this repository. Use when asked for a changelog or release notes.
---

1. Read the merged pull requests since the last tag...
```

When two directories have a skill with the same name, the later one in the list above wins. A skill whose front
matter has `disable-model-invocation: true` is kept but not offered to the model. `leeway skills` shows what a
session here would see. Plugins can add skills from other places with a [skill source](extending.md#skill-source).

### Finding a skill

A session with at least one skill the model may use gets a `find_skills` tool, the skills counterpart of
[`search_tools`](#finding-a-tool): the model gives the task in a few words and gets every skill that fits, best first
(up to 10 unless it asks for more), each with where it comes from (built-in, your skills, the project, a plugin or the workbench), a match score, its description and its `SKILL.md`, or "No skill found". Then `load_skill` with the skill's
name gives its `SKILL.md` in full and lists the other files in its folder with their sizes, the way `mcp schema`
follows `mcp search`. An unknown name answers "No skill named X" with the closest names. Both tools read the skills
again on each call, so a skill added during a session is found. Skills hidden with `disable-model-invocation` are
never returned or loaded.

The skills aren't listed in the first message: it says how many there are and to use `find_skills`, then
`load_skill`. Both tools only read, so they run without asking in every permission mode but Ask.

Skills are ranked exactly as tools are: the same model, the same 0.7 meaning plus 0.3 words score, and the same
`tool_search_threshold` and `tool_search_model` settings. On the set in
`crates/leeway-mcp/tests/skill_search_tuning.rs` (30 skills), 27 of 33 everyday requests found their skill at the
default 0.4 (26 of them ranked first), and none of 8 requests that no skill fits returned one.
`leeway skills search WORDS` searches from the command line (see [CLI](cli.md)).
