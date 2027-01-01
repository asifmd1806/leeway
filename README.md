# Leeway

**An agent harness that gives the model room to work: bots that run your errands and hand each other work, plus code,
research and security projects, on your own computer or your own servers, with any model.**

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/bots-together-dark.png">
  <img alt="Chief of staff asked Pricing scout and Inbox helper for work; Pricing scout's answer is open beside the chat" src="docs/images/bots-together-light.png">
</picture>

## Bots that work together

A bot is one place you talk to for one ongoing job: watching competitor prices, sorting your inbox, keeping a reading
list. Each has its own chat, memory, routines and files, on this computer or on a server.

Your **primary bot** is your chief of staff. Tell it what you need and it does its own part and asks the other bots
for the rest. Above, Chief of staff asked Pricing scout for the latest prices and Inbox helper for the related mail,
then wrote the summary from their reports. Each request runs as the other bot, with its own memory and limits, and its
answer comes back as a report in the asking bot's chat. Bots on different computers send each other work the same way.

Bots talk the way people do: a sentence or two, the answer first. Longer work goes to background tasks that report
back.

## Everything a bot keeps

<table>
  <tr>
    <td width="50%"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/bot-tasks-dark.png"><img alt="Pricing scout's open tasks, the first one asked by Chief of staff" src="docs/images/bot-tasks-light.png"></picture></td>
    <td width="50%"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/bot-routines-dark.png"><img alt="Pricing scout's routines with when each runs next" src="docs/images/bot-routines-light.png"></picture></td>
  </tr>
  <tr>
    <td><b>Tasks.</b> What the bot is working on, what other bots asked it, and what you added.</td>
    <td><b>Routines.</b> Work on a schedule, such as a daily price check. The bot suggests them; you add them.</td>
  </tr>
  <tr>
    <td><picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/bot-memory-dark.png"><img alt="Pricing scout's memory, with its price table open" src="docs/images/bot-memory-light.png"></picture></td>
    <td><picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/bot-artifacts-dark.png"><img alt="Pricing scout's artifacts: a price chart, a comparison and digests" src="docs/images/bot-artifacts-light.png"></picture></td>
  </tr>
  <tr>
    <td><b>Memory.</b> Your rules and the facts it needs, in plain files it reads every time. Tell it to forget and it does.</td>
    <td><b>Artifacts.</b> Charts, digests and pages from its chat, tasks and routine runs.</td>
  </tr>
</table>

Every routine run is kept with its report, so you can see what the bot found each morning:

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/routine-runs-dark.png">
  <img alt="The Daily Globex check routine and its last five runs" src="docs/images/routine-runs-light.png">
</picture>

## Talk to it

Press the pill at the top of the window, or ⇧⌘L (Ctrl+Shift+L) from any app, and talk to your primary bot. You see
your words as they're heard, the bot answers out loud, and every turn lands in the same chat you type in. It runs on a
speech-to-speech model from the providers you added: OpenAI's Realtime models or Google's Gemini Live models.

<p align="center">
  <img alt="Asking Chief of staff out loud to have Inbox helper draft a note, and its spoken reply" src="docs/images/voice.gif" width="600">
</p>

With Leeway in the background, the panel opens at the top of the screen instead: as a notch over the menu bar on a
Mac, or a floating panel elsewhere.

## Why Leeway

Most agent harnesses are bloated with restrictions. They wrap the model in a fixed workflow and a long prompt of
rules, hand it a narrow set of tools, and summarise its context away behind its back. Leeway trusts a capable model to
decide how to work.

- **No fixed workflow.** The core gives the model one tool, `bash`, and a short prompt that describes its situation.
- **The model owns its context.** The transcript is a file it can edit; nothing is compacted unless you turn it on.
- **You set the limits.** A sandbox, approvals for destructive steps, spend caps and hooks, each set the way you want.
- **Any model, your machines.** OpenAI, Anthropic, Bedrock, Vertex AI, Azure OpenAI, OpenRouter, Ollama, or your
  ChatGPT plan. Bots and direct remote Project workflows can run over SSH; new Spaces currently use a local machine.
- **Extend anything.** MCP servers, plugin folders, plugins installed from marketplaces, or your own tools in Rust.

## Spaces and workbenches

A human-owned Space has a stable primary conversation, ordinary sessions, and can choose a **workbench** with its own tools and panels. Bots remain independent:

- **Dev:** the agent works in your repository; review its changes side by side and comment on lines.
- **Research:** search and read papers, track experiments, and write LaTeX papers.
- **Security:** keep the engagement, assessments and findings as Markdown files, and write reports. Calls to targets
  the engagement lists as out of scope are stopped.

Every chat can hand work to threads, run on a schedule, open pages in your browser, keep artifacts and undo any
message with its file changes.

Run it as the **desktop app** (Linux, macOS, Windows), the same app in your **browser** with `leeway serve`, the
**terminal** with `leeway` (or `leeway -p` for scripts), or inside your **editor** through the Agent Client Protocol.

## Get it

Installers for Linux, macOS and Windows, and the `leeway` program on its own, are on the
[Releases](https://github.com/asifmd1806/leeway/releases) page. Each release's notes say whether its Mac build is
notarized; if it isn't, open it once as [First launch](docs/desktop.md#first-launch) shows. To build from source, see [Getting started](docs/getting-started.md)
for the `leeway` program and [Build and run](docs/desktop.md#build-and-run) for the desktop app.

## Learn more

- [Spaces](docs/spaces-foundation.md): independent machine-bound workspaces and Primary conversations.
- [Bots](docs/bots.md): working together, tasks, routines, memory and talking to a bot.
- [Documentation](docs/README.md): every page, for people using Leeway and for people building on it.
- [Getting started](docs/getting-started.md), [Desktop and web apps](docs/desktop.md),
  [Workbenches](docs/workbenches.md), [Providers](docs/providers.md).
- [Architecture](docs/architecture.md): how it's designed, and the crates in this repository.
- [Security](docs/security.md): what Leeway does and does not protect against. Run it in a container or VM when the
  task or the repository is not trusted.

## License

MIT. See [LICENSE](LICENSE) and [NOTICE](NOTICE).
