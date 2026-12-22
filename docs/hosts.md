# Hosts: where Leeway runs things

Some of Leeway's features work *in a project's folder*: the terminal today, and the file tree, the editor and the
review of changes as they arrive. A project's folder can be on this computer or on another computer you reach over
SSH (a build box, a GPU machine, a dev container). The `leeway-host` crate is the one place that knows the
difference, so each feature is written once and works in both.

## For people

### A project on another computer

In the desktop or web app, **New project** goes in three steps, with **Back** and **Next**:

1. **Project:** the name and a description (optional).
2. **Location:** which **Computer** the project is on (**This computer**, or one of the hosts in Settings > SSH hosts,
   each shown with whether it's connected), then the working folder and the source folders, all on that computer.
3. **Details:** the workbench and the section.

Pick the folders with the folder button: on this computer the desktop app shows its own folder picker; on an SSH host
(and in the web app) Leeway's folder browser lists that computer's folders, through Leeway's relay there, so the host
has to be connected. The browser goes up a folder, back to the home folder, shows or hides hidden folders, takes a
path typed in, and makes a **New folder**. Double-click a folder to open it; **Choose** takes the folder picked, or
the one that is open.

The computer is picked when the project is made and can't be changed afterwards (its folders can move on that
computer). A project's folders are all on its computer: a source folder on another one is refused (an older project
keeps any it already has). In `projects.json` and the API a folder on another computer is
`{"kind": "ssh", "host": ..., "path": ...}`.

What works on such a project today:

- **Terminals** run on that computer, in that folder: the project page's **Terminal** button, the terminal button in
  the title bar while the project's page is open, or **Terminal in NAME** in Ctrl+K. They run in Leeway's program
  there (on Linux and macOS, the host daemon below), so a shell keeps running when the connection drops or you quit
  the app, and shows again, with what it printed meanwhile, once the host connects.
- **Sessions** run there. A new chat in the project starts on that computer, through the relay: the agent, its
  commands, the sandbox and the session's transcript are all that computer's, under its `~/.leeway`. Nothing of the
  chat is kept on this computer; the app keeps only the project. The model and its key, the permission mode, the
  spend limits and your settings are this computer's: the app hands them to the relay, which keeps them in memory
  only. When you change them here, every connected host gets them at once, so chats already running there use them
  as chats here do; a host that wasn't connected gets them when a chat starts or opens there.
- **Workbenches**: the host's Leeway gets the project's workbench (one that ships with Leeway) when a chat starts or
  opens there, and uses this computer's workbench settings. A **Studio** project edits and renders on the host, and
  its panels show what the host's engine draws (see [workbenches](workbenches.md#the-studio-workbench)).
- The project's **MCP servers** and **plugins** are kept in step on the host's copy of the project: when a chat
  starts or opens there, and when you change them while the host is connected. A plugin is installed there from the
  same marketplace (added there first if it's missing), so a plugin from a marketplace that is only a folder on this
  computer isn't added. Its hooks run there too; Stop hooks on that computer turns them off. Sign-ins to MCP servers are that
  computer's own.
- **Your own skills** (`~/.leeway/skills` here) are copied to the host's `~/.leeway/skills` when a chat, a bot or a
  scheduled run starts or opens there, so its chats find them as chats here do. Only skills that changed are sent,
  and one you delete here is deleted there. A skill the host has of its own under the same name is kept. Hidden files
  and folders aren't copied, nor a skill with a file over 5 MB or over 20 MB in all.
- While the host isn't connected, the project stays in the sidebar, greyed out and marked **offline**, with none of
  its chats: they show again once the host connects. A chat keeps running there while the connection is down, and
  one waiting for your yes keeps waiting. When the host connects again, the open chat picks up where it was, with
  what happened meanwhile; if the host restarted in between, it asks to be opened again, and a turn the restart
  stopped carries on there once the app connects.
- Not yet: the file tree, the editor, the review of changes and the files panel of a chat on another computer, and
  forking or bookmarking such a chat. A ChatGPT sign-in isn't handed to the host yet either.
- A **schedule** can use a project on a host. This computer keeps the schedule and starts each run at its time, and
  the run itself happens on the host, so both have to be on: when the host isn't connected at the run's time, the
  run is marked missed, and when this computer is off, nothing runs. A run that waits for your yes waits on this
  computer's schedule page, and Stop reaches the host. Nothing about the schedule is left on the host. A run that
  has started keeps going when the connection drops, and this computer picks it up again once the host connects; a
  run the host loses because it restarted is marked failed.

### Settings > SSH hosts

Settings > SSH hosts lists the computers Leeway knows: the hosts you added there. **Import from SSH config** lists
the hosts your `~/.ssh/config` names that aren't added yet, each with an **Add** button; an added one is marked
`~/.ssh/config` and keeps taking its address, user, port, key and jump host from there. Each row shows the address, whether Leeway is connected, and the state of Leeway's
**relay** there (the Leeway program that runs that computer's projects): not installed, installing, starting,
running, stopped or failed. The button on the row does the next thing: **Trust** a host whose key `ssh` doesn't know
yet, **Connect**, **Install** after a failed install, or **Stop**.

**Add host** asks for a name, the host name or address, the user, the port, how to sign in (a key, with its
identity file, or a password), a jump host: another computer `ssh` connects through first, for a host that can
only be reached from inside a network (`ProxyJump` in `~/.ssh/config`), and the **Worktrees folder**: where sessions
on that host make their git worktrees (see [Worktrees](sessions.md#worktrees)), a path on the host, filled with
`~/.leeway/worktrees` there. Edit the host to change it; left empty, the host's `~/.leeway/worktrees` is used. Editing a `~/.ssh/config` host keeps only what you change in Leeway;
the rest still comes from `~/.ssh/config`. Hosts are kept in `~/.leeway/hosts.json`; Leeway also writes
`~/.leeway/ssh/config` from them and gives it to every `ssh` it runs, with your own `~/.ssh/config` included after
Leeway's hosts, so a field set in Leeway wins and everything else is as `ssh` would do it without Leeway.

A **password** is kept in the system's keyring (the macOS Keychain, Windows Credential Manager, or the Secret Service
on Linux), never in a file; `ssh` gets it from the app itself, which it runs as its password program, and only for
that host's own password prompt. Only the desktop app keeps passwords; `leeway serve` asks you to use a key.

Every host you added, and every host a project's folder is on, is **connected when the app starts**, each on its
own, so a slow or unreachable host never holds up another, a local project or the window. The relay there is always
the same version as your app: when it isn't on that computer yet, the computer downloads that release itself. When
a connection drops, Leeway tries again after
a pause that grows from 2 seconds to a minute. Some failures wait for you instead: a host key to trust, a refused
sign-in (fix the password or key, then Connect), a key that changed (sort out `known_hosts` yourself), a failed
install (Install).

### How Leeway reaches it

Leeway runs the `ssh` program that is already on your computer (OpenSSH; on Windows it ships with Windows 10 and
later as an optional feature). So everything you have set up for `ssh` applies: `~/.ssh/config` and its `Host`
aliases, keys, the SSH agent, `ProxyJump`, known hosts. Apart from passwords saved in Settings > SSH hosts (above),
Leeway never asks for, sees or stores a password:

- **Commands** that features run in the background (listing a folder, reading a file, `git diff`) use
  `BatchMode=yes`: they fail rather than wait for a password. Use a key (with the agent) for those. On macOS and
  Linux, Leeway shares connections (`ControlMaster`, sockets in `~/.leeway/ssh`, kept for five minutes after the
  last use), so commands reuse a signed-in connection.

The other computer needs a POSIX shell (`sh`); your login shell there can be bash, zsh or another POSIX-like shell. A
terminal there starts your login shell (`$SHELL -l`) in the project's folder, or in your home folder, with a line
saying so, if the folder is missing.

### Leeway on the other computer

For sessions to run on a remote project, the agent has to run where the files are, so Leeway puts its own
command-line program on that computer. `leeway remote HOST` does it from a terminal; the apps will do it the first
time a remote project needs it.

1. Leeway connects with `ssh` and runs a small script (`crates/leeway-host/src/install.sh`, sent with the command, so
   nothing is installed to run it). The script works out the system and processor: Linux on x86-64 or ARM64, or
   macOS on either.
2. If that version is already in `~/.leeway/bin/VERSION/leeway` there, nothing more happens.
3. Otherwise the script **downloads** the matching build from the release (`leeway-VERSION-TARGET.tar.gz`, with
   `curl` or `wget`), checks it against the release's `.sha256` file, and moves it into place. This is the usual way:
   the other computer fetches it itself, so nothing large crosses your connection.
4. If the download fails (no internet there, or the address needs a sign-in) and you pass `--copy`, Leeway **copies**
   its own program over the SSH connection instead, and the script checks the copy's checksum the same way. That
   works only from a static Linux build or a macOS build to a computer of the same kind.

Each version gets its own folder, so the program on the other computer always matches the Leeway that uses it, and a
half-finished install is never used. The other computer needs `tar` and `sha256sum` or `shasum`, which most have.

**Chats keep running when you go.** On Linux and macOS hosts, chats run in a Leeway program that stays on the other
computer when you quit the app or the connection drops. A turn goes on with its commands and tool calls, and a turn
that waits for your yes keeps waiting until you connect again and answer. **Upgrades don't cut running work** either:
when you update the app, the new version is installed beside the old one and new sessions go to it, while the old one
finishes every turn it is running and ends once nobody is connected to it. Terminals there keep running the same
way, until you close them.

```text
leeway remote build-box --check        # what is it, and is this version there?
leeway remote build-box                # download this version there
leeway remote build-box --copy         # ... or copy this program over if that fails
leeway remote build-box --url https://example.com/leeway/{version}   # download from another place
leeway remote build-box -- acp         # download if missing, then start `leeway acp` there
```

With arguments after `--`, the same connection downloads Leeway when it is missing and then starts it with those
arguments, with your terminal's input and output. That is how the apps will start a remote project's Leeway: one
`ssh` command, nothing to install by hand, and the program's output is all that comes back (the script's own lines
go to standard error).

A build from source has no release to download, so pass `--version` with a released version. While the GitHub
repository is private, its release files need a sign-in, so the download fails until they are published somewhere
public; use `--url` for such a place, or `--copy`.

Sessions will then run through that program: Leeway starts it with `acp` over `ssh` as above and talks to it with the
Agent Client Protocol, so the agent's tools (bash, file edits, search) run there, while the window stays
on your computer. That part is not built yet.

## For developers

`crates/leeway-host` has no Leeway dependencies. Its types:

| Type | What it is |
| --- | --- |
| `Host` | `Local`, or `Ssh { target }` (an `ssh` destination, checked so it can't be an option like `-oProxyCommand=…`) |
| `Place` | A folder on a host: `{ host, path }`. `Folder::place()` in `leeway_core::project` turns a project's folder into one. |
| `Exec` / `Output` | Input and time limit for a command (60 s by default); its exit code, stdout, stderr and whether it timed out |
| `Entry` | A folder entry from `Place::list`: name, kind (`file`, `dir`, `link`) and size (local files only) |
| `pty::Terminal` | A running shell: reader, writer, `Resizer`, `Process` (wait, kill) |
| `install::{check, download, copy, ensure, start}` | Put a Leeway version on an SSH host (above); `install::release()` is this build's release, from `LEEWAY_RELEASE` at build time |

What a `Place` does, the same on both kinds of host:

```rust
use leeway_host::{Exec, Place};

let place = project.workdir.place();                       // or Place::local(dir), Place::ssh("me@box", "/srv")?
let out = place.exec(&["git", "status", "--porcelain"])?;  // a program and its arguments: no shell, no quoting
if !out.ok() { return Err(out.failure()) }                 // the last lines of stderr, or the exit code
let text = place.read("src/main.rs")?;                     // paths are relative to the folder;
place.write("notes.txt", b"hello")?;                       //   `..` and absolute paths are refused
let entries = place.list("src")?;                          // sorted by name, hidden entries included
let sub = place.join("crates/leeway-core")?;               // a folder inside this one
let piped = place.exec_with(&["patch", "-p1"], &Exec { stdin: Some(diff), timeout: None })?;
let cmd = place.command(&["git", "log", "-p"])?;           // a std Command, to stream output yourself
```

On an SSH host each call runs `ssh [options] target 'exec sh -c SCRIPT leeway FOLDER PROGRAM ARGS…'`: a fixed
script, with every value single-quoted as an argument, so the quoting is one rule whatever the login shell is. Exit
code 125 means the folder is missing there; 255 usually means `ssh` couldn't connect. Each call is a new `ssh`
process (fast once a shared connection exists), so a feature that needs many small reads should batch them into one
command.

Terminals (`pty::spawn`, behind the `pty` feature) use [portable-pty](https://crates.io/crates/portable-pty): a PTY on
macOS and Linux, ConPTY on Windows. Locally the shell is `$SHELL` (`-l` on a Mac, so Homebrew's PATH is read) or
PowerShell on Windows; on an SSH host it is `ssh -tt` inside a local PTY, so resizing reaches the other side.
`leeway-core` uses the crate without that feature, for the types only.

The app's terminals (`crates/leeway-app/src/terminals.rs`) sit on top: they belong to the backend, keep the last
megabyte of output for a window that reloads, and stream output to the window as `terminal_output` events (base64,
with a running byte count so a reloaded view can join its buffer and the live stream without repeats or gaps). The
commands are `terminal_open {project?, cols, rows}`, `terminal_write {id, data}`, `terminal_resize {id, cols, rows}`,
`terminal_close {id}`, `terminal_list` and `terminal_buffer {id}`, the same in the desktop app (Tauri commands) and
the web app (`POST /api/<command>`, events on `/api/events`).

A project on an SSH host opens its terminals in the host's backend (`backend/host_terminals.rs`): `terminal_open`
goes to the relay with the host's copy of the project, and the shell is a local PTY there, owned by the host daemon,
so it outlives the connection (16 per host). The window knows such a terminal by an id from this computer's count
(`terminals::HostTerms` keeps which host and which host id it is); the other commands and the host's
`terminal_output`/`terminal_exit` events are translated both ways. `terminal_list` adds each connected host's
terminals of this computer's projects, giving an id to any it didn't know (opened before the app started, or by
another computer). When a host connects and its daemon didn't send everything missed (or is a new daemon, which has
none of the old terminals), the window gets `{"kind": "terminals_reload"}`: it lists the terminals again and each
view refills itself from `terminal_buffer`. A daemon of an old version ends only once no shell runs in it.

The desktop app's terminals on this computer run the same way in the terminal keeper (`keeper.rs`): the desktop
program started again with `--terminal-keeper`, on its own (a session of its own on macOS and Linux, no console on
Windows; in an AppImage the AppImage file runs again), so quitting the app doesn't end its shells. One keeper runs per
user, holding a lock on `~/.leeway/run/terminals-1.lock`; the app connects to `terminals-1.sock` there (0600, the
peer's user id checked), or on Windows to 127.0.0.1 with the port and a random token from `terminals-1.addr`. The
protocol is the relay's JSON lines with commands `open`, `write`, `resize`, `close`, `list` and `buffer`. The app
starts a keeper the first time it opens a terminal and none runs, and knows the keeper's terminals by ids from its
own count, as it does a host's; `terminal_list` gives an id to any it didn't know (opened before the app started). A
keeper ends once no app has been connected for 10 seconds and no shell runs in it. When the keeper can't be started,
the terminal opens in the app as before and ends with it. The web app (`leeway serve`) keeps its terminals in its own
process.

### SSH hosts and the relay

- `leeway_host::hosts`: `~/.leeway/hosts.json` (`HostsFile`, `HostEntry`, `HostRow`), and the `~/.leeway/ssh/config`
  written from it. `leeway_host::sshconfig` reads `~/.ssh/config` (with `Include`) for the rows.
- `leeway_host::ssh::{options, command}`: what every `ssh` Leeway runs gets: `-F ~/.leeway/ssh/config` when it
  exists, and for a password host `SSH_ASKPASS` (the app itself), `SSH_ASKPASS_REQUIRE=force` and
  `LEEWAY_ASKPASS_HOST`, with `NumberOfPasswordPrompts=1` in place of `BatchMode`. `leeway_app::secrets` keeps the
  password in the keyring (feature `keyring`, on in the desktop app only) and answers `ssh`'s prompt
  (`askpass_if_asked`, first thing in each program's `main`), only when the prompt is that host's own.
- `leeway relay` (`leeway_app::relay`): a backend spoken to as JSON lines on stdin and stdout. On Linux and macOS
  the relay is a bridge to the host daemon below, which runs that backend; elsewhere it runs the backend itself. It
  says `{"hello": {"protocol", "version", "home", "os", "arch", "daemon_id"}}` first (protocol 2; `daemon_id` is new
  each time a daemon starts); then `{"id", "cmd", "args"}` in (any command of
  `Backend::call`, each on its own thread, plus `ping`), `{"id", "ok"}` or `{"id", "error"}` out, and the backend's
  events as `{"event": ...}`. A relay that runs the backend itself, when its input ends, answers what it was asked, then waits until no turn runs in
  it (`relay::drain`; a turn waiting for approval is answered no), with SIGHUP ignored and stdio pointed at
  `/dev/null`, and only then ends. A relay installed in `~/.leeway/bin/VERSION/` marks that folder with
  `.relay-PID` while it runs; the install script's `run` writes the version it starts to `~/.leeway/bin/current`.
  A relay that ends removes its folder when it isn't the current version and no other relay's mark names a live
  process; a relay that starts removes other versions' folders that nothing uses and that haven't changed for ten
  minutes (`relay::Installed`). `tests/relay_drain.rs` covers a turn finishing after the input ends and a waiting
  turn being stopped.
- `leeway hostd` (`leeway_app::hostd`): the host daemon, one per user and version, on the socket
  `~/.leeway/run/hostd-VERSION.sock` (folder 0700, socket 0600; `/tmp/leeway-UID/` when that path is too long for a
  socket), with a `flock` on `hostd-VERSION.lock` beside it so only one runs. `leeway relay` connects to it
  (`hostd::bridge`), starting it in its own session (`setsid`, output to `~/.leeway/logs/hostd.log`) when none
  answers, and copies lines both ways. Each connection's user id is checked (`SO_PEERCRED`, `getpeereid`) and any
  other user's is closed before the hello. Several apps can be connected at once; each gets its own answers. Every
  event is numbered (`{"event", "seq"}`) and the daemon keeps the last 4 MB of them. A connection gets events once it
  sends `attach {"client", "last_seq", "daemon_id"}` (or any other command): when `daemon_id` is this daemon's and
  every event after `last_seq` is still kept, those come first and the answer says `replayed: true`; otherwise the
  answer says `replayed: false` and the app reads the open session again (`reload_session`) when the daemon is the
  same one. The app (`remote::Hosts`) keeps the last number it got per host, skips any it has already had, and
  attaches after each connect. Each connection is a window with its own open session; a request may name its window
  with `"view"` (the app names each of its windows after its own run, so a window keeps its session through a
  dropped connection), and `view_closed {"view"}` lets one go. A named window no connection uses is let go after ten
  minutes, and a connection's own when it closes; a session it had open runs on in the background while a turn runs.
  A session open in two windows has one worker. The daemon doesn't end when the apps leave: turns go on and approvals wait. Once a newer
  version has been installed (`~/.leeway/bin/current`), it hands its turns over (`Backend::hand_over`: each stops
  before its next model call, and one waiting for a yes stops waiting), and it ends once no app is connected and no
  turn or terminal shell runs, checked every 30 s; then it removes its socket and releases the lock. It keeps the
  sessions with a turn running, or handed over, in `~/.leeway/turns/host-VERSION.json`; the daemon that runs next
  (after the old one ended, or the host restarted) carries them on once the app sends its settings and keys
  (`Backend::carry_on_left_over`). `tests/hostd.rs` covers two bridges sharing
  a daemon that stays after both, replay after a gap, a gap too long to replay, another user's connection, a bridge
  starting the daemon and the folder's mode; `tests/host_reconnect.rs` drops the connection during a running turn,
  during an approval and while a terminal's command runs, connects again, and finds the terminal from a second app; `tests/remote_sessions.rs` runs its host through a bridge and daemon.
- `leeway_app::remote::Hosts`: a slot per host, each with its own thread: `install::check`, `install::download` when
  missing, `install::start(.., ["relay"])`, wait for the hello, then wait for the connection to end and try again
  (2 s doubling to 60 s; a run over a minute resets it). Untrusted keys, refused sign-ins, changed keys and failed
  installs wait for an action instead. `Relay::call(cmd, args, timeout)` runs a command there. Statuses go to the
  window as `{"kind": "hosts", "hosts": [HostStatus]}`; `Backend::hosts(action, args)` (`list`, `save`, `remove`,
  `import`, `connect`, `trust`, `stop`, `set_downloads`; `list` also gives `importable`, the `~/.ssh/config` hosts
  not added yet) is the Settings pane's command. The version a host runs is
  `LEEWAY_RELAY_VERSION`, else this build's release (`LEEWAY_RELEASE`, set by the release workflow for the app too).
  The window has nothing to set about it; `set_downloads` (another download address, kept in `hosts.json`) and
  `LEEWAY_RELAY_VERSION` are for testing.

- Sessions on a host (`leeway_app::onhost`, `backend/on_host.rs`): the commands for a session in a project whose
  working folder is on a host go to that host's relay instead of this computer's pool. `new_session` in such a
  project finds the host's own project for the folder (or makes it there, `list_projects`/`create_project`) and
  calls `new_session` there; commands that name a session (`resume_session`, `rename_session`, `archive_session`,
  ...) go to the host the session was seen on, and commands for the open session (`send_message`,
  `set_permission`, `interrupt`, ...) to the host it was opened on, as long as the relay is the same one
  (`Relay::serial`). Before each, `use_settings {settings, config, keys, limits, workbenches}` hands the relay this
  computer's settings, `config.json` (without `memory_dir`), model keys, spend limits and workbench settings, which
  the relay keeps in memory (`settings::hold`, `config::set_home_layer`, `spend::hold_limits`,
  `leeway_workbench::hold_settings`). `save_settings`, `use_key_store`,
  `save_provider` and `remove_provider` hand them to every running relay again (`Hosts::relays`), each in a thread
  of its own. `sync_projects` keeps the host's copy of each project in step: it adds and removes the project's
  `mcp_servers` there (`project_mcp add/remove`) and its plugins (`plugin_market install/remove_from_project`,
  `add_marketplace` first when the host lacks the marketplace) and installs the project's workbench there
  (`install_workbench`) when the host lacks it; it runs before `new_session` and `resume_session`
  there, and in the background after `project_mcp add/remove` and `plugin_market install/remove_from_project/
  uninstall` here. With `use_settings`, `skill_copy::sync` brings the host's copies of your own skills in step:
  `use_skills {action: state}` answers the ones it holds from the app (name and hash, kept in
  `~/.leeway/skills/.copied-from-app.json` there), and `use_skills {action: put, skills, keep}` writes the changed
  ones (through `~/.leeway/skills-incoming`) and deletes those not in `keep`. `OnHost::localize` turns the host's answers and events into the window's: a host's
  worker number becomes `2^40 * (slot + 1) + n`, the host's project ids become this computer's, and each session
  id seen is noted with its host. `list_sessions` adds the connected hosts' sessions (each host asked at once, 5 s at
  most), `running_sessions` the hosts' running ones, and `list_projects` gives each row `offline` (its host isn't
  connected) with its chats counted on the host. `Hosts::adopt` takes a relay started without SSH for tests:
  `tests/remote_sessions.rs` runs the test program itself as the host.
- Scheduled runs on a host (`leeway_app::host_runs`): the schedule stays in this computer's `schedules.json`, and
  this computer's scheduler claims the run as usual. For a project whose working folder is on a host,
  `Scheduler::execute` hands the run to `HostRuns::run` instead: it takes that host's relay (the app's and `leeway
  serve`'s connections; `leeway scheduler run` and the CLI make their own, waiting up to a minute while one
  connects), hands it `use_settings` and `sync_projects` as for a session, and calls `scheduled_start {schedule,
  run, due, trigger}` with the host's project id. The relay keeps a scheduler of its own that never starts runs by
  itself, at `~/.leeway/relay-runs.json` there (`Scheduler::run_given`: the schedule paused, the run under the id it
  was given), runs it, and answers `scheduled_status {run}` (status, session, summary, cost, waiting),
  `scheduled_answer {run, allow}` and `scheduled_stop {run}`. This computer polls the status, copies the session and
  any waiting call into its own run, and passes on its answer and Stop. No host connected at the run's time makes a
  scheduled run missed and a run-now failed. When the connection drops partway, the run waits for the host to
  connect again and polls on; if the daemon there is another one (`Relay::daemon`, the host restarted) the run fails
  with "HOST restarted during the run.", and a Stop pressed while the host is away ends the run here only. A relay
  without a daemon stops its runs with the connection, so there a lost connection fails the run.
  `tests/remote_sessions.rs` runs a schedule on the test host and then with the host gone; `tests/host_reconnect.rs`
  drops the connection during a run and restarts the host's daemon during another.
- `browse_folder {host, path, hidden, name}` (`leeway_app::browse`): one folder's subfolders (`path`, `parent`,
  `home`, `dirs`, `truncated`); an empty path is the home folder, `~/` is expanded, and `name` makes that folder first.
  With `host` it runs on that host's relay (`Relay::call`), so the listing is that computer's; a host that isn't
  connected is an error. `Folder::machine` is the computer a folder is on, and `Projects::update` refuses a working
  folder on another one.
