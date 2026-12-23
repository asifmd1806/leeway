# Development

## Build and test

```sh
(cd apps/desktop/ui && npm ci && npm run build)   # the window's front end, embedded by leeway serve and the app
cargo build                          # library, providers, CLI and workbenches
cargo test                           # their unit and integration tests, no network needed
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt                            # format the Rust code (rustfmt.toml)
cargo build -p leeway-desktop        # the desktop app (needs the system packages in docs/desktop.md)
cargo test -p leeway-desktop         # the desktop app's own tests
cargo test -p leeway-studio          # Studio's video engine, over Cutlass's code in vendor/cutlass
cargo test -p leeway-workbench-studio  # the Studio workbench's tools
```

The workspace's default members leave out `apps/desktop`, because it needs a system webview, so `cargo build` and
`cargo test` at the root work on a machine without one. `--workspace` includes it.

They leave out `crates/leeway-studio` too. It compiles Cutlass's video engine from `vendor/cutlass`, about a million
lines of Rust, so it takes much longer. `vendor/cutlass` is a workspace of its own and keeps Cutlass's code as it
was taken; see its `NOTICE.md`. Don't reformat it. `workbenches/studio` is left out for the same reason, and
`leeway-app` builds it in only with its `studio` feature. The desktop app and the `leeway` program (and so SSH hosts
and `leeway serve`) turn that on; `cargo build -p leeway-cli --no-default-features` builds the program without Studio.

The front end in `apps/desktop/ui` needs Node.js 22 or newer. Without a build there, `cargo build` still works and
prints a warning, and `leeway serve` shows a page that says to build it; the desktop app needs the build. `npm run
build` type-checks (`tsc`) before it bundles, and `npm run typecheck` does only that. `npm run lint` checks the code
with Biome, by the lint and formatting rules in `biome.jsonc`, and `npm run format` formats it.

`npm test` runs `apps/desktop/ui/tests/*.test.mjs` with Node's test runner. `tests/support/setup.mjs` lets a test
import the window's code (`@/` paths and imports without `.ts`) and stands in for the desktop app; the backend's
commands go to `tests/support/backend.mjs`, where `backend.answer(cmd, value)` sets what a command answers and
`backend.sent(cmd)` lists what the window sent it.

Two integration tests in `crates/leeway-core/tests/agent_loop.rs` run `python3` inside the commands they script,
so `cargo test` expects `python3` on the `PATH`.

Clippy's rules for every crate are in `[workspace.lints]` in the root `Cargo.toml`, and `scripts/pr-check.sh` treats
any warning as an error. `unwrap()` is one of them outside tests: return an error instead, or use `expect` with the
reason when a value can't fail. A new crate takes the rules in with this in its `Cargo.toml`:

```toml
[lints]
workspace = true
```

## Testing without a model

`leeway_core::testing::ScriptedProvider` replays scripted replies and records every request it was sent, so the
whole loop (tool calls, hooks, transcript edits, interrupts, resuming) is tested without a network or an API key.
`crates/leeway-core/tests/agent_loop.rs` shows how. The providers' request and response conversions are pure
functions with their own unit tests.

## Where things are

| Change | Where |
|--------|-------|
| The agent loop, limits, retries, transcript edits | `crates/leeway-core/src/agent.rs` |
| A tool call's run, permissions, hooks, context keeping, rewind, spend and voice in the loop | `crates/leeway-core/src/agent/` |
| The system prompt, the notes added to a conversation, helper-call prompts and tool descriptions | `prompts/` (see its README) |
| Settings and their defaults | `crates/leeway-core/src/config.rs` |
| The session directory | `crates/leeway-core/src/session.rs` |
| The `bash` tool | `crates/leeway-core/src/bash.rs` |
| Command hooks | `crates/leeway-core/src/hooks.rs` |
| Skills and `AGENTS.md` discovery | `crates/leeway-core/src/skills.rs`, `agent.rs` |
| Prices and the meter line | `crates/leeway-core/src/meter.rs` |
| A provider's wire format | `crates/leeway-providers/src/{responses,chat,anthropic,bedrock,vertex,azure,chatgpt}.rs` |
| Cloud sign-in | `crates/leeway-providers/src/cloud.rs` |
| Undo and compaction | `crates/leeway-core/src/{undo,compaction}.rs` |
| Plugin folders | `crates/leeway-core/src/manifest.rs` |
| Workbenches: the trait, views and installing | `crates/leeway-workbench` |
| The Dev and Research workbenches | `workbenches/dev`, `workbenches/research` |
| MCP client | `crates/leeway-mcp` |
| CLI flags and output | `crates/leeway-cli/src/main.rs`, the full-screen view in `tui.rs`, ACP in `acp.rs` |
| The desktop and web apps | `crates/leeway-app` and `apps/desktop` (see [Desktop and web apps](desktop.md#how-its-built)) |

When you add a setting, flag or command, update [Configuration](configuration.md) or the
[CLI reference](cli.md) in the same change.

## Before opening a pull request

Run the release build's checks on your machine before you open a pull request:

```sh
scripts/pr-check.sh             # what this branch changes, compared with origin/main
scripts/pr-check.sh --full      # everything, as the release does
scripts/pr-check.sh --base REF  # compare with REF instead
scripts/pr-check.sh --strict    # also fail when a check the change needs can't run on this machine
```

It looks at what the branch changes, committed or not, and runs each check only when the change can affect it.
`scripts/pr_scope.py` decides and prints its answer first; a change to the root `Cargo.toml`, `Cargo.lock`, the
workflows or the check itself runs everything, and a change only to `docs/` or the README runs nothing.

| Check | Runs | When |
|-------|------|------|
| Formatting | `cargo fmt --check`, by the rules in `rustfmt.toml` | always |
| Front end | `npm ci`, `npm run build` (type check and bundle), `npm run lint` (Biome's lint and formatting), `npm test` in `apps/desktop/ui` | the front end changed (the build also runs for any Rust change, since the app embeds it) |
| `Cargo.lock` | `cargo metadata --locked`, as the release's `--locked` builds need | any Rust changed |
| Rust lint | `cargo clippy --all-targets -- -D warnings` on each changed package and every package that uses it | any Rust changed |
| Rust tests | `cargo test` on each changed package and every package that uses it | any Rust changed |
| Desktop app tests | `cargo test -p leeway-desktop` | the app is affected |
| macOS | `cargo check` of the app and the `leeway` program for the Mac's other processor | any Rust changed, on a Mac |
| Windows | `cargo check` of the app and the `leeway` program for `x86_64-pc-windows-gnu` | any Rust changed, off Windows |
| Linux command-line program | the release's static builds, `cargo zigbuild` for x86_64 and arm64 musl | a manifest, build script or `Cargo.lock` changed; off Linux, any Rust change |
| Linux installers | `tauri build --debug --bundles deb,appimage` | the app's packaging (`tauri*.json`, icons, capabilities, `Info.plist`) or dependencies changed, on Linux |

`cargo fmt` formats the Rust code by the rules in `rustfmt.toml`; `vendor/` keeps its own style and isn't
touched.

A check that needs something this machine doesn't have is listed under "not run" in the summary at the end, with
what it needs. To run them all, install once:

```sh
rustup target add x86_64-pc-windows-gnu x86_64-unknown-linux-musl aarch64-unknown-linux-musl
cargo install cargo-zigbuild --locked
python3 -m pip install ziglang       # or zig from your package manager
brew install mingw-w64               # macOS; sudo apt-get install gcc-mingw-w64-x86-64 on Ubuntu
rustup target add x86_64-apple-darwin  # on an Apple silicon Mac (aarch64-apple-darwin on an Intel one)
```

On Linux the desktop app's tests and installers also need the system packages in
[Desktop and web apps](desktop.md). A Mac runs every check except the Linux desktop app and its installers; Linux
runs every check except macOS.

## Builds and releases

`.github/workflows/desktop-release.yml` builds the desktop app and publishes a GitHub Release with the installers.

**When it runs**

- On every push to `main`, so each merged pull request is released. A push that changes only docs, the README,
  `LICENSE`, `NOTICE`, `.gitignore`, the pull request template or `scripts/` isn't released; the list is
  `on.push.paths-ignore` in the workflow. To merge without a release, put `[skip ci]` in the merge commit's message.
- By hand, from the repository's Actions tab ("Run workflow"). Run on `main`, it builds and releases; run on another
  branch, it only builds, and the installers are attached to the run as artifacts.

One run goes at a time on a branch. A merge that lands while a run is going waits for it; if several merges wait, only
the newest runs and the ones in between are skipped, so its release holds all of them.

**What it does**

1. Builds the front end (`npm ci` and `npm run build` in `apps/desktop/ui`, Node 22), then runs the tests (`cargo test`
   and `cargo test -p leeway-desktop`) on Linux.
2. Builds the installers at once on separate runners:
   - Linux (Ubuntu 22.04): `.deb` and AppImage;
   - macOS: the app and the `leeway` program are each compiled for Apple silicon and for Intel in four parallel jobs,
     then joined with `lipo` into one universal `.dmg` and one universal `leeway` archive, checked to hold both
     architectures;
   - Windows: `.msi` and a setup `.exe` (NSIS).
3. Publishes a release named `Leeway <version>` with every installer attached and notes generated from the commits
   since the last release. Releases are on the repository's Releases page.

**Versions**

Each release is `vMAJOR.MINOR.N`. `MAJOR` and `MINOR` come from `version` in `apps/desktop/tauri.conf.json`, and `N`
is the workflow's run number, so every release gets a new, higher version, and the installers inside carry it too
(for example `Leeway_0.1.12_amd64.deb`). The patch number in `tauri.conf.json` is ignored. For a bigger step, bump
`MAJOR` or `MINOR` in `tauri.conf.json` and in `[workspace.package]` in the root `Cargo.toml`, keeping the two the
same.

A release is never overwritten. If the tag already exists, for example when you re-run a run that finished, the
workflow stops with an error and leaves the release alone; start a new run instead. Re-running a run that failed
before it released is fine.

**Signing**

The macOS app and command-line program are signed with the Developer ID in the repository's Apple secrets, and the
app is notarized when the Apple Account secrets are set too; the top of the workflow file lists them. Without the
certificate secrets, both are ad-hoc signed, as before (see [First launch](desktop.md#first-launch)). The
`macos-universal` job reports which it managed (`adhoc`, `developer-id` or `notarized`), and the release notes say
so. The Windows installers are unsigned, so Windows SmartScreen may warn.

**Updates from inside the app**

Installed apps update themselves from **Settings** (see [Updating the app](desktop.md#updating-the-app)) when the
release carries `latest.json` and signed update files. The workflow makes them when the repository has an update key:

```sh
npx @tauri-apps/cli signer generate -w ~/.tauri/leeway.key
```

Then, in the repository's **Settings > Secrets and variables > Actions**, add:

- secret `TAURI_SIGNING_PRIVATE_KEY`: the contents of `~/.tauri/leeway.key`;
- secret `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`: the password you gave it;
- variable `LEEWAY_UPDATER_PUBKEY`: the contents of `~/.tauri/leeway.key.pub`.

Keep the private key safe: installed apps only accept updates signed with it. The first release built with the key
has to be installed by hand once; every release after it can be installed from the app.

## Version numbers

The version is set once, in `[workspace.package]` in the root `Cargo.toml`, and in `apps/desktop/tauri.conf.json`
for the app's installers. Keep the two the same. Release builds take only `MAJOR.MINOR` from it (see
[Versions](#builds-and-releases) above).
