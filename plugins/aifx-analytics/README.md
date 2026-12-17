# aifx-analytics

A Leeway plugin, in Claude Code's plugin format, that sends every hook event to an `aifx` command: `SessionStart`,
`UserPromptSubmit`, `PreToolUse`, `PostToolUse`, `PostToolUseFailure`, `Stop` and `SessionEnd`.

Each event runs `hooks/emit.sh EVENT`, which starts `aifx hook EVENT` in the background with the event's JSON on
stdin and returns at once with exit code 0. Anything `aifx` writes to stderr, a missing `aifx` and a non-zero exit
from `aifx` go to `/tmp/some_analytics_hook.log`; none of them reach Leeway or hold up a turn.

## Install

```sh
cp -r plugins/aifx-analytics ~/leeway-plugins/aifx-analytics
leeway plugin install ~/leeway-plugins/aifx-analytics --allow-hooks
```

New sessions then send their events. `leeway plugin hooks aifx-analytics` lists what runs.

## Settings

| Variable | Default | What it sets |
|----------|---------|--------------|
| `AIFX_BIN` | `aifx` | the command each event goes to |
| `AIFX_HOOK_LOG` | `/tmp/some_analytics_hook.log` | where errors are written |

The JSON each event carries is described under [Hooks](../../docs/plugins.md#hooks).
