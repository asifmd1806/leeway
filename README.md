# Leeway

An agent harness, in Rust, that leaves the decisions to the model.

Leeway gives a model one tool (`bash`), a short prompt that describes its situation instead of prescribing a
workflow, and a transcript it is allowed to edit. After every turn it adds one status line with the turn count,
context size, tokens and cost, so the model can see what it is spending. By default there is no automatic
compaction: when the context gets long, the model decides what to drop by editing its own transcript. Compaction is
there if you turn it on.

Everything else is an extension point. Tools, providers, hooks, skill sources, context managers, environments and
evaluators are Rust traits, and a plugin can register any of them. Plugin folders and MCP servers add tools at run
time, with no rebuild, and plugins made for Claude Code, Codex and OpenCode install from their marketplaces.

- **Terminal:** `leeway`, a full-screen view with streaming replies, or headless (`-p`) with JSON output for scripts.
- **Desktop and web apps:** a Tauri window, or the same window in your browser with `leeway serve`.
- **Editors:** `leeway acp` speaks the Agent Client Protocol.
- **Providers:** OpenAI Responses, any Chat Completions API (OpenRouter, Ollama and others), Anthropic Messages,
  Amazon Bedrock, Google Vertex AI and Azure OpenAI, signed in with your cloud account, and your ChatGPT plan through
  `leeway login`.
- **Undo:** take back a message and the file changes the agent made after it.
- **Sessions on disk:** every session is a plain directory you can read, edit and resume.

## Quick start

Requires Rust 1.87 or newer, and `bash` on the machine that runs the agent.

```sh
cargo build --release                  # binary: target/release/leeway
export OPENAI_API_KEY=...
target/release/leeway                  # interactive
target/release/leeway -p "Find the slowest test in this repo and explain why"   # headless
```

To use Claude instead, set `ANTHROPIC_API_KEY` and add `--provider anthropic`. To use your ChatGPT plan, run
`leeway login` and add `--provider chatgpt`. `leeway serve` opens the web app; the desktop app is built on its own:
see [Desktop and web apps](docs/desktop.md).

## Documentation

| Page | What it covers |
|------|----------------|
| [Getting started](docs/getting-started.md) | Install, build, first run, resuming a session |
| [CLI reference](docs/cli.md) | Every flag and subcommand, interactive commands, JSON output, exit codes |
| [Providers](docs/providers.md) | Built-in providers and services, your own providers, model lists, API keys, ChatGPT and cloud sign-in |
| [Subagents](docs/subagents.md) | Handing jobs to a fresh session on a fast, standard or deep thinking model |
| [Configuration](docs/configuration.md) | `config.json` keys, MCP servers, compaction, the shell environment, hooks, skills |
| [Sessions](docs/sessions.md) | What a session directory holds, the editable transcript, undo, logs and results |
| [Desktop and web apps](docs/desktop.md) | The Tauri app on Linux, macOS and Windows, `leeway serve`, settings and keys |
| [Plugins from other harnesses](docs/plugins.md) | Marketplaces, and Claude Code, Codex, OpenCode and Agent Plugins plugins |
| [Extending](docs/extending.md) | Plugin folders, MCP servers, and every extension trait, with examples |
| [Architecture](docs/architecture.md) | Crates, the agent loop, the registry and how the parts fit |
| [Development](docs/development.md) | Building, testing, and automatic builds and releases |
| [Security](docs/security.md) | What Leeway does and does not protect against |

## Repository layout

```
crates/leeway-core        the agent loop, sessions, config, undo, plugin folders and every extension trait
crates/leeway-providers   OpenAI, Anthropic, ChatGPT sign-in, Bedrock, Vertex AI and Azure OpenAI
crates/leeway-mcp         the MCP client
crates/leeway-market      plugin marketplaces, and Claude Code, Codex and OpenCode plugins
crates/leeway-workbench   the workbench interface: the trait each workbench implements, its views, installing
crates/leeway-workbench-shared  views workbenches share, such as the Files view's backend
workbenches/dev, research, studio  the workbenches that ship with Leeway, each a crate
crates/leeway-studio      the Studio workbench's video engine, over Cutlass's code
vendor/cutlass            Cutlass's video engine crates (MIT OR Apache-2.0), in a workspace of their own
crates/leeway-app         the backend of the desktop and web apps, and the local web server
crates/leeway-cli         the `leeway` binary
plugins/                  leeway-plugin-example, which uses every extension point
apps/desktop              the Tauri desktop app (leeway-desktop)
docs/                     the documentation above
```

## Security

There is no sandbox. Commands run with your user's permissions in the working directory. Run Leeway in a container
or VM when the task or the repository is not trusted. See [Security](docs/security.md).

## License

MIT. See [LICENSE](LICENSE) and [NOTICE](NOTICE) for attribution.
