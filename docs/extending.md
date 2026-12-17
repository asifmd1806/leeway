# Extending Leeway

On this page: [plugin folders](#plugin-folders) · [MCP servers](#mcp-servers) · [the traits](#the-traits) ·
[a plugin](#a-plugin) · [embedding Leeway](#embedding-leeway) ·
[tool](#tool) · [provider](#provider) · [hook](#hook) · [skill source](#skill-source) ·
[context manager](#context-manager) · [environment and evaluator](#environment-and-evaluator) · [testing](#testing)

For how these parts fit together at run time, see [Architecture](architecture.md).

There are three ways to add to Leeway. A plugin folder or an MCP server needs no Rust and no rebuild; a compiled-in
plugin can use every extension trait. Plugins written for Claude Code, Codex, OpenCode or the Agent Plugins format
install from their marketplaces with `leeway plugin install`; see [Plugins from other harnesses](plugins.md).

## Plugin folders

A folder with a `plugin.json` is a plugin, loaded when a session starts. Put it in `~/.leeway/plugins/NAME/`, or in
the repository's `.leeway/plugins/NAME/` (searched after yours when `load_project_files` is on, so a project can't
replace a plugin you installed). It runs only once enabled by name: `"plugins": ["NAME"]` in `config.json`, or
`--plugin NAME`. `leeway plugins` lists the folders it finds.

```json
{
  "name": "tickets",
  "description": "Search and open tickets",
  "tools": [{
    "name": "ticket_search",
    "description": "Search tickets by text.",
    "parameters": {"type": "object", "properties": {"query": {"type": "string"}}, "required": ["query"]},
    "command": ["./search.sh"],
    "timeout_s": 60
  }],
  "skills": "skills",
  "hooks": {"post_turn": ["./notify.sh"]},
  "mcp_servers": {"tickets": {"command": "./server", "args": ["--stdio"]}}
}
```

- **Tools:** a command tool gets the model's arguments as one JSON object on stdin (and in `LEEWAY_TOOL_ARGS`), runs
  in the session's working directory with `LEEWAY_PLUGIN_DIR` set, and its stdout and stderr go back to the model. A
  non-zero exit marks the call as failed. `command` is a list (program and arguments, run directly) or a string (run
  by the shell).
- **Skills:** a folder of skills inside the plugin (default `skills`, when it exists).
- **Hooks:** the same events and format as [command hooks](configuration.md#command-hooks).
- **MCP servers:** the same format as `mcp_servers` in `config.json`; a server with the same name in `config.json`
  wins.

A path that starts with `./` means a file in the plugin's folder, in commands, hooks and MCP servers alike.

A plugin folder with a `workbench` object in its `plugin.json` is a workbench: it is installed from Settings or
`leeway workbench install`, needs no entry in `plugins`, and once a project picks it adds instructions and panels
beside the chat to the project's sessions. Workbenches can also be written in Rust, against the `Workbench` trait in the `leeway-workbench`
crate, as the ones that ship with Leeway are. See [Workbenches](workbenches.md).

## MCP servers

Any [Model Context Protocol](https://modelcontextprotocol.io) server can add tools: list it under `mcp_servers` in
`config.json` (see [Configuration](configuration.md#mcp-servers)) or in a plugin folder. Its tools reach the model as
`SERVER__TOOL`, or through the `mcp` command in bash in [code mode](configuration.md#code-mode). Local servers run
over stdio and remote ones over Streamable HTTP, signed in with the MCP authorization flow where the server asks for
it (see [Signing in to remote servers](configuration.md#signing-in-to-remote-servers)). The client is the
`leeway-mcp` crate; a program that embeds Leeway can call `leeway_mcp::connect` and then `Connected::register` to
add the tools to its registry by each server's mode.

Code mode is an `Environment` (see [the traits](#the-traits)): it describes the `mcp` command in the first message,
and its `tool_env()` adds `LEEWAY_MCP_URL`, `LEEWAY_MCP_TOKEN` and the folder holding `mcp` to the environment of
every command the bash tool and command tools run. Another environment can hand commands variables the same way.

## The traits

Every extension point is a trait in `leeway-core`. A `Plugin` registers implementations into a `Registry`, and the
agent reads everything from the registry. The core registers only the bash tool, command hooks from config.json, and
the standard skill directories; the built-in providers come from the `leeway-providers` plugin.

| Trait             | Module                    | What it does                                                         |
|-------------------|---------------------------|----------------------------------------------------------------------|
| `Tool`            | `leeway_core::tool`       | A function the model can call                                        |
| `ProviderFactory` | `leeway_core::provider`   | Builds a `Provider` that turns a transcript into a model reply       |
| `Hook`            | `leeway_core::hooks`      | Observes or blocks tool calls; session and turn events               |
| `SkillSource`     | `leeway_core::skills`     | Offers skills the model is told about at the start of a session      |
| `ContextManager`  | `leeway_core::context`    | May rewrite the transcript before each model call (opt-in)           |
| `Environment`     | `leeway_core::eval`       | Prepares the working directory before the first turn                 |
| `Evaluator`       | `leeway_core::eval`       | Scores a finished headless run                                       |
| `Plugin`          | `leeway_core::plugin`     | Registers any of the above                                           |

These map onto a research loop: skill sources serve skills produced or distilled elsewhere, environments set up
tasks, evaluators score outcomes, and the journal and `result.md` record what happened, so separate tools can
optimise skills, environments or evaluators from that feedback without changes to the harness.

## A plugin

```rust
use leeway_core::plugin::{Plugin, Registry};
use leeway_core::Config;
use std::sync::Arc;

pub struct MyPlugin;

impl Plugin for MyPlugin {
    fn name(&self) -> &str { "mine" }
    fn description(&self) -> &str { "what it adds" }

    fn register(&self, r: &mut Registry, config: &Config) -> anyhow::Result<()> {
        // Settings live under the plugin's own key in config.json: {"mine": {...}}
        let _settings = config.plugin_setting("mine");
        r.add_tool(Arc::new(MyTool));
        Ok(())
    }
}
```

To ship it in the `leeway` binary (the CLI, `leeway serve` and `leeway acp`), add the crate as a dependency of
`leeway-cli` and add it to `catalog()` in `crates/leeway-cli/src/main.rs`. Users enable it with `--plugin mine` or
`"plugins": ["mine"]`. The desktop app has its own `catalog()` in `apps/desktop/src/main.rs`; add the plugin there
too to offer it in the app's Settings.

## Embedding Leeway

To run the agent from your own program instead of the CLI, build a registry yourself:

```rust
let mut registry = Registry::core(&config, &cwd);
registry.install(&leeway_providers::BuiltinProviders, &config)?;
registry.install(&MyPlugin, &config)?;
let session = Session::create(&Session::root(), &cwd, &config)?;
let mut agent = Agent::new(config, session, registry)?;
let (status, summary) = agent.run("the task")?;
```

A program that keeps API keys itself can pass them with `leeway_providers::http::set_api_key("OPENAI_API_KEY",
Some(key))` instead of setting the environment variable; the key then stays out of the environment that bash commands
get. `apps/desktop` is a complete example of embedding: it runs the agent on a worker thread, shows its `Event`s in a
window and adds a `Hook` of its own.

## Tool

```rust
use leeway_core::tool::{Tool, ToolContext, ToolSpec};
use serde_json::{json, Value};

pub struct MyTool;

impl Tool for MyTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "word_count".into(),
            description: "Count the words in a file.".into(),
            parameters: json!({"type": "object", "properties": {"path": {"type": "string"}},
                               "required": ["path"], "additionalProperties": false}),
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let path = ctx.workdir.join(args["path"].as_str().unwrap_or_default());
        let text = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
        Ok(text.split_whitespace().count().to_string())
    }
}
```

`Err` is shown to the model as a failed call. Arguments are checked against `required` before `call` (for bash, only
`command` is checked; its `description` is asked for but optional). Long-running
tools should poll `ctx.cancel` and return when it is set. Output longer than `tool_output_max_chars` is truncated in
the middle, and the full text is kept under `log/outputs/`. Every result the model gets starts with one line naming
that file and its size, `[full output: <path>, <n> bytes]`, so later shortening, which keeps the start, never loses it;
the person never sees that line. Registering a tool with an existing name replaces it, and
`Registry::remove_tool` removes one; the tools offered to the model follow the registry. The default prompt names
only bash (`Tool: bash.`). To name every registered tool, put `{tool_names}` in a session's prompt.md.

A tool that stands for an MCP server's tool returns the server's name from `mcp_server()` (the default is `None`), so
the activity drawer counts it under MCP tools rather than the built-in tools.

## Provider

```rust
use leeway_core::provider::{Provider, ProviderError, Request, Response};

struct MyProvider;

impl Provider for MyProvider {
    fn name(&self) -> &str { "my-api" }
    fn complete(&self, req: &Request) -> Result<Response, ProviderError> {
        // req.system, req.items (the transcript), req.tools, req.config
        todo!()
    }
}

// In a plugin: a closure is a ProviderFactory.
r.add_provider("my-api", Arc::new(|_cfg: &Config| -> anyhow::Result<Box<dyn Provider>> {
    Ok(Box::new(MyProvider))
}));
```

Return `ProviderError::Http { status, .. }` or `ProviderError::Network` for transport failures: 408, 409, 429, 5xx and
network errors are retried with backoff. A 400 after the model edited its transcript restores the last accepted
transcript. Put provider-specific state you need back on the next call (reasoning, signatures) in
`Item::Reasoning { provider, data }`; other providers skip it.

## Hook

```rust
use leeway_core::hooks::{Hook, ToolEvent, ToolOutcome, TurnEvent};

struct NoRm;

impl Hook for NoRm {
    fn pre_tool(&self, ev: &ToolEvent<'_>) -> Option<String> {
        let cmd = ev.args["command"].as_str().unwrap_or("");
        cmd.contains("rm -rf /").then(|| "blocked by policy".to_string())
    }
    fn post_turn(&self, ev: &TurnEvent<'_>) { eprintln!("{}", ev.status_line); }
}
```

Returning `Some(reason)` from `pre_tool` blocks the call and gives the model the reason. Hooks never change the
model's tools or prompt. Shell-command hooks from config.json are the same trait, built by `CommandHooks`.

A hook that wants to answer as a Claude Code hook can implement the `HookResponse` methods instead: `session_start`,
`user_prompt`, `before_tool`, `after_tool`, `turn_end` and `session_end`. A `HookResponse` can block (a tool call, the
person's message, or the end of a turn, which keeps the agent going with the reason), decide a tool call
(`permission`: `Allow` skips the approval step, `Ask` asks the person, `Deny` blocks), replace its arguments
(`updated_input`), add context for the model, show the person messages, end the turn (`stop_turn`) and report
failures (`notices`). The answers of every hook on an event are merged: `Deny` wins over `Ask` and `Ask` over
`Allow`. Each of these methods by default calls the older one above, so existing hooks need no change.

```rust
use leeway_core::hooks::{Hook, HookResponse, Permission, ToolEvent};

impl Hook for NoRm {
    fn before_tool(&self, ev: &ToolEvent<'_>) -> HookResponse {
        let cmd = ev.args["command"].as_str().unwrap_or("");
        if cmd.contains("rm -rf") {
            return HookResponse { permission: Some(Permission::Ask), permission_reason: Some("deletes files".into()), ..Default::default() };
        }
        HookResponse::default()
    }
}
```

Claude Code's other events (`PreCompact`, `SubagentStart`, `PermissionRequest`, `Notification` and the rest of
`leeway_core::hooks::MOMENTS`) come to one method, `moment(ev, event, subject, fields)`: `event` is the event's
name, `subject` is what its matcher is tried on, and `fields` holds the event's own input keys. Its `HookResponse`
is read as that event reads an answer: `block` blocks a compaction, a `/command` or a model switch, or keeps a
subagent going; `permission` and `updated_input` answer a `PermissionRequest`; `retry` answers a
`PermissionDenied`; `additional_context` adds context where the event takes it. The default does nothing.
`HookInfo` carries `agent_id` and `agent_type` when the hook runs inside a subagent.

`listing()` returns the hook's commands for `leeway hooks list`, as `HookListing` rows; a hook with none isn't
listed.

The agent times every hook and keeps the stats of each turn in the session's `log/hooks.jsonl`, which the apps show
under each reply (see [Reply actions](desktop.md#reply-actions)). Two optional methods make those stats readable:
`name()` labels the hook (a hook a plugin registers without a name is listed under the plugin's name), and
`handles(event)` says whether the hook does anything for an event (`"on_session_start"`, `"pre_tool"`,
`"post_tool"`, `"post_turn"`, or one of Claude Code's other events by name), so a hook that only watches tool calls isn't counted after every turn. Both have
defaults, so existing hooks need no change.

```rust
impl Hook for NoRm {
    fn name(&self) -> String { "no rm -rf /".into() }
    fn handles(&self, event: &str) -> bool { event == "pre_tool" }
    // ...
}
```

## Skill source

```rust
use leeway_core::skills::{Skill, SkillSource};

struct FromRegistry;

impl SkillSource for FromRegistry {
    fn skills(&self, cwd: &std::path::Path) -> Vec<Skill> {
        // Return skills with a name, a description and the path of their SKILL.md.
        vec![]
    }
}
```

`DirSkillSource { dirs }` reads directories of `*/SKILL.md`; later directories win on a name clash, and a skill whose
front matter says `disable-model-invocation: true` is not listed.

## Context manager

Leeway does not compact by default; the model manages its own context. A context manager is opt-in policy that runs
before each model call and may edit the items. Return `Some(note)` to tell the model what changed.
`TrimOldToolOutput` in `leeway_core::context` is an example.

## Environment and evaluator

```rust
use leeway_core::eval::{Environment, Evaluation, Evaluator, RunOutcome};

struct Fixture;
impl Environment for Fixture {
    fn name(&self) -> &str { "fixture" }
    fn prepare(&self, workdir: &std::path::Path) -> anyhow::Result<()> { /* write files */ Ok(()) }
    fn describe(&self) -> Option<String> { Some("a fixture repo".into()) }
}

struct TestsPass;
impl Evaluator for TestsPass {
    fn name(&self) -> &str { "tests" }
    fn evaluate(&self, o: &RunOutcome<'_>) -> Evaluation {
        Evaluation { evaluator: "tests".into(), score: 1.0, passed: true, feedback: String::new() }
    }
}
```

Environments run once, before the first turn of a new session. An environment whose `describe()` text is about MCP
servers, as code mode's is, returns `true` from `describes_mcp()`, so the activity drawer counts that text as MCP
server instructions. Evaluators run after a headless run (`leeway -p`);
results go to `log/result.md` and the journal.

## Testing

`leeway_core::testing::ScriptedProvider` replays scripted replies and records what was sent, so an agent loop can be
tested without a network. See `crates/leeway-core/tests/agent_loop.rs`.
