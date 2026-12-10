# Workbenches

A workbench sets Leeway up for one kind of work, such as coding, protein design or security review. It is a
[plugin folder](extending.md#plugin-folders) with one extra `workbench` object in its `plugin.json`. Besides the
plugin's tools, skills, hooks and MCP servers, a workbench brings:

- instructions that are added to the system prompt;
- starter prompts, listed in a new session's empty chat;
- panels: views beside the chat that show the workbench's own data, such as test runs, a diff or a 3D structure.

You install and uninstall workbenches in **Settings > Workbenches**, or with `leeway workbench`. The workbench button
in the title bar opens the workbench panel on the right of the session, which shows one of the session's workbenches
at a time (a tab for each at its top picks another) and nothing but that workbench's panels. The session's activity
is a drawer over the chat instead, so both can be open.

Leeway ships two workbenches:

- **Dev**: a file tree and editor for the session's folders, runs the project's tests and keeps the results, shows
  what changed in the repository, and reviews the changes between two branches. Panels: Files, Changes, Review and
  Tests. See [Reviewing changes](#reviewing-changes).
- **Protein**: folds sequences with ESMFold, fetches structures from the RCSB PDB and AlphaFold DB, looks proteins
  up in UniProt and analyses structure files. Panels: Structure (a 3D viewer coloured by pLDDT) and Jobs.

## Where workbenches live

Installed workbenches are folders in `~/.leeway/workbenches/NAME/` (under `LEEWAY_HOME` when that is set).
Installing copies the folder there. Uninstalling deletes that copy. Files the workbench wrote into your working
folders, such as `structures/`, stay where they are.

## Which sessions get which workbenches

- By default, every installed workbench is on in every new session.
- A project can narrow that: the project dialog's **Workbenches** field picks some of them, or keeps "Every installed
  workbench, including ones installed later". It is saved as `workbenches` in `projects.json`. `null` or a missing
  key means all.
- A new session saves its list as `workbenches` in its `config.json`. A resumed session keeps that list, even if
  you install more workbenches later. Names that are no longer installed are skipped.
- `"workbenches": []` in `config.json` turns them all off for new sessions that have no project.

The activity drawer's tool list names the workbench each tool came from, and its instructions list shows each
workbench's instructions file.

## The manifest

```json
{
  "name": "protein",
  "description": "Fold sequences, fetch structures and look at them",
  "tools": [
    {
      "name": "protein_fold",
      "description": "Predict a protein's structure from its sequence with ESMFold ...",
      "parameters": {"type": "object", "properties": {"sequence": {"type": "string"}}, "required": ["sequence"]},
      "command": ["python3", "./tools/protein.py", "fold"],
      "timeout_s": 240
    }
  ],
  "skills": "skills",
  "mcp_servers": {},
  "workbench": {
    "title": "Protein",
    "summary": "Fold sequences with ESMFold, fetch structures from the PDB and AlphaFold DB, and see structures beside the chat.",
    "version": "0.1.0",
    "requires": ["python3"],
    "network": ["api.esmatlas.com", "files.rcsb.org", "alphafold.ebi.ac.uk", "rest.uniprot.org"],
    "instructions": "INSTRUCTIONS.md",
    "starters": ["Fetch PDB 1UBQ and describe its structure."],
    "layout": "tabs",
    "panels": [
      {"id": "structure", "title": "Structure", "view": "structure", "command": ["python3", "./tools/protein.py", "panel-structures"]},
      {"id": "jobs", "title": "Jobs", "view": "list", "command": ["python3", "./tools/protein.py", "panel-jobs"], "poll_s": 3}
    ]
  }
}
```

Everything outside `workbench` is an ordinary plugin manifest; see [Extending](extending.md#plugin-folders).

| Key | Meaning |
|---|---|
| `title` | Name shown in Settings and at the top of the workbench panel. Defaults to `name`. |
| `summary` | One or two sentences shown in Settings. Defaults to `description`. |
| `version` | Shown in Settings. Optional. |
| `requires` | Programs the workbench needs on `PATH`. Settings shows any that are missing. Optional. |
| `network` | Hosts the tools reach, shown in Settings so you know what leaves your computer. Optional. |
| `instructions` | A Markdown file, relative to the folder, added to the system prompt of sessions that use the workbench. Optional. |
| `starters` | Starter prompts, shown in a new session's empty chat. Clicking one puts it in the message box; it is not sent. Optional. |
| `layout` | How the workbench panel lays the panels out: `tabs` (the default) shows one at a time with a tab for each; `stack` shows all of them, one under another, each under its title. Optional. |
| `panels` | Views for the workbench panel, in order. Optional. |

A panel has an `id`, a `title`, a `view` (one of the views below), a `command` (except for the `files` view, which
the app fills itself), and an optional `poll_s`: while the
agent is working, the app runs the command again every `poll_s` seconds. Every panel on screen also refreshes when
the workbench panel opens, after each tool call and when a turn ends.

## Panels

A panel's command runs in the session's working folder with:

- `LEEWAY_SESSION`: the session's folder, once the session has been saved;
- `LEEWAY_WORKDIR`: the working folder;
- `LEEWAY_PLUGIN_DIR`: the workbench's installed folder.

Tools get `LEEWAY_SESSION` too, so a tool can record what it did (a job, a test run) in the session folder and the
panel can show it. The command must print one JSON object on stdout and finish within 30 seconds.

Panels ship no HTML or JavaScript. They hand data to views the app already has, so a workbench can't run code in the
app's window.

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

### `files`

```json
{"id": "files", "title": "Files", "view": "files"}
```

The session's folders as a tree, with an editor beside it. It takes no command: the app reads and saves the files
itself. The folders are the session's working folder and source folders (a project's folders, when the session has
a project). Paths never leave those folders, links included.

- **Tree**: folders open as you click them; **Go to file** finds files by name across the folders (it skips big
  folders such as `.git`, `node_modules` and `target`). The tree and any open file are read again after each tool
  call, so the agent's edits show.
- **Editor**: a tab per open file, line numbers and syntax highlighting in the code palette from Settings >
  Appearance > Code. Tab and Shift+Tab indent, Enter keeps the indent, Ctrl/Cmd+/ comments lines, Ctrl/Cmd+S saves
  and Esc leaves the editor. Markdown files can be previewed. Files over 4 MB, binary files and files that aren't
  UTF-8 don't open. `\r\n` line endings are kept.
- **Saving** writes the file in place. If the file changed on disk since it was opened (say the agent edited it),
  the editor asks before it replaces that version. With unsaved changes, a change on disk is shown, not loaded.
- **Room**: drag the panel's left edge to make it wider, or press **Widen**. From about 600 pixels the tree and the
  editor sit side by side.
- **Other computers**: a project folder on another computer (kind `ssh`) is read and written there, over `ssh`,
  with short POSIX `sh` commands. Projects can't hold such folders yet.

### `review`

The app draws this view itself, so a `review` panel has no `command`:

```json
{"id": "review", "title": "Review", "view": "review"}
```

It shows the two sides being compared, the files that differ, and a **Review changes** button that opens the review
in the main column. See below.

## Reviewing changes

**Review changes** (in the Dev workbench's Review panel, or under its Changes panel) opens a page that compares two
sides of a repository and shows the diff file by file:

- **Base** and **Compare** pick a branch (local or remote), a commit or any revision you type. Compare can also be
  **Working tree** (everything not committed, new files included) or **Staged changes**. The base starts at the
  repository's default branch (`origin/HEAD`, then `main`, `master`, `trunk` or `develop`) and Compare at the working
  tree. The swap button exchanges them.
- **Only the compared side's changes** (on by default) diffs from where the two sides split, as a pull request does;
  turned off, it is a straight diff between the two.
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

`target` may be `:worktree` or `:index`. Only the session's own folders can be read, revisions and paths that look
like options are refused, and large diffs are cut off with a note. Git runs behind a small host interface, so a
project folder on another machine (over SSH) will run its git there once remote folders are allowed.

Every diff line has a stable anchor: the file's path, the side (`old` for a removed line, `new` for an added or
unchanged one) and that side's line number. Add-ons can hang buttons in the gutter, content under a line, items in
a file's header, content under a file and a bar above the files off these anchors (`components/review/addons.ts` in
the app). [Review comments](review-comments.md#hooking-a-diff-view-up) are one such add-on.

## The protein workbench

It needs only Python 3 and its standard library. Nothing heavy is installed: folding runs on Meta's public ESMFold
service (ESM Atlas), which takes one sequence of up to 400 residues, needs no multiple sequence alignment and
usually answers within a minute. Structures come from the RCSB PDB and AlphaFold DB, and protein entries from
UniProt. Each tool's result says which service it used.

Set `LEEWAY_ESMFOLD_URL`, `LEEWAY_RCSB_URL`, `LEEWAY_AFDB_URL` or `LEEWAY_UNIPROT_URL` to point a tool at another
server, such as your own ESMFold. For longer sequences, complexes or design work (ColabFold, Boltz, ProteinMPNN,
RFdiffusion), install those tools yourself and add them to a workbench as tools or MCP servers; the Structure panel
shows any `.pdb` or `.cif` file put in `structures/`.

## The command line

```sh
leeway workbench list                 # bundled and installed workbenches
leeway workbench install protein      # a bundled workbench by name
leeway workbench install ./my-bench   # or a folder
leeway workbench install protein --replace
leeway workbench uninstall protein
```

The CLI's sessions get the same workbench tools, skills, instructions and MCP servers. Panels are only in the apps.

## Writing a workbench

1. Make a plugin folder with tools and skills, as in [Extending](extending.md#plugin-folders).
2. Add a `workbench` object with a title, a summary and any instructions, starters and panels.
3. Write each panel as a command that prints JSON for one of the views above. Keep state in `$LEEWAY_SESSION` or the
   working folder.
4. Install it with **Settings > Workbenches > Install from a folder** or `leeway workbench install ./folder`, and
   reinstall with `--replace` after changes.

The bundled workbenches are in [`workbenches/`](../workbenches); `workbenches/tests` has their tests.

## Not yet

- Custom agents and permission defaults bundled with a workbench.
- More views: tables, charts, images and sequence views.
- Creating, renaming and deleting files from the Files view.
- A catalogue to install workbenches from, beyond the bundled ones and local folders.
