# Desktop app

`apps/desktop` is a [Tauri 2](https://tauri.app) app that runs the same agent in a window. It links `leeway-core`
and `leeway-providers` directly, and its sessions are ordinary sessions under `~/.leeway/sessions/`, so the CLI can
resume a session started in the app (`leeway --resume <id>`) and the other way round.

The window is plain HTML, CSS and JavaScript in `apps/desktop/ui`, built into the binary. No Node.js is needed.

## What it does

- **Chat:** one view per session. Each tool call is shown as a card with the command, then its output when it
  finishes, and the meter line (turn, context, tokens, cost, time) updates after every model turn.
- **Sessions:** start a new session in a folder you pick, or resume one from the list of earlier sessions (this
  folder's, or every folder's).
- **Settings:** provider, model, API key, API base URL, key variable, reasoning effort, a cost limit and the
  compiled-in plugins.
- **Stop:** interrupts the current turn, the way Ctrl-C does in the CLI.
- **Approval:** an optional "Ask before each tool call runs" switch holds every tool call until you press Allow or
  Decline.

Output arrives turn by turn: each reply, tool call and tool result appears as soon as the loop produces it. The
providers don't stream tokens yet, so a reply appears whole.

## Build and run

The app is a workspace member, but it needs a system webview, so a plain `cargo build` or `cargo test` at the root
leaves it out. Build it by name:

```sh
cargo run -p leeway-desktop                     # debug build, opens the window
cargo build --release -p leeway-desktop         # binary: target/release/leeway-desktop
cargo test -p leeway-desktop                    # the app's own tests
```

Install what Tauri needs on your system first ([full list](https://tauri.app/start/prerequisites/)):

- **Linux (Debian or Ubuntu):**

  ```sh
  sudo apt install libwebkit2gtk-4.1-dev build-essential curl wget file libxdo-dev libssl-dev \
                   libayatana-appindicator3-dev librsvg2-dev
  ```

- **macOS:** the Xcode command line tools (`xcode-select --install`).
- **Windows:** the WebView2 runtime (preinstalled on Windows 11) and the MSVC build tools.

## Installers

To make installers, install the Tauri CLI and bundle from the app's directory:

```sh
cargo install tauri-cli --version "^2" --locked
cd apps/desktop && cargo tauri build
```

This builds every format the platform supports (`.deb`, `.rpm` and AppImage on Linux, `.app` and `.dmg` on macOS,
`.msi` on Windows) under `target/release/bundle/`. For one format, pass `--bundles`, for example
`cargo tauri build --bundles deb`.

## macOS

A Mac build needs a Mac (Apple's SDK is only licensed for Apple hardware), either your own or a macOS runner.

### On your Mac

macOS 11 or newer:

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

### On GitHub

`.github/workflows/desktop-macos.yml` builds the same universal `.dmg` on a macOS runner. It runs when you start it
from the Actions tab, when you push a `v*` tag, and on pull requests that change the app, the crates, the plugins or
the workflow. Download the `Leeway-macos-universal` artifact from the run. See [Development](development.md#macos-build-workflow).

### First launch

The app is ad-hoc signed, not signed with an Apple Developer ID or notarized, so Gatekeeper blocks the first launch
of a copy that was downloaded (a build you made on your own Mac opens normally). After dragging Leeway to
Applications, either open it once, then go to System Settings > Privacy & Security and press "Open Anyway", or
clear the download flag in Terminal:

```sh
xattr -dr com.apple.quarantine /Applications/Leeway.app
```

To ship builds that open without this, sign with a Developer ID and notarize; the workflow file lists the secrets
Tauri reads for that.

### Keys and PATH on macOS

An app opened from Finder doesn't see variables set in your shell profile, so an `OPENAI_API_KEY` exported in
`~/.zshrc` is not picked up: save the key in Settings instead. The app does take `PATH` from your login shell at
startup, so the agent's bash finds Homebrew and other tools the way your terminal does.

## Settings and keys

Settings made in the app are kept in `~/.leeway/desktop.json` and apply to new sessions, on top of
`~/.leeway/config.json`, the way flags do in the CLI. A resumed session keeps the settings it was started with.

An API key entered in the app is saved in `~/.leeway/desktop-keys.json`, readable only by your user, under the name
of the variable it stands for (`OPENAI_API_KEY`, `ANTHROPIC_API_KEY`, or the one set in "Key variable"). The app
hands keys to the providers in memory and never puts them in the environment, so commands the model runs can't
read them. A key already set in the environment works too, and the Settings panel says where each key comes from.

## How it's built

| File | Role |
|------|------|
| `src/main.rs` | Tauri commands the window calls (sessions, settings, send, stop, approval) and the plugin `catalog()` |
| `src/worker.rs` | One thread per open session that owns the `Agent` and sends its events to the window |
| `src/history.rs` | Turns a saved transcript into chat entries when a session is resumed |
| `src/settings.rs` | `desktop.json` and `desktop-keys.json` |
| `src/shellpath.rs` | On macOS, reads `PATH` from the login shell at startup |
| `ui/` | The window: `index.html`, `style.css`, `app.js` |
| `tauri.conf.json` | Window, security policy and bundle settings |

The app registers its own `Hook` (the same extension point plugins use) to report the meter and to hold tool calls
for approval. To offer another compiled-in plugin in the app, add it to `catalog()` in `apps/desktop/src/main.rs`
and as a dependency in `apps/desktop/Cargo.toml`, as for the CLI. See [Extending](extending.md).
