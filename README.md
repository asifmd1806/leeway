# Leeway

**An agent harness that gives the model room to work: code, research and security testing, on your own computer or
your own servers, with any model.**

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/leeway-review-dark.png">
  <img alt="Leeway's desktop app: bots and projects in the sidebar, a chat in a Dev project, and the agent's changes reviewed side by side" src="docs/images/leeway-review-light.png">
</picture>

## Why Leeway

Most agent harnesses are bloated with restrictions. They wrap the model in a fixed workflow and a long prompt of
rules, hand it a narrow set of tools, and summarise its context away behind its back. The model ends up working
around the harness instead of on your problem.

Leeway takes the opposite view: a capable model should be trusted to decide how to work.

- **No fixed workflow.** The core gives the model one tool, `bash`, and a short prompt that describes its situation
  instead of prescribing steps. It plans for itself.
- **The model owns its context.** The transcript is a file it can edit. Nothing is compacted behind its back unless
  you turn compaction on.
- **It sees what it spends.** After every turn, a status line shows the turn count, context size, tokens and cost.
- **You set the limits, not the harness.** A sandbox, approval of tool calls, spend caps and command hooks are all
  there, each set the way you want it.
- **Any model, your machines.** OpenAI, Anthropic, Amazon Bedrock, Google Vertex AI, Azure OpenAI, OpenRouter, a local
  model through Ollama, or your ChatGPT plan. Sessions are plain folders on your disk, and a project can live on
  another computer over SSH, where its chats keep running when your laptop disconnects.
- **Extend anything.** Add tools with MCP servers or plugin folders, install plugins made for Claude Code, Codex and
  OpenCode, or write your own in Rust.

## Who it's for

- **Engineers** who want an agent working in their repositories and on their own servers.
- **Researchers** who find, read and write papers and run experiments.
- **Security testers** on authorised engagements, who need the agent kept inside the agreed scope.
- **Builders** who would rather extend a harness than write one from scratch.

## What you can do

Each project picks a **workbench**, a setup for one kind of work with its own panels beside the chat:

- **Dev:** the agent works in your repository; you review its changes side by side and comment on lines.
- **Research:** search and read papers (with alphaXiv), track experiments, and write LaTeX papers.
- **Security:** set the targets and rules of engagement, record findings, write reports, and look up known
  vulnerabilities. Tool calls aimed outside the scope are stopped.

In every project:

- **Threads and subagents:** hand work to background sessions that report back while you keep talking.
- **Bots:** a project with one ongoing job, its own memory and routines, on this computer or a server.
- **Schedules:** sessions that run on their own, every morning or every hour.
- **Browser:** the agent and you share a Chrome tab, live in the side panel.
- **Artifacts:** screenshots, reports and pages the agent made, kept with the chat.
- **Undo:** take back any message and the file changes that came after it.

Run it the way you like: the **desktop app** (Linux, macOS, Windows), the same app in your **browser** with
`leeway serve`, the **terminal** with `leeway` (or headless with `leeway -p` for scripts), or inside your **editor**
through the Agent Client Protocol.

## Quick start

You need Rust 1.87 or newer and Node.js 22 or newer.

```sh
git clone https://github.com/asifmd1806/leeway.git && cd leeway
(cd apps/desktop/ui && npm ci && npm run build)   # the app's window
cargo build --release -p leeway-desktop           # the desktop app: target/release/leeway-desktop
cargo build --release                             # the terminal and web app: target/release/leeway
```

Open the desktop app and add a provider in Settings, or from a terminal:

```sh
export OPENAI_API_KEY=...
target/release/leeway                  # a chat in this folder
target/release/leeway serve            # the app in your browser
```

The desktop app needs your system's webview first: see [Desktop and web apps](docs/desktop.md#build-and-run). For
Claude, a ChatGPT plan or a cloud account, see [Getting started](docs/getting-started.md).

## Where it stands

Leeway is early and changing quickly. Linux is where it is tested most; macOS and Windows build, and some parts, such
as the macOS sandbox, have had less use there. There are no prebuilt downloads yet, so build it from source.

Next up:

- The file tree, editor and change review for projects on SSH hosts.
- A catalogue to install workbenches from, and more views for workbenches to use.
- More vulnerability sources for the Security workbench.

## Learn more

- [Documentation](docs/README.md): every page, for people using Leeway and for people building on it.
- [Getting started](docs/getting-started.md), [Desktop and web apps](docs/desktop.md), [Workbenches](docs/workbenches.md),
  [Providers](docs/providers.md).
- [Architecture](docs/architecture.md): how it's designed, and the crates in this repository.
- [Security](docs/security.md): what Leeway does and does not protect against. Run it in a container or VM when the
  task or the repository is not trusted.

## License

MIT. See [LICENSE](LICENSE) and [NOTICE](NOTICE).
