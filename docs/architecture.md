# Architecture

Leeway is one small loop with everything else plugged into it. This page describes the crates, the loop and the
registry. The traits themselves, with code, are in [Extending](extending.md).

## Design

- **The model decides.** The prompt describes the model's situation (its tools, its editable transcript, the meter)
  and does not prescribe a workflow. The harness doesn't plan, compact or summarise on the model's behalf unless
  you turn [compaction](configuration.md#compaction) on.
- **One tool.** The core registers only `bash`. Plugins can add or replace tools.
- **The model manages its own context.** By default there is no automatic compaction: the transcript is a file the
  model may edit. Optional compaction, or a [context manager](extending.md#context-manager), adds a policy for
  people who want one.
- **Everything is visible.** The meter line after every turn shows the model what it is spending, and the session
  directory records everything that happened (see [Sessions](sessions.md)).
- **Everything else is an extension point.** Providers, hooks, skills, environments and evaluators are traits.

## Crates

```
   leeway-cli (`leeway`: terminal UI, headless, acp, serve)     apps/desktop (leeway-desktop, Tauri)
              |            \                                        /
              |             leeway-app (the window's backend and the web server)
              |            /              |
         leeway-mcp    leeway-providers (OpenAI, Anthropic, ChatGPT, Bedrock, Vertex, Azure)    plugins/*
              \                |                                                               |
               +-------> leeway-core  <---------------------------------------------------------+
         agent loop · sessions · config · bash tool · hooks · skills · plugin folders · undo · traits · registry
```

| Crate | Path | What it holds |
|-------|------|---------------|
| `leeway-core` | `crates/leeway-core` | The `Agent` loop, `Session`, `Config`, the meter, the `bash` tool, command hooks, skill discovery, plugin folders, the project store, undo checkpoints, compaction, the memory folder (`memory`), the activity report (`activity`), review comments on diffs (`review`), every extension trait, the `Registry`, and `ScriptedProvider` for tests. No network code. |
| `leeway-providers` | `crates/leeway-providers` | The built-in providers as one plugin (`BuiltinProviders`), the cloud and ChatGPT sign-ins, the HTTP client and streaming, proxies and in-memory keys. |
| `leeway-mcp` | `crates/leeway-mcp` | The MCP client: starts or reaches servers, wraps their tools as Leeway tools, signs in to remote servers (`auth`), and serves code mode's `mcp` command (`code`). |
| `leeway-market` | `crates/leeway-market` | Plugin marketplaces and installed plugins: reads `marketplace.json` and `plugin.json`, fetches plugins (git, https, `npm pack --ignore-scripts`), keeps what is installed under `~/.leeway`, runs their command hooks, and registers each installed plugin as a `Plugin`. |
| `leeway-host` | `crates/leeway-host` | Where things run: this computer or another one over SSH (`Host`, `Place`). Commands, file reads, writes and listings in a folder, and terminals in a PTY (feature `pty`). Used by the app's terminals; see [Hosts](hosts.md). |
| `leeway-workbench` | `crates/leeway-workbench` | The `Workbench` trait every workbench implements, the views its panels fill (`view`), folder workbenches (`folder`) and the `Catalog` that installs, lists and loads workbenches. See [Workbenches](workbenches.md). |
| `leeway-workbench-shared` | `crates/leeway-workbench-shared` | The backend of the Files view every session's side panel has (`files`). |
| `leeway-workbench-dev`, `leeway-workbench-research`, `leeway-workbench-security` | `workbenches/dev`, `workbenches/research`, `workbenches/security` | The Dev, Research and Security workbenches. |
| `leeway-sandbox` | `crates/leeway-sandbox` | The sandbox for the commands the agent runs: Seatbelt on macOS, bubblewrap on Linux. See [Security](security.md#the-sandbox). |
| `leeway-secrets` | `crates/leeway-secrets` | Where API keys and sign-ins are kept: files encrypted with a key held in the system keychain, a passphrase or a key file. |
| `leeway-browser` | `crates/leeway-browser` | The browser installed on the computer (Chrome, Chromium, Edge and Brave over the Chrome DevTools Protocol, Firefox over WebDriver BiDi), driven by the `browser` command the browser skill teaches. See [Browser](browser.md). |
| `leeway-log` | `crates/leeway-log` | The app log: one JSON line per event in `~/.leeway/logs`, with secrets taken out. |
| `leeway-prompts` | `crates/leeway-prompts` | Every prompt and tool description, as templates in the workspace's `prompts/` folder, built in and filled in by `render`. |
| `leeway-studio`, `leeway-workbench-studio` | `crates/leeway-studio`, `workbenches/studio` | Studio's video engine over Cutlass's code in `vendor/cutlass`, and the Studio workbench. Built into `leeway-app` with its `studio` feature, which the desktop app and `leeway-cli` turn on. |
| `leeway-app` | `crates/leeway-app` | The backend behind the desktop and web windows (sessions on threads, settings, keys, sign-in) and the local web server. |
| `leeway-cli` | `crates/leeway-cli` | The `leeway` binary: flags, the full-screen and line-by-line interactive modes, headless and JSON output, `login`, `serve`, `acp`, and the CLI's plugin `catalog()`. |
| `leeway-desktop` | `apps/desktop` | The Tauri app. Not in the workspace's default members, because it needs a system webview. |

The front ends are thin: each builds a `Registry`, creates or opens a `Session`, makes an `Agent`, and shows its
`Event`s.

## Repository layout

```
crates/leeway-core        the agent loop, sessions, config, undo, plugin folders and every extension trait
crates/leeway-providers   OpenAI, Anthropic, ChatGPT sign-in, Bedrock, Vertex AI and Azure OpenAI
crates/leeway-mcp         the MCP client
crates/leeway-market      plugin marketplaces and installed plugins
crates/leeway-host        where things run: this computer or another one over SSH
crates/leeway-sandbox     the sandbox for the agent's commands (Seatbelt on macOS, bubblewrap on Linux)
crates/leeway-secrets     where API keys and sign-ins are kept, encrypted
crates/leeway-browser     The installed browser and the `browser` command (guidance is bundled in leeway-core)
crates/leeway-log         the app log in ~/.leeway/logs, with secrets taken out
crates/leeway-prompts     builds in the templates in prompts/ and fills them in
crates/leeway-workbench   the workbench interface: the trait each workbench implements, its views, installing
crates/leeway-workbench-shared  views workbenches share, such as the Files view's backend
workbenches/dev, research, security, studio  the workbenches that ship with Leeway, each a crate
crates/leeway-studio      the Studio workbench's video engine, over Cutlass's code
vendor/cutlass            Cutlass's video engine crates (MIT OR Apache-2.0), in a workspace of their own
crates/leeway-app         the backend of the desktop and web apps, the local web server, the app daemon and the host daemon
crates/leeway-cli         the `leeway` binary
apps/desktop              the Tauri desktop app (leeway-desktop) and its window in apps/desktop/ui
prompts/                  every prompt and tool description, as templates (see its README)
docs/                     the documentation
```

## The registry

A `Registry` holds everything the agent can use: tools, hooks, skill sources, provider factories, context managers,
environments and evaluators. It is built in three steps:

1. `Registry::core(&config, &cwd)` adds the `bash` tool, the `review_comments` tool when `cwd` is in a git
   repository (see [Review comments](review-comments.md)), the command hooks from `config.json` and the standard skill
   directories.
2. `registry.install(&leeway_providers::BuiltinProviders, &config)` adds the built-in providers.
3. Each enabled plugin's `register` adds what it provides: compiled-in plugins first, then plugin folders. A plugin
   reads its own settings from `config`.
4. For a session with skills the model may use, `find_skills` and `load_skill` are added: the first searches them the
   way `search_tools` searches tools, the second gives one by name (see
   [Finding a skill](configuration.md#finding-a-skill)), and the first message names only how many skills there are. Then the tools of the MCP servers in `mcp_servers` and in enabled plugin folders are added, as tools,
   through code mode (an environment that serves the `mcp` command), or both, by `mcp_mode` and each server's `mode`.
   Each server sits behind a `Link` that reconnects it when it goes away and reports its health to the app. Then
   `search_tools` is added, which searches the session's tools (see
   [Finding a tool](configuration.md#finding-a-tool)).

The agent reads everything from the registry, so the tools the model is offered, the hooks that run and the skills
the model is told about all follow what was registered.

## The loop

`Agent::run` (headless) and `Agent::submit` (one interactive message) both drive the same turn loop:

1. **Start.** For a new session, environments prepare the working directory, `on_session_start` hooks run, and the
   first message is built: an `<environment>` block, the `AGENTS.md` files and the list of skills, then the task.
   Before each message, an undo checkpoint is saved (see [Sessions](sessions.md#undo)).
2. **Check limits.** Stop if `max_turns` or `max_cost_usd` is reached, or if the person interrupted.
3. **Pick up edits.** If the model (or you) edited `transcript.json`, load it.
4. **Context managers** may rewrite the transcript; by default there are none. If compaction is on and the last
   context reached its threshold, the older part is summarized.
5. **Call the model** through the provider, streaming the reply when `stream` is on and retrying transient failures.
   If the API rejects an edited transcript, restore the last good one and tell the model.
6. **Run the tool calls.** For each call: check the arguments, run `pre_tool` hooks (any of them can block it), run
   the tool, keep its full output in `log/outputs/`, truncate what goes back to the model, and run `post_tool` hooks.
   What goes back starts with `[full output: <path>, <n> bytes]`, naming that file.
7. **End the turn.** Append the meter line, save the transcript and the session's state, and run `post_turn` hooks.
8. **Repeat** until the model replies without calling a tool. That reply is the summary (headless) or the answer to
   your message (interactive).

After a headless run, evaluators score the outcome and `log/result.md` is written.

Throughout, the agent sends `Event`s (`ModelCall`, `Delta` for streamed text, `Assistant`, `ToolStart`, `ToolEnd`,
`Note`, `Retry`, `TranscriptEdit`) to an observer. The terminal UI draws them, `--json` serialises them, `leeway acp`
turns them into ACP updates, and the desktop and web apps forward them to the window.

## Providers and the transcript

The transcript is a provider-neutral list of `Item`s: `User`, `Assistant`, `ToolCall`, `ToolResult`, `Note` and
`Reasoning`. A `Provider` gets a `Request` (system prompt, items, tool specs, config, session id) and returns a
`Response` (new items, token usage, and whether the reply was cut off). Each built-in provider converts between the
items and its API's wire format with pure functions, so the conversions are tested without a network.

`Reasoning` items carry state only the provider that produced it can read back, such as encrypted reasoning or
signed thinking blocks. They are tagged with the provider's name, and other providers skip them.

## Interrupts

The agent has a cancel flag (`Agent::cancel_handle`). The CLI sets it on Ctrl-C or Esc, the desktop and web apps
on Stop, and `leeway acp` when the editor cancels. Running
commands are stopped, the current turn ends with an `interrupted` status, and the session can be continued with the
next message.
