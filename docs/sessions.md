# Sessions

Every session is a directory under `~/.leeway/sessions/<id>/` (or `$LEEWAY_HOME/sessions/`). Everything a run needs
or produces is in it, so a session can be resumed, inspected or edited with ordinary tools. The CLI, the desktop
app, the web app and editors using `leeway acp` use the same directories, so any of them can resume a session
another started.

Session ids look like `20261208-082233-4f9a1c`: the UTC date and time the session started, then a random suffix.
Any unique prefix works with `--resume`.

## What's in the directory

```
prompt.md            the system prompt (interactive sessions end it with a line saying so); edit it to change the
                     prompt the next time the session is opened
config.json          the settings the session was started with
task.md              the first task or message
transcript.json      the conversation; the model may edit it, and edits are picked up before the next call
log/journal.jsonl    every model call, tool call, retry, edit and error, one JSON object per line
log/hooks.jsonl      the hook stats of each turn: one line per turn, keyed by its last reply
log/outputs/         the full output of every tool call
log/result.md        how the last headless run ended: status, summary and evaluations
.state/meta.json     the session's id, directory, status, title (and who wrote it) and meter, and the memory
                     files the agent created, changed or removed (see Configuration > Memory)
.state/transcript.last_good.json   the last transcript the API accepted
.state/running      there, and held under a file lock, while a turn runs: any process can tell the session is busy,
                     and a process that dies mid-turn leaves no false mark
.state/seen          when you last had the session open in the desktop or web app; with `replied` in meta.json
                     (when a turn last ended, other than a stop you asked for) it decides the sidebar's green dot
.state/waiting       the tool call a turn waits on you to approve, while it waits (the apps' "waiting on you" count)
.state/threads.json  the threads the session started, and how far it has read each (see Threads)
.state/task-outcome.json  the active task attempt and its independent outcome/evidence receipts (new task turns)
.state/inbox.jsonl   reports and notes from its threads that the session hasn't taken in yet
.state/plan.json     the steps the agent keeps with update_plan (see Plans)
.state/attach.json   images artifact_read showed the model, until the next call takes them
artifacts/           the chat's artifacts: index.json and copies of the files (see Artifacts)
.state/checkpoints/  one checkpoint per message you sent, for undo
.state/snapshots.git a private git store of the working directory's files, for undo
```

## The editable transcript

`transcript.json` is the context the model works with. Leeway writes it after every turn, and the system prompt
tells the model where it is. To manage its context, the model edits the file with bash: it can drop old tool
output, shorten what it no longer needs, or reorganise. Before each model call, Leeway checks whether the file
changed and, if it did, sends the model's version, tells the model how many items it went from and to, and records
a `transcript_edit` event.

You can edit it too, between turns. The file is `{"items": [...]}` (a bare array also works), and each item has a
`type`:

| `type` | Fields | What it is |
|--------|--------|------------|
| `user` | `content`: a list of `{"type": "text", "text": ...}` or `{"type": "image", "path": ...}` parts | Your message or the task |
| `assistant` | `text` | Text the model wrote |
| `tool_call` | `call_id`, `name`, `arguments` (a JSON string) | A tool call the model made |
| `tool_result` | `call_id`, `output` | Its result |
| `note` | `text` | A note from the harness, such as the meter line |
| `reasoning` | `provider`, `data` | Opaque reasoning only that provider can read back |

To show the model an image, add an `image` part with an absolute `path` to a `user` item. The file is read when the
request is sent, up to `image_max_bytes`.

Edits that can't be parsed are ignored, and the model is told. If the API rejects an edited transcript (HTTP 400 or
422), Leeway restores `.state/transcript.last_good.json`, tells the model, and goes on.

## The meter

After every turn Leeway adds a note like this, so the model can see what it is spending:

```
[harness] turn 3 | context 4,321 / 200,000 tokens | total in 12,345 (cached 1,000) out 99 | $0.50 | 1.5 min elapsed
```

The context window part appears when `context_window` is set, and the cost when the model's price is known (see
[Providers](providers.md#cost)). Turn it off with `"status_line": false`. In the CLI, `/status` prints the same line.

## Undo

Before each message you send, the session saves a checkpoint: the transcript as it was, and a snapshot of the
working directory's files. `/undo` in the CLI and in the desktop and web apps' message box goes back to the checkpoint
before your last message: the message and everything the agent did after it leave the transcript, and the files are
put back as they were. Undo again to go further back. Checkpoints survive resuming, so you can undo in a later
session too. In the apps, **Edit in place** on an earlier message goes back to that message's checkpoint the same way
and then sends the changed message (see [Message actions](desktop.md#message-actions)).

The file snapshots live in `.state/snapshots.git`, a git store of the session's own; your project's `.git` is never
touched, and files your project ignores are neither saved nor restored. When the working directory is in a git
repository, the store reads the repository's objects instead of copying them, and starts from its index, so the
first snapshot only reads files that changed since your last `git add`. Snapshots need `git`, and are skipped when
the working directory is your home directory or the filesystem root; then undo still restores the transcript and
says why the files were left alone. Set `"undo_files": false` to turn snapshots off.

## Resuming

`leeway -c` continues the most recently used session started in the current directory, and `leeway --resume <id>`
resumes any session. A resumed session uses its own `config.json`, with your `~/.leeway/config.json` underneath it
and the flags you pass on top.

A session started in a [project](desktop.md#projects) records the project's id in `.state/meta.json` and keeps
the project's source folders in its `config.json` (`source_dirs`), so resuming it later gives the model the same
folders even if the project has changed since.

The desktop and web apps can archive, pin and rename a session. Archiving only hides it from their lists and pinning
puts it first (the ids are kept in `~/.leeway/projects.json`); the directory is untouched, and `--resume` still opens
it. A rename sets `title` in `.state/meta.json` with `"title_by": "person"`, and a running session keeps it. The apps
can also delete a session, which removes its directory. See [The title bar](desktop.md#the-title-bar).

## Forking

A fork is a new session that starts from a copy of another one's conversation, to try a different approach without
losing the first. The fork is a new session directory with the same prompt and settings, the kept part of the
transcript, and a copy of its hook stats; its title ends in "(fork)", `forked_from` in its `.state/meta.json` names
the original, and its journal records where it came from. The original session is not touched. The fork's spending
starts at zero: what was spent before the fork stays with the original, so adding sessions up counts nothing twice.

There are three ways to cut the conversation:

- **At a reply:** the fork keeps everything up to and including that reply's turn (the apps'
  [Reply actions](desktop.md#reply-actions)).
- **Before one of your messages:** the fork keeps everything before that message, to send it again changed (the
  apps' **Edit**, then **Fork**, under the message: see [message actions](desktop.md#message-actions), or
  `leeway --fork <id> --fork-at <N>` in the [CLI](cli.md#options), which puts the message in the box).
- **The whole conversation:** `/fork` in the apps or the CLI, or **Fork into a new session** in the apps' session menu.

A session that has been compacted can be forked only after the summary. The apps list a fork under the session it
came from, and its title bar links back there (see [The sidebar](desktop.md#the-sidebar)).

Hook stats are written to `log/hooks.jsonl` after every turn, by the CLI, the apps and the editor server alike: a
line holds the time, the key of the turn's last reply (an FNV-1a hash of its text), the start of your message, and
one row per hook and event with the runs, total and longest time in milliseconds, and the calls it blocked.

Tool calls left without a result, after an interrupt or a crash, each get an error result when the session is
resumed, and the model is told to re-run them if it still needs them.

## Worktrees

Many sessions can run at once in one project. A session in a Dev project works in a git worktree of its own once it
makes one: a second checkout of the repository, on a branch of its own, sharing its history. The Dev workbench tells
the agent to make one with its `git_create_worktree` tool before it changes any file, so sessions don't write over
each other and each one's changes and commits show apart. Until then, and in a folder that isn't in a git
repository, the session works in the project's folder.

A human-owned Space is different: its Primary and ordinary conversations use the selected folder's existing
checkout for normal edits, even with Dev selected. Worktrees are opt-in when the person explicitly requests
isolation; an existing tracked worktree keeps its checkout, and independently delegated coding tasks retain
isolation guidance. No existing branches or worktrees are moved by changing this default.

- `git_create_worktree` makes the worktree at `WORKTREES/REPOSITORY/BRANCH` (a `/` in the branch becomes `-`), on the
  new branch the agent names, from the commit the project's folder is on, and the session works there from its next
  step on. WORKTREES is **Settings > Session > Worktrees folder** (`~/.leeway/worktrees` when empty). A session on an
  SSH host uses that host's own Worktrees folder (Settings > SSH hosts). A project folder below the repository's top
  works in the same folder below the worktree's, and source folders in the repository move into the worktree too.
- A worktree is a full checkout of the repository. In a large monorepo the agent can pass `scoped: true` to check out
  only the project's folder (with the files at the repository's top), a sparse checkout; its forks are scoped the
  same way.
- The session's bar shows its branch. Its Files and Changes views show the worktree first and the project's own folder
  beside it.
- Threads work in their session's folder: its worktree, once it has one. A fork of a session in a worktree gets a
  worktree of its own, made from that session's branch (its commits; files left uncommitted stay in the first one).
- Files git ignores, such as dependencies or `.env`, aren't in a new worktree: install or copy them there.
- To take a session's work into your branch, merge its branch from the project's folder in the Git view.
- Archiving a session removes its worktree and branch when nothing would be lost: no changes left uncommitted and no
  commits that the branch it was made from doesn't have. A session brought back from the archive gets its worktree
  again when it opens, on its branch if that is still there. Deleting a session removes them the same way, and asks
  first when something would be lost; keeping them leaves the work in the worktree's folder and on its branch.
- The session's `config.json` keeps the worktree (`worktree`), and `.state/meta.json` the folder it was made from
  (`worktree_of`), which the session is listed under.

## Results and evaluation

When a headless run (`leeway -p`) ends, any evaluators registered by plugins score it, and Leeway writes
`log/result.md`:

```markdown
# done

The summary the model gave.

## Evaluations

- check-command: score 1.00, passed
```

The same status, summary and evaluations go to the journal as a `finish` event. Because every run leaves its task,
transcript, journal and scores on disk, runs can be compared, or fed to other tools that improve skills,
environments or evaluators. See [Extending](extending.md#environment-and-evaluator).

## Session traces

With **Settings > Session > Logs and telemetry > Keep a trace of each session** on (it's off until you turn it on), each
session keeps `log/trace.jsonl` in its folder: one line per step, in the shape OpenTelemetry's OTLP/JSON uses for a
span, with the names OpenTelemetry gives AI work (`gen_ai.*`, semantic conventions 1.37.0), so a trace service can read
it as it is. A session is one trace, and its id is made from the session id.

- **What's in it:** the session; each run of a turn (`invoke_agent`); each model call (`chat MODEL`, with input,
  output and cached tokens, cost, why the model stopped and a `retry` event for each retry); each tool call
  (`execute_tool NAME`, with its arguments up to 1,000 characters, how much it wrote and where); each hook; each wait
  for your answer to a permission question (`permission.wait`); and each compaction.
- **Subagents** are in the same trace, under the tool call that started them; their own folders keep no trace.
- **Errors** carry an `error.type` from a fixed list: `rate_limited`, `overloaded`, `auth`, `timeout`, `network`,
  `context_overflow`, `bad_request`, `tool_failed`, `tool_blocked`, `declined`, `cancelled`, `internal`.
- Saved keys and token shapes are taken out of arguments and error messages, as in [the app log](#the-app-log).
- Traces are removed once they're older than the days Settings keeps logs for (14 unless changed); the session stays.
- Neither the app nor the CLI shows traces. `leeway trace export SESSION --to ADDRESS` sends one to a trace service
  (see [the CLI](cli.md)).

## The app log

What Leeway itself runs into, outside any one session's transcript, goes to `~/.leeway/logs/leeway-YYYY-MM-DD.jsonl`,
a file per day, one JSON object per line: an MCP server that didn't start (and the lines it wrote to its standard
error, at most 60 a minute), a workbench or hook that failed, a scheduled run that couldn't start, the window's own
errors, and a crash with its backtrace. Each line has `timestamp` (UTC), `level`, `target` (the part of Leeway:
`mcp`, `scheduler`, `workbench`, `hook`, `ui`, `panic`, `secrets`, `backend`), `message` and fields such as `server`
or `session`.

- Saved keys, environment variables whose names end in `_KEY`, `_TOKEN`, `_SECRET`, `_PASSWORD` or `_PASSPHRASE`,
  and common token shapes (`sk-…`, `Bearer …`, `ghp_…`) are taken out before a line is written.
- The level is `info`. Starting Leeway with `--debug` (the CLI, `leeway serve` or the desktop app) writes debug lines
  too, and `LEEWAY_LOG` (the same syntax as `RUST_LOG`, such as `LEEWAY_LOG=debug` or `LEEWAY_LOG=info,mcp=debug`)
  wins over both.
- Files are kept 14 days unless Settings says otherwise, and the folder is held under 100 MB.
- The CLI and `leeway serve` still print warnings and errors on standard error as before.
- `leeway logs` reads it. Settings > Session > Logs and telemetry sets how many days are kept.
