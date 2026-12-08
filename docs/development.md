# Development

## Build and test

```sh
cargo build                          # library, providers, CLI and example plugin
cargo test                           # their unit and integration tests, no network needed
cargo clippy --workspace --all-targets
cargo build -p leeway-desktop        # the desktop app (needs the system packages in docs/desktop.md)
cargo test -p leeway-desktop         # the desktop app's own tests
```

The workspace's default members leave out `apps/desktop`, because it needs a system webview, so `cargo build` and
`cargo test` at the root work on a machine without one. `--workspace` includes it.

Two integration tests in `crates/leeway-core/tests/agent_loop.rs` run `python3` inside the commands they script,
so `cargo test` expects `python3` on the `PATH`.

## Testing without a model

`leeway_core::testing::ScriptedProvider` replays scripted replies and records every request it was sent, so the
whole loop (tool calls, hooks, transcript edits, interrupts, resuming) is tested without a network or an API key.
`crates/leeway-core/tests/agent_loop.rs` shows how. The providers' request and response conversions are pure
functions with their own unit tests.

## Where things are

| Change | Where |
|--------|-------|
| The agent loop, limits, retries, transcript edits | `crates/leeway-core/src/agent.rs` |
| The default system prompt | `crates/leeway-core/src/prompt.md` |
| Settings and their defaults | `crates/leeway-core/src/config.rs` |
| The session directory | `crates/leeway-core/src/session.rs` |
| The `bash` tool | `crates/leeway-core/src/bash.rs` |
| Command hooks | `crates/leeway-core/src/hooks.rs` |
| Skills and `AGENTS.md` discovery | `crates/leeway-core/src/skills.rs`, `agent.rs` |
| Prices and the meter line | `crates/leeway-core/src/meter.rs` |
| A provider's wire format | `crates/leeway-providers/src/{responses,chat,anthropic}.rs` |
| CLI flags and output | `crates/leeway-cli/src/main.rs` |
| The desktop app | `apps/desktop` (see [Desktop app](desktop.md#how-its-built)) |

When you add a setting, flag or command, update [Configuration](configuration.md) or the
[CLI reference](cli.md) in the same change.

## macOS build workflow

`.github/workflows/desktop-macos.yml` builds the desktop app on a `macos-latest` runner. It runs:

- when started by hand from the repository's Actions tab;
- on a pushed tag that starts with `v`, such as `v0.1.0`;
- on pull requests that change `apps/desktop`, `crates`, `plugins`, `Cargo.toml`, `Cargo.lock` or the workflow.

It runs the tests, builds a universal (Apple silicon and Intel) `Leeway.app` and `.dmg` with ad-hoc signing,
checks that the binary holds both architectures, and uploads the `.dmg` as the `Leeway-macos-universal` artifact.
For Developer ID signing and notarization, add the Apple secrets listed at the top of the workflow file and pass
them to the Build step.

## Releases

The version is set once, in `[workspace.package]` in the root `Cargo.toml`, and in `apps/desktop/tauri.conf.json`
for the app's installers. Keep the two the same.
