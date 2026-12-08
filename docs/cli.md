# CLI reference

```
leeway [OPTIONS] [COMMAND]
```

With no command, `leeway` starts or resumes a session: interactive by default, headless with `-p`. The commands
below print information and exit.

## Options

| Option | What it does |
|--------|--------------|
| `-p`, `--print <TASK>` | Run `TASK` without the interactive prompt. Activity goes to stderr, the final summary to stdout. |
| `--json` | With `-p`: print every event as one JSON object per line on stdout. |
| `-c`, `--continue` | Continue the most recent session started in this directory. |
| `--resume <SESSION>` | Resume a session by id. A unique prefix of the id is enough. |
| `--model <MODEL>` | Model name sent to the API. |
| `--provider <PROVIDER>` | `openai-responses`, `openai-chat`, `anthropic`, or one a plugin adds. Without `--model`, the provider's default model is used. |
| `--api-base <API_BASE>` | API base URL, for example `https://openrouter.ai/api/v1` with `--provider openai-chat`. |
| `--api-key-env <API_KEY_ENV>` | Environment variable that holds the API key. |
| `--effort <EFFORT>` | Reasoning effort: `low`, `medium` or `high`. |
| `-C`, `--workdir <WORKDIR>` | Working directory for commands. Default: the current directory. |
| `--max-turns <MAX_TURNS>` | Stop after this many loop iterations per run or message. |
| `--max-cost <USD>` | Stop when the accumulated cost exceeds this many US dollars. |
| `--plugin <NAME>` | Enable a compiled-in plugin. Repeatable. `leeway plugins` lists them. |
| `--no-project-files` | Leave out the project's `AGENTS.md` and project skills. |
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
| `--no-project-files` | `load_project_files: false` |

`--plugin` adds to the `plugins` list in `config.json` instead of replacing it.

## Commands

| Command | What it prints |
|---------|----------------|
| `leeway sessions [--all] [--limit N]` | Sessions started in this directory, newest first: id, status, turns, cost and title. `--all` lists every directory's sessions and shows each one's directory. `--limit` defaults to 30. |
| `leeway skills` | The skills a session started here would be told about, or, if there are none, the directories searched. |
| `leeway plugins` | The plugins compiled into this binary. |
| `leeway providers` | The registered providers and their default models. |
| `leeway config` | The settings a new session here would get, as JSON, after `config.json` and flags are applied. |

`skills`, `providers` and `config` apply the flags you pass, so `leeway --provider anthropic config` shows the
settings with that provider and its default model, and `leeway --plugin example skills` includes the skills the
example plugin adds.

## Interactive mode

`leeway` with no `-p` prints the model, provider, session id and working directory, then waits for a message.

| Input | What it does |
|-------|--------------|
| a message | Sent to the model; the loop runs until the model replies without calling a tool. |
| `/status` | The meter: turn, context size, tokens, cost and elapsed time. |
| `/context` | The path of the session's editable `transcript.json`. |
| `/help` | The list of commands. |
| `/exit`, `/quit`, Ctrl-D | Quit. |
| Ctrl-C | Stop the current turn. Press it again to quit. |

The model's replies are printed on stdout. Each tool call is shown on stderr as a `•` line with the command's
description (or the command), followed by up to six lines of its output; the full output is kept in the session's
`log/outputs/`.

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
| `OPENAI_API_KEY`, `ANTHROPIC_API_KEY` | Default key variables (see [Providers](providers.md)). |
| `HTTPS_PROXY`, `HTTP_PROXY`, `ALL_PROXY`, `NO_PROXY` | Proxy for API requests. |

Commands the model runs get `LEEWAY_SESSION`, the path of the session directory.
