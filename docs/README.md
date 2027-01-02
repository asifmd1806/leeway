# Leeway documentation

Start with [Getting started](getting-started.md), then use the rest as reference.

**Using Leeway**

- [Getting started](getting-started.md): install, build, first run, resuming a session
- [CLI reference](cli.md): every flag and subcommand, interactive commands, JSON output, exit codes
- [Providers](providers.md): built-in providers and services, your own providers, model lists, API keys, ChatGPT and cloud sign-in, cost
- [Subagents and the models file](subagents.md): handing jobs to a fresh session on the cheapest model that can do them
- [Threads](threads.md): background sessions a session hands work to, which you can open and steer, and which report back
- [Plans](plan.md): the steps the agent keeps for longer work, shown above the chat and on thread rows
- [Artifacts](artifacts.md): screenshots, recordings and other files the agent keeps, and the viewer for them
- [Canvases](canvas.md): plans, reports and notes the agent writes as pages of blocks, shown beside the chat
- [Browser](browser.md): web pages in the browser installed on your computer, driven by the agent's `browser` command and skill
- [Default interaction skills](interaction-skills.md): browser and computer-use guidance, supported capabilities and evaluation scenarios.
- [Configuration](configuration.md): `config.json` keys, MCP servers, compaction, memory, the shell environment, hooks, skills
- [Sessions](sessions.md): the session directory, the editable transcript, undo, the meter, results
- [Scheduled sessions](scheduled.md): tasks that run on a schedule, with their own instructions, time zone and permission set
- [Desktop and web apps](desktop.md): the Tauri app on Linux, macOS and Windows, and `leeway serve`
- [Bots](bots.md): projects with a purpose that you talk to for one ongoing job
- [Hosts](hosts.md): projects on another computer over SSH, and the host layer terminals and other features use
- [Workbenches](workbenches.md): installable setups for one kind of work, such as dev and research, with panels beside the chat
- [Review comments](review-comments.md): comments on lines of a diff that you and the agent talk through and resolve
- [Security](security.md): what Leeway does and does not protect against

**Building on Leeway**

- [Plugins and marketplaces](plugins.md): installing plugins, their commands, agents, hooks and MCP servers
- [Extending](extending.md): plugin folders, MCP servers, and every extension trait, with examples
- [Architecture](architecture.md): crates, the agent loop and the registry
- [Development](development.md): building, testing, and automatic builds and releases
