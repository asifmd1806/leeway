# Subagents and model tiers

The agent can hand a self-contained job to a **subagent**: a fresh session that gets the job written out, works on
it with the same tools in the same working folder, and returns its final reply. The agent says which **tier** of
model the job needs, and you choose the model for each tier:

| Tier | For | Example jobs |
|------|-----|--------------|
| `fast` | Small, quick jobs that a cheap model does well | finding files, summing up a long log, a simple edit |
| `standard` | Everyday work | writing a function and its test, a routine change across a few files |
| `deep` (Deep thinking) | Hard problems that need careful reasoning | a design, a tricky bug, a review |

A tier you haven't set runs on the session's own model, so subagents work before you set anything. Leeway doesn't pick
models for the tiers: prices and what a model is good at change too often, and which ones you can use depends on your
keys. [`leeway models`](providers.md#model-lists) and Settings > Providers show each model's price, context size and
whether it reasons, to help you choose.

## Choosing the models

From the command line:

```sh
leeway tiers                                   # what each tier runs on
leeway tiers fast groq/MODEL                   # set one (PROVIDER/MODEL, providers from `leeway providers`)
leeway tiers deep anthropic/claude-opus-5-5
leeway tiers fast --clear                      # back to the session's own model
```

`leeway tiers` writes `model_tiers` in `~/.leeway/config.json`. You can write it yourself, with a reasoning effort
for a tier if you like:

```json
{
  "model_tiers": {
    "fast": "groq/MODEL",
    "standard": "anthropic/claude-sonnet-5-5",
    "deep": {"model": "anthropic/claude-opus-5-5", "reasoning_effort": "high"}
  }
}
```

A tier's model is `PROVIDER/MODEL`. A value without a registered provider in front is a model on the session's own
provider (OpenRouter model names such as `anthropic/claude-x` have slashes too, so prefix them:
`openrouter/anthropic/claude-x`).

In the desktop and web apps, Settings > Subagent models has the three tiers. Pick each one's model from the models
the providers you added offer in the message box's picker (tick more under Settings > Providers), then Save. Once
the app has saved tiers, they replace `model_tiers` from `config.json` for sessions the app starts. Models picked for
tiers also appear in the message box's model picker.

## What a subagent gets

- **The job, and nothing else of the conversation.** The agent writes the task so it stands alone.
- **The same tools, hooks, MCP servers, plugins and working folder** as the session that started it. Approvals work
  the same way: in the apps, a subagent's tool calls ask you first if the session's do.
- **The tier's model and provider.** When the provider differs from the session's, the session's `api_base`,
  `api_key_env` and `request_extra` are left behind, since they belong to the session's provider; the tier's provider
  uses its own address and key. A tier's `reasoning_effort` replaces the session's.
- **No subagents of its own.** Subagents run one at a time, and can't start more.
- **Its own session**, kept in the parent session's `subagents/` folder, so it can be read or resumed like any other.
  Its steps go into the parent's tool output log as it works.

The agent gets back a header line, then the subagent's final reply:

```
[subagent, fast tier, on groq/MODEL: ok, 3 model call(s), 18,204 tokens in, 912 out, $0.0021; session ~/.leeway/sessions/.../subagents/...]
```

When the subagent finishes, its cost is added to the parent's meter, so `max_cost_usd` and
the [spend limit](desktop.md#spend-limit) count it; the subagent stops at what is left of the session's limit. A subagent
that is stopped, runs out of turns or fails comes back as a tool error with what it managed. Interrupting the session
stops a running subagent too.

## Turning subagents off

`"subagents": false` in `config.json` takes the `subagent` tool away from the agent, so sessions work alone.
