# Architecture

Leeway is one small loop with everything else plugged into it. This page describes the crates, the loop and the
registry. The traits themselves, with code, are in [Extending](extending.md).

## Design

- **The model decides.** The prompt describes the model's situation (its tools, its editable transcript, the meter)
  and does not prescribe a workflow. The harness doesn't plan, compact or summarise on the model's behalf.
- **One tool.** The core registers only `bash`. Plugins can add or replace tools.
- **The model manages its own context.** Instead of automatic compaction, the transcript is a file the model may
  edit. A [context manager](extending.md#context-manager) can add a policy for people who want one.
- **Everything is visible.** The meter line after every turn shows the model what it is spending, and the session
  directory records everything that happened (see [Sessions](sessions.md)).
- **Everything else is an extension point.** Providers, hooks, skills, environments and evaluators are traits.

## Crates

```
            leeway-cli (the `leeway` binary)        apps/desktop (leeway-desktop, Tauri)
                         \                             /
                          \                           /
         leeway-providers (OpenAI Responses, Chat Completions, Anthropic)    plugins/*
                                       |                                      |
                                 leeway-core  <-------------------------------+
         agent loop · sessions · config · bash tool · hooks · skills · traits · registry
```

| Crate | Path | What it holds |
|-------|------|---------------|
| `leeway-core` | `crates/leeway-core` | The `Agent` loop, `Session`, `Config`, the meter, the `bash` tool, command hooks, skill discovery, every extension trait, the `Registry`, and `ScriptedProvider` for tests. No network code. |
| `leeway-providers` | `crates/leeway-providers` | The three built-in providers as one plugin (`BuiltinProviders`), plus the HTTP client, proxies and in-memory keys. |
| `leeway-cli` | `crates/leeway-cli` | The `leeway` binary: flags, the interactive prompt, headless and JSON output, and the CLI's plugin `catalog()`. |
| `leeway-plugin-example` | `plugins/leeway-plugin-example` | An example plugin that uses every extension point. |
| `leeway-desktop` | `apps/desktop` | The Tauri app. Not in the workspace's default members, because it needs a system webview. |

The CLI and the desktop app are thin: both build a `Registry`, create or open a `Session`, make an `Agent`, and
show its `Event`s.

## The registry

A `Registry` holds everything the agent can use: tools, hooks, skill sources, provider factories, context managers,
environments and evaluators. It is built in three steps:

1. `Registry::core(&config, &cwd)` adds the `bash` tool, the command hooks from `config.json` and the standard skill
   directories.
2. `registry.install(&leeway_providers::BuiltinProviders, &config)` adds the three providers.
3. Each enabled plugin's `register` adds what it provides. A plugin reads its own settings from `config`.

The agent reads everything from the registry, so the tools the model is offered, the hooks that run and the skills
the model is told about all follow what was registered.

## The loop

`Agent::run` (headless) and `Agent::submit` (one interactive message) both drive the same turn loop:

1. **Start.** For a new session, environments prepare the working directory, `on_session_start` hooks run, and the
   first message is built: an `<environment>` block, the `AGENTS.md` files and the list of skills, then the task.
2. **Check limits.** Stop if `max_turns` or `max_cost_usd` is reached, or if the person interrupted.
3. **Pick up edits.** If the model (or you) edited `transcript.json`, load it.
4. **Context managers** may rewrite the transcript; by default there are none.
5. **Call the model** through the provider, retrying transient failures. If the API rejects an edited transcript,
   restore the last good one and tell the model.
6. **Run the tool calls.** For each call: check the arguments, run `pre_tool` hooks (any of them can block it), run
   the tool, keep its full output in `log/outputs/`, truncate what goes back to the model, and run `post_tool` hooks.
7. **End the turn.** Append the meter line, save the transcript and the session's state, and run `post_turn` hooks.
8. **Repeat** until the model replies without calling a tool. That reply is the summary (headless) or the answer to
   your message (interactive).

After a headless run, evaluators score the outcome and `log/result.md` is written.

Throughout, the agent sends `Event`s (`ModelCall`, `Assistant`, `ToolStart`, `ToolEnd`, `Note`, `Retry`,
`TranscriptEdit`) to an observer. The CLI prints them, `--json` serialises them, and the desktop app forwards them to
its window.

## Providers and the transcript

The transcript is a provider-neutral list of `Item`s: `User`, `Assistant`, `ToolCall`, `ToolResult`, `Note` and
`Reasoning`. A `Provider` gets a `Request` (system prompt, items, tool specs, config, session id) and returns a
`Response` (new items, token usage, and whether the reply was cut off). Each built-in provider converts between the
items and its API's wire format with pure functions, so the conversions are tested without a network.

`Reasoning` items carry state only the provider that produced it can read back, such as encrypted reasoning or
signed thinking blocks. They are tagged with the provider's name, and other providers skip them.

## Interrupts

The agent has a cancel flag (`Agent::cancel_handle`). The CLI sets it on Ctrl-C and the desktop app on Stop. Running
commands are stopped, the current turn ends with an `interrupted` status, and the session can be continued with the
next message.
