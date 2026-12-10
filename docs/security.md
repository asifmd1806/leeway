# Security

Leeway runs whatever commands the model decides to run. Read this before pointing it at anything you care about.

## What Leeway does not do

- **No sandbox.** Commands run with your user's permissions, in the working directory, through `bash -lc`. They can
  read and change anything your user can, and reach the network.
- **No command filtering by default.** Nothing checks a command before it runs unless you add a hook.

Run Leeway in a container or VM when the task, the repository or the files the model will read are not trusted. A
repository's `AGENTS.md`, skills and file contents all reach the model, and any of them can try to steer it.

## What you can do

- **Block commands with a hook.** A `pre_tool` [command hook](configuration.md#command-hooks) sees every tool call
  before it runs and can block it, with a reason the model is shown. A plugin can do the same in Rust with a
  [`Hook`](extending.md#hook).
- **Approve calls.** In the [desktop or web app](desktop.md), Auto-approve (the default) has the model check each
  tool call against what you asked for and asks you about the risky ones, and Ask every time asks about every one. The
  model's check is a judgement, not a guarantee, so use Ask or a container for anything you can't afford. Or run
  `leeway acp` without `--allow-all` (or pick the "Ask" mode in the editor) so the editor asks, to allow or decline
  every call yourself.
- **Undo.** `/undo` (or Undo in the apps) restores the files the agent changed since your last message, from the
  session's own snapshots (see [Sessions](sessions.md#undo)). It is a convenience, not a backup: files your project
  ignores, and anything outside the working directory, are not covered.
- **Keep keys out of commands.** By default commands inherit Leeway's environment, including exported API keys.
  `shell_environment_policy` can drop them: see [The shell environment](configuration.md#the-shell-environment).
  The desktop app hands keys to the providers in memory, so commands it runs never see them. This keeps keys out of
  the model's view by accident; it does not stop a determined command from reading files your user can read.
- **Cap the spend.** `max_cost_usd` and `max_turns` stop a run that goes on too long.
- **Read a plugin's hooks before allowing them.** Installing a plugin from a marketplace copies files and runs
  nothing; its hooks stay off until you allow them, and an update that changes them turns them off again (see
  [Plugins from other harnesses](plugins.md#hooks)). Its skills, commands and MCP servers do reach new sessions, and
  an MCP server is a program that runs when the session starts, so install from marketplaces you trust.
- **Leave out project files.** `--no-project-files` keeps a repository's `AGENTS.md`, skills and plugin folders out.
  Plugin folders and MCP servers run programs; enable only those you trust.
- **Review afterwards.** `log/journal.jsonl` records every model call and tool call, and `log/outputs/` keeps every
  command's full output (see [Sessions](sessions.md)).

## Where keys are kept

The CLI reads keys only from environment variables. The desktop and web apps save keys you enter in
`~/.leeway/desktop-keys.json`, readable only by your user; they do not use the system keychain. A ChatGPT sign-in is
kept in `~/.leeway/auth/chatgpt.json`, also readable only by your user; `leeway logout` revokes it. MCP server
sign-ins are kept in `~/.leeway/auth/mcp.json`, readable only by your user, and each token is sent only to the
server it was issued for; `leeway mcp logout NAME` revokes one. `${NAME}` in an MCP server's `headers`, `env` and
`oauth` lets those secrets stay in environment variables rather than `config.json`. The cloud providers keep
nothing: they ask the cloud's own tools for short-lived credentials.

## MCP code mode

In [code mode](configuration.md#code-mode), each session serves its MCP tools on `127.0.0.1` at a random port, for
the `mcp` command. Every request needs the session's random key (`LEEWAY_MCP_TOKEN`, handed only to the commands the
session runs); requests from a browser page, or naming another host, are refused. Any program the session runs can
call every MCP tool the session has, and a hook or the approval prompt sees the bash command, not each MCP call. The
endpoint and the `mcp` script's folder go away when the session ends.

## The web app

`leeway serve` listens on `127.0.0.1` only and needs the random key in the address it prints for every request; it
refuses requests whose `Host` or `Origin` names another site. Anyone with the address can run commands as you, so
don't share it, and forward the port over SSH rather than exposing it to a network.
