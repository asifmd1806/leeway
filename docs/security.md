# Security

Leeway runs whatever commands the model decides to run. Read this before pointing it at anything you care about.

## What Leeway does not do

- **No sandbox unless it's on.** With the [sandbox](#the-sandbox) off, commands run with your user's permissions, in
  the working directory, through `bash -lc`. They can read and change anything your user can, and reach the network.
  It is off by default; turn it on in Settings › Sandbox or in `config.json`. An install that already saved a
  setting keeps it.
- **No command filtering by default.** Nothing checks a command before it runs unless you add a hook.

Run Leeway in a container or VM when the task, the repository or the files the model will read are not trusted. A
repository's `AGENTS.md`, skills and file contents all reach the model, and any of them can try to steer it.

## What you can do

- **Block commands with a hook.** A `pre_tool` [command hook](configuration.md#command-hooks) sees every tool call
  before it runs and can block it, with a reason the model is shown. A plugin can do the same in Rust with a
  [`Hook`](extending.md#hook).
- **Approve calls.** In the [desktop or web app](desktop.md), Auto-approve (the default) asks you only before
  destructive steps: deleting or discarding something, rewriting git history, stopping programs, wiping data, or a
  step that can't be taken back. Ask every time asks before every change. Commands are read for destructive words
  first, and anything they don't settle gets a short model check; both are a judgement, not a guarantee, so use Ask or a container for anything you can't afford. Or run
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
- **Read a plugin's hooks.** A plugin's hooks run in new sessions once it is installed; Stop hooks (or `leeway
  plugin hooks NAME --deny`) turns them off, and they stay off across updates (see
  [Plugins and marketplaces](plugins.md#hooks)). Its skills, commands and MCP servers do reach new sessions, and
  an MCP server is a program that runs when the session starts, so install from marketplaces you trust.
- **Leave out project files.** `--no-project-files` keeps a repository's `AGENTS.md`, skills and plugin folders out.
  Plugin folders and MCP servers run programs; enable only those you trust.
- **Review afterwards.** `log/journal.jsonl` records every model call and tool call, and `log/outputs/` keeps every
  command's full output (see [Sessions](sessions.md)).

## The sandbox

With the sandbox on (Settings › Sandbox, or `"sandbox"` in `config.json`: see
[Configuration](configuration.md#sandbox)), the programs the model starts run inside one: bash commands, plugin
command tools and the Dev workbench's test runner. On macOS it is Seatbelt (`sandbox-exec`); on Linux it is
[bubblewrap](https://github.com/containers/bubblewrap) (`bwrap`), which you may need to install (`apt install
bubblewrap`, `dnf install bubblewrap`, `pacman -S bubblewrap`). Windows has none yet; run Leeway in WSL for one.
`leeway sandbox` shows whether it can start, the policy in force and a quick check that it holds.

- **Files.** Commands can read everything your user can except the hidden secrets (`~/.ssh`, cloud and registry
  credentials, Leeway's saved keys and sign-ins), which read as empty or missing. They can change only the folders
  the policy lists: in the Workspace preset, the working folder, the project's source folders, the session's
  temporary folder (`$TMPDIR`), the system's temporary folder, package caches and the memory folder. Inside those,
  git hooks and `.git/config`, `.leeway`, Leeway's own folder and your shell's startup files stay read-only.
- **Network.** Off, Allowed sites, or On. Off (the Read-only preset) cuts commands off from the internet and your
  local network; they can still reach the session's MCP code-mode endpoint. Allowed sites lets commands reach only
  the sites you list, over HTTP and HTTPS: each command gets a small proxy on this computer (through `HTTPS_PROXY`
  and friends) that refuses every other host, and the operating system keeps the command from reaching anything but
  that proxy, so ssh and programs that ignore the proxy variables reach nothing. `github.com` allows that host;
  `*.github.com` allows any host under it. A site that points to this computer or your local network is refused
  unless the list names it exactly. On Linux, Leeway's own program runs first inside the command's network
  namespace to carry its connections out to the proxy. An entry can also be an IPv4 range (`10.20.0.0/24`), and an
  entry starting with `!` keeps out what it covers whatever else is listed. A project can set its own network on its
  page's **Network** row, in place of the one in Settings, and a workbench can narrow it further (the Security
  workbench keeps commands to the engagement's in-scope targets).
- **Environment.** In the sandbox, commands don't get variables whose names hold `KEY`, `SECRET`, `TOKEN` or
  `PASSWORD`, unless `shell_environment_policy` says otherwise.
- **Blocked commands.** When the sandbox stops a write or a network call, the command's output ends with
  `[sandbox] blocked:` lines saying what was stopped, the app marks the call "blocked by the sandbox", and the
  session's journal records a `sandbox_blocked` event.
- **Leaving it.** The model can ask to run one command outside the sandbox (`outside_sandbox: true`). You are asked
  every time, in any permission mode but Approve all, which never lets a command out; with nobody to ask (the CLI,
  scheduled runs) the command is refused. Set "Leaving the sandbox" to Never to refuse every such request. With the
  sandbox off, or set to Never, the model isn't offered `outside_sandbox` at all, so it just runs commands under your
  permission mode and never asks about the sandbox; turning it off mid-chat tells the chat the same.
- **When it can't start.** With the sandbox on but nothing here to enforce it, the app asks once per session whether
  to run commands without it; Approve all, the CLI and scheduled runs refuse them. "If it can't start" set to Don't run
  commands refuses them everywhere.

What it doesn't cover: MCP servers and hooks (programs Leeway starts itself, not the model), the terminal you type
in, and what a command can read (everything but the secrets). Treat it as a guard against mistakes and a check on
a model that goes astray, not as a wall around hostile code: for that, use a container or a VM.

## Where keys are kept

API keys saved in Leeway (in the app's Settings, or with `leeway secrets set NAME`), the ChatGPT sign-in and MCP
server sign-ins are kept encrypted (AES-256-GCM) in `~/.leeway/desktop-keys.json`, `~/.leeway/auth/chatgpt.json` and
`~/.leeway/auth/mcp.json`, each readable only by your user. The key that encrypts them is kept in one of:

- **keychain** (the default where there is one): the macOS Keychain, the Windows Credential Manager, or the Secret
  Service keyring on Linux.
- **passphrase**: derived with Argon2id from a passphrase typed at a terminal or set in `LEEWAY_VAULT_PASSPHRASE`.
- **file**: `~/.leeway/vault.key`, readable only by your user; for computers with no keychain and no one to type a
  passphrase. Anyone who can read your files can read the keys.

`LEEWAY_VAULT_KEY` (64 hex digits, or base64 of 32 bytes) overrides all three, for containers and CI. `leeway secrets
status` says which is in use, `leeway secrets use keychain|passphrase|file` moves the key (the files are encrypted
again with a new one), and `leeway secrets reset` removes everything when the key is lost. Files saved by older
versions in plain text are encrypted the first time Leeway starts.

A key saved in Leeway wins over an environment variable of the same name; a provider or MCP server set up to read a
variable reads the saved key first, then the environment. The app and CLI hand keys to the providers in memory and
never put them in the environment, and the sandbox keeps commands away from these files and `vault.key`.
On an SSH host, the app's connection reaches Leeway's host daemon through a socket in `~/.leeway/run/` that only
your user can open; the daemon also checks that each connection comes from your user. Nothing listens on the network.

`leeway logout` revokes the ChatGPT sign-in and `leeway mcp logout NAME` an MCP server's; each MCP token is sent only
to the server it was issued for. The cloud providers keep nothing: they ask the cloud's own tools for short-lived
credentials.

## MCP code mode

In [code mode](configuration.md#code-mode), each session serves its MCP tools on `127.0.0.1` at a random port, for
the `mcp` command. Every request needs the session's random key (`LEEWAY_MCP_TOKEN`, handed only to the commands the
session runs); requests from a browser page, or naming another host, are refused. Any program the session runs can
call every MCP tool the session has, and a hook or the approval prompt sees the bash command, not each MCP call. The
endpoint and the `mcp` script's folder go away when the session ends.

## The web app

`leeway serve` listens on `127.0.0.1` unless `--listen` names a Tailscale or Cloudflare Mesh address, and refuses
any other address, since it speaks plain HTTP. Every request needs the key in the address it prints, kept in
`~/.leeway/web-key` (readable by you only), or the cookie of a browser that signed in with it. The cookie is
`HttpOnly` and `SameSite=Strict`, sent over HTTPS only when the page came over HTTPS, and works only beside a request
header that pages of other sites can't send; the server keeps a hash of each browser's secret in
`~/.leeway/web-devices.json`, never the secret. Wrong keys are slowed down. Settings > Web app signs browsers out, and
`--new-key` replaces the key and signs out every browser. It refuses requests whose `Host` or `Origin`
names another site, apart from the names `--allow-host` adds for a proxy such as `tailscale serve` or a Cloudflare
tunnel. Anyone with the address can run commands as you, so don't share it. A Cloudflare tunnel's name is reachable
from the internet: put a Cloudflare Access policy in front of it.
