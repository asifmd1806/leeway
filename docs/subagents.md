# Subagents and the models file

The agent can hand a self-contained job to a **subagent**: a fresh session that gets the job written out, works on
it with the same tools in the same working folder, and returns its final reply. It can also start a
[thread](threads.md). For either, the agent picks the **model** and the **effort** the job runs with, from the models
you selected, so a quick job doesn't land on an expensive, slow model.

## The models file

At the start of each session Leeway writes `~/.leeway/models.md`: one row for each model you selected, with the rule
the agent picks by. The same table is in the `subagent` and `start_thread` tools' descriptions.

```
Pick the cheapest, fastest model that can handle the task; use the default if unsure.
default: anthropic/claude-opus-5-5, effort high

model | effort | context | cost | speed
groq/MODEL | none | 128k | $ | fast
anthropic/claude-sonnet-5-5 | low, medium, high, max | 1M | $$$ | medium
anthropic/claude-opus-5-5 | low, medium, high, xhigh, max | 1M | $$$$ | slow
```

- **Which models:** each provider's models ticked in Settings > Providers (a model joins once a test call works), or
  the provider's default model when none are ticked, plus the session's own model. Models that can't call tools are
  left out. The rows run cheapest first; past 20, the dearest are dropped, never the default.
- **default:** the session's own model and effort. A job that doesn't name a model runs on it.
- **effort:** the levels the model takes, from its details (`none` when it takes no effort setting).
- **cost:** from the model's price per million tokens, input weighted three to one against output: `$` under $1,
  `$$` under $5, `$$$` under $15, `$$$$` above; `free` for a local provider or a model priced at nothing, `?` when the price is
  unknown.
- **speed:** measured by Leeway from your own calls, the median of the last 20 that wrote 50 tokens or more: `fast`
  above 100 tokens a second, `medium` from 40, `slow` below; `?` until it has been measured. Speeds are kept in
  `~/.leeway/cache/model-speed.json`.

When you have only one model, the tools have no list and every job runs on it.

The model of the main chat stays the one you picked; only the jobs it hands out are steered.

## What the agent passes

The `subagent` and `start_thread` tools take, beside the task:

- `model`: one from the list, `provider/model`, or the bare model name when only one provider has it. Left out, the
  job runs on the default.
- `effort`: one of the model's levels. Left out with a model, the model's own default; left out with no model, the
  default's effort. A level the model doesn't take is moved to its nearest one (the higher on a tie), and the result
  says so.

A [named agent](#named-agents) can set its own model and effort; those win over what the agent passes.

## What a subagent gets

- **The job, and nothing else of the conversation.** The agent writes the task so it stands alone.
- **The same tools, hooks, MCP servers, plugins and working folder** as the session that started it. Approvals work
  the same way: in the apps, a subagent's tool calls ask you first if the session's do.
- **The chosen model and effort.** When the provider differs from the session's, the session's `api_base`,
  `api_key_env` and `request_extra` are left behind, since they belong to the session's provider; the chosen provider
  uses its own address and key.
- **No subagents of its own.** Subagents run one at a time, and can't start more.
- **Its own session**, kept in the parent session's `subagents/` folder, so it can be read or resumed like any other.
  Its steps go into the parent's tool output log as it works.

The agent gets back a header line, then the subagent's final reply:

```
[subagent on groq/MODEL: ok, 3 model call(s), 18,204 tokens in, 912 out, $0.0021; session ~/.leeway/sessions/.../subagents/...]
```

When the subagent finishes, its cost is added to the parent's meter, so `max_cost_usd` and
the [spend limit](desktop.md#spend-limit) count it; the subagent stops at what is left of the session's limit. A subagent
that is stopped, runs out of turns or fails comes back as a tool error with what it managed. Interrupting the session
stops a running subagent too.

## Named agents

An agent file in `~/.leeway/agents` or a project's `.leeway/agents` can say which model and effort it always runs on:

```
---
name: reviewer
description: Reviews a change for bugs
model: anthropic/claude-opus-5-5
effort: high
---
Read the diff and list real bugs only.
```

The project page's Agents tab edits the same two fields. Files from older versions may have a `tier:` line; it is
ignored.

## Turning subagents off

`"subagents": false` in `config.json` takes the `subagent` tool away from the agent, so sessions work alone.
