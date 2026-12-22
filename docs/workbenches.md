# Workbenches

A workbench sets Leeway up for one kind of work, such as coding, research or security review. It brings:

- tools the model can call, and skills;
- instructions that are added to the system prompt;
- panels: views beside the chat that show the workbench's own data, such as test runs, a diff or a list of papers;
- MCP servers that its projects' sessions connect to, such as Research's alphaXiv.

A workbench is Rust code that implements one interface, the `Workbench` trait in the
[`leeway-workbench`](../crates/leeway-workbench) crate. The ones that ship with Leeway are crates of their own under
[`workbenches/`](../workbenches), compiled into the app. A plugin folder whose `plugin.json` has a `workbench` object
is a workbench too, for people who would rather not write Rust (see [Folder workbenches](#folder-workbenches)).

Nothing is on until you install it. You install and uninstall workbenches in **Settings > Workbenches**, or with
`leeway workbench`. A project picks one installed workbench, or none, when it is created, and the project's sessions get it
(see [Which sessions get which workbenches](#which-sessions-get-which-workbenches)). A session has one workbench at
most, and a chat with no project has none. The side panel on the right of every session has the app's own
**Files** and **Terminal**, with or without a workbench; a workbench adds its views to them. The side panel button in
the title bar opens it. The session's activity is a drawer over the chat instead, so both can be open.

Leeway ships these workbenches:

- **Dev**: what changed in the repository (the uncommitted changes, all the changes against the base branch, or two
  sides compared), and a `run_tests` tool for the agent. View: Changes. See [The side panel](#the-side-panel) and
  [Reviewing changes](#reviewing-changes). The agent changes git only with its git tools: `git_commit` (stages the
  files itself; `files` picks which, `push` pushes after), `git_create_branch`, `git_create_worktree` (a new branch in a
  worktree of the session's own, which the session moves into: see [Worktrees](sessions.md#worktrees)) and `git_push` (never forces). Bash commands that change a repository
  are turned away; reading git in bash is fine.
- **Research**: finding, reading and writing papers, with the [alphaXiv](https://www.alphaxiv.org) MCP server.
  Views: Library, Experiments and Papers (the LaTeX papers in the project folder). See
  [The research workbench](#the-research-workbench).
- **Security**: authorised security testing of web apps, APIs, networks and code. Views: Engagement (the targets,
  scope and rules of engagement), Assessments (what was assessed on each target, and the findings), Reports and
  Vulnerabilities (a database of known vulnerabilities and public exploits). Leeway stops any tool call that names a
  target outside the scope. See
  [The security workbench](#the-security-workbench).
- **Studio**: editing video, over [Cutlass](https://github.com/1mrnewton/cutlass)'s engine. The agent makes and
  changes edits, looks at frames and exports. Views: Edit (the edit's frame, played with sound, and its timeline), Media and Exports. Only in builds with the `studio` feature, which the desktop app
  and the `leeway` program turn on. See [The studio workbench](#the-studio-workbench).

The Protein workbench was removed. A `~/.leeway/workbenches/protein` folder left from before is ignored and kept
on disk, and projects that used it open without a workbench (files, previews and the terminal).

## The side panel

The panel on the right of a session shows views as tabs in its bar. Nothing is open at first: open a view with **+**
in the bar, or with the strip of icons down the panel's right edge, one per view. Both list the app's two views first,
**Files** (see [Files](#files)) and **Terminal** (see [Terminals](#terminals)), which every session has, then after
a line the views of the session's workbench, if it has one. A chat with no project, or a session in a project that
picks no workbench, has Files and Terminal only. A view such as Files, Changes or Library opens once; pressing
it again shows its tab. Some views open more tabs of their own: a file **Files** opens in a new tab gets a
tab with an editor, and each terminal is a tab (**+ > New
terminal** opens another; the terminal icon shows the last one). Close a tab with its ×, or a middle click. The open
views are kept for the next session.

A Markdown file's eye button swaps its editor for the preview in the same place; press it again to edit.

The maximise button in the panel's bar makes the panel fill the window and hides the chat, whatever the workbench.
Press it again, or close the panel, to bring the chat back. The choice is kept for the next time the panel opens.

## The crates

| Crate | What is in it |
|---|---|
| [`leeway-workbench`](../crates/leeway-workbench) | The `Workbench` trait, the views panels fill, folder workbenches, and the catalog that installs and lists workbenches. |
| [`leeway-workbench-shared`](../crates/leeway-workbench-shared) | The Files view's backend (listing, reading, saving and finding the session's files, here or over SSH). Every session's side panel has Files. |
| [`workbenches/dev`](../workbenches/dev) (`leeway-workbench-dev`) | The Dev workbench. |
| [`workbenches/research`](../workbenches/research) (`leeway-workbench-research`) | The Research workbench. |
| [`workbenches/studio`](../workbenches/studio) (`leeway-workbench-studio`) | The Studio workbench's tools. Its engine is [`leeway-studio`](../crates/leeway-studio). |

The app's list of the workbenches that ship is `crates/leeway-app/src/workbenches.rs`. The git work behind Dev's Git
view lives in `leeway-core` (`git`) and the app's `review` command, so any workbench can show a `review` panel.

## Where workbenches live

Installed workbenches are folders in `~/.leeway/workbenches/NAME/` (under `LEEWAY_HOME` when that is set).

- A workbench that ships with Leeway writes its instructions and skills there (`INSTRUCTIONS.md`,
  `skills/NAME/SKILL.md`) and a `workbench.json` with its version. Its code is in the app. When a new Leeway brings
  a new version, the files are written again the next time the workbench is loaded. A folder left by an older Leeway,
  when the bundled workbenches were Python scripts, is taken over the same way.
- A folder workbench is copied there.

Uninstalling deletes the folder. Files the workbench wrote into your working folders, such as `structures/`, stay
where they are.

## Which sessions get which workbenches

- A project picks one installed workbench, or none, when it is created: the New project dialog's **Workbench**
  field. It is saved as `workbench` in `projects.json`; a missing key or `null` means none. It can't be changed later:
  the Edit dialog shows it, and the backend refuses an edit that changes it. A session in the project gets that workbench's
  tools, skills, instructions, MCP servers and views, in the app, `leeway --project NAME`, and a scheduled run in the
  project.
- A session with no project gets no workbench: a chat started outside a project in the app, `leeway` and `leeway -p`
  without `--project`, a connected editor's session (`leeway acp`), the web app's chats outside a project, and a
  scheduled run without a project. It still has the app's Files and Terminal in its side panel.
- A new session saves what it got as `workbenches` in its `config.json` (a list of one name, or empty). A resumed
  session keeps it. A workbench that is no longer installed is skipped.
- Installing a workbench doesn't turn it on anywhere: pick it for a new project.

The activity drawer's tool list names the workbench each tool came from, and its instructions list shows each
workbench's instructions file.

## Writing a workbench in Rust

Make a crate that depends on `leeway-workbench` and `leeway-core`, and implement the trait. Only `about` is required.

```rust
use leeway_workbench::{About, Markdown, Panel, PanelContext, View, ViewKind, Workbench};

pub struct Notes;

impl Workbench for Notes {
    fn about(&self) -> About {
        About::new("notes", "Notes")
            .description("Keep notes beside the chat")
            .version("0.1.0")
            .starters(&["Summarise today's notes."])
    }

    fn panels(&self) -> Vec<Panel> {
        vec![Panel::new("today", "Today", ViewKind::Markdown).poll(5.0)]
    }

    fn tools(&self) -> Vec<std::sync::Arc<dyn leeway_core::tool::Tool>> {
        vec![] // your leeway_core::tool::Tool types
    }

    fn files(&self) -> Vec<(&'static str, &'static str)> {
        vec![("INSTRUCTIONS.md", "Keep notes in notes/.\n")]
    }

    fn panel(&self, id: &str, ctx: &PanelContext) -> Result<View, String> {
        match id {
            "today" => Ok(Markdown { markdown: std::fs::read_to_string(ctx.workdir.join("notes/today.md")).unwrap_or_default(), empty: Some("No notes yet.".into()) }.into()),
            _ => Err(format!("Notes has no panel {id:?}")),
        }
    }
}
```

| Method | What it gives |
|---|---|
| `about` | Name (the folder it installs in), title, description, summary, version, programs it needs on `PATH` (`requires`), hosts its tools reach (`network`), starter prompts and `layout`. |
| `panels` | The tabs, in order: an id, a title, a view and an optional poll interval. |
| `tools` | Tools the model gets, as `leeway_core::tool::Tool`. A tool gets the working folder and the session's folder; keep what it did under `leeway_workbench::state_dir(session, name)` so a panel can show it. |
| `files` | Files written into the installed folder: `INSTRUCTIONS.md` for the system prompt and `skills/NAME/SKILL.md` for skills. Bump the version when they change. |
| `panel` | The data for a panel, as a typed view (`List`, `Markdown`, `Structures`). Called when the panel shows, after each tool call, when a turn ends and every `poll` seconds while a turn runs. Never called for `review`, which the app draws itself. |
| `choices` | Settings the workbench's pane in **Settings** shows, each a row of options. `leeway_workbench::chosen` reads what was picked. |
| `register`, `mcp_servers` | For more than tools, skills and instructions: anything a `leeway_core::plugin::Plugin` can add, and MCP servers to start. |
| `net_limit` | Narrows the sandbox's network for the workbench's projects to the sites it names (`!site` keeps one out). |

Then add it to the list in `crates/leeway-app/src/workbenches.rs` and to the workspace. Panels ship no HTML or
JavaScript: they hand data to views the app already has, so a workbench can't run code in the app's window.

## Folder workbenches

A [plugin folder](extending.md#plugin-folders) with a `workbench` object in its `plugin.json` is a workbench whose
tools and panels are programs. Install it with
`leeway workbench install ./folder`, and reinstall with `--replace` after changes. It can't take the name of a
workbench that ships with Leeway.

### The manifest

```json
{
  "name": "notes",
  "description": "Keep notes beside the chat",
  "tools": [
    {
      "name": "add_note",
      "description": "Add a line to today's notes.",
      "parameters": {"type": "object", "properties": {"text": {"type": "string"}}, "required": ["text"]},
      "command": ["python3", "./tools/notes.py", "add"],
      "timeout_s": 30
    }
  ],
  "skills": "skills",
  "mcp_servers": {},
  "workbench": {
    "title": "Notes",
    "summary": "Keep notes beside the chat.",
    "version": "0.1.0",
    "requires": ["python3"],
    "instructions": "INSTRUCTIONS.md",
    "layout": "tabs",
    "panels": [
      {"id": "today", "title": "Today", "view": "markdown", "command": ["python3", "./tools/notes.py", "panel-today"], "poll_s": 5}
    ]
  }
}
```

Everything outside `workbench` is an ordinary plugin manifest; see [Extending](extending.md#plugin-folders).

| Key | Meaning |
|---|---|
| `title` | Name shown in Settings, the project dialog and the side panel's tips. Defaults to `name`. |
| `summary` | One or two sentences shown in Settings. Defaults to `description`. |
| `version` | Shown in Settings. Optional. |
| `requires` | Programs the workbench needs on `PATH`. Settings shows any that are missing. Optional. |
| `network` | Hosts the tools reach, shown in Settings so you know what leaves your computer. Optional. |
| `instructions` | A Markdown file, relative to the folder, added to the system prompt of sessions that use the workbench. Optional. |
| `starters` | Starter prompts. The app no longer shows them; the field is read and kept for older workbenches. Optional. |
| `layout` | How the side panel lays the workbench's panels out: `tabs` (the default) shows one at a time, with a tab for each in the panel's bar; `stack` shows all of them, one under another, each under its title. Optional. |
| `panels` | Views for the side panel, in order, after the app's Files, Artifacts and Terminal. Optional. |

A panel has an `id`, a `title`, a `view` (one of the views below), a `command` (except for the `review` and `library`
views, which the app fills itself), and an optional `poll_s`: while the agent is working, the app runs the command again every
`poll_s` seconds. Every panel on screen also refreshes when the side panel opens, after each tool call and when a
turn ends. Files and terminals aren't views a workbench names: every session's side panel has them.

A folder panel's command runs in the session's working folder with:

- `LEEWAY_SESSION`: the session's folder, once the session has been saved;
- `LEEWAY_WORKDIR`: the working folder;
- `LEEWAY_PLUGIN_DIR`: the workbench's installed folder.

Tools get `LEEWAY_SESSION` too, so a tool can record what it did (a job, a test run) in the session folder and the
panel can show it. The command must print one JSON object on stdout, in the shape of one of the views below, and
finish within 30 seconds.

## Views

A Rust workbench returns these as types from `leeway_workbench::view`; a folder workbench prints the same JSON.

### `list`

```json
{
  "items": [
    {
      "title": "src/parse.py",
      "detail": "+1 −0",
      "status": "ok",
      "badge": "changed",
      "body": "@@ -2,6 +2,7 @@ ...",
      "format": "diff",
      "path": "/home/me/app/src/parse.py",
      "review": {"path": "src/parse.py"}
    }
  ],
  "review": {"base": "HEAD", "head": null},
  "note": "On main: 3 files changed, +2 −1",
  "empty": "Nothing has changed since the last commit.",
  "actions": [{"label": "Run the tests", "prompt": "Run the tests and fix what fails."}]
}
```

Every item key but `title` is optional. `status` is `ok`, `fail` or `running` and draws a dot. An item with a
`body` can be expanded; `"format": "diff"` styles added and removed lines. `path` adds a copy button. `actions` are
buttons that put their `prompt` in the message box; an action with `"open": "review"` in place of a prompt opens the
review of the changes instead. `empty` is shown when there are no items.

`review` turns on [review comments](review-comments.md): on the list, it names the diff the items show (`base`, and
`head`, null for the working tree), and adds a bar with the open threads and **Send to agent**; on a diff item, it
names the file (`path`, relative to the repository root, and `old_path` for a rename), and the diff gets line numbers,
a comment button on each line and the threads under their lines.

### `markdown`

```json
{"markdown": "# Notes\n...", "empty": "Nothing yet."}
```

### `structure`

```json
{
  "structures": [
    {
      "name": "helix-bundle.pdb",
      "title": "helix-bundle",
      "path": "/home/me/lab/structures/helix-bundle.pdb",
      "source": "ESMFold",
      "confidence": "plddt",
      "summary": {"residues": 122, "chains": ["A"], "mean_plddt": 81.6, "share_below_70": 0.23,
                  "low_confidence": ["A:1-4", "A:35-44"], "radius_of_gyration": 18.6},
      "atoms": [["A", 1, "MET", 12.1, -3.4, 5.0, 38.2]]
    }
  ],
  "empty": "No structures yet."
}
```

`atoms` holds one alpha carbon per residue: chain, residue number, residue name, x, y and z in ångström, and the
B-factor column. With `"confidence": "plddt"` the trace is coloured with the AlphaFold DB bands (very high ≥ 90,
confident 70–90, low 50–70, very low < 50); otherwise it is coloured by chain. Drag turns it, the wheel zooms and a
double-click resets it. When there are several structures, a menu picks one.

### Files

Not a view a workbench names: every session's side panel has it, with or without a workbench. The session's folders
as a tree, the file browser. A click on a file previews it beside the tree, with the editor; with nothing previewed
the tree fills the view, and × on the preview closes it. A narrow panel widens when a preview opens. **Open in a new
tab** gives a file a tab of its own, and as many files as you like can be open. Ctrl+Shift+E (Cmd+Shift+E on a Mac) shows Files from anywhere in the session, and pressed on Files hides
the panel. The app reads and saves the files itself. The folders are the session's working folder and source folders (a project's folders, when the session has
a project). Paths never leave those folders, links included.

- **Tree**: folders open as you click them; **Go to file** finds files by name across the folders (it skips big
  folders such as `.git`, `node_modules` and `target`). The tree and any open file are read again after each tool
  call, so the agent's edits show.
- **Editor**: a tab in the panel per open file, line numbers and syntax highlighting in the code palette from Settings >
  Appearance > Code. Tab and Shift+Tab indent, Enter keeps the indent, Ctrl/Cmd+/ comments lines, Ctrl/Cmd+S saves
  and Esc leaves the editor. Markdown files can be previewed, with the pictures they show (paths from the Markdown
  file's folder), and so can SVG drawings. Subtitles (`.srt`, `.vtt`) open as their timed lines, with the eye switching to the text. PDFs (up to 64 MB) open in the [PDF viewer](artifacts.md#pdf-viewer).
  Other files over 4 MB, binary files and files that aren't UTF-8 don't open. `\r\n` line endings are kept.
- **Pictures, recordings and videos** open in a viewer or a player instead of the editor: PNG, JPEG, GIF, WebP,
  AVIF, BMP, ICO and SVG pictures (fit to the panel or at actual size, with their size in pixels); MP3, WAV, Ogg,
  Opus, M4A, AAC, FLAC and WebM recordings; MP4, WebM, Ogg and MOV videos (what plays depends on the system's
  webview). The window loads them through the same address as artifacts (`leeway-media://localhost/file/...`, or
  `/media/file/...` from `leeway serve`), which serves only these kinds of file and only from the session's folders.
  A file on another computer is read whole over `ssh`, up to 64 MB, and kept for a minute so a player can seek.
- **Saving** writes the file in place. If the file changed on disk since it was opened (say the agent edited it),
  the editor asks before it replaces that version. With unsaved changes, a change on disk is shown, not loaded.
- **Menu**: right-click a file or folder for **Open in a new tab** (files), **Copy**, **Paste**, **Copy path**,
  **Copy relative path** and, on this computer, opening the folder in the file manager. Paste copies what Copy took
  into the folder (beside a file), adding " copy" to a name that is there already; a folder is copied with all it
  holds, links as links. Ctrl+C and Ctrl+V (Cmd on a Mac) do the same on a row. Files can't be pasted from one
  computer to another.
- **Studio edits**: in a Studio project, a folder under `edits/` opens in the Edit view; its chevron shows the files.
- **Room**: drag the panel's left edge to make it wider, or press **Widen**.
- **Other computers**: a project folder on another computer (kind `ssh`) is read and written there, over `ssh`,
  with short POSIX `sh` commands. Projects can't hold such folders yet.

### Terminals

Not a view a workbench names either: every session's side panel has **Terminal**. Shells in the session's working
folder (the project's working folder, on the other computer over SSH for a project kept there; for a chat with no
project, the folder the chat works in), each in a tab of the panel: **+ > New terminal** opens one, and the terminal
icon on the panel's right edge shows the last one (or opens one). Terminals belong to the backend: they keep running
while another tab shows or the panel is closed, and come back after a reload. In the desktop app they also keep
running after you quit, and come back when you open it again. Ctrl+` (⌃` on a Mac) shows a terminal
from anywhere in the session, opening a first one when there is none, and pressed on a terminal hides the panel.

### `review`

The app draws this view itself, so a `review` panel has no `command`:

```json
{"id": "git", "title": "Changes", "view": "review"}
```

Dev's Changes view. A bar under the panel's tabs holds, from the left:

- A button that shows or hides the file list.
- The comparison: **Uncommitted changes** (the last commit to the working tree, new files included), **All changes vs
  main** (the repository's base branch to the working tree, from where they split, as a pull request does) or
  **Compare…**, which adds **From** and **To** pickers: a branch (local or remote) or any revision you type, and for To
  also the working tree or the staged changes. The swap button exchanges them.
- **File list**: Show files; File list position (Left, Right or Automatic, which puts the list beside the diff when
  the view is wide and above it when narrow); Go to file; Find in changes, which marks the lines that hold the text and
  steps through them.
- **Diff view**: Collapse all files, Expand all files, Side by side, Word wrap and Hide whitespace.
- **More settings**: Refresh, Group files by folder and Highlight changed words (both on at first), and the
  repository when the session has more than one.

In a narrow panel (under 340 px) File list and Diff view become submenus of More settings, the comparison shows a
short name, and From and To sit one above the other. With Word wrap on, long lines wrap at spaces and break a word
only when it can't fit on a line by itself; with it off, lines stay whole and the diff scrolls sideways.

Each file in the list is coloured by its kind of change (added, changed, deleted, renamed), shows the lines it adds
and removes, and shows its full path on hover. A click shows that file's diff alone; a double click shows every
file's diff one after another, scrolled to that file. The choices are kept. Review comments work here as on the
review page.

With **Uncommitted changes**, the view also stages and commits:

- The box at the end of each file's row stages the whole file, or unstages it when it is all staged. A dash in it
  means part of the file is staged. A folder's box stages every file under it, and the box over the list stages every
  change.
- Right-click a file or a folder for Stage, Unstage, Discard changes… (puts the files back as they are in the last
  commit and deletes new ones, after asking) and Copy path.
- The commit box under the list commits what is staged: write the message and press **Commit to** the branch, or
  Ctrl+Enter (Cmd+Enter on a Mac). Its menu holds **Commit and push**, **Amend last commit** (the box starts from the
  last commit's message; left empty, the message stays as it was) and **Push**. A branch with no upstream yet is pushed
  to `origin` (or the repository's only remote) under its own name and tracks it from then on. A failed push leaves
  the commit made and says why.

- In the diff, each changed line starts with a box, filled when the line is staged. Click it to stage or unstage that
  line; Shift+click does the same to every changed line from the last one clicked. Each hunk's header holds **Stage
  hunk**, **Unstage hunk** and **Discard**, which throws away the hunk's unstaged lines after asking.
- Over the commit box, the branch row shows the checked-out branch. Its menu switches to another branch (a remote
  branch is checked out as a local one that tracks it), and holds New branch…, Rename branch…, Merge into the branch,
  Rebase onto and Delete branch (which asks again before deleting commits no other branch has). The sync button
  beside it shows the commits waiting to be pulled (↓) and pushed (↑); its menu holds Pull (fast-forward only), Pull
  with rebase, Pull with merge, Push and Fetch (every remote, dropping branches they no longer have).
- A merge, rebase, cherry-pick or revert that stops on a conflict shows a bar over the files: what it is, how many
  conflicts are left, **Continue** and **Stop** (which puts everything back as it was before it started). Conflicted
  files say so in the list. Edit them and stage them, or right-click for Keep this branch's version and Keep the
  incoming version; Continue works once none are left.
- The commit button's menu also holds **Stash all changes** (new files included, leaving the working tree clean) and
  **Stashes**, where each stash can be brought back (and taken off the list), applied and kept, or dropped. Stash in
  a file's or folder's right-click menu puts only those files aside.
- **Undo** and **Redo** (Ctrl+Z and Ctrl+Shift+Z, Cmd on a Mac, or More settings) take back and do again what the view
  did to the branches: commits and amends (their changes go back to staged), switching, new, renamed and deleted
  branches, pulls, merges, rebases, picks, reverts and moving the branch. Nothing is undone over changes it would
  lose: an undo that throws commits away waits until the working tree has no changes, and one whose branch has moved
  since is refused.
- AI help, from the cheapest of your selected models (or the model new chats use): the sparkle in the commit box
  writes the message from the staged changes, following the style of the last commits; **Stage with AI…** in the
  commit button's menu stages only the unstaged hunks and new files that match what you describe; **Explain with AI**
  on a commit in History explains what it changes and why, reading the repository's `AGENTS.md` too, with Copy and
  Dismiss under it.
- Keys, when the focus is in the view and not in a text box: j and k go to the next and previous file, s stages the
  file, u unstages it, x discards it and c goes to the commit message.

In a repository with no commits yet, Uncommitted changes lists every file, and the first commit is made the same way.

**History**, the comparison's fourth choice, lists the commits newest first beside the commit graph, each with the
branches and tags at it (the checked-out branch filled in) and the day it was made. More settings › All branches
(on at first) shows every branch's commits, or only the checked-out one's; Show more at the end reads the next ones.
A click opens a commit's own changes, as files and diffs, under a header with its whole message, who wrote it and
when; the arrow goes back to the list. Right-click a commit, or use the header's menu, for:

- **Check out**: the commit by itself, with no branch.
- **New branch here…** and **New tag…**
- **Pick onto** the branch: its changes as a new commit on the checked-out branch.
- **Revert**: a new commit that undoes it.
- **Move** the branch **here**: Keep the changes staged, Keep the changes unstaged, or Throw the changes away (which
  asks first, as it can't be undone).
- **Push** and **Delete** a tag at the commit.
- **Copy commit id**.

A pick or revert that stops on a conflict shows the same bar as a merge does.
These changes run on the computer the repository is on, over SSH for a project on another computer.

### `library`

The person's paper library, which the app also draws itself, so a `library` panel has no `command`:

```json
{"id": "library", "title": "Library", "view": "library"}
```

Research's Library: see [The research workbench](#the-research-workbench).

### `experiments`

A project's experiments, which the app also draws itself, so an `experiments` panel has no `command`:

```json
{"id": "experiments", "title": "Experiments", "view": "experiments"}
```

Research's Experiments: see [The research workbench](#the-research-workbench).

### `engagement`

A project's engagement (targets, scope and rules of engagement), which the app also draws itself, so an
`engagement` panel has no `command`:

```json
{"id": "engagement", "title": "Engagement", "view": "engagement"}
```

Security's Engagement: see [The security workbench](#the-security-workbench).

### `assessments`

A project's assessments and findings (the files in `assessments/` in the project folder), which the app also draws
itself, so an `assessments` panel has no `command`:

```json
{"id": "assessments", "title": "Assessments", "view": "assessments"}
```

Security's Assessments: see [The security workbench](#the-security-workbench).

### `reports`

A project's reports (the files in `reports/` in the project folder), which the app also draws itself, so a `reports`
panel has no `command`:

```json
{"id": "reports", "title": "Reports", "view": "reports"}
```

Security's Reports: see [The security workbench](#the-security-workbench).

### `vulns`

The vulnerability database every security project shares, which the app also draws itself, so a `vulns` panel has
no `command`:

```json
{"id": "vulns", "title": "Vulnerabilities", "view": "vulns"}
```

Security's Vulnerabilities: see [The security workbench](#the-security-workbench).

### `edit`

A Studio edit, which the app draws itself from the `studio` command, so an `edit` panel has no `command`:

```json
{"id": "edit", "title": "Edit", "view": "edit"}
```

Studio's Edit: see [The studio workbench](#the-studio-workbench).

### `media` and `exports`

Studio's Media and Exports, drawn by the app like `edit`:

```json
{"id": "media", "title": "Media", "view": "media"}
{"id": "exports", "title": "Exports", "view": "exports"}
```

## Reviewing changes

**All changes** (over a file's diff) opens a page that compares two sides of a repository and shows the diff file by
file. It compares what the Changes view compares:

- **Base** and **Compare** pick a branch (local or remote), a commit or any revision you type. Compare can also be
  **Working tree** (everything not committed, new files included) or **Staged changes**. They start at the last
  commit and the working tree: the uncommitted changes. The swap button exchanges them.
- **Only the compared side's changes** diffs from where the two sides split, as a pull request does; turned off, it
  is a straight diff between the two.
- Each file is a card with its status and counts, collapsed or opened, in a **Unified** or **Split** view (the choice
  is kept). Long unchanged stretches are folded; **Show the whole file** opens them. The file list on the left jumps to
  a file.
- When the session has source folders as well as a working folder, a menu picks which repository to review.

The git work runs in Leeway's backend, the same for the desktop app and `leeway serve`, through one `review` command
(`POST /api/review` on the web) with these actions:

| action | arguments | returns |
| --- | --- | --- |
| `folders` | | the session's folders that can be reviewed |
| `refs` | `folder` | the repository root, current branch, branches with their last commit, default base, number of changed files |
| `compare` | `folder`, `base`, `target`, `merge_base` | the commits compared and every file with its status and line counts |
| `file` | `folder`, `base`, `target`, `merge_base`, `path`, `old_path`, `context`, `untracked` | the file's hunks, each line with its old and new line numbers |
| `log` | `folder`, `base`, `skip`, `limit` | the history of `base`, newest first: each commit's hash, short hash, parents, author, date and subject |

`target` may be `:worktree` or `:index`, and `base` may be `:empty` (nothing, so a first commit shows every file as
added). Only the session's own folders can be read, revisions and paths that look
like options are refused, and large diffs are cut off with a note. Git runs behind a small host interface, so a
project folder on another machine (over SSH) will run its git there once remote folders are allowed.

Every diff line has a stable anchor: the file's path, the side (`old` for a removed line, `new` for an added or
unchanged one) and that side's line number. Add-ons can hang buttons in the gutter, content under a line, items in
a file's header, content under a file and a bar above the files off these anchors (`components/review/addons.ts` in
the app). [Review comments](review-comments.md#hooking-a-diff-view-up) are one such add-on.

## The research workbench

Its projects' sessions connect to alphaXiv's MCP server (`https://api.alphaxiv.org/mcp/v1`) for searching papers,
reading them and keeping a library. Every alphaXiv tool is offered except publishing a paper. Enter an alphaXiv API
key once, under **API key** in **Settings > Research**, and every project that picks Research uses it. The link under
it opens [alphaXiv's MCP page](https://alphaxiv.org/docs/mcp), which says where keys are made (Settings > MCP/API on
alphaXiv). The key is kept, encrypted, in `~/.leeway/auth/mcp.json` and sent as a Bearer token.

From the command line, `leeway mcp key alphaxiv` takes a key (from standard input), and `leeway mcp login alphaxiv`
signs in in the browser instead. Set `LEEWAY_ALPHAXIV_URL` to point the server somewhere else.

Its views:

- **Library**: every paper the person or the agent added, one library for all projects (a `library` view, which
  the app draws itself). Papers pinned in this project come first, then the rest, newest first; each row gives the
  title and the authors, year, journal and how many notes the person made. The pin on a row pins it in this project.
  A click opens the paper in a tab of its own: its PDF in the [PDF viewer](artifacts.md#pdf-viewer), where selected
  text can be highlighted or noted (**Notes** lists them by page, and a note can also be on the paper as a whole).
  The tab's ⋯ menu copies its BibTeX or `\cite{key}`, edits its details, adds or replaces its PDF and removes it.
  **+** adds a paper: an arXiv or alphaXiv link, an arXiv id or a DOI fills in the title, authors, year and journal
  (from arXiv or Crossref), and an arXiv paper's PDF is fetched; or type the details and choose a PDF.
- **Experiments**: the project's experiments (an `experiments` view, which the app draws itself). An experiment
  belongs to the project, not to one chat, so every chat in the project can read and change it. It is a page of
  [canvas](canvas.md) blocks (the question and setup as facts, a table of runs, the results so far) with a status:
  Planned, Running, Done or Failed. The view lists them, running ones first with a bar for their runs, with a chip
  for each status to show only those. A click opens one in a tab of its own, where the status is set; the tab's ⋯
  menu edits its title and question and removes it. **New experiment** makes an empty one, and **Plan one with the
  agent** starts a message asking the agent to plan one. A table's Status column shows each run's state with its
  mark (done, running, queued, failed), in canvases too.
- **Papers**: every LaTeX paper in the project folder (a `.tex` file with `\documentclass`, up to three folders
  deep), newest first, with when its PDF was last built.
- **The paper editor**: a `.tex` file opened from Files in a Research session (on this computer) gets **Source**,
  **Split** and **Preview** in its header, a line on the last build ("Built 3 s ago · 1 warning") and **Build**.
  Split shows the built PDF beside the source in the [PDF viewer](artifacts.md#pdf-viewer) (under it in a narrow
  panel). The build's errors and warnings are listed under the source; a click goes to the line, or opens the file
  it is in. Saving builds again while the PDF shows. Typing in `\cite{` lists the library's papers by key, title
  and authors ("From your library"); Enter or Tab puts the key in.

The library is kept in `~/.leeway/library`: `library.json` (each paper's details, its BibTeX key and the projects
that pinned it), `pdfs/<id>.pdf` and `notes/<id>.json` (the person's notes and highlights). The agent reaches it
with five tools:

| Tool | Does |
|---|---|
| `library_search` | Lists the papers that match words in their details, pinned in this project first. |
| `library_add` | Adds a paper from an arXiv id or link, an alphaXiv link or a DOI (looked up, with arXiv's PDF), or from details and a PDF in the project folder. A paper already there isn't added twice. Can pin it here. |
| `library_read` | A paper's details, its BibTeX key, where its PDF is and the person's notes on it. |
| `library_pin` | Pins a paper in this project, or unpins it. |
| `library_cite` | BibTeX entries for papers, to put in a paper's `.bib` file. |

Set `LEEWAY_ARXIV_URL` or `LEEWAY_CROSSREF_URL` to look papers up somewhere else.

Experiments are kept in `~/.leeway/projects/<project>/experiments/<id>.json`: the title, question, status, a line on
how it stands (`note`, such as why it failed), the runs done of how many, when it started and finished, the page's
blocks, who changed it last (`by`: a chat's session id, or `you`) and the chats that changed it (`chats`). Blocks keep
the canvas's ids, versions and `by`. The agent reaches them with five tools, in a project's chats only:

| Tool | Does |
|---|---|
| `experiment_list` | The project's experiments, each with its status, runs, question and note. Running ones first. |
| `experiment_create` | Makes one, with its question and blocks (as `canvas_write`); it starts planned. |
| `experiment_read` | Its status, question, note and an outline of its page, or blocks in full. |
| `experiment_edit` | Changes its title, question or blocks (with `canvas_edit`'s ops, or all blocks at once). |
| `experiment_set_status` | Sets its status, and a note and the runs done of how many. |

A plan block isn't allowed on an experiment's page (a plan is one chat's).

Papers are built with [Tectonic](https://tectonic-typesetting.github.io) 0.17.0, which isn't shipped with Leeway:
the first build downloads it from its GitHub release, checks it against the release's SHA-256, and keeps it in
`~/.leeway/tools/tectonic/0.17.0/`. Tectonic then downloads the TeX files a paper needs the first time it uses them,
and keeps them in its own cache, so the first build takes a minute or two. Set `LEEWAY_TECTONIC` to use a `tectonic`
you installed, or `LEEWAY_TECTONIC_URL` to download the release files from somewhere else. A build starts from the
paper's root: the file itself when it has `\documentclass`, else the file a `% !TEX root = ...` line names, else a
`.tex` file with `\documentclass` in its folder or the folders above it, `main.tex` first. The PDF is written next to
the root. Before each build, the `.bib` file the paper names (`\bibliography{...}` or `\addbibresource{...}`) gets
the library's BibTeX for each key the paper cites that the file doesn't have yet; what's already in the file stays as
it is. A key in neither is a warning. Shell escape stays off. The agent builds with `paper_build`, which takes any
`.tex` file of the paper and answers whether it built, the errors and warnings with their file and line, where the
PDF is and, when it failed, the end of Tectonic's output. It runs Tectonic in the session's sandbox, so the
sandbox's network setting applies to the TeX files a first build downloads.

## The security workbench

For authorised security testing: web apps and APIs, networks and hosts, and code review (white box). It brings no
scanning or exploitation tools; the agent works with the tools the session already has, and the workbench keeps it
inside the engagement the person set up.

Its views:

- **Engagement**: the project's engagement on one page (an `engagement` view, which the app draws itself): its name,
  client, dates, type and testing window; the targets, each with its kind (web app, API, host, network, code
  repository or other) and whether it is in scope; the scope in words; the rules of engagement (allowed, not
  allowed and other rules); the contacts; and the authorisation. **Edit** changes it. The agent can add targets;
  only the person changes the rest, and only the person brings a target they listed as out of scope into scope.
- **Assessments**: the project's assessments (an `assessments` view, which the app draws itself), as a **Table** or
  as **Coverage**. The table has a row for each assessment: its id, what was assessed and on which target, its
  status, and its outcome (its findings, worst first). Search and the target and status filters narrow it. A row
  opens to the file as it was written and its findings, each with its severity, whether it was confirmed, and the
  assessments it was found and confirmed in; a finding or **Open** opens its file. Coverage is a grid of what was
  assessed (rows, taken from the files) on which target (columns, the engagement's, out of scope ones shaded), so
  gaps stand out; a cell opens its row in the table.
- **Reports**: the project's reports (a `reports` view, which the app draws itself): a flat list beside the open
  report, or in a narrow panel the list until one is picked. **New report** puts a request in the message box for
  the agent to write. A report shows its blocks as a page; the bar above it says how many live parts are out of date,
  and **Update** writes them again from the files.
- **Vulnerabilities**: the vulnerability database (a `vulns` view, which the app draws itself). Search by product,
  service or server and version, or by CVE, GHSA or ExploitDB id, and filter by severity and by whether it's known to be
  exploited or has a public exploit. In a wide panel the results are a table (product, affected versions, id,
  severity, known exploited, public exploit); in a narrow one each entry is a short block. An entry opens to its
  summary, affected versions, fixed version, CISA's word on it, and links to NVD, GitHub's advisory, the other advisories,
  CISA's catalogue, ExploitDB and Metasploit. **Add entry** and **Edit** add or change one by hand. With no search it lists the
  products with the most entries, under the SBOMs imported into the project. The line above the results says when
  each source was last read; **Update now** reads them again. **Import SBOM** reads a CycloneDX file (JSON or XML);
  an import opens to its components with their versions, known vulnerabilities (vulnerable ones first), package URL,
  what each depends on and what uses it.

The engagement is kept in `~/.leeway/projects/<project>/security/engagement.json`, outside the project folder, with a
version that goes up on each save; a save made from an older version is refused. The agent reaches it with five
tools, in a project's chats only:

| Tool | Does |
|---|---|
| `engagement_get` | The engagement in full: targets, scope, testing window, rules and contacts. |
| `target_list` | The targets, all of them or only those in or out of scope. |
| `scope_check` | Whether each of some targets (host names, URLs, IP addresses or ranges, repositories) is in scope, and why. |
| `target_add` | Adds targets, in scope unless it says otherwise, with a note; the kind is worked out from the value when left out. One under a target the person listed as out of scope isn't added. |
| `scope_change_draft` | Drafts a request to the person to add or remove targets, with the reason. Changes nothing. |

`target_add` is approved like any other change, by the chat's permission mode. A call stopped because it names a
client host or address that isn't a target yet tells the agent to add it when the scope covers it and run the call
again; one stopped because of a target listed as out of scope tells it not to look for another way.

**Assessments and findings** are Markdown files in the project folder, so chats, the Files panel and Git see them,
and the person can edit them by hand:

```
assessments/
  a-04-api-access-control.md       one file per assessment
  findings/
    f-004-invoice-download-skips-ownership-check.md
```

Each file opens with a few `key: value` lines and is free text after them. An assessment carries `id`, `target`,
`assessed` (what was assessed) and `status` (planned, in progress, done or any other word). A finding carries `id`,
`title`, `severity` (critical, high, medium, low or info), `target`, `verified` (confirmed, partly or not
confirmed) and `found_in` (the assessment that found it), and may carry `confirmed_in` (another assessment that
confirmed it), `cvss`, `cve` and `evidence` (paths, comma-separated). Both carry `by` (the chat that wrote them) and
`updated`. Other lines are kept. What the text says is up to the person; the workbench's `assessment` skill says what
an assessment and a finding need to include (what was done and how, the result, how a finding was found and how it
was confirmed or why it wasn't), not how to write it.

| Tool | Does |
|---|---|
| `assessment_list` | The assessments, filtered by target, status or words in them. |
| `assessment_get` | One assessment in full, with its findings. |
| `assessment_write` | Starts an assessment or changes one (target, what was assessed, status, text). |
| `finding_list` | The findings, filtered by severity, target or whether they were confirmed. |
| `finding_add` | Records a finding. |
| `finding_update` | Changes a finding, such as marking it confirmed in a later assessment. |

The three that write are approved like any other file change, by the chat's permission mode. An assessment's or
finding's target must be in scope; one that isn't is refused.

**Reports** are pages of canvas blocks (the same blocks as a chat's canvas) kept as `reports/<name>.canvas` in the
project folder. There are no report kinds and no template: one report can cover the whole engagement, another one
team's findings, another an interim update. The workbench's `report` skill says what a report needs to include (the
scope and rules, what was done, each finding's severity, impact and fix, how it was found and confirmed or why it
wasn't, the evidence and assessments behind it, and a plain summary), not how to lay it out.

A block can be a **live part**, given as `{"type": "live", "part": ...}`, which the workbench turns into an ordinary
block drawn from the engagement, the assessment files and the project's chats:

| Part | Shows |
|---|---|
| `counts` | Findings by severity, and how many are confirmed (a facts block; the app draws it as cards). |
| `findings` | A table of findings: id, title, severity, target, verified, the assessments behind it. |
| `assessments` | A table of assessments: id, target, what was assessed, status, findings. |
| `finding` | One finding (`finding`: its id) in full: severity, target, verified, CVSS and CVE, the assessments it was found and confirmed in, its text and evidence. |
| `engagement` | The engagement's name, client, dates, type, testing window, targets in and out of scope, and rules. |
| `activity` | Every action the agent took in the project's chats, oldest first: when, the chat, the tool, the command, address or arguments, and what came of it (done, failed, stopped and why, declined). Read from each chat's journal, with secrets taken out; reading the engagement, the assessment list and the reports is left out. |

`counts`, `findings`, `assessments` and `activity` take a `target` to show only that target's. The file notes which blocks are
live; a live block someone changes by hand stops being live. When the files change, the live parts that no longer
match are out of date until they are refreshed (by `report_refresh` or the panel's **Update**), which leaves every
other block as it is, so two reports that pull in the same finding both show a fix to it.

| Tool | Does |
|---|---|
| `report_list` | The reports: id, title, blocks and live parts, version, file. |
| `report_get` | One report as an outline (each live part with what it shows and whether it is out of date), or blocks in full. |
| `report_write` | Makes a report, or changes one: its title, all its blocks, or some with canvas edit ops. |
| `report_refresh` | Brings a report's live parts up to date with the files. |

The two that write are approved like any other file change.

**The vulnerability database** lists known vulnerabilities and the public exploits that exist for them, the way
ExploitDB's or Metasploit's index does. It is shared by every security project and kept in Leeway's home folder:

```
~/.leeway/security/vulndb/
  nvd/2024.jsonl      NVD's CVEs, a compact entry a line, by the year in the CVE id
  github/2024.jsonl   GitHub's reviewed advisories that have a CVE, by the year in the CVE id
  github/other.jsonl  GitHub's advisories with no CVE, under their GHSA id
  github/ids.json     GHSA id to the entry it belongs to
  github/state.json   how far the last read of GitHub's advisories got
  index.json          product (vendor:product, or a package's namespace:name) to ids
  kev.json            CISA's Known Exploited Vulnerabilities list
  exploitdb.json      ExploitDB's index: exploit ids, titles and the CVEs they name
  mine/<id>.json      entries added by hand, and changes to NVD's
  status.json         when each source was last read
```

It is filled from four public sources: NVD's JSON feeds for CVEs (every year the first time and after a week away,
otherwise only the last eight days' changes), GitHub's reviewed advisories (all of them the first time, then only
the ones changed since), CISA's known exploited list, and ExploitDB's index. **Update now** reads them in the
background; opening the panel reads them again when the last update was more than a day ago. One source failing
leaves the others as they were. Reading the sources touches no target. The addresses can be changed with
`LEEWAY_NVD_FEEDS_URL`, `LEEWAY_GITHUB_ADVISORIES_URL`, `LEEWAY_KEV_URL` and `LEEWAY_EXPLOITDB_URL`.

GitHub's advisories come from its REST API (`GET /advisories`, reviewed only), 100 a page. Without a sign-in GitHub
allows 60 pages an hour, so the first read stops part way, and an update an hour or more later carries on where it
stopped; the panel says so. With a GitHub token it reads them all at once. Leeway signs in with `GITHUB_TOKEN`, then `GH_TOKEN`, then
the GitHub CLI's own sign-in (`gh auth token`), and sends the token to `api.github.com` only; a token GitHub refuses
is dropped and the read goes on without it. An advisory with a CVE joins that CVE's entry: its GHSA id, its package
ranges (named with the registry, such as `lodash (npm)`), its link, and its summary or severity where NVD has none.
One without a CVE is an entry of its own under its GHSA id. A withdrawn advisory is taken out. A GHSA id finds its
entry in a search or `vuln_get`.

An entry holds the products and affected version ranges with the fixed version, the CVE (or an `EDB-` id for an
exploit with no CVE, or a `V-` id for an entry added by hand with neither), severity and CVSS, a summary, whether it's
on CISA's list, pointers to public exploits (ExploitDB ids and Metasploit module names), advisory links, notes, and
when it was last checked by hand. It stores pointers to public sources only: no exploit code or payloads, and a
change whose text looks like code is refused. It runs nothing. A change to an NVD entry is kept beside it, so the next
update doesn't undo it. Versions compare the way people read them (1.10 after 1.9, 3.0rc1 before 3.0, 8.2p1 after
8.2). The workbench's `vulnerabilities` skill says what an entry needs to include and how to use the database during
an assessment.

| Tool | Does |
|---|---|
| `vuln_search` | Entries by product and version, CVE, GHSA or ExploitDB id, severity, known exploited, public exploit. |
| `vuln_get` | One entry in full. |
| `vuln_add` | Adds an entry. |
| `vuln_update` | Changes an entry: versions, severity, references, exploit pointers, notes. Marks it checked. |

The two that write are approved like any other change.

**SBOM imports.** A CycloneDX file (JSON or XML) is read for its components (name, group, version,
package URL, scope; nested components flattened), the dependency graph, and its vulnerabilities (id, severity and
CVSS, affected components and versions, advisory links, and the analysis state, such as not affected). The import is
kept per project in `~/.leeway/projects/<project>/security/sboms/<id>.json`, named after the file; importing a file
of the same name again replaces it. The file's vulnerabilities join the database as entries that say which file they
came from; a CVE NVD already has is left as it is, and ones the file marks not affected, false positive or resolved
aren't added. Each component is checked against the whole database again whenever the import is read, so an update
of the feeds shows up without importing again. A component matches entries for its product name (its group has to
name the vendor when more than one vendor has that product), and only when the file gives its version. A range from
GitHub counts only when the component's package URL is for the same registry. The file's GHSA ids join the CVE that
GitHub lists them under. Removing an
import leaves its entries in the database. SPDX files aren't read yet.

| Tool | Does |
|---|---|
| `sbom_import` | Imports a CycloneDX file from the project folder. Approved like any other change. |
| `sbom_list` | The project's imports, with how many components have known vulnerabilities. |
| `sbom_get` | One import checked against the database: a line a component, vulnerable first. |

**The scope check.** Before a shell command (the `browser` command too), an MCP tool or a web fetch runs, Leeway reads the host
names, URLs, IPv4 addresses and ranges in its arguments and checks them against the engagement. The call is stopped,
before it runs and with no Allow card, in every permission mode including Approve all, when it names:

- a target marked out of scope, or an address range that overlaps one;
- an IP address that no in-scope target covers (loopback and `0.0.0.0` aside);
- a host in one of the client's domains (taken from the in-scope host targets) that isn't an in-scope target.

Other sites, such as public references, pass. A shell command that touches the engagement file is stopped too. The
chat shows a stopped call as **stopped**, with the reason, and the model is told not to try another way and that the
person adds targets on the Engagement panel. If the engagement can't be read, every checked call is stopped. The
testing window and the rules of engagement are given to the agent to follow; Leeway doesn't enforce them. IPv6
addresses are not checked yet.

**The sandbox's network.** With the sandbox on in Settings, a Security project's commands reach only its in-scope
targets: host names (and every host under a `*.` target), IPv4 addresses and ranges. Out-of-scope targets are kept
out, even inside an in-scope range, and repository targets add no sites. The project page's **Network** row shows the
lists; it can turn the network off, or add sites of its own (a package registry, say) beside the targets, but it
can't open the network wider or let an out-of-scope target back in. If the engagement can't be read, the network is
off. Like any allowed-sites network, this covers HTTP and HTTPS through Leeway's proxy; ssh and raw connections reach
nothing.

## The studio workbench

For editing video. Its engine is Cutlass's code, taken into `vendor/cutlass` and run by the
[`leeway-studio`](../crates/leeway-studio) crate inside Leeway, with no separate program. An edit is a folder under
the project's `edits/` folder, in Cutlass's format, and is saved after every change.

The agent's tools:

| Tool | What it does |
|---|---|
| `studio_edit_new`, `studio_edit_list` | Makes an edit, or lists the project's edits. |
| `studio_draft_query` | Reads an edit: its timelines, tracks, clips, media and effects. |
| `studio_draft_apply` | Changes an edit with Cutlass's operations, as one step that `studio_draft_undo` takes back (`studio_draft_redo` puts it back). |
| `studio_look` | Draws the frame at a time and shows it to the model. |
| `studio_media_probe` | Reads a media file's length, size and streams. |
| `studio_catalog_search` | Searches the effects, transitions and titles that come with the engine. |
| `studio_audio_normalize`, `studio_mix_loudness` | Sets a clip's loudness, and measures the mix's. |
| `studio_export` | Writes the edit as an H.264 MP4 or MOV, or one frame as a PNG, to `exports/` unless a path is given. It won't write over a file unless asked to. |
| `studio_transcribe` | Hears the words in a stretch of the edit's mix, each with its start and end on the timeline, for captions and cuts. |
| `studio_speak` | Says a text as a WAV file in `media/voice/`, to import and place on an audio track. |
| `media_generate` | Makes a picture, video clip or sound effect with the provider picked for it, from words or from a picture, into `media/images/`, `media/video/` or `media/sound/`. A picture or a sound comes back with its file; a video answers a job id at once. |
| `media_jobs`, `media_wait`, `media_cancel` | List the chat's media jobs, wait for them to finish, or stop one where the provider can (fal, Replicate and Runway). |
| `studio_describe` | Watches a video file and says what it shows and says, with times, or answers a question about it. |

Tools that only read (listing and reading edits, looking at a frame, probing media, searching the catalog, measuring
loudness, hearing words, watching a video, and a dry run of a change) run without asking under Auto-approve. Changes to an edit are
checked like file edits. An export that writes over a file that is there waits for you under Auto-approve and Ask
every time; only Approve all runs it without asking.

Skills: **captions**, **remove-pauses**, **motion-graphics**, **product-demo** and **project-setup** (rewritten from
Cutlass's own), **rough-cut** (footage and a brief in, a first cut out) and **vertical-short** (a 9:16 short with
captions, the subject kept in frame).

**The Edit panel** shows one of the project's edits (a picker at the top when there are several): its frame, a
transport to play it with sound or scrub it, and its timeline, with a lane for each track (V1 and up for video, A1
and down for sound, T for titles). Video clips show pictures from their footage, with their sound's wave along the
bottom, and sound clips show their wave; both fill in as they are read, and pictures are kept in
`~/.leeway/cache/studio-film/`. On the timeline:

- Click a clip to pick it; Shift or Cmd/Ctrl adds to the pick. Click the ruler or an empty lane to move the playhead.
- Drag picked clips to move them, up or down to another lane of the same kind. Drag a clip's edge to trim it, and
  Alt+drag to slip its media under it. Clips snap to each other's edges and to the playhead while the magnet is on.
- **S** splits the picked clips (or every clip under the playhead) at the playhead, **Delete** takes the picked
  clips off, **Shift+Delete** also closes the gap, and **E** turns them off or on. Space plays, and the arrow keys
  step a frame. Cmd/Ctrl+wheel zooms. Right-click has the same, and **Name in the chat**, which puts
  `@clip:EDIT/CLIP` in the message box for the agent.
- Right-click a clip on the main lane that has a clip right after it for **Add transition**, which lists Cutlass's
  transitions by group; the transition goes on the cut after the clip, shortened to fit the two clips. Once there, it
  shows as a bar over the cut: drag its ends to make it longer or shorter, and right-click the clip or the bar for
  **Change transition** or **Remove transition**.
- **Add title** (the T button) asks for the words and puts them at the playhead for three seconds, on the first title
  lane free there, else a new one.
- Drag a file from the Media panel, or a picture, video or recording from the Artifacts view, onto the timeline: it
  starts where it's dropped, on that lane when the lane is of its kind and free, else on another or a new one. Hold
  the file over the Edit tab to switch to it on the way.

Each change is one step in the edit's undo history, which the panel and the agent share: Undo in the panel takes
back the agent's last change too. The panel reads the edit again after each of the agent's tool calls.

**The Media panel** lists the footage, sound and pictures in the project's folder (not `edits/` or `exports/`), with
each one's length, size in pixels, frame rate, codecs and file size, and marks those the shown edit uses. **Add** (or a double-click)
puts the picked file at the end of its lane in that edit, as one undoable step; a picture gets 5 seconds.

**The Exports panel** lists the files in `exports/`, the newest first, with the edit each came from and the mix's
loudness. An export being written shows how far along it is. The picked file plays at the top. **Export** writes the
edit the Edit panel shows as `exports/NAME.mp4` (H.264 video, AAC sound), at the canvas's size or 720p, 1080p or 4K
on its short side; a name that is taken is refused.

**Settings > Studio > Render on** picks where the Edit panel's playback, the agent's looks and exports are drawn:

- **GPU**: a graphics card draws every frame, effect clips included, and on a Mac or Windows the system's own codecs
  (VideoToolbox, Media Foundation) read and write movies where they can, Cutlass's codecs the rest. With no graphics
  card, the CPU draws and each picture says so.
- **CPU**: Cutlass's software renderer draws on the processor, spread over its cores, with Cutlass's own codecs. Effect
  clips are GPU shaders: a frame with one draws it on a software GPU (Mesa's llvmpipe or lavapipe on Linux, WARP on
  Windows) when one is installed, and leaves it out, saying so, when none is.
- **Automatic** (the default): the GPU when there is one, else the CPU.

A video or recording the app's web view can't play (ProRes, MKV and the like) plays in the Files view and the Exports
panel through the engine instead, the same way an edit plays, with its sound.

**Media models.** Studio makes media with the media models of the providers in **Settings > Providers** (see
[Media models](providers.md#media-models)): add a provider there, with its key, and its models are offered here.
**Settings > Studio** picks a provider, then one of its models, for each thing Studio makes: **Speech to text**,
**Text to speech** (with a **Voice** once the provider lists its voices) and **Video to text**, then, under
**Generation**, **Images**, **Video** and **Sound**. A row shows once some provider makes it. Images and Video cover
both starting from words and starting from a picture: when the model picked can't start from a picture, the
provider's first model that can is used, else the first provider's that can. A row with no pick is made by the first
provider that makes it and has a key, on its first model. The picks are kept in
`~/.leeway/workbench-settings/studio.json`.

**Media jobs.** A video takes the provider minutes, so `media_generate` starts it as a job and answers at once. Leeway
follows the job in the background, saves the file into the project's media folder, keeps it as one of the chat's
artifacts, and leaves the chat a note it reads with its next model call. A chat keeps its jobs in its own
`.state/jobs.json`, and follows any still running again when it starts or the person next writes, so a job outlasts a
restart; a chat on an SSH host follows its jobs on the host.

The side panel's Artifacts view shows a chat's jobs while they're made, under **Being made**, with what each makes,
its model and how long it has run; **Cancel** stops one where the provider can. A finished file shows with its model
and provider, and hovering it shows the prompt. When a job finishes while you're in another chat or another app, a
system notification says so. In a Studio project, a picture, video or recording on the list has **Add to edit**
(right-click, or the button at the top of its tab), which puts it at the end of its lane in the shown edit.

**Outside Studio.** Any other project can make media too: turn on the switch on its page's **Media models** card,
and its new chats get `media_generate`, `media_jobs`, `media_wait` and `media_cancel`, and the media skill, which says
how to pick a model, make no spares, start jobs and wait for them, and name the files.

A project can pick its own: its page's **Media models** card has a row for each thing some provider makes,
starting on **Studio default**. A project's picks are kept as its `media` in `~/.leeway/projects.json`, such as
`{"video": {"provider": "fal", "model": "fal-ai/kling-video/v3/standard/text-to-video"}}`. What is made uses the model a
call names, then the project's pick, then Studio's, then the first provider that makes it.

**On an SSH host.** A Studio project whose folder is on an SSH host edits and renders there: the `leeway` program the
host runs includes the engine, and the host's Leeway gets the Studio workbench the first time a chat there needs it.
Footage, edits and exports stay on the host. The panels ask the host, and only what they show comes back: frames,
a stretch of sound, the lanes and clips, the clips' pictures and waves, and the media and exports lists. A file played in Media or Exports comes a
range at a time. **Download** (right-click an export) copies it into this computer's Downloads folder; a file of that
name there is kept, and the copy gets a number. A host without a GPU renders every effect on the CPU. The host uses
this computer's Studio settings, providers and API keys, in memory only, as it does the app's other settings.

## The command line

```sh
leeway workbench list                 # what ships with Leeway, and what is installed
leeway workbench install research     # one that ships with Leeway, by name
leeway workbench install ./my-bench   # or a folder workbench
leeway workbench install research --replace
leeway workbench uninstall research
```

`leeway --project NAME` sessions get the project's workbench: its tools, skills, instructions and MCP servers.
Sessions without a project get none. Panels are only in the apps.

The workbenches' tests run with the rest: `cargo test -p leeway-workbench-dev -p leeway-workbench-research -p leeway-workbench-security`. Studio's are
`cargo test -p leeway-studio -p leeway-workbench-studio`.

## Not yet

- Studio: codecs and frame rates in Media, clip
  pictures and sound waves on the timeline.
- Custom agents and permission defaults bundled with a workbench.
- More views: tables, charts, images and sequence views.
- Creating, renaming, moving and deleting files from the Files view.
- A catalogue to install workbenches from, beyond the bundled ones and local folders.
- More sources for the vulnerability database (such as vendor advisories), and
  importing other tools' exports into it: SPDX files, and scanners' reports.
