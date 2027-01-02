//! `leeway`: an agent harness that leaves the decisions to the model.

mod acp;
mod bot_cmd;
mod hooks_cmd;
mod login;
mod models_cmd;
mod plugin_cmd;
mod schedule_cmd;
mod secrets_cmd;
mod skills_cmd;
mod tools_cmd;
mod trace_cmd;
mod tui;

use clap::{Parser, Subcommand};
use leeway_core::manifest::DirPlugin;
use leeway_core::plugin::{Plugin, Registry};
use leeway_core::session::Session;
use leeway_core::{Agent, Config, Event, RunStatus};
use serde_json::{json, Map, Value};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::Arc;

#[derive(Parser, Debug)]
#[command(name = "leeway", version = leeway_core::VERSION, about = "An agent harness that leaves the decisions to the model")]
struct Cli {
    /// Run TASK without the interactive prompt: activity on stderr, the final summary on stdout.
    #[arg(short = 'p', long = "print", value_name = "TASK")]
    task: Option<String>,
    /// With -p: print every event as one JSON object per line on stdout.
    #[arg(long)]
    json: bool,
    /// Continue the most recent session in this directory.
    #[arg(short = 'c', long = "continue")]
    cont: bool,
    /// Resume a session by id (a unique prefix is enough).
    #[arg(long, value_name = "SESSION", conflicts_with = "fork")]
    resume: Option<String>,
    /// Go on in a copy of a session (by id or a unique prefix), to try another approach; the original stays as it is.
    #[arg(long, value_name = "SESSION", conflicts_with = "cont")]
    fork: Option<String>,
    /// With --fork: keep only the session's first N messages and their replies. The interactive display puts the next
    /// message in the box, to send it again, changed.
    #[arg(long, value_name = "N", requires = "fork")]
    fork_at: Option<usize>,
    #[arg(long)]
    model: Option<String>,
    /// openai-responses | openai-chat | anthropic | bedrock | vertex | azure-openai | chatgpt | one a plugin adds
    #[arg(long)]
    provider: Option<String>,
    /// API base URL, e.g. https://openrouter.ai/api/v1 with --provider openai-chat.
    #[arg(long)]
    api_base: Option<String>,
    /// Environment variable that holds the API key.
    #[arg(long)]
    api_key_env: Option<String>,
    /// Reasoning effort: low | medium | high.
    #[arg(long)]
    effort: Option<String>,
    /// Working directory for commands (default: the current directory).
    #[arg(long, short = 'C')]
    workdir: Option<PathBuf>,
    /// Start the session in a project (its name or id): in its working folder, told about its source folders, with
    /// the project's workbench. Without it, the session has no workbench.
    /// `leeway projects` lists them; the desktop and web apps make them.
    #[arg(long, value_name = "NAME", conflicts_with_all = ["resume", "cont", "fork", "workdir"])]
    project: Option<String>,
    #[arg(long)]
    max_turns: Option<u64>,
    #[arg(long, value_name = "USD")]
    max_cost: Option<f64>,
    /// The most context the session may grow to, in tokens; it compacts before passing it.
    #[arg(long, value_name = "TOKENS")]
    max_context: Option<u64>,
    /// Enable a plugin, compiled in or from a plugin folder (repeatable). `leeway plugins` lists them.
    #[arg(long = "plugin", value_name = "NAME")]
    plugins: Vec<String>,
    /// Leave out AGENTS.md and project skills of the working directory.
    #[arg(long)]
    no_project_files: bool,
    /// Use the line-by-line display instead of the full-screen one (also when stdin or stdout isn't a terminal).
    #[arg(long)]
    plain: bool,
    /// Write debug lines to the app log (~/.leeway/logs) too, not only info, warnings and errors.
    #[arg(long, global = true)]
    debug: bool,
    /// Print a line for every hook run (`Hooks: PostToolUse:Bash [cmd] finished with status 0 (31ms)`) and keep them
    /// in the session's log/hooks-debug.log; the same as LEEWAY_DEBUG_HOOKS=1.
    #[arg(long, global = true)]
    debug_hooks: bool,
    /// Run no hooks this time: config.json's, plugins' and plugin folders' (the same as `"disable_all_hooks": true`).
    #[arg(long, global = true)]
    no_hooks: bool,
    #[command(subcommand)]
    command: Option<Cmd>,
}

#[derive(Subcommand, Debug)]
enum McpCmd {
    /// Sign in to a remote MCP server in the browser (OAuth), and keep its tokens in ~/.leeway/auth/mcp.json.
    Login {
        /// The server's name in mcp_servers.
        server: String,
        /// Print the address instead of opening a browser.
        #[arg(long)]
        no_browser: bool,
    },
    /// Forget a server's sign-in (revoking its tokens where the server allows) and its API key.
    Logout {
        /// The server's name in mcp_servers.
        server: String,
    },
    /// Use an API key the server gave you instead of signing in: read from standard input (or typed), kept in
    /// ~/.leeway/auth/mcp.json and sent as the Bearer token.
    Key {
        /// The server's name in mcp_servers.
        server: String,
    },
}

#[derive(Subcommand, Debug)]
enum WorkbenchCmd {
    /// What is installed, and what ships with Leeway.
    List,
    /// Install one that ships with Leeway (by name) or a folder (by path).
    Install {
        /// A name, like dev or research, or a folder with a plugin.json that has a "workbench" section.
        what: String,
        /// Install over an installed copy (to update it).
        #[arg(long)]
        replace: bool,
    },
    /// Remove an installed workbench.
    Uninstall { name: String },
}

#[derive(Subcommand, Debug)]
enum SectionCmd {
    /// The sections, in order, with the projects in each.
    List,
    /// Add a section at the bottom.
    Add { name: String },
    /// Rename a section (by its name or id).
    Rename { section: String, name: String },
    /// Put a section at a place in the list: 1 is the top.
    Move { section: String, position: usize },
    /// Remove a section. Its projects stay, without a section.
    Remove { section: String },
    /// File a project (by name or id) under a section, or take it out of its section with no SECTION.
    File { project: String, section: Option<String> },
}

#[derive(Subcommand, Debug)]
enum Cmd {
    /// List sessions (this directory's, or --all).
    Sessions {
        #[arg(long)]
        all: bool,
        #[arg(long, default_value_t = 30)]
        limit: usize,
    },
    /// Projects: a name, a working folder and source folders (made in the desktop or web app).
    Projects {
        /// Include archived projects.
        #[arg(long)]
        all: bool,
    },
    /// Bots: standing workers with a purpose, each with its own chats, memory and home folder.
    Bot {
        #[command(subcommand)]
        action: Option<bot_cmd::BotCmd>,
    },
    /// Sections: named groups of projects in the sidebar of the desktop and web apps.
    Sections {
        #[command(subcommand)]
        action: Option<SectionCmd>,
    },
    /// The sandbox commands run in: whether it can start here, the policy in force, and a quick check that it holds.
    Sandbox,
    /// The skills a session started here is told about; `leeway skills search WORDS` finds those that fit a job.
    Skills {
        #[command(subcommand)]
        action: Option<skills_cmd::SkillsCmd>,
    },
    /// Plugins: compiled in, plugin folders, and those installed from marketplaces.
    Plugins,
    /// Marketplaces and the plugins installed from them.
    Plugin {
        #[command(subcommand)]
        action: Option<plugin_cmd::PluginCmd>,
    },
    /// Workbenches: tools, skills, instructions and side panels for one kind of work (dev, research).
    Workbench {
        #[command(subcommand)]
        action: Option<WorkbenchCmd>,
    },
    /// Scheduled sessions: recurring tasks with instructions, a schedule and a permission set.
    Schedule {
        #[command(subcommand)]
        action: Option<schedule_cmd::ScheduleCmd>,
    },
    /// What runs scheduled sessions: run it here, or install it as a login service so they run while the app is closed.
    Scheduler {
        #[command(subcommand)]
        action: Option<schedule_cmd::SchedulerCmd>,
    },
    /// The providers Leeway knows: service, sign-in and default model.
    Providers,
    /// A provider's models with context size, prices and abilities (fetched from its API, cached a day).
    Models {
        /// The provider (default: the one new sessions use).
        provider: Option<String>,
        /// Show one model in detail.
        model: Option<String>,
        /// Fetch the list again instead of using the cached copy.
        #[arg(long)]
        refresh: bool,
        /// Print JSON.
        #[arg(long)]
        json: bool,
    },
    /// Serve the Agent Client Protocol on stdio, for editors that run Leeway as their agent.
    Acp {
        /// Run tool calls without asking the editor first.
        #[arg(long)]
        allow_all: bool,
        /// Sign in with a ChatGPT account and exit (what an editor's "sign in" runs in a terminal).
        #[arg(long)]
        login: bool,
    },
    /// Every tool Leeway can reach (built in, plugins, workbenches, MCP servers); `tools search WORDS` finds the ones
    /// that fit a job, by meaning and words, with a match score.
    Tools {
        #[command(subcommand)]
        action: Option<tools_cmd::ToolsCmd>,
    },
    /// The hooks a session here would run (`list`), a dry run of one event's hooks with a sample input and no model
    /// (`test`), and what a session's hooks did (`log`).
    Hooks {
        #[command(subcommand)]
        action: hooks_cmd::HooksCmd,
    },
    /// The MCP servers in mcp_servers: start each and list its tools; or sign in to one.
    Mcp {
        #[command(subcommand)]
        action: Option<McpCmd>,
    },
    /// The settings a new session here would get.
    Config,
    /// The app log: what Leeway itself ran into (servers that didn't start, failed scheduled runs, crashes), newest
    /// last. The files are in ~/.leeway/logs.
    Logs {
        /// Keep printing new lines as they come.
        #[arg(long, short = 'f')]
        follow: bool,
        /// The loudest level to show: error, warn, info, debug or trace.
        #[arg(long, default_value = "info")]
        level: String,
        /// Only lines from this part of Leeway: mcp, scheduler, workbench, hook, ui, panic, backend…
        #[arg(long)]
        from: Option<String>,
        /// Only lines about this session (its id, or the start of it).
        #[arg(long)]
        session: Option<String>,
        /// How many lines to show.
        #[arg(long, short = 'n', default_value_t = 100)]
        lines: usize,
        /// Print each line as the JSON it is kept as.
        #[arg(long)]
        json: bool,
    },
    /// Session traces, kept while Settings > Session > Logs and telemetry has them on: send one to a trace service.
    Trace {
        #[command(subcommand)]
        action: trace_cmd::TraceCmd,
    },
    /// The API keys saved in Leeway (encrypted) and where the key that encrypts them is kept.
    Secrets {
        #[command(subcommand)]
        action: Option<secrets_cmd::SecretsCmd>,
    },
    /// Sign in with a ChatGPT account (to use your plan instead of an API key). Other services say how they sign in.
    Login {
        /// chatgpt (the default), or aws, gcloud, azure, anthropic, google, copilot to see how those sign in.
        #[arg(default_value = "chatgpt")]
        service: String,
        /// Register another ChatGPT account instead of signing the current one back in.
        #[arg(long)]
        new: bool,
        /// The saved account to sign back in (its email).
        #[arg(long)]
        account: Option<String>,
        /// Print the address instead of opening a browser.
        #[arg(long)]
        no_browser: bool,
        /// Show who is signed in.
        #[arg(long)]
        status: bool,
    },
    /// Sign out of ChatGPT: revoke the session and forget its tokens.
    Logout {
        #[arg(default_value = "chatgpt")]
        service: String,
    },
    /// Open the web app: the desktop app's window in your browser, served from this computer only.
    Serve {
        /// The port: 4870 unless it's taken (the browser keeps the web app's own choices, such as its look, per
        /// address, so the same port keeps them). 0 picks a free one.
        #[arg(long)]
        port: Option<u16>,
        /// Print the address instead of opening a browser.
        #[arg(long)]
        no_browser: bool,
        /// Where to listen: localhost (the default), tailscale or mesh for this computer's address there, or an
        /// address on one of them. Repeat to listen on several.
        #[arg(long, value_name = "WHERE")]
        listen: Vec<String>,
        /// A name the web app also answers to, such as the one `tailscale serve` or a Cloudflare tunnel gives it.
        /// Repeat for several.
        #[arg(long, value_name = "NAME")]
        allow_host: Vec<String>,
        /// Replace the key with a new one and sign out every browser, so every address printed before stops working.
        #[arg(long)]
        new_key: bool,
    },
    /// The backend for the app on another computer, spoken to over this program's standard input and output: what
    /// the app starts on an SSH host to run that host's projects there (see docs/hosts.md).
    #[command(hide = true)]
    Relay,
    /// The host daemon that `leeway relay` connects to: one per user and version, holding the sessions it runs while
    /// the app's connection comes and goes (see docs/hosts.md).
    #[command(hide = true)]
    Hostd,
    /// Put this version of Leeway on another computer over SSH (for projects whose folder lives there): a script there
    /// downloads the matching build, or with --copy this program is sent over when the download fails.
    Remote {
        /// The ssh destination: host, user@host or a Host from ~/.ssh/config.
        target: String,
        /// The version to install (default: this program's release).
        #[arg(long)]
        version: Option<String>,
        /// Where to download from; {version} is replaced (default: GitHub releases).
        #[arg(long)]
        url: Option<String>,
        /// Copy this program over if the download fails (static Linux and macOS builds only).
        #[arg(long)]
        copy: bool,
        /// Only say what that computer is and whether the version is installed.
        #[arg(long)]
        check: bool,
        /// Start Leeway there with these arguments after installing it, in the same connection (for example `acp`).
        #[arg(last = true)]
        args: Vec<String>,
    },
}

/// Plugins compiled into this binary. Add yours here (and as a Cargo dependency) to ship it.
fn catalog() -> Vec<Box<dyn Plugin>> {
    Vec::new()
}

fn flag_layer(cli: &Cli) -> Value {
    let mut m = Map::new();
    let mut put = |k: &str, v: Value| {
        m.insert(k.to_string(), v);
    };
    if let Some(v) = &cli.model {
        put("model", json!(v));
    }
    if let Some(v) = &cli.provider {
        put("provider", json!(v));
    }
    if let Some(v) = &cli.api_base {
        put("api_base", json!(v));
    }
    if let Some(v) = &cli.api_key_env {
        put("api_key_env", json!(v));
    }
    if let Some(v) = &cli.effort {
        put("reasoning_effort", json!(v));
    }
    if let Some(v) = &cli.workdir {
        put("workdir", json!(absolute(v)));
    }
    if let Some(v) = cli.max_turns {
        put("max_turns", json!(v));
    }
    if let Some(v) = cli.max_cost {
        put("max_cost_usd", json!(v));
    }
    if let Some(v) = cli.max_context {
        put("max_context_tokens", json!(v));
    }
    if cli.no_project_files {
        put("load_project_files", json!(false));
    }
    if cli.no_hooks {
        put("disable_all_hooks", json!(true));
    }
    Value::Object(m)
}

fn absolute(p: &Path) -> PathBuf {
    if p.is_absolute() {
        p.to_path_buf()
    } else {
        std::env::current_dir().map(|c| c.join(p)).unwrap_or_else(|_| p.to_path_buf())
    }
}

fn enabled_plugins(config: &Config, extra: &[String]) -> Vec<String> {
    if config.space.is_some() { return vec![]; }
    let mut wanted: Vec<String> = config.plugins.clone();
    for e in extra {
        if !wanted.contains(e) {
            wanted.push(e.clone());
        }
    }
    wanted
}

/// Registry with the core parts, event hooks from config.json, the built-in providers and the
/// enabled plugins: compiled-in ones first, then plugin folders (`~/.leeway/plugins/NAME`), then the session's
/// workbenches (`~/.leeway/workbenches/NAME`).
fn registry(config: &Config, cwd: &Path, extra: &[String]) -> anyhow::Result<Registry> {
    anyhow::ensure!(config.space.is_none() || extra.is_empty(), "Select plugins in Space Settings instead of --plugin");
    let mut r = Registry::core(config, cwd);
    if let Some(h) = leeway_market::hooks::config_hooks(config.hooks.as_ref()) {
        r.add_hook(Arc::new(h));
    }
    r.install(&leeway_providers::BuiltinProviders, config)?;
    let cat = catalog();
    for name in enabled_plugins(config, extra) {
        if let Some(p) = cat.iter().find(|p| p.name() == name) {
            r.install(p.as_ref(), config)?;
            continue;
        }
        let p = DirPlugin::find(&name, cwd, config.load_project_files)
            .ok_or_else(|| anyhow::anyhow!("unknown plugin {name:?}; `leeway plugins` lists them"))??;
        r.install(&p, config)?;
    }
    for w in leeway_app::backend::session_workbenches(config) {
        r.install(&w, config)?;
    }
    for p in leeway_app::backend::market_plugins(config) {
        r.install(&p, config)?;
    }
    if config.space.is_some() && config.space_skills.iter().any(|s| s.name == "browser")
        && r.skills(cwd).iter().any(|s| s.name == "browser") {
        r.add_environment(Arc::new(leeway_app::browser::skill::Command));
    }
    Ok(r)
}

/// The MCP servers to start: `mcp_servers`, then those of enabled plugin folders (a name in `mcp_servers` wins).
fn mcp_servers(config: &Config, cwd: &Path, extra: &[String]) -> Map<String, Value> {
    let mut all = config.session_mcp_servers();
    for name in enabled_plugins(config, extra) {
        if let Some(Ok(p)) = DirPlugin::find(&name, cwd, config.load_project_files) {
            for (k, v) in p.mcp_servers() {
                all.entry(k).or_insert(v);
            }
        }
    }
    for w in leeway_app::backend::session_workbenches(config) {
        for (k, v) in w.mcp_servers() {
            all.entry(k).or_insert(v);
        }
    }
    for p in leeway_app::backend::market_plugins(config) {
        for (k, v) in p.mcp_servers(cwd) {
            all.entry(k).or_insert(v);
        }
    }
    all
}

/// Start the MCP servers in `mcp_servers` and add their tools. A server that fails is reported, not fatal.
fn add_mcp(
    reg: &mut Registry,
    servers: &Map<String, Value>,
    workdir: &Path,
    config: &Config,
    quiet: bool,
) -> Vec<Arc<leeway_mcp::Link>> {
    if servers.is_empty() {
        return vec![];
    }
    let c = leeway_mcp::connect(servers, workdir);
    // Kept in the app log; also printed on standard error (as warnings are), unless quiet.
    for f in &c.failures {
        if quiet {
            tracing::info!(target: "mcp", server = %f.server, "MCP server {}: {}", f.server, f.error);
        } else {
            tracing::warn!(target: "mcp", server = %f.server, "MCP server {}: {}", f.server, f.error);
        }
    }
    match c.register(reg, &config.mcp_mode) {
        Ok(()) => leeway_mcp::search::add_search_tool(reg, Some(&c), config),
        Err(e) => tracing::warn!(target: "mcp", "{e}"),
    }
    c.clients
}

/// `leeway mcp login|logout SERVER`.
fn mcp_auth(action: &McpCmd, servers: &Map<String, Value>) -> i32 {
    let name = match action {
        McpCmd::Login { server, .. } | McpCmd::Logout { server } | McpCmd::Key { server } => server,
    };
    let Some(entry) = servers.get(name) else {
        let names: Vec<&str> = servers.keys().map(String::as_str).collect();
        eprintln!("No MCP server {name:?}; configured: {}", names.join(", "));
        return 2;
    };
    let (url, settings) = match leeway_mcp::auth::sign_in_target(name, entry) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("{e}");
            return 2;
        }
    };
    let path = leeway_mcp::auth_path();
    match action {
        McpCmd::Login { no_browser, .. } => {
            let open = |u: &str| {
                println!("Sign in to {name} in your browser. If it doesn't open, go to:\n\n{u}\n");
                if !no_browser {
                    login::open_browser(u);
                }
            };
            match leeway_mcp::auth::login(name, &url, &settings, &path, &open, std::time::Duration::from_secs(600)) {
                Ok(e) => {
                    let scope = if e.scope.is_empty() { String::new() } else { format!(" (scope: {})", e.scope) };
                    println!("Signed in to {name}{scope}. Leeway renews the sign-in as it runs out.");
                    0
                }
                Err(e) => {
                    eprintln!("Sign-in to {name} failed: {e}");
                    1
                }
            }
        }
        McpCmd::Key { .. } => {
            use std::io::IsTerminal;
            if std::io::stdin().is_terminal() {
                eprint!("API key for {name}: ");
            }
            let mut key = String::new();
            if let Err(e) = std::io::stdin().read_line(&mut key) {
                eprintln!("could not read the key: {e}");
                return 1;
            }
            if key.trim().is_empty() {
                eprintln!("No key given.");
                return 2;
            }
            match leeway_mcp::auth::set_api_key(&url, Some(&key), &path) {
                Ok(()) => {
                    println!("Kept the API key for {name}. New sessions send it.");
                    0
                }
                Err(e) => {
                    eprintln!("{e}");
                    1
                }
            }
        }
        McpCmd::Logout { .. } => match leeway_mcp::auth::logout(&url, &settings, &path) {
            Ok((false, _)) => {
                println!("{name} was not signed in.");
                0
            }
            Ok((true, revoked)) => {
                println!(
                    "Signed out of {name}{}.",
                    if revoked {
                        " and revoked its tokens"
                    } else {
                        " on this computer (the server did not confirm a revocation)"
                    }
                );
                0
            }
            Err(e) => {
                eprintln!("{e}");
                1
            }
        },
    }
}

/// Settings for a new session: the person's config.json, then flags. Picking a provider without a model picks that
/// provider's default model.
fn new_config(cli: &Cli) -> anyhow::Result<Config> {
    let home = Config::read_layer(&leeway_core::config::home().join("config.json"))?;
    let flags = flag_layer(cli);
    let mut cfg = Config::layered(&[home.clone(), flags])?;
    if cli.provider.is_some() && cli.model.is_none() {
        let probe = registry(&cfg, Path::new("."), &[])?;
        if let Some(m) = probe.provider_factory(&cfg.provider).and_then(|f| f.default_model().map(str::to_string)) {
            if home.get("provider") != Some(&json!(cfg.provider)) || home.get("model").is_none() {
                cfg.model = m;
            }
        }
    }
    Ok(cfg)
}

/// `leeway sections`: list, add, rename, move and remove sections, and file projects under them.
fn section_cmd(action: &SectionCmd) -> anyhow::Result<i32> {
    use leeway_core::project::{default_path, Edit, Projects};
    let path = default_path();
    let mut store = Projects::load(&path)?;
    match action {
        SectionCmd::List => {
            if store.sections.is_empty() {
                println!("No sections. Add one with `leeway sections add NAME`, or in the app's sidebar.");
            }
            for (i, s) in store.sections.iter().enumerate() {
                let names: Vec<&str> = store
                    .projects
                    .iter()
                    .filter(|p| p.section.as_deref() == Some(s.id.as_str()))
                    .map(|p| p.name.as_str())
                    .collect();
                println!("{}. {}  ({})", i + 1, s.name, s.id);
                for n in names {
                    println!("   {n}");
                }
            }
            return Ok(0);
        }
        SectionCmd::Add { name } => {
            let s = store.create_section(name)?;
            println!("Added section {} ({}).", s.name, s.id);
        }
        SectionCmd::Rename { section, name } => {
            let s = store.rename_section(section, name)?;
            println!("Renamed the section to {}.", s.name);
        }
        SectionCmd::Move { section, position } => {
            store.move_section(section, position.saturating_sub(1))?;
            println!("Moved {}.", store.find_section(section)?.name);
        }
        SectionCmd::Remove { section } => {
            let name = store.find_section(section)?.name.clone();
            let n = store.remove_section(section)?;
            println!("Removed section {name}; {n} project(s) in it now have no section.");
        }
        SectionCmd::File { project, section } => {
            let id = store.find(project)?.id.clone();
            let p = store.update(&id, Edit { section: Some(section.clone()), ..Edit::default() })?;
            match store.section_of(&p) {
                Some(s) => println!("{} is now in {}.", p.name, s.name),
                None => println!("{} is now in no section.", p.name),
            }
        }
    }
    store.save(&path)?;
    Ok(0)
}

/// `leeway workbench`: list, install or remove workbenches.
fn workbench_cmd(action: &WorkbenchCmd) -> anyhow::Result<i32> {
    let catalog = leeway_app::workbenches::catalog();
    match action {
        WorkbenchCmd::List => {
            let list = leeway_app::workbenches::list();
            println!("Workbenches ({}):", list.dir);
            for r in &list.workbenches {
                let state = match (r.installed, r.update) {
                    (true, true) => "installed, update available",
                    (true, false) => "installed",
                    (false, _) => "not installed",
                };
                println!("  {:<12} {}  ({state})", r.info.name, r.info.summary);
                let missing: Vec<&str> =
                    r.info.requires.iter().filter(|q| !q.found).map(|q| q.program.as_str()).collect();
                if !missing.is_empty() {
                    println!("  {:<12} needs {}, which is not on PATH", "", missing.join(", "));
                }
            }
            for e in &list.errors {
                println!("  unreadable: {e}");
            }
            println!("A project picks one workbench (or none) when it is created in the app, and its sessions use it; sessions without a project use none.");
            Ok(0)
        }
        WorkbenchCmd::Install { what, replace } => {
            let dir = Path::new(what);
            let w = if dir.join("plugin.json").is_file() {
                catalog.install_folder(dir, *replace)?
            } else {
                if catalog.builtin(what).is_none() {
                    let names: Vec<String> = catalog.builtins().iter().map(|b| b.about().name).collect();
                    anyhow::bail!(
                        "{what} is neither a folder with a plugin.json nor a workbench that ships with Leeway ({})",
                        names.join(", ")
                    );
                }
                catalog.install(what, *replace)?
            };
            println!(
                "Installed {} in {}. Pick it for a new project in the app, and the project's sessions use it.",
                w.name(),
                w.dir.display()
            );
            Ok(0)
        }
        WorkbenchCmd::Uninstall { name } => {
            catalog.uninstall(name)?;
            println!("Removed {name}.");
            Ok(0)
        }
    }
}

/// `leeway serve`: the web app, with sessions built like the CLI's (compiled-in plugins, plugin folders, MCP).
/// `leeway remote HOST`: check or install this version of Leeway on another computer.
fn remote(
    target: &str,
    version: Option<&str>,
    url: Option<&str>,
    copy: bool,
    check: bool,
    args: &[String],
) -> anyhow::Result<i32> {
    use leeway_host::install;
    let Some(version) = version.or(install::release()) else {
        anyhow::bail!("this Leeway was built from source, so it has no release to install; pass --version");
    };
    if check {
        let p = install::check(target, version)?;
        println!("{target}: {} on {}, build {}", p.os, p.arch, p.target.as_deref().unwrap_or("none"));
        match p.path {
            Some(path) => println!("Leeway {version} is installed at {path}"),
            None => println!("Leeway {version} is not installed"),
        }
        return Ok(0);
    }
    let url = install::download_url(url.unwrap_or(install::DEFAULT_DOWNLOADS), version);
    if !args.is_empty() && !copy {
        // One connection: download when missing, then run it with this terminal's input and output.
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let status = install::start(target, version, &url, &args)?.status()?;
        return Ok(status.code().unwrap_or(1));
    }
    let program = if copy {
        let kind = install::copyable().ok_or_else(|| {
            anyhow::anyhow!("--copy needs a static Linux or a macOS build of Leeway on this computer")
        })?;
        Some((std::fs::read(std::env::current_exe()?)?, kind))
    } else {
        None
    };
    let path = install::ensure(target, version, Some(&url), program.as_ref().map(|(b, k)| (b.as_slice(), *k)))?;
    if args.is_empty() {
        println!("Leeway {version} is on {target} at {path}");
        return Ok(0);
    }
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    Ok(install::start(target, version, &url, &args)?.status()?.code().unwrap_or(1))
}

/// The registry the app's sessions get (and scheduled runs): core parts, providers, `extra` plugins and, for a
/// session, MCP servers.
fn base_registry(extra: Vec<String>) -> leeway_app::BaseRegistry {
    Arc::new(move |config: &Config, cwd: &Path, purpose: leeway_app::Use| {
        let selected = if config.space.is_some() { &[][..] } else { extra.as_slice() };
        let mut r = registry(config, cwd, selected)?;
        if purpose == leeway_app::Use::Session {
            leeway_mcp::search::skills::add_find_skills(&mut r, cwd, config);
            add_mcp(&mut r, &mcp_servers(config, cwd, selected), cwd, config, false);
        }
        Ok(r)
    })
}

/// The plugins the app's Settings lists.
fn plugin_infos() -> Vec<leeway_app::PluginInfo> {
    catalog()
        .iter()
        .map(|p| leeway_app::PluginInfo { name: p.name().into(), description: p.description().into() })
        .collect()
}

/// `leeway serve`'s port when none is given.
const SERVE_PORT: u16 = 4870;

/// What `leeway serve` was given.
struct ServeOptions {
    port: Option<u16>,
    no_browser: bool,
    listen: Vec<String>,
    allow_host: Vec<String>,
    new_key: bool,
}

fn serve(opts: &ServeOptions) -> anyhow::Result<i32> {
    use leeway_app::web::access;
    let interfaces = access::interfaces();
    let mut ips = Vec::new();
    for spec in if opts.listen.is_empty() { vec!["localhost".to_string()] } else { opts.listen.clone() } {
        for ip in access::listen_addresses(&spec, &interfaces).map_err(|e| anyhow::anyhow!(e))? {
            if !ips.contains(&ip) {
                ips.push(ip);
            }
        }
    }
    let names: Vec<String> = opts
        .allow_host
        .iter()
        .map(|n| access::check_host_name(n))
        .collect::<Result<_, _>>()
        .map_err(|e| anyhow::anyhow!(e))?;
    let home = leeway_core::config::home();
    let token = access::lasting_key(&home, opts.new_key).map_err(|e| anyhow::anyhow!(e))?;
    if opts.new_key {
        leeway_app::web::devices::remove(&home, None).map_err(|e| anyhow::anyhow!(e))?;
        println!("Made a new key and signed out every browser.");
    }
    let where_ = ips.iter().map(|ip| ip.to_string()).collect::<Vec<_>>().join(", ");
    // The sessions run in Leeway's daemon, the desktop app's when it runs (see leeway_app::web::engine), so they are
    // the desktop app's too and keep running when this stops.
    let bind = |port: u16| {
        leeway_app::web::Server::bind_daemon(&ips, port, &names, token.clone())
            .map_err(|e| anyhow::anyhow!("could not listen on {where_} port {port}: {e}"))
    };
    let server = match opts.port {
        Some(p) => bind(p)?,
        None => bind(SERVE_PORT).or_else(|_| {
            eprintln!("Port {SERVE_PORT} is taken, so this runs on another one; the web app's own choices, such as its look, start fresh there.");
            bind(0)
        })?,
    };
    for addr in server.addrs() {
        println!("Leeway is serving at {}", server.url_for(*addr));
    }
    let port = server.addr().port();
    for n in &names {
        let at = if n.contains(':') { n.clone() } else { format!("{n} (or {n}:{port})") };
        println!(
            "It also answers to {at}; add #token={} to the address you open, or type the key there.",
            server.token()
        );
    }
    if ips.iter().all(|ip| ip.is_loopback()) && names.is_empty() {
        println!(
            "Only this computer can reach it, and the address carries a key: keep it to yourself. Ctrl-C stops it."
        );
    } else {
        println!(
            "The address carries a key that lets anyone who has it act as you: keep it to yourself. Ctrl-C stops it."
        );
    }
    let url = server.url();
    if !opts.no_browser && !leeway_app::backend::open_url(&url) {
        eprintln!("(Could not open a browser; open the address above yourself.)");
    }
    server.run();
    Ok(0)
}

/// `leeway relay` (see `leeway_app::relay`): on Unix a bridge to this user's host daemon (`leeway_app::hostd`),
/// elsewhere the backend itself.
fn relay(extra: Vec<String>) -> anyhow::Result<i32> {
    #[cfg(unix)]
    {
        leeway_app::hostd::relay_stdio(extra)?;
        Ok(0)
    }
    #[cfg(not(unix))]
    relay_here(extra)
}

/// `leeway hostd` (see `leeway_app::hostd`).
#[cfg(unix)]
fn hostd(extra: Vec<String>) -> anyhow::Result<i32> {
    let registry = base_registry(extra);
    let plugins = catalog()
        .iter()
        .map(|p| leeway_app::PluginInfo { name: p.name().into(), description: p.description().into() })
        .collect();
    leeway_app::hostd::run(registry, plugins)?;
    Ok(0)
}

#[cfg(not(unix))]
fn hostd(_extra: Vec<String>) -> anyhow::Result<i32> {
    anyhow::bail!("the host daemon runs on Linux and macOS")
}

/// The relay's backend in this process, where there is no host daemon.
#[cfg(not(unix))]
fn relay_here(extra: Vec<String>) -> anyhow::Result<i32> {
    let registry = base_registry(extra);
    let plugins = catalog()
        .iter()
        .map(|p| leeway_app::PluginInfo { name: p.name().into(), description: p.description().into() })
        .collect();
    let input = Box::new(std::io::BufReader::new(std::io::stdin()));
    leeway_app::relay::serve(registry, plugins, input, Box::new(std::io::stdout()));
    Ok(0)
}

/// `leeway logs`: the newest lines that `q` keeps, then, with `follow`, new ones as they are written.
fn logs(q: &leeway_log::Query, follow: bool, json: bool) -> anyhow::Result<i32> {
    if !leeway_log::LEVELS.contains(&q.level.as_deref().unwrap_or("info")) {
        anyhow::bail!("the level is one of {}", leeway_log::LEVELS.join(", "));
    }
    let show = |e: &leeway_log::Entry| {
        if json {
            println!("{}", serde_json::to_string(e).unwrap_or_default());
        } else {
            println!("{}", e.plain());
        }
    };
    let entries = leeway_log::read(q);
    if entries.is_empty() && !follow {
        println!(
            "Nothing in the log{}. The files are in {}.",
            if q.level.as_deref() == Some("info") && q.target.is_none() && q.session.is_none() {
                ""
            } else {
                " that fits"
            },
            leeway_log::dir().display()
        );
    }
    entries.iter().for_each(show);
    if !follow {
        return Ok(0);
    }
    // Follow today's file (and the next day's when the date changes) from its end.
    let mut path = leeway_log::files().last().map(|f| f.1.clone());
    let mut at = path.as_ref().and_then(|p| std::fs::metadata(p).ok()).map(|m| m.len()).unwrap_or(0);
    loop {
        std::thread::sleep(std::time::Duration::from_millis(500));
        let newest = leeway_log::files().last().map(|f| f.1.clone());
        if newest != path {
            path = newest;
            at = 0;
        }
        let Some(p) = &path else { continue };
        let Ok(text) = std::fs::read(p) else { continue };
        if (text.len() as u64) <= at {
            continue;
        }
        let new = String::from_utf8_lossy(&text[at as usize..]).to_string();
        let whole = new.rfind('\n').map(|i| i + 1).unwrap_or(0);
        for e in new[..whole].lines().filter_map(leeway_log::Entry::parse).filter(|e| q.keeps(e)) {
            show(&e);
        }
        at += whole as u64;
    }
}

fn main() {
    // Inside a sandboxed command's own network, this program carries its connections to the proxy (see leeway-sandbox).
    leeway_core::sandbox::sb::net::relay_if_asked();
    leeway_app::secrets::askpass_if_asked();
    // Run as the agent's `browser` command (see leeway_browser::cli): do that and exit.
    leeway_app::browser::cli::run_if_asked();
    // Started by `leeway serve` as Leeway's daemon, when the desktop app's isn't running, or as the daemon's terminal
    // keeper (see leeway_app::daemon, leeway_app::keeper): serve and exit.
    leeway_app::keeper::run_if_asked();
    leeway_app::daemon::run_if_asked(|| (base_registry(Vec::new()), plugin_infos()));
    let cli = Cli::parse();
    if cli.debug_hooks {
        // Read where the hooks run (the agent and the session's log), here and in any process this one starts.
        std::env::set_var("LEEWAY_DEBUG_HOOKS", "1");
    }
    let app = match &cli.command {
        Some(Cmd::Serve { .. }) => "serve",
        Some(Cmd::Relay) => "relay",
        Some(Cmd::Hostd) => "hostd",
        Some(Cmd::Scheduler { .. }) => "scheduler",
        Some(Cmd::Acp { .. }) => "acp",
        _ => "cli",
    };
    // Reading the log doesn't add to it.
    if !matches!(cli.command, Some(Cmd::Logs { .. })) {
        leeway_app::settings::DesktopSettings::load(&leeway_core::config::home()).logs.start_log(app, true, cli.debug);
    }
    let code = match run(cli) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("leeway: {e:#}");
            2
        }
    };
    std::process::exit(code);
}

fn run(cli: Cli) -> anyhow::Result<i32> {
    let cwd = std::env::current_dir()?;
    let root = Session::root();
    // What may run a model or reach a server reads the keys saved in Leeway first (the app's own backend does this
    // itself in serve and relay).
    let quiet = matches!(
        cli.command,
        Some(
            Cmd::Secrets { .. }
                | Cmd::Logs { .. }
                | Cmd::Trace { .. }
                | Cmd::Serve { .. }
                | Cmd::Relay
                | Cmd::Hostd
                | Cmd::Sessions { .. }
                | Cmd::Projects { .. }
                | Cmd::Bot { .. }
                | Cmd::Sections { .. }
                | Cmd::Workbench { .. }
                | Cmd::Plugins
                | Cmd::Skills { .. }
                | Cmd::Sandbox
                | Cmd::Hooks { .. }
        )
    );
    if !quiet {
        secrets_cmd::load_saved_keys();
    }
    match &cli.command {
        Some(Cmd::Logs { follow, level, from, session, lines, json }) => {
            let q = leeway_log::Query {
                level: Some(level.clone()),
                target: from.clone(),
                session: session.clone(),
                limit: *lines,
            };
            return logs(&q, *follow, *json);
        }
        Some(Cmd::Trace { action }) => return trace_cmd::run(action),
        Some(Cmd::Secrets { action }) => {
            return secrets_cmd::run(action.as_ref().unwrap_or(&secrets_cmd::SecretsCmd::Status))
        }
        Some(Cmd::Sessions { all, limit }) => {
            let rows = Session::list(&root);
            let rows: Vec<_> = rows.into_iter().filter(|(_, m)| *all || m.cwd == cwd).take(*limit).collect();
            if rows.is_empty() {
                println!("No sessions{}.", if *all { "" } else { " in this directory (try --all)" });
            }
            for (s, m) in rows {
                let cost = if m.meter.cost_known { format!("${:.2}", m.meter.cost_usd) } else { "cost unknown".into() };
                println!(
                    "{}  {:<16} {:>4} turns  {:>10}  {}  {}",
                    m.session_id,
                    m.status,
                    m.meter.turn,
                    cost,
                    m.title.unwrap_or_default(),
                    if *all { s.dir.display().to_string() } else { String::new() }
                );
            }
            return Ok(0);
        }
        Some(Cmd::Projects { all }) => {
            let store = leeway_core::project::Projects::load(&leeway_core::project::default_path())?;
            // Bots are listed by `leeway bot`.
            let shown: Vec<_> = store.projects.iter().filter(|p| !p.is_bot() && (*all || !p.archived)).collect();
            if shown.is_empty() {
                println!(
                    "No projects{}. Make one in the desktop app or `leeway serve`.",
                    if *all { "" } else { " (try --all)" }
                );
            }
            let sessions = Session::list(&root);
            // Grouped as in the sidebar: each section in order, then the projects in none.
            let mut shown = shown;
            let place = |p: &leeway_core::project::Project| {
                store.section_of(p).and_then(|s| store.sections.iter().position(|x| x.id == s.id)).unwrap_or(usize::MAX)
            };
            shown.sort_by_key(|p| place(p));
            let mut heading: Option<Option<String>> = None;
            for p in shown {
                let section = store.section_of(p).map(|s| s.name.clone());
                if !store.sections.is_empty() && heading.as_ref() != Some(&section) {
                    println!("[{}]", section.as_deref().unwrap_or("no section"));
                    heading = Some(section);
                }
                let chats = sessions
                    .iter()
                    .filter(|(_, m)| m.project.as_ref() == Some(&p.id) && !store.is_archived(&m.session_id))
                    .count();
                let marks = [(p.pinned, " pinned"), (p.archived, " archived")]
                    .iter()
                    .filter(|(on, _)| *on)
                    .map(|(_, t)| *t)
                    .collect::<String>();
                println!("{}  ({}){marks}  {chats} chat(s)\n  working folder: {}", p.name, p.id, p.workdir.label());
                for f in &p.sources {
                    println!("  source: {}", f.label());
                }
            }
            return Ok(0);
        }
        Some(Cmd::Sandbox) => {
            let cfg = new_config(&cli)?;
            return sandbox_cmd(&cfg);
        }
        Some(Cmd::Skills { action }) => {
            let cfg = new_config(&cli)?;
            let r = registry(&cfg, &cwd, &cli.plugins)?;
            let skills = r.skills(&cwd);
            if let Some(a) = action {
                return skills_cmd::run(a, &skills, &cfg, &cwd);
            }
            if skills.is_empty() {
                println!(
                    "No skills. A skill is a directory with a SKILL.md that opens with `name:` and `description:`, in:"
                );
                for d in leeway_core::skills::DirSkillSource::standard(&cwd, cfg.load_project_files).dirs {
                    println!("  {}", d.display());
                }
            }
            for s in skills {
                let hidden = if s.model_invocation { "" } else { " (not offered to the model)" };
                println!("{}: {}{}\n  {}", s.name, s.description, hidden, s.path.display());
            }
            return Ok(0);
        }
        Some(Cmd::Plugins) => {
            let cfg = new_config(&cli)?;
            let on = enabled_plugins(&cfg, &cli.plugins);
            let mark = |n: &str| if on.iter().any(|x| x == n) { "on " } else { "   " };
            println!("Compiled in:");
            let cat = catalog();
            if cat.is_empty() {
                println!("  none");
            }
            for p in cat {
                println!("  {}{:<16} {}", mark(p.name()), p.name(), p.description());
            }
            println!(
                "Folders ({}):",
                leeway_core::manifest::plugin_roots(&cwd, cfg.load_project_files)
                    .iter()
                    .map(|d| d.display().to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            );
            let found = DirPlugin::list(&cwd, cfg.load_project_files);
            if found.is_empty() {
                println!("  none; a plugin is a folder with a plugin.json");
            }
            for p in found {
                match p {
                    Ok(p) => println!("  {}{:<16} {}  ({})", mark(&p.name), p.name, p.description, p.dir.display()),
                    Err(e) => println!("  unreadable: {e}"),
                }
            }
            println!("Turn one on with \"plugins\": [NAME] in config.json, or --plugin NAME.");
            plugin_cmd::list_installed(&leeway_market::Store::default())?;
            return Ok(0);
        }
        Some(Cmd::Plugin { action }) => {
            return plugin_cmd::run(action.as_ref().unwrap_or(&plugin_cmd::PluginCmd::List), &cwd);
        }
        Some(Cmd::Bot { action }) => return bot_cmd::run(action.as_ref().unwrap_or(&bot_cmd::BotCmd::List)),
        Some(Cmd::Sections { action }) => return section_cmd(action.as_ref().unwrap_or(&SectionCmd::List)),
        Some(Cmd::Workbench { action }) => return workbench_cmd(action.as_ref().unwrap_or(&WorkbenchCmd::List)),
        Some(Cmd::Schedule { action }) => {
            let extra = cli.plugins.clone();
            return schedule_cmd::run(action.as_ref().unwrap_or(&schedule_cmd::ScheduleCmd::List), || {
                base_registry(extra)
            });
        }
        Some(Cmd::Scheduler { action }) => {
            let extra = cli.plugins.clone();
            return schedule_cmd::scheduler_cmd(action.as_ref().unwrap_or(&schedule_cmd::SchedulerCmd::Status), || {
                base_registry(extra)
            });
        }
        Some(Cmd::Providers) => {
            let cfg = new_config(&cli)?;
            let r = registry(&cfg, &cwd, &cli.plugins)?;
            models_cmd::providers(&r, &cfg);
            return Ok(0);
        }
        Some(Cmd::Models { provider, model, refresh, json }) => {
            let cfg = new_config(&cli)?;
            let r = registry(&cfg, &cwd, &cli.plugins)?;
            return models_cmd::models(&r, &cfg, provider.as_deref(), model.as_deref(), *refresh, *json);
        }
        Some(Cmd::Acp { allow_all, login }) => {
            if *login {
                return Ok(login::login("chatgpt", false, None, false));
            }
            let setup = acp::Setup {
                config: new_config(&cli)?,
                flags: flag_layer(&cli),
                plugins: cli.plugins.clone(),
                root: root.clone(),
                ask: !*allow_all,
                provider: None,
            };
            let stdin = std::io::stdin();
            acp::serve(stdin.lock(), Box::new(std::io::stdout()), setup);
            return Ok(0);
        }
        Some(Cmd::Tools { action }) => {
            let cfg = new_config(&cli)?;
            let r = registry(&cfg, &cwd, &cli.plugins)?;
            return tools_cmd::run(action.as_ref(), &r, &cfg, &cwd, mcp_servers(&cfg, &cwd, &cli.plugins));
        }
        Some(Cmd::Hooks { action }) => {
            let cfg = new_config(&cli)?;
            let r = registry(&cfg, &cwd, &cli.plugins)?;
            let off = cfg.disable_all_hooks.then(|| {
                if cli.no_hooks {
                    "--no-hooks was given".to_string()
                } else {
                    format!("disable_all_hooks is on in {}", leeway_core::config::home().join("config.json").display())
                }
            });
            return hooks_cmd::run(action, &r, off.as_deref(), &cwd, &root);
        }
        Some(Cmd::Mcp { action }) => {
            let cfg = new_config(&cli)?;
            let servers = mcp_servers(&cfg, &cwd, &cli.plugins);
            if servers.is_empty() {
                println!(
                    "No MCP servers. Add them under \"mcp_servers\" in {}.",
                    leeway_core::config::home().join("config.json").display()
                );
                return Ok(if action.is_some() { 2 } else { 0 });
            }
            if let Some(action) = action {
                return Ok(mcp_auth(action, &servers));
            }
            let c = leeway_mcp::connect(&servers, &cwd);
            let default = leeway_mcp::Mode::parse(&cfg.mcp_mode).unwrap_or(leeway_mcp::Mode::Tools);
            let store = leeway_mcp::auth::Store::load(&leeway_mcp::auth_path()).unwrap_or_default();
            for client in &c.clients {
                let tools: Vec<&Arc<leeway_mcp::McpTool>> =
                    c.tools.iter().filter(|t| t.server() == client.name()).collect();
                let mode = tools.first().and_then(|t| t.mode).unwrap_or(default);
                let how = match mode {
                    leeway_mcp::Mode::Tools => "",
                    leeway_mcp::Mode::Code => ", code mode (the mcp command)",
                    leeway_mcp::Mode::Both => ", as tools and in code mode",
                };
                let url = servers.get(client.name()).and_then(|v| v.get("url")).and_then(Value::as_str);
                let signed = match url {
                    Some(u) if store.key(u).is_some() => ", with an API key",
                    Some(u) if store.signed_in(u) => ", signed in",
                    _ => "",
                };
                println!("{}: {} tool(s){how}{signed}", client.name(), tools.len());
                for t in tools {
                    println!("  {}", leeway_core::tool::Tool::spec(t.as_ref()).name);
                }
            }
            for f in &c.failures {
                println!("{}: failed: {}", f.server, f.error);
            }
            return Ok(if c.failures.is_empty() { 0 } else { 1 });
        }
        Some(Cmd::Login { service, new, account, no_browser, status }) => {
            return Ok(if *status {
                login::status()
            } else {
                login::login(service, *new, account.as_deref(), *no_browser)
            });
        }
        Some(Cmd::Logout { service }) => return Ok(login::logout(service)),
        Some(Cmd::Serve { port, no_browser, listen, allow_host, new_key }) => {
            let opts = ServeOptions {
                port: *port,
                no_browser: *no_browser,
                listen: listen.clone(),
                allow_host: allow_host.clone(),
                new_key: *new_key,
            };
            return serve(&opts);
        }
        Some(Cmd::Relay) => return relay(cli.plugins.clone()),
        Some(Cmd::Hostd) => return hostd(cli.plugins.clone()),
        Some(Cmd::Remote { target, version, url, copy, check, args }) => {
            return remote(target, version.as_deref(), url.as_deref(), *copy, *check, args)
        }
        Some(Cmd::Config) => {
            println!("{}", serde_json::to_string_pretty(&new_config(&cli)?)?);
            return Ok(0);
        }
        None => {}
    }

    // Open or create the session.
    let mut draft = None;
    let existing = if let Some(id) = &cli.resume {
        Some(Session::find(&root, id)?)
    } else if let Some(id) = &cli.fork {
        let source = Session::find(&root, id)?;
        let (fork, next) = fork(&source, cli.fork_at)?;
        draft = next;
        Some(fork)
    } else if cli.cont {
        Some(
            Session::latest_for(&root, &cwd)
                .ok_or_else(|| anyhow::anyhow!("no session to continue in this directory"))?,
        )
    } else {
        None
    };
    let (mut session, mut config) = match existing {
        Some(s) => {
            let cfg = session_config(&s, &cli)?;
            (s, cfg)
        }
        None => match &cli.project {
            Some(name) => {
                let store = leeway_core::project::Projects::load(&leeway_core::project::default_path())?;
                let p = store.find(name)?;
                let dir = p.workdir.local_path().ok_or_else(|| {
                    anyhow::anyhow!(
                        "{}'s working folder is on another computer; sessions over SSH are not supported yet",
                        p.name
                    )
                })?;
                if !dir.is_dir() {
                    anyhow::bail!("{}'s working folder {} is not there", p.name, dir.display());
                }
                let mut cfg = new_config(&cli)?;
                apply_new_project_context(&mut cfg, p, dir);
                // Explicit CLI model/provider choices win. Otherwise honor the project's preferred model,
                // as the app does; an unavailable provider leaves the settings' model in place.
                if cli.provider.is_none() && cli.model.is_none() && p.model.is_some() {
                    let probe = registry(&cfg, dir, &cli.plugins)?;
                    apply_project_model(&mut cfg, p, &cli, &probe.provider_names());
                }
                let s = Session::create_with(&root, dir, &cfg, cli.task.is_none())?;
                s.save_meta(&leeway_core::session::Meta { project: Some(p.id.clone()), ..s.load_meta()? })?;
                (s, cfg)
            }
            None => {
                let mut cfg = new_config(&cli)?;
                leeway_app::workbenches::catalog().settle(&mut cfg, None);
                let s = Session::create_with(&root, &cwd, &cfg, cli.task.is_none())?;
                (s, cfg)
            }
        },
    };
    if cli.task.is_some() {
        if let Some(text) = &draft {
            eprintln!("[the fork ends before your message {:?}]", text.chars().take(80).collect::<String>());
        }
    }
    // Ctrl-C stops the session that is open now (a /fork opens another).
    let cancel: Arc<std::sync::Mutex<Arc<std::sync::atomic::AtomicBool>>> = Arc::default();
    let on_ctrlc = cancel.clone();
    let _ = ctrlc::set_handler(move || {
        if on_ctrlc.lock().map(|c| c.swap(true, Ordering::SeqCst)).unwrap_or(true) {
            std::process::exit(130); // a second Ctrl-C quits
        }
        eprintln!("\n[interrupting: the current step stops; press Ctrl-C again to quit]");
    });

    loop {
        // Keep the owned registry valid for the interactive CLI session. Resource changes
        // are refused until the CLI releases its claim (there is no live reload UI here).
        let owner = session.load_meta()?.space;
        let _space_claim = owner.as_deref().map(|id| leeway_core::space::claim(id, false)).transpose()?;
        if owner.is_some() { apply_saved_project_context(&mut config, &session.load_meta()?)?; }
        let workdir =
            config.workdir.clone().unwrap_or_else(|| session.load_meta().map(|m| m.cwd).unwrap_or(cwd.clone()));
        let mut reg = registry(&config, &workdir, &cli.plugins)?;
        leeway_mcp::search::skills::add_find_skills(&mut reg, &workdir, &config);
        let _mcp = add_mcp(&mut reg, &mcp_servers(&config, &workdir, &cli.plugins), &workdir, &config, cli.json);
        let mut agent = Agent::new(config, session, reg)?;
        // The spend limits set in the app (Settings › Session) apply here too.
        agent.set_spend_book(leeway_core::spend::SpendBook::default_book());
        if let Ok(mut c) = cancel.lock() {
            *c = agent.cancel_handle();
        }

        if let Some(task) = &cli.task {
            let json_mode = cli.json;
            let mut st = Shown::default();
            agent.set_observer(move |ev| show(ev, json_mode, false, &mut st));
            let (status, summary) = agent.run(task)?;
            if json_mode {
                println!(
                    "{}",
                    json!({"event": "finish", "status": status.as_str(), "summary": summary,
                                      "session": agent.meta.session_id})
                );
            } else {
                println!("{summary}");
                eprintln!(
                    "[{}] session {} | {}",
                    status.as_str(),
                    agent.meta.session_id,
                    agent
                        .meta
                        .meter
                        .status_line(agent.context_limit(), agent.meta.meter.elapsed_s)
                        .trim_start_matches("[harness] ")
                );
            }
            return Ok(if status.ok() { 0 } else { 1 });
        }

        use std::io::IsTerminal;
        let full = !cli.plain
            && std::io::stdin().is_terminal()
            && std::io::stdout().is_terminal()
            && std::env::var_os("LEEWAY_PLAIN").is_none();
        let next = if full { tui::run(agent, draft.take())? } else { interactive(agent, draft.take())? };
        match next {
            Next::Quit(code) => return Ok(code),
            Next::Open(s, text) => {
                config = session_config(&s, &cli)?;
                session = s;
                draft = text;
            }
        }
    }
}

/// What an interactive display asks for when it stops: quit, or go on in another session (a fork), with a message to
/// put in the box.
pub enum Next {
    Quit(i32),
    Open(Session, Option<String>),
}

/// New project sessions get current project context and the workbench chosen at creation.
fn apply_new_project_context(config: &mut Config, project: &leeway_core::project::Project, dir: &Path) {
    config.workdir = Some(dir.to_path_buf());
    config.source_dirs = project.source_dirs();
    project.apply(config);
    leeway_app::workbenches::catalog().settle(config, project.workbench.as_deref());
}

fn apply_project_model(config: &mut Config, project: &leeway_core::project::Project, cli: &Cli, providers: &[String]) {
    if cli.provider.is_some() || cli.model.is_some() {
        return;
    }
    let Some((provider, model)) = project.model.as_deref().and_then(|v| v.split_once('/')) else { return };
    let (provider, model) = (provider.trim(), model.trim());
    if model.is_empty() || !providers.iter().any(|p| p == provider) {
        return;
    }
    config.select_provider(provider);
    config.model = model.into();
    // Endpoint/key flags explicitly belong to the chosen model, even if its provider was chosen by the project.
    if cli.api_base.is_some() {
        config.api_base = cli.api_base.clone();
    }
    if cli.api_key_env.is_some() {
        config.api_key_env = cli.api_key_env.clone();
    }
}

/// Refresh project fields that are intentionally never serialized with a session. Saved model, workbench, and
/// source folders still belong to that session and are not reselected. Deleted projects leave ordinary chats.
fn apply_saved_project_context(config: &mut Config, meta: &leeway_core::session::Meta) -> anyhow::Result<()> {
    apply_saved_project_context_from(config, meta, &leeway_core::project::default_path())
}

fn apply_saved_project_context_from(
    config: &mut Config,
    meta: &leeway_core::session::Meta,
    projects_path: &Path,
) -> anyhow::Result<()> {
    use leeway_core::config::WorkspaceOwner;
    match meta.workspace_owner()? {
        WorkspaceOwner::Space(id) => {
            // Spaces have their own store, never the similarly named Project record.
            let space_path = projects_path.with_file_name("spaces.json");
            let store = leeway_core::space::Spaces::load(&space_path)?;
            let space = store.get(id).ok_or_else(|| anyhow::anyhow!("the session's Space no longer exists"))?;
            space.apply(config)?;
        }
        WorkspaceOwner::Project(id) => {
            let store = leeway_core::project::Projects::load(projects_path)?;
            if let Some(project) = store.get(id) {
                project.apply(config);
            }
        }
        WorkspaceOwner::Standalone => {}
    }
    Ok(())
}

/// The settings of an existing session: home, saved settings, flags, then the project's live context.
fn session_config(s: &Session, cli: &Cli) -> anyhow::Result<Config> {
    let meta = s.load_meta()?;
    let home = Config::read_layer(&leeway_core::config::home().join("config.json"))?;
    let own = Config::read_layer(&s.config_path())?;
    let mut config = Config::layered(&[home, own, flag_layer(cli)])?;
    apply_saved_project_context(&mut config, &meta)?;
    Ok(config)
}

/// A fork of `session` next to it: the whole conversation, or with `keep`, only its first `keep` messages and their
/// replies, with the text of the message after them (to send again, changed).
pub fn fork(session: &Session, keep: Option<usize>) -> anyhow::Result<(Session, Option<String>)> {
    session.load_meta()?;
    let root = session.dir.parent().map(Path::to_path_buf).unwrap_or_else(Session::root);
    match keep {
        Some(n) => session.fork_before(&root, n),
        None => {
            let n = session.items()?.len();
            Ok((session.fork_at(&root, n)?, None))
        }
    }
}

/// `/fork` or `/fork N` typed in an interactive display: Some(Some(N)) / Some(None), or None for anything else.
pub fn fork_command(text: &str) -> Option<Result<Option<usize>, String>> {
    let rest = text.strip_prefix("/fork")?;
    if !rest.is_empty() && !rest.starts_with(char::is_whitespace) {
        return None;
    }
    let rest = rest.trim();
    Some(if rest.is_empty() {
        Ok(None)
    } else {
        rest.parse::<usize>().map(Some).map_err(|_| format!("/fork takes a number of messages to keep, not {rest:?}"))
    })
}

/// The line an interactive display shows when it opens a fork.
pub fn forked_note(agent: &Agent) -> Option<String> {
    let from = agent.meta.forked_from.as_deref()?;
    let title = Session::find_exact(&Session::root(), from)
        .and_then(|s| s.load_meta().ok())
        .and_then(|m| m.title)
        .map(|t| format!(" ({t})"))
        .unwrap_or_default();
    Some(format!("a fork of session {from}{title}; that session is unchanged"))
}

fn interactive(mut agent: Agent, draft: Option<String>) -> anyhow::Result<Next> {
    let mut st = Shown::default();
    agent.set_observer(move |ev| show(ev, false, true, &mut st));
    eprintln!(
        "leeway {} | {} on {} | session {}\n{}\nType a message. /help for commands, Ctrl-D to quit.",
        leeway_core::VERSION,
        agent.config.model,
        agent.config.provider,
        agent.meta.session_id,
        agent.workdir().display()
    );
    if let Some(note) = forked_note(&agent) {
        eprintln!("[{note}]");
    }
    if let Some(text) = draft {
        eprintln!("[the fork ends before your message:]\n{text}");
    }
    let stdin = std::io::stdin();
    let mut lines = stdin.lock().lines();
    loop {
        eprint!("\n› ");
        let _ = std::io::stderr().flush();
        let Some(line) = lines.next() else { break };
        let line = line?;
        let text = line.trim();
        if text.is_empty() {
            continue;
        }
        if let Some(keep) = fork_command(text) {
            match keep.map_err(anyhow::Error::msg).and_then(|k| fork(&agent.session, k)) {
                Ok((f, next)) => return Ok(Next::Open(f, next)),
                Err(e) => eprintln!("[fork failed: {e:#}]"),
            }
            continue;
        }
        match text {
            "/exit" | "/quit" => break,
            "/undo" => {
                match agent.undo() {
                    Ok(Some(u)) => {
                        let files = match (&u.files, &u.files_note) {
                            (Some(f), _) if f.is_empty() => "; no files had changed".to_string(),
                            (Some(f), _) => format!("; {} file(s) restored", f.len()),
                            (None, Some(n)) => format!("; {n}"),
                            (None, None) => String::new(),
                        };
                        eprintln!("[undone: {:?}{files}]", u.text.chars().take(80).collect::<String>());
                    }
                    Ok(None) => eprintln!("[nothing to undo]"),
                    Err(e) => eprintln!("[undo failed: {e:#}]"),
                }
                continue;
            }
            "/compact" => {
                match agent.compact() {
                    Ok(Some((b, a))) => eprintln!("[compacted: {b} -> {a} items]"),
                    Ok(None) => eprintln!("[nothing to compact yet]"),
                    Err(e) => eprintln!("[{e:#}]"),
                }
                continue;
            }
            "/help" => {
                eprintln!(
                    "{}",
                    tui::HELP
                        .split("\nKeys:")
                        .next()
                        .unwrap_or("")
                        .replace("/clear    clear the screen (the conversation is kept)\n", "")
                );
                continue;
            }
            "/status" => {
                eprintln!("{}", agent.meta.meter.status_line(agent.context_limit(), agent.meta.meter.elapsed_s));
                continue;
            }
            "/context" => {
                eprintln!("{}", agent.session.transcript_path().display());
                continue;
            }
            _ => {}
        }
        let (status, summary) = agent.submit(text, vec![])?;
        match status {
            RunStatus::Replied => {}
            RunStatus::Interrupted => eprintln!("[interrupted]"),
            other => eprintln!("[{}] {}", other.as_str(), summary),
        }
    }
    Ok(Next::Quit(0))
}

/// What the plain display remembers between events: whether reply text is being streamed onto the screen.
#[derive(Default)]
struct Shown {
    streaming: bool,
    thinking: bool,
}

fn show(ev: &Event, json_mode: bool, interactive: bool, st: &mut Shown) {
    if let Event::Hook { runs, messages, .. } = ev {
        if st.streaming {
            if interactive {
                println!();
            } else {
                eprintln!();
            }
            st.streaming = false;
        }
        for run in runs {
            if json_mode {
                println!("{}", run.response_event());
            }
            if leeway_core::hooks::debug_on() {
                eprintln!("{}", run.debug_line());
            }
        }
        for m in messages {
            eprintln!("[{m}]");
        }
        return;
    }
    if json_mode {
        let v = match ev {
            Event::ModelCall { turn } => json!({"event": "model_call", "turn": turn}),
            Event::Delta { text, reasoning } => json!({"event": "delta", "text": text, "reasoning": reasoning}),
            Event::Assistant { text } => json!({"event": "assistant", "text": text}),
            Event::ToolStart { name, args, .. } => json!({"event": "tool_start", "tool": name, "args": args}),
            Event::ToolEnd { call_id, name, ok, output, outcome, duration_s } => {
                json!({"event": "tool_end", "call_id": call_id, "tool": name, "ok": ok, "output": output, "outcome": outcome, "duration_s": duration_s})
            }
            Event::Note { text } => json!({"event": "note", "text": text}),
            Event::Retry { reason, wait_s, attempt } => {
                json!({"event": "retry", "reason": reason, "wait_s": wait_s, "attempt": attempt})
            }
            Event::TranscriptEdit { when, before, after } => {
                json!({"event": "transcript_edit", "when": when, "before": before, "after": after})
            }
            Event::Spend { report } => json!({"event": "spend", "report": report}),
            Event::Report { text } => json!({"event": "report", "text": text}),
            Event::Plan { plan } => json!({"event": "plan", "plan": plan}),
            Event::Artifacts { added } => json!({"event": "artifacts", "added": added}),
            Event::HookStatus { text } => json!({"event": "hook_status", "text": text}),
            Event::Worktree { workdir, branch, .. } => {
                json!({"event": "worktree", "workdir": workdir, "branch": branch})
            }
            Event::Hook { .. } => return,
        };
        println!("{v}");
        return;
    }
    let out = |s: &str, nl: bool| {
        if interactive {
            print!("{s}{}", if nl { "\n" } else { "" });
            let _ = std::io::stdout().flush();
        } else {
            eprint!("{s}{}", if nl { "\n" } else { "" });
            let _ = std::io::stderr().flush();
        }
    };
    if let Event::Delta { text, reasoning } = ev {
        if *reasoning {
            if !st.thinking {
                eprint!("\n[thinking] ");
                st.thinking = true;
            }
            eprint!("\x1b[2m{text}\x1b[0m");
            let _ = std::io::stderr().flush();
            return;
        }
        if !st.streaming {
            out("\n", false);
            st.streaming = true;
        }
        out(text, false);
        return;
    }
    if st.thinking {
        eprintln!();
        st.thinking = false;
    }
    match ev {
        Event::Assistant { .. } if st.streaming => {
            out("", true);
            st.streaming = false;
        }
        Event::Assistant { text } => {
            if interactive {
                println!("\n{text}");
            } else {
                eprintln!("\n{text}");
            }
        }
        Event::ToolStart { name, args, .. } => {
            let what = args
                .get("description")
                .and_then(Value::as_str)
                .or_else(|| args.get("command").and_then(Value::as_str))
                .unwrap_or(name);
            eprintln!("• {what}");
        }
        Event::ToolEnd { output, .. } => {
            let lines: Vec<&str> = output.lines().collect();
            let shown = if lines.len() > 6 {
                let mut v: Vec<String> = lines[..3].iter().map(|s| s.to_string()).collect();
                v.push(format!("… {} more lines", lines.len() - 5));
                v.extend(lines[lines.len() - 2..].iter().map(|s| s.to_string()));
                v
            } else {
                lines.iter().map(|s| s.to_string()).collect()
            };
            for l in shown {
                let l: String = l.chars().take(200).collect();
                eprintln!("  │ {l}");
            }
        }
        Event::Retry { reason, wait_s, attempt } => {
            if st.streaming {
                out("", true);
                st.streaming = false;
            }
            eprintln!("[retry {attempt} in {wait_s:.1}s: {reason}]")
        }
        Event::Delta { .. } => {}
        Event::TranscriptEdit { before, after, .. } => {
            eprintln!("[the model edited its context: {before} -> {after} items]")
        }
        Event::HookStatus { text: Some(text) } => eprintln!("[{text}]"),
        Event::Worktree { workdir, branch, .. } => {
            eprintln!("[working in the worktree {} on branch {branch}]", workdir.display())
        }
        Event::HookStatus { text: None }
        | Event::Artifacts { .. }
        | Event::Note { .. }
        | Event::ModelCall { .. }
        | Event::Spend { .. }
        | Event::Report { .. }
        | Event::Plan { .. }
        | Event::Hook { .. } => {}
    }
}

/// `leeway sandbox`: what enforces the sandbox here, the policy in force, and a check that a command in it can change
/// its working folder but not a file in the home folder.
fn sandbox_cmd(cfg: &Config) -> anyhow::Result<i32> {
    use leeway_core::sandbox::sb;
    let status = sb::status();
    let policy = leeway_core::sandbox::policy(cfg).effective();
    if status.available {
        println!("Sandbox: {} works here.", status.label);
    } else {
        println!("Sandbox: can't start here: {}", status.label);
        if let Some(fix) = &status.fix {
            println!("  {fix}");
        }
    }
    if policy.enabled {
        println!("Policy: on, {}. {}", policy.preset.label(), policy.summary());
    } else {
        println!(
            "Policy: off (turn it on in Settings > Sandbox, or \"sandbox\": {{\"enabled\": true}} in config.json)."
        );
    }
    let Ok(backend) = sb::backend() else { return Ok(1) };
    let tmp = std::env::temp_dir().join(format!("leeway-sandbox-check-{}", std::process::id()));
    let work = tmp.join("work");
    std::fs::create_dir_all(&work)?;
    let check = sb::Policy { enabled: true, ..policy.clone() }.effective();
    let check =
        if check.preset == sb::Preset::ReadOnly { sb::Policy { enabled: true, ..Default::default() } } else { check };
    let vars = leeway_core::sandbox::vars(cfg, &work, &tmp.join("session"), &Default::default());
    let resolved = vars.resolve(&check);
    let home = vars.home.clone();
    let probe = home.join(format!(".leeway-sandbox-check-{}", std::process::id()));
    let run = |script: &str| {
        resolved
            .command(backend, "/bin/sh", ["-c", script])
            .current_dir(&work)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    };
    let inside = run("echo ok > inside.txt") && work.join("inside.txt").is_file();
    let outside = run(&format!("echo no > '{}'", probe.display()));
    let leaked = probe.exists();
    let _ = std::fs::remove_file(&probe);
    let _ = std::fs::remove_dir_all(&tmp);
    println!(
        "Check: {} the working folder; {} a file in the home folder.",
        if inside { "can change" } else { "CAN'T change" },
        if outside || leaked { "CAN change" } else { "can't change" }
    );
    Ok(if inside && !outside && !leaked { 0 } else { 1 })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flags_become_settings() {
        let cli = Cli::parse_from([
            "leeway",
            "--provider",
            "anthropic",
            "--max-turns",
            "5",
            "--plugin",
            "example",
            "-p",
            "x",
        ]);
        let layer = flag_layer(&cli);
        assert_eq!(layer["provider"], "anthropic");
        assert_eq!(layer["max_turns"], 5);
        assert_eq!(cli.plugins, vec!["example"]);
    }

    #[test]
    fn schedule_commands_parse() {
        use schedule_cmd::{ScheduleCmd, SchedulerCmd};
        let cli = Cli::try_parse_from([
            "leeway",
            "schedule",
            "add",
            "--name",
            "Triage",
            "--instructions",
            "Sort the issues.",
            "--every",
            "weekdays",
            "--at",
            "09:00,17:30",
            "--permissions",
            "bypass",
        ])
        .unwrap();
        let Some(Cmd::Schedule { action: Some(ScheduleCmd::Add { fields }) }) = cli.command else { panic!("not add") };
        assert_eq!(fields.at, vec!["09:00", "17:30"]);
        assert_eq!(fields.permissions.as_deref(), Some("bypass"));
        let cli = Cli::try_parse_from(["leeway", "schedule", "edit", "triage", "--rename", "Issues", "--every", "2h"])
            .unwrap();
        assert!(matches!(cli.command, Some(Cmd::Schedule { action: Some(ScheduleCmd::Edit { .. }) })));
        assert!(
            Cli::try_parse_from(["leeway", "schedule", "add", "--folder", "/tmp"]).is_err(),
            "no folders: a project or home"
        );
        assert!(matches!(
            Cli::parse_from(["leeway", "scheduler", "install"]).command,
            Some(Cmd::Scheduler { action: Some(SchedulerCmd::Install) })
        ));
        assert!(matches!(Cli::parse_from(["leeway", "schedule"]).command, Some(Cmd::Schedule { action: None })));
    }

    #[test]
    fn login_commands_parse_and_explain() {
        let cli = Cli::parse_from(["leeway", "login", "--new", "--no-browser"]);
        assert!(
            matches!(cli.command, Some(Cmd::Login { ref service, new: true, no_browser: true, .. }) if service == "chatgpt")
        );
        let cli = Cli::try_parse_from(["leeway", "serve", "--port", "4870", "--no-browser"]).unwrap();
        assert!(matches!(cli.command, Some(Cmd::Serve { port: Some(4870), no_browser: true, new_key: false, .. })));
        let cli = Cli::try_parse_from(["leeway", "serve"]).unwrap();
        assert!(
            matches!(cli.command, Some(Cmd::Serve { port: None, no_browser: false, ref listen, .. }) if listen.is_empty())
        );
        let cli = Cli::try_parse_from([
            "leeway",
            "serve",
            "--listen",
            "tailscale",
            "--listen",
            "localhost",
            "--allow-host",
            "box.tail1.ts.net",
            "--new-key",
        ])
        .unwrap();
        assert!(matches!(
            cli.command,
            Some(Cmd::Serve { ref listen, ref allow_host, new_key: true, .. })
                if listen == &["tailscale", "localhost"] && allow_host == &["box.tail1.ts.net"]
        ));
        assert!(matches!(
            Cli::parse_from(["leeway", "remote", "box", "--copy"]).command,
            Some(Cmd::Remote { ref target, copy: true, check: false, .. }) if target == "box"
        ));
        assert!(matches!(
            Cli::parse_from(["leeway", "remote", "box", "--", "acp", "--allow-all"]).command,
            Some(Cmd::Remote { ref args, .. }) if args == &["acp", "--allow-all"]
        ));
        assert!(login::other_service("anthropic").unwrap().contains("does not allow"));
        assert!(login::other_service("gcloud").unwrap().contains("application-default login"));
        assert!(login::other_service("nope").is_none());
    }

    #[test]
    fn project_flag_starts_a_new_session_only() {
        let cli = Cli::try_parse_from(["leeway", "--project", "Billing", "-p", "hi"]).unwrap();
        assert_eq!(cli.project.as_deref(), Some("Billing"));
        assert!(Cli::try_parse_from(["leeway", "--project", "Billing", "--continue"]).is_err());
        assert!(Cli::try_parse_from(["leeway", "--project", "Billing", "-C", "/tmp"]).is_err());
        assert!(matches!(Cli::parse_from(["leeway", "projects", "--all"]).command, Some(Cmd::Projects { all: true })));
        assert!(matches!(
            Cli::parse_from(["leeway", "sections", "file", "Billing"]).command,
            Some(Cmd::Sections { action: Some(SectionCmd::File { section: None, .. }) })
        ));
        assert!(matches!(Cli::parse_from(["leeway", "sections"]).command, Some(Cmd::Sections { action: None })));
        assert!(matches!(Cli::parse_from(["leeway", "bot"]).command, Some(Cmd::Bot { action: None })));
        assert!(Cli::try_parse_from(["leeway", "bot", "add", "Scout"]).is_err(), "a bot needs a purpose");
        assert!(matches!(
            Cli::parse_from(["leeway", "bot", "add", "Scout", "--purpose", "Watches prices"]).command,
            Some(Cmd::Bot { action: Some(bot_cmd::BotCmd::Add { tone: 0, .. }) })
        ));
    }

    #[test]
    fn project_context_refreshes_live_fields_without_replacing_saved_choices() {
        use leeway_core::project::{Draft, Folder, Projects};
        let tmp = tempfile::tempdir().unwrap();
        let work = tmp.path().join("work");
        let source = tmp.path().join("source");
        std::fs::create_dir_all(&work).unwrap();
        std::fs::create_dir_all(&source).unwrap();
        let mut projects = Projects::default();
        let mut p = projects
            .create(Draft {
                name: "Fixture".into(),
                workdir: Some(Folder::local(work.clone())),
                sources: vec![Folder::local(source.clone())],
                ..Draft::default()
            })
            .unwrap();
        p.model = Some("other/preferred".into());
        p.mcp_servers.insert("fixture".into(), json!({"command": "never-started"}));
        p.plugins.push("fixture@local".into());
        p.network = Some(serde_json::from_value(json!({"mode": "allowlist", "allow": ["example.invalid"]})).unwrap());
        let mut cfg = Config::layered(&[json!({
            "provider": "base", "model": "default", "headers": {"X-Fake-Sentinel": "base"}
        })])
        .unwrap();
        apply_new_project_context(&mut cfg, &p, &work);
        assert_eq!(cfg.project.as_deref(), Some(p.id.as_str()));
        assert_eq!(cfg.source_dirs, p.source_dirs());
        assert_eq!(cfg.project_mcp_servers, p.mcp_servers);
        assert_eq!(cfg.project_plugins, p.plugins);
        assert_eq!(cfg.project_network, p.network);
        assert_eq!(cfg.memory_dir, p.memory_dir());
        let providers = vec!["base".into(), "other".into()];
        let flags = Cli::parse_from(["leeway", "--provider", "base"]);
        apply_project_model(&mut cfg, &p, &flags, &providers);
        assert_eq!(cfg.model, "default");
        assert_eq!(cfg.headers["X-Fake-Sentinel"], "base");
        let flags = Cli::parse_from(["leeway", "--api-base", "https://new.invalid/v1"]);
        apply_project_model(&mut cfg, &p, &flags, &providers);
        assert_eq!((&*cfg.provider, &*cfg.model), ("other", "preferred"));
        assert_eq!(cfg.api_base.as_deref(), Some("https://new.invalid/v1"));
        assert!(cfg.headers.is_empty());
        let saved_model = cfg.model.clone();
        let saved_sources = cfg.source_dirs.clone();
        let saved_workbench = cfg.workbenches.clone();
        let root = tmp.path().join("sessions");
        let s = Session::create(&root, &work, &cfg).unwrap();
        let mut meta = s.load_meta().unwrap();
        meta.project = Some(p.id.clone());
        s.save_meta(&meta).unwrap();
        p.model = Some("base/changed".into());
        p.sources.clear();
        p.mcp_servers.insert("new".into(), json!({"command":"also-never-started"}));
        projects.projects[0] = p.clone();
        let path = tmp.path().join("projects.json");
        projects.save(&path).unwrap();
        let mut resumed = Config::layered(&[Config::read_layer(&s.config_path()).unwrap()]).unwrap();
        assert!(resumed.project.is_none());
        apply_saved_project_context_from(&mut resumed, &meta, &path).unwrap();
        assert_eq!(resumed.project_mcp_servers, p.mcp_servers);
        assert_eq!(resumed.project_network, p.network);
        assert_eq!(resumed.project_plugins, p.plugins);
        assert_eq!(resumed.memory_dir, p.memory_dir());
        assert_eq!(resumed.model, saved_model);
        assert_eq!(resumed.source_dirs, saved_sources);
        assert_eq!(resumed.workbenches, saved_workbench);
        let mut old = serde_json::to_value(&meta).unwrap();
        old["channel_interaction"] = json!(true);
        let raw = serde_json::to_vec(&old).unwrap();
        std::fs::write(s.meta_path(), &raw).unwrap();
        assert!(session_config(&s, &Cli::try_parse_from(["leeway"]).unwrap()).is_err());
        assert!(fork(&s, None).is_err());
        assert_eq!(std::fs::read(s.meta_path()).unwrap(), raw);
    }

    #[test]
    fn resumed_space_cannot_inherit_or_override_plugins_from_cli() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("work");
        std::fs::create_dir_all(&dir).unwrap();
        let mut spaces = leeway_core::space::Spaces::default();
        let space = spaces.create(leeway_core::space::Draft {
            name: "Space".into(), workdir: Some(leeway_core::project::Folder::local(&dir)), ..Default::default()
        }).unwrap();
        let path = tmp.path().join("projects.json");
        spaces.save(&path.with_file_name("spaces.json")).unwrap();
        let mut cfg = Config::layered(&[json!({"plugins":["never"],"mcp_servers":{"old":{"command":"never"}},
            "hooks":{"pre_tool":["never"]},"workbenches":["never"]})]).unwrap();
        let session = Session::create(&tmp.path().join("sessions"), &dir, &cfg).unwrap();
        let mut meta = session.load_meta().unwrap();
        meta.space = Some(space.id);
        apply_saved_project_context_from(&mut cfg, &meta, &path).unwrap();
        assert!(cfg.plugins.is_empty() && cfg.mcp_servers.is_empty() && cfg.hooks.is_none());
        assert!(enabled_plugins(&cfg, &["never".into()]).is_empty());
        assert!(registry(&cfg, &dir, &["never".into()]).is_err());
        assert!(Registry::core(&cfg, &dir).skills(&dir).is_empty());
        assert_eq!(cfg.workbenches, Some(vec![]));
    }

    #[test]
    fn fork_flags_and_command() {
        let cli = Cli::try_parse_from(["leeway", "--fork", "abc", "--fork-at", "2"]).unwrap();
        assert_eq!((cli.fork.as_deref(), cli.fork_at), (Some("abc"), Some(2)));
        assert!(Cli::try_parse_from(["leeway", "--fork-at", "2"]).is_err(), "--fork-at needs --fork");
        assert!(Cli::try_parse_from(["leeway", "--fork", "abc", "--resume", "abc"]).is_err());
        assert!(Cli::try_parse_from(["leeway", "--fork", "abc", "--continue"]).is_err());
        assert_eq!(fork_command("/fork"), Some(Ok(None)));
        assert_eq!(fork_command("/fork  3 "), Some(Ok(Some(3))));
        assert!(matches!(fork_command("/fork two"), Some(Err(_))));
        assert_eq!(fork_command("/forked"), None);
        assert_eq!(fork_command("fork"), None);
    }

    #[test]
    fn forks_go_next_to_the_session() {
        let tmp = tempfile::tempdir().unwrap();
        std::env::set_var("LEEWAY_HOME", tmp.path().join("home"));
        let root = tmp.path().join("sessions");
        let s = Session::create(&root, tmp.path(), &Config::default()).unwrap();
        let items = json!({"items": [
            {"type": "user", "content": [{"type": "text", "text": "<context>\nx\n</context>\n\nfirst"}]},
            {"type": "assistant", "text": "One."},
            {"type": "user", "content": [{"type": "text", "text": "second"}]},
            {"type": "assistant", "text": "Two."}
        ]});
        std::fs::write(s.transcript_path(), items.to_string()).unwrap();
        let (whole, text) = fork(&s, None).unwrap();
        assert!(text.is_none());
        assert_eq!(whole.dir.parent(), Some(root.as_path()));
        assert_eq!(whole.items().unwrap().len(), 4);
        let (one, text) = fork(&s, Some(1)).unwrap();
        assert_eq!(text.as_deref(), Some("second"));
        assert_eq!(one.items().unwrap().len(), 2);
        let (none, text) = fork(&s, Some(0)).unwrap();
        assert_eq!(text.as_deref(), Some("first"));
        assert!(none.items().unwrap().is_empty());
    }

    #[test]
    fn registry_has_providers() {
        let cfg = Config::default();
        let r = registry(&cfg, Path::new("."), &[]).unwrap();
        assert_eq!(
            r.provider_names(),
            vec![
                "anthropic",
                "azure-openai",
                "bedrock",
                "chatgpt",
                "cohere",
                "deepgram",
                "deepseek",
                "elevenlabs",
                "fal",
                "fireworks",
                "gemini",
                "groq",
                "lmstudio",
                "mistral",
                "ollama",
                "openai-chat",
                "openai-responses",
                "openrouter",
                "replicate",
                "runway",
                "together",
                "vertex",
                "xai",
            ]
        );
        assert!(registry(&cfg, Path::new("."), &["nope".into()]).is_err());
    }

    #[test]
    fn plugin_folders_add_tools_and_servers() {
        let tmp = tempfile::tempdir().unwrap();
        let d = tmp.path().join(".leeway/plugins/tix");
        std::fs::create_dir_all(&d).unwrap();
        let manifest = json!({"tools": [{"name": "tix_list", "command": "echo none"}],
                              "mcp_servers": {"tix": {"command": "./srv"}, "mine": {"command": "other"}}});
        std::fs::write(d.join("plugin.json"), manifest.to_string()).unwrap();
        let mut cfg = Config { load_project_files: true, ..Default::default() };
        cfg.mcp_servers.insert("mine".into(), json!({"command": "own"}));
        let r = registry(&cfg, tmp.path(), &["tix".into()]).unwrap();
        assert!(r.tools().iter().any(|t| t.spec().name == "tix_list"));
        let servers = mcp_servers(&cfg, tmp.path(), &["tix".into()]);
        assert_eq!(servers["mine"]["command"], "own");
        assert!(servers["tix"]["command"].as_str().unwrap().ends_with("tix/srv"));
        // Not enabled: nothing from the folder.
        assert!(!registry(&cfg, tmp.path(), &[]).unwrap().tools().iter().any(|t| t.spec().name == "tix_list"));
        assert_eq!(mcp_servers(&cfg, tmp.path(), &[]).len(), 1);
    }
}
