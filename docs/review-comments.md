# Review comments

Review comments let you leave notes on lines of a diff, talk them through with the agent, and resolve them, the way
you would on a pull request. They are a core part of Leeway, not of one workbench: the Dev workbench's diff views
show them, and any later view of a diff (a review panel, a branch compare, a remote project) uses the same store,
the same commands and the same agent tool.

This note is the design. The first version builds all of it except what is listed under [Later](#later).

## What you can do

- Hover a line of a diff and press its comment button to start a comment on that line; Shift+click another line's
  button first to take in the lines between.
- Reply to a thread, edit or delete your own comments, resolve a thread and reopen it.
- Press **Send to agent**: the open threads that have something new from you go to the session as one message, with
  each thread's file, lines, code and conversation. The agent changes the code where you asked, then replies to or
  resolves each thread with its `review_comments` tool. Its replies show in the same threads.
- Comments stay when the diff changes. A thread whose lines moved follows them; a thread whose lines changed or went
  away is marked **outdated** and keeps the code it was written on.

## Data model

A review store holds the threads of one repository. A thread is anchored to a range of lines on one side of a diff
and holds a list of comments.

```json
{
  "repo": "/home/me/code/app",
  "threads": [
    {
      "id": "r-20261209-142955-3fa2c1",
      "status": "open",
      "anchor": {
        "path": "src/lib.rs",
        "old_path": null,
        "side": "new",
        "start": 40,
        "end": 42,
        "lines": ["    let x = parse(input)?;", "    if x.is_empty() {", "        return Ok(());"],
        "before": ["fn run(input: &str) -> Result<()> {"],
        "after": ["    }"],
        "diff": {"base": "HEAD", "base_commit": "7ee887b2…", "head": null, "head_commit": null}
      },
      "comments": [
        {"id": "c-…", "author": "user", "body": "Should an empty input really succeed?", "created": 1765290595.2},
        {"id": "c-…", "author": "agent", "body": "No: it now returns an error. See the new test.", "created": 1765290701.9,
         "session_id": "20261209-143001-a1b2c3"}
      ],
      "created": 1765290595.2,
      "session_id": "20261209-143001-a1b2c3",
      "project": "p-…",
      "sent": 1765290640.0,
      "resolved": null
    }
  ]
}
```

**Thread**

| Field | Meaning |
|---|---|
| `id` | `r-` and a time-ordered random id. The agent names threads by it. |
| `status` | `open` or `resolved`. |
| `anchor` | Where the thread sits; see below. |
| `comments` | The conversation, oldest first. A thread always has at least one. |
| `created` | When the first comment was made (seconds since 1970). |
| `session_id`, `project` | The session and project open when the thread was started, if any. They are for filtering and display; they do not limit where the thread shows. |
| `sent` | When the thread was last sent to the agent, or null. A thread is sent again only when a comment of yours is newer. |
| `resolved` | `{"by": "user" \| "agent", "at": …}` while the thread is resolved. |

**Comment**: `id`, `author` (`user` or `agent`), `body` (Markdown), `created`, `edited` (when it was last edited, or
absent), and `session_id` for the agent's comments (the session whose agent wrote it).

Every object keeps keys it doesn't know (`#[serde(flatten)] extra`), so an older Leeway reading a newer store loses
nothing when it writes it back.

### Anchors

An anchor says which lines a thread is about, in words that survive a new diff:

| Field | Meaning |
|---|---|
| `path` | The file, relative to the repository root, with `/` separators. On the `old` side, the file's old name. |
| `old_path` | For a renamed file, the other name, so the thread can still be matched when the view shows the rename. |
| `side` | `new` (the right side: added and unchanged lines) or `old` (the left side: removed lines). |
| `start`, `end` | 1-based line numbers on that side, both included. |
| `lines` | The text of those lines when the comment was made. |
| `before`, `after` | Up to three lines of context above and below, to tell repeated code apart. |
| `diff` | The diff the comment was made on: `base` and `head` as the view named them (a branch, `HEAD`, a commit; `head: null` or `:worktree` means the working tree, `:index` the staged changes), and `base_commit` / `head_commit`, the commits they pointed at. |

Line numbers alone go stale with every edit, and a diff's identity alone ties a comment to one compare. Keeping the
lines' own text lets a thread find its place again in any later diff that shows the same file.

### Placing a thread in a diff

When a view lists threads, it says which diff it shows (`base`, `head`). For each thread, Leeway reads the file on
the thread's side of that diff (from the working tree, or with `git show <commit>:<path>`) and places the thread:

1. **current**: the lines at `start..end` are still `lines`. The thread sits where it was made.
2. **moved**: the same lines are elsewhere in the file (code was added above them). When the block appears more than
   once, the copy whose context matches best wins, then the one nearest the old place. The thread sits there.
   Trailing white space is ignored in both steps.
3. **outdated**: the lines are gone or changed, or the file is. The thread is shown apart, in an Outdated list, with
   the code it was written on.

Placement is worked out each time threads are listed; only the anchor is stored, so the same thread can be current in
one diff and outdated in another. A reply never moves a thread: its anchor is where the first comment was made.

## Where comments are kept

`~/.leeway/reviews/<name>-<hash>.json` (under `LEEWAY_HOME` when that is set), one file per repository. `<name>` is
the repository folder's name and `<hash>` is a short hash of its full path, so two clones of one project don't share
threads.

Comments belong to the code, not to a chat: you may review in one session and fix in another, or come back to a
review after a session is archived. So the store is keyed by the repository, and each thread records the session and
project it was started in. The window shows the threads of the open session's repository; it can narrow them to the
session.

A folder that isn't a git repository keys by the folder itself. For a project on a remote host (later), the key is
made from the host and the path, so its threads are kept apart from a local folder with the same path.

Writes go through a temporary file and a rename, so a crash never leaves half a file. Each change reads the file,
changes it and writes it back while holding a lock in the process, so the window and the agent's tool in the same app
never undo each other's changes. Keys added by a newer Leeway are kept.

## Sending comments to the agent

**Send to agent** sends, as one message in the open session, every open thread that has a comment of yours newer
than when it was last sent (or the threads you picked). The message reads:

````text
Review comments on the diff HEAD → working tree: 2 open threads. Make the changes they ask for, then answer each
thread with the review_comments tool: reply to say what you did or to ask, or resolve it when it is done.

1. Thread r-20261209-142955-3fa2c1 · src/lib.rs, lines 40-42 (new)
```
    let x = parse(input)?;
    if x.is_empty() {
        return Ok(());
```
Reviewer: Should an empty input really succeed?

2. Thread … · src/main.rs, line 12 (old, outdated: the lines have changed since)
…
````

Then each sent thread's `sent` is set. The message is a plain user message, so it shows in the transcript, can be
undone and is kept in the session like any other.

### The agent's tool

Sessions whose working folder is in a git repository get one small tool, `review_comments` (`"review_comments":
false` in `config.json` leaves it out):

| Action | Does |
|---|---|
| `list` | The repository's open threads, with their place, code and comments (also resolved ones with `all: true`). |
| `reply` | Add a comment from the agent to a thread (`thread`, `body`). |
| `resolve` | Resolve a thread, with an optional closing comment. |
| `reopen` | Open a resolved thread again, with an optional comment. |

The agent can't edit or delete your comments, or start threads. The window refreshes its threads when a tool call
ends, so the agent's replies show as it works.

## Commands

The desktop app (Tauri commands) and the web app (`POST /api/<command>`) call the same backend commands. Each needs
an open session. `workdir` is optional everywhere: without it, the session's working folder is used; with it, it
must be one of the session's folders (its working folder or a source folder), a folder inside one, or a folder in
the same repository as one. Any other folder is refused.

| Command | Arguments | Returns |
|---|---|---|
| `review_threads` | `workdir?`, `diff?` (`{base, head}`), `include_resolved?` | `{repo, threads: [{thread, place}]}` where `place` is `{state, start, end}` |
| `review_add` | `workdir?`, `anchor`, `body` | the new thread |
| `review_reply` | `workdir?`, `thread`, `body` | the thread |
| `review_edit` | `workdir?`, `thread`, `comment`, `body` | the thread |
| `review_delete` | `workdir?`, `thread`, `comment` | the thread, or null when its last comment went |
| `review_resolve` | `workdir?`, `thread`, `resolved` | the thread |
| `review_send` | `workdir?`, `threads?`, `diff?` | how many threads were sent |

The window keeps them in one store (`apps/desktop/ui/src/store/review.ts`).

## Hooking a diff view up

A diff view doesn't need to know how comments are kept. There are two ways to show threads.

**The review page** (the Dev workbench's Review changes, `components/review/ReviewPage.tsx`) draws its own diffs and
takes features through its addons (`components/review/addons.ts`). The comments are one addon,
`components/review/comments.tsx`, registered at start-up: a comment button in each line's gutter (Shift+click a
second line of the same side for a range), the threads and the new-comment box under the line a thread ends on, a
count of open threads in each file's header, under each file the threads on lines its diff folds away and the
outdated ones, and above the files the bar with **Send to agent**. It names the diff from the page's own context:
the folder being compared, the base (and the merge base, when only the compared side's changes are shown) and the
compared side, with the commits both resolved to.

**Any other view** uses the parts in `apps/desktop/ui/src/components/review/` and `store/review.ts`:

- `ReviewDiff` draws a unified diff from its text, with line numbers, a comment button on each line, and threads
  under the lines they belong to. A view that has the diff text can use it as is.
- A view that draws its own lines uses `lineKey(side, line)` and `useReviewThreads(diff).forFile(path).byLine` to find
  the threads under a line, `<Thread>` to draw one, `<CommentBox>` for the new-comment box, and `makeAnchor(...)` to
  build an anchor from the lines the person picked. Outside React, `threadsNow(diff)` gives the same view.
- `<ReviewBar diff>` shows the counts, the threads on files the view doesn't show, and **Send to agent**.

Every one of them takes the diff the view shows as `{base, head}` (`head` null for the working tree), optionally with
`base_commit`, `head_commit` and `folder` (the session folder whose repository holds the threads). That is how
threads are placed and what a new thread's anchor records. `base` and `head` must be revisions `git show` reads, or
`:worktree` and `:index`; a view that compares branches three-dot style passes the merge base as `base_commit`.

A workbench panel turns comments on without code of its own: a `list` panel whose data has `review: {base, head}`
and whose diff items have `review: {path}` gets the bar and commentable diffs (see
[Workbenches](workbenches.md#list)). Dev's Changes view and its file diffs take comments through the same store.

## Later

- A **Review** pane of its own listing every thread across files, with filters (session, author, state).
- Suggestions: a comment that carries replacement lines the agent or you can apply.
- Threads on whole files and on commits.
- `leeway review` in the CLI to list, reply and resolve from a terminal.
- Comments on remote projects, keyed by host and path.
- Pushing threads to and pulling them from GitHub pull requests.
