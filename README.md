# Leeway

An agent harness, in Rust, that leaves the decisions to the model.

Leeway gives a model one tool (bash), a short prompt that describes its situation instead of prescribing a
workflow, and a transcript it is allowed to edit. After every turn it adds one status line with the turn count,
context size, tokens and cost, so the model can see what it is spending. There is no automatic compaction: when the
context gets long, the model decides what to drop by editing `transcript.json` itself.

Everything else is an extension point. Tools, providers, hooks, skill sources, context managers, environments and
evaluators are Rust traits, and a plugin can register any of them.

## Build

```sh
cargo build --release        # binary: target/release/leeway
cargo test                   # unit and integration tests, no network needed
```

Requires Rust 1.87 or newer, and `bash` on the machine that runs the agent.

A plain `cargo build` or `cargo test` builds the library, providers, CLI and example plugin. The desktop app is a
workspace member too, but it needs a system webview, so it is built on its own (see [Desktop app](#desktop-app)).

## Desktop app

`apps/desktop` is a [Tauri 2](https://tauri.app) app that runs the same agent in a window. It links `leeway-core`
and `leeway-providers` directly, and its sessions are ordinary sessions under `~/.leeway/sessions/`, so the CLI can
resume a session started in the app (`leeway --resume <id>`) and the other way round.

What it does:

- a chat view per session, with each tool call shown as a card (the command, then its output when it finishes)
  and the meter line (turn, context, tokens, cost, time) updated after every model turn;
- new session in a folder you pick, and a list of earlier sessions (this folder, or all folders) to resume;
- a Settings panel for provider, model, API key, API base URL, key variable, reasoning effort, cost limit and the
  compiled-in plugins;
- Stop, which interrupts the current turn the same way Ctrl-C does in the CLI;
- an optional "Ask before each tool call runs" switch, which holds every tool call until you press Allow or Decline.

Output arrives turn by turn: each reply, tool call and tool result appears as soon as the loop produces it. The
providers do not stream tokens yet, so a reply appears whole.

### Build and run

Install the system packages Tauri needs ([full list](https://tauri.app/start/prerequisites/)). On Debian or Ubuntu:

```sh
sudo apt install libwebkit2gtk-4.1-dev build-essential curl wget file libxdo-dev libssl-dev \
                 libayatana-appindicator3-dev librsvg2-dev
```

macOS needs the Xcode command line tools, and Windows needs the WebView2 runtime (preinstalled on Windows 11) and
the MSVC build tools. Then, from the repository root:

```sh
cargo run -p leeway-desktop                     # debug build, opens the window
cargo build --release -p leeway-desktop         # binary: target/release/leeway-desktop
cargo test -p leeway-desktop                    # the app's own tests
```

No Node.js is needed: the window is plain HTML, CSS and JavaScript in `apps/desktop/ui`, built into the binary.
To make installers (`.deb`, `.rpm`, AppImage, `.dmg`, `.msi`), install the Tauri CLI and bundle from the app's
directory:

```sh
cargo install tauri-cli --version "^2" --locked
cd apps/desktop && cargo tauri build
```

### macOS

A Mac build needs a Mac (Apple's SDK is only licensed for Apple hardware), either your own or a macOS runner.

On your Mac (macOS 11 or newer):

```sh
xcode-select --install                                    # Apple's command line tools, once
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh   # Rust, if you don't have it
rustup target add aarch64-apple-darwin x86_64-apple-darwin
cargo install tauri-cli --version "^2" --locked

cargo run -p leeway-desktop                               # try it straight away
cd apps/desktop && cargo tauri build --target universal-apple-darwin --bundles app,dmg
open ../../target/universal-apple-darwin/release/bundle/dmg   # Leeway_0.1.0_universal.dmg is here
```

The universal build runs on Apple silicon and Intel Macs. For one architecture only, drop `--target` (or use
`aarch64-apple-darwin` or `x86_64-apple-darwin`); the output is then under `target/release/bundle/`.

On GitHub, `.github/workflows/desktop-macos.yml` builds the same universal `.dmg` on a macOS runner. Start it from
the Actions tab (or push a `v*` tag) and download the `Leeway-macos-universal` artifact from the run.

**First launch.** The app is ad-hoc signed, not signed with an Apple Developer ID or notarized, so Gatekeeper
blocks the first launch of a copy that was downloaded (a build you made on your own Mac opens normally). After
dragging Leeway to Applications, either open it once, then go to System Settings > Privacy & Security and press
"Open Anyway", or clear the download flag in Terminal:

```sh
xattr -dr com.apple.quarantine /Applications/Leeway.app
```

To ship builds that open without this, sign with a Developer ID and notarize; the workflow file says which
secrets Tauri reads for that.

An app opened from Finder does not see variables set in your shell profile, so an `OPENAI_API_KEY` exported in
`~/.zshrc` is not picked up: save the key in Settings instead. The app does take `PATH` from your login shell at
startup, so the agent's bash finds Homebrew and other tools the way your terminal does.

### Settings and keys

Settings made in the app are kept in `~/.leeway/desktop.json` and apply to new sessions, on top of
`~/.leeway/config.json`, the way flags do in the CLI. A resumed session keeps the settings it was started with.

An API key entered in the app is saved in `~/.leeway/desktop-keys.json`, readable only by your user, under the name
of the variable it stands for (`OPENAI_API_KEY`, `ANTHROPIC_API_KEY`, or the one set in "Key variable"). The app
hands keys to the providers in memory and never puts them in the environment, so commands the model runs cannot
read them. A key already set in the environment works too, and the Settings panel says where each key comes from.

The app registers its own `Hook` (the same extension point plugins use) to report the meter and to hold tool calls
for approval. To ship another compiled-in plugin in the app, add it to `catalog()` in `apps/desktop/src/main.rs`
and as a dependency in `apps/desktop/Cargo.toml`, as for the CLI.

## Quick start

```sh
export OPENAI_API_KEY=...
leeway -p "Find the slowest test in this repo and explain why"   # headless: summary on stdout
leeway                                                            # interactive
leeway -c                                                         # continue the last session here
leeway --resume 20261208-0822                                     # resume by id prefix
leeway sessions                                                   # list sessions for this directory
```

Headless runs print activity on stderr and the final summary on stdout. Add `--json` for one JSON event per line.
In interactive mode, `/status`, `/context`, `/help` and `/exit` are available, and Ctrl-C interrupts the current
turn (twice to quit).

### Providers

| `--provider`        | API                        | Key (default)       | Default model     |
|---------------------|----------------------------|---------------------|-------------------|
| `openai-responses`  | OpenAI Responses           | `OPENAI_API_KEY`    | `gpt-6-astra`     |
| `openai-chat`       | Chat Completions           | `OPENAI_API_KEY`    | `gpt-6-astra`     |
| `anthropic`         | Anthropic Messages         | `ANTHROPIC_API_KEY` | `claude-opus-5-5` |

Any Chat Completions compatible gateway works through `openai-chat`:

```sh
leeway --provider openai-chat --api-base https://openrouter.ai/api/v1 --api-key-env OPENROUTER_API_KEY \
       --model some/model -p "..."
leeway --provider openai-chat --api-base http://localhost:11434/v1 --model qwen3 -p "..."   # Ollama
```

`HTTPS_PROXY`, `HTTP_PROXY`, `ALL_PROXY` and `NO_PROXY` are honoured.

## Sessions

Each session is a directory under `~/.leeway/sessions/<id>/` (or `$LEEWAY_HOME/sessions`):

```
prompt.md            the system prompt this session uses (edit it to change the prompt)
config.json          the settings this session was started with
task.md              the first task
transcript.json      the conversation; the model may edit it, and edits are picked up at the next turn
log/journal.jsonl    every model call, tool call, retry and edit
log/outputs/         full output of every tool call
log/result.md        final status, summary and evaluations
.state/              metadata and the last transcript the API accepted
```

If an edited transcript is rejected by the API, Leeway restores the last accepted one, tells the model, and goes on.
Tool calls left without a result (after an interrupt or a crash) are closed on resume.

## Configuration

Settings are layered: built-in defaults, then `~/.leeway/config.json`, then flags. `leeway config` prints the result.

```json
{
  "model": "gpt-6-astra",
  "provider": "openai-responses",
  "reasoning_effort": "high",
  "bash_timeout_s": 120,
  "tool_output_max_chars": 40000,
  "max_turns": 1000,
  "max_cost_usd": 5.0,
  "context_window": 400000,
  "pricing_per_token": {"input": 1e-6, "cached_input": 1e-7, "output": 8e-6},
  "request_extra": {"temperature": 0.2},
  "shell_environment_policy": {"inherit": "core", "exclude": ["*_TOKEN"], "set": {"CI": "1"}},
  "plugins": ["example"],
  "hooks": {
    "pre_tool":  [{"command": "~/.leeway/hooks/check.sh", "timeout_s": 10}],
    "post_turn": ["~/.leeway/hooks/notify.sh"]
  }
}
```

Command hooks get one JSON event on stdin. A non-zero exit from a `pre_tool` hook blocks the call, and its output is
given to the model as the reason. Other hooks (`on_session_start`, `post_tool`, `post_turn`) only observe.

## Project files and skills

At the start of a session the model is shown:

- `~/.leeway/AGENTS.md` and the project's `AGENTS.md`, if present;
- the skills found in `~/.leeway/skills/`, and `.agents/skills/` or `.leeway/skills/` in the git root and the
  current directory. A skill is a directory with a `SKILL.md` whose front matter has `name` and `description`;
  the model is told where it is and reads it with bash when it needs it.

`--no-project-files` leaves out the project's `AGENTS.md` and skills.

## Extending

Leeway is a library (`leeway-core`), a set of providers (`leeway-providers`), a thin CLI (`leeway-cli`) and a
desktop app (`apps/desktop`).
To add a tool, provider, hook, skill source, context manager, environment or evaluator, implement its trait and
register it from a `Plugin`. See [docs/extending.md](docs/extending.md) and the example plugin in
[plugins/leeway-plugin-example](plugins/leeway-plugin-example), which uses every extension point:

```sh
leeway --plugin example -p "What time is it?"
leeway plugins
```

## Security

There is no sandbox. Commands run with your user's permissions in the working directory. Run Leeway in a container
or VM when the task or the repository is not trusted, and use a `pre_tool` hook for policy checks.

## License

MIT. See [LICENSE](LICENSE) and [NOTICE](NOTICE) for attribution.
