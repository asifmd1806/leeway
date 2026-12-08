# Getting started

This page takes you from a fresh checkout to a first run, then shows how to pick up a session later.

## Requirements

- Rust 1.87 or newer ([rustup](https://rustup.rs)).
- `bash` on the machine that runs the agent. Linux and macOS work as they are.
- An API key for one of the [providers](providers.md), or a local model behind a Chat Completions API.

The desktop app needs more (a system webview); see [Desktop app](desktop.md).

## Build

```sh
git clone https://github.com/asifmd1806/leeway.git
cd leeway
cargo build --release        # binary: target/release/leeway
cargo test                   # unit and integration tests, no network needed
```

A plain `cargo build` or `cargo test` builds the library, the providers, the CLI and the example plugin. To put
`leeway` on your `PATH`, run `cargo install --path crates/leeway-cli`.

## First run

Set the key for your provider and start a session in the directory you want the agent to work in:

```sh
export OPENAI_API_KEY=...
cd ~/code/some-project
leeway
```

Type a message and press Enter. The model's replies are printed, each command it runs is shown as a `•` line with
a short preview of its output, and the session keeps going until you quit with `/exit` or Ctrl-D. Ctrl-C stops the
current turn; press it twice to quit.

For a one-off task with no prompt, use headless mode. Activity goes to stderr and the model's final summary to
stdout, so you can pipe it:

```sh
leeway -p "Find the slowest test in this repo and explain why" > answer.md
```

Add `--json` to get one JSON event per line instead (see [CLI reference](cli.md#json-output)).

To use Claude:

```sh
export ANTHROPIC_API_KEY=...
leeway --provider anthropic
```

Choosing a provider without `--model` picks that provider's default model. `leeway providers` lists them.

## Picking up where you left off

Every session is saved under `~/.leeway/sessions/`, so you can come back to it:

```sh
leeway sessions                       # sessions started in this directory
leeway sessions --all                 # every session, with its directory
leeway -c                             # continue the most recent session here
leeway --resume 20261208-0822         # resume by id; a unique prefix is enough
```

A resumed session keeps the settings it was started with; flags you pass on resume override them. See
[Sessions](sessions.md) for what a session holds.

## Next steps

- Set defaults such as the model, a cost limit or hooks in `~/.leeway/config.json`: [Configuration](configuration.md).
- Give the model project instructions with an `AGENTS.md`, or skills it can read: [Configuration](configuration.md#agentsmd-and-skills).
- Run it in a window: [Desktop app](desktop.md).
- Add your own tools or providers: [Extending](extending.md).
