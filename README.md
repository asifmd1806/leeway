# Leeway

**One app for doing real work with AI agents: code, research, security testing and video, on your own computer or
your own servers, with any model.**

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/leeway-dev-dark.png">
  <img alt="Leeway's desktop app: a chat in a Dev project, with the agent's changes open as a diff in the side panel" src="docs/images/leeway-dev-light.png">
</picture>

## Why Leeway

Agent tools today are each built for one job, tied to one company's models, and keep your work on their servers.
Moving from a coding agent to a research chat to a video editor means three tools, three bills and three places your
work lives.

Leeway is one workspace for all of it:

- **Any model.** OpenAI, Anthropic, Amazon Bedrock, Google Vertex AI, Azure OpenAI, OpenRouter, a local model through
  Ollama, or your ChatGPT plan. Pick a different model per job.
- **Your machines.** Sessions are plain folders on your disk. A project can live on another computer over SSH, such as
  a GPU box or a build server, and its chats keep running there when your laptop disconnects.
- **The model does the work.** Leeway stays out of the way: a small core, a short prompt, a transcript the model can
  edit, and a running count of what each turn costs.
- **Built to be extended.** Add tools with MCP servers or plugin folders, install plugins made for Claude Code, Codex
  and OpenCode, or write your own in Rust.

## Who it's for

- **Engineers** who want an agent working in their repositories and on their own servers.
- **Researchers** who find, read and write papers and run experiments.
- **Security testers** on authorised engagements, who need the agent kept inside the agreed scope.
- **Creators** who edit video and want an agent to do the cutting, subtitles and voice-over.
- **Builders** who would rather extend a harness than write one from scratch.

## What you can do

Each project picks a **workbench**, a setup for one kind of work with its own panels beside the chat:

- **Dev:** the agent works in your repository; you review its changes as a diff and comment on lines.
- **Research:** search and read papers (with alphaXiv), track experiments, and write LaTeX papers.
- **Security:** set the targets and rules of engagement, record findings, write reports, and look up known
  vulnerabilities. Tool calls aimed outside the scope are stopped.
- **Studio:** edit video with the agent, on a timeline, with speech, voice, image and video from the providers you
  choose.

In every project:

- **Threads and subagents:** hand work to background sessions that report back while you keep talking.
- **Bots:** a project with one ongoing job, its own memory and routines, on this computer or a server.
- **Schedules:** sessions that run on their own, every morning or every hour.
- **Browser:** the agent and you share a Chrome tab, live in the side panel.
- **Artifacts:** screenshots, recordings, reports and pages the agent made, kept with the chat.
- **Safety and cost:** undo any message and its file changes, approve risky tool calls, turn on a sandbox, and cap
  what a session may spend.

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

Leeway is early and changing quickly. Linux is where it is tested most; macOS and Windows build, and some parts (the
macOS sandbox, Studio) have had less use there. There are no prebuilt downloads yet, so build it from source.

Next up:

- Studio: playing footage the window can't (ProRes, MKV), and clip pictures and sound waves on the timeline.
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
