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
- **Approve each call in the desktop app.** Turn on "Ask before each tool call runs" in the
  [desktop app](desktop.md) to allow or decline every call yourself.
- **Keep keys out of commands.** By default commands inherit Leeway's environment, including exported API keys.
  `shell_environment_policy` can drop them: see [The shell environment](configuration.md#the-shell-environment).
  The desktop app hands keys to the providers in memory, so commands it runs never see them. This keeps keys out of
  the model's view by accident; it does not stop a determined command from reading files your user can read.
- **Cap the spend.** `max_cost_usd` and `max_turns` stop a run that goes on too long.
- **Leave out project files.** `--no-project-files` keeps a repository's `AGENTS.md` and skills out of the context.
- **Review afterwards.** `log/journal.jsonl` records every model call and tool call, and `log/outputs/` keeps every
  command's full output (see [Sessions](sessions.md)).

## Where keys are kept

The CLI reads keys only from environment variables. The desktop app saves keys you enter in
`~/.leeway/desktop-keys.json`, readable only by your user; it does not use the system keychain.
