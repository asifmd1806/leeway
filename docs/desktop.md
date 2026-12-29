# Desktop and web apps

`apps/desktop` is a [Tauri 2](https://tauri.app) app that runs the same agent in a window. `leeway serve` shows the
same window in your browser. Both run the backend in `crates/leeway-app`, and their sessions are ordinary sessions
under `~/.leeway/sessions/`, so the CLI can resume a session started in either (`leeway --resume <id>`) and the
other way round.

The window is a React app in `apps/desktop/ui` (TypeScript, built with Vite), compiled into both binaries. Building
Leeway from source needs Node.js 22 or newer for that step; the installers and the `leeway` binary don't.
It has one monochrome look, in light and dark, built for long reading: a real type scale, lines kept to a comfortable
length, and code in its own font.

## What it does

- **Chat:** one view per session. Replies appear as they stream, with Markdown shown as headings, lists, tables,
  quotes and code blocks (each with a Copy button, and colors you choose for each theme). Links are shown but not
  followed: clicking one copies its address. Pictures in a reply (`![alt](path)`, a path from the working folder
  or an absolute one inside the session's folders) show in place, and clicking one opens it in the side panel;
  recordings and videos written the same way get a player. Pictures from the web aren't loaded (an address can carry
  what the agent read to another server): they show as a link whose address a click copies. Each tool call is a card that opens to show the command and its
  output. How much of the session the chat shows is up to you: see [Transcript view](#transcript-view). The
  Verbose view shows the status line (turn, context, tokens, cost, time) after each model turn, and the activity
  panel shows how the context is spent.
- **Message box:** one bar with a plus at its start, the message, and Send (or Stop) at its end. The plus offers
  **Add a file** (starts an `@`) and **Commands and skills** (starts a `/`). Under the bar, on the left, is the
  computer the session runs on: **This computer**, or the SSH host its project's folder is on. On the right are the
  model picker and the permission picker.
- **Model picker:** under the message box, on the right. It shows the model the session's next message goes to;
  pick another and the session switches from the next model call on, and keeps it. See
  [Picking the model](#picking-the-model).
- **Reply actions:** under the last reply of each finished turn: copy it, see the turn's hook stats, fork the
  session there, or bookmark it. See [Reply actions](#reply-actions).
- **Message actions:** under each of your messages, on hover: copy it, or edit it and send it again, in a fork or in
  place. See [Message actions](#message-actions).
- **Projects:** a named place for related sessions, with one working folder, any number of source folders and one
  workbench or none. See [Projects](#projects).
- **Side panel:** every session's panel on the right has its files and terminals; a session in a project with a
  workbench has that workbench's views too. See [Workbenches](#workbenches).
- **Terminals:** shells in tabs of the side panel, in the session's folder, on this computer or, for a project kept on
  another computer, there over SSH. See [Terminals](#terminals).
- **Sessions:** start a new session in a folder you pick, or resume one from the list of earlier sessions (this
  folder's, or every folder's). A session can be archived, which hides it from the lists without deleting it, and
  sessions can be archived by themselves after a quiet spell. See [Session settings](#session-settings).
- **Title bar:** the window's own bar, in place of the system's, split to match the columns under it: the open
  session's title, written by the model after the first reply, starts where the chat starts, with a ⋯ menu to rename,
  pin, archive or delete the session and to pick its transcript view, the session's bookmarks and its Activity button;
  the side panel's tabs sit over the panel on the right. See [The title bar](#the-title-bar).
- **Settings:** provider, model, API key, API base URL, key variable, reasoning effort, a spend limit (under Session) and the
  plugins (compiled in and plugin folders). With the `chatgpt` provider, Settings has "Sign in with ChatGPT" in
  place of a key.
- **Project settings:** a project's ⋯ menu > **Settings**, or MCP servers or Plugins in its Details, opens the MCP
  servers and plugins that project's sessions get beside everyone's. **MCP servers** lists the project's own servers
  (Add server: a name and a command or URL) and the ones it gets from `config.json`, plugins and its workbench.
  Remote servers that take a sign-in have Sign in or Sign out (see
  [Signing in to remote servers](configuration.md#signing-in-to-remote-servers)). A server an open session uses
  shows whether it is connected; one that went away and couldn't be reached again shows Disconnected with Retry, and
  a notification says so (see [When a server goes away](configuration.md#when-a-server-goes-away)). **Plugins** is
  the plugins view below, where Install installs a plugin for this project only. Both are kept in
  `~/.leeway/projects.json` and reach the project's next session and any it resumes.
- **Stop:** interrupts the current turn, the way Ctrl-C does in the CLI.
- **Slash menu:** type `/` at the start of a message to list Leeway's own commands, `/undo` (take back the last
  message and the file changes after it, see [Sessions](sessions.md#undo)) and `/compact` (summarize the older part
  of the conversation now), then the session's skills and plugin commands, each with where it comes from. The list
  narrows as you type. Arrows move, Enter or Tab puts the pick in the message box, Escape closes the menu. Undo and
  Compact are also in the Ctrl+K commands.
- **@ files:** type `@` anywhere in a message to list the files and folders of the session's working folder and
  the project's source folders, best match first, the file's own name counting most. Picking one puts its path after
  the `@` (relative in the working folder, where the agent runs; the whole path in a source folder), and the agent
  reads it from there. Picking a folder keeps the menu open on what's inside it. The folders are walked at most once
  every 15 seconds, skipping `.git`, `node_modules`, `target` and other build folders, so the menu stays quick in a
  big repository.
- **Permissions:** the picker under the message box, at its right end, sets the open session's mode. **Auto-approve** (the default) waits for you only before destructive steps. Reading, searching, building, testing and the session's own plan, threads, canvases and artifacts run at once; a command that plainly deletes, discards or wipes something (`rm`, `git reset --hard`, a force-push, `DROP TABLE`) waits, with what it destroys; anything else gets one small model check that waits only when the call destroys something or can't be taken back (spending money, publishing, sending messages), with the model's reason. If the check can't judge a command, the command runs; another tool waits and says "Auto-approve couldn't check this" and why. **Approve all** runs every tool call without asking. **Ask every time** waits for you before every change; reads and the session's own bookkeeping still run. A few calls wait for you in both Auto-approve and Ask
  every time, with their reason, such as a Studio export that writes over a file. A call that
  waits shows Allow and Decline. The picker changes this session only, from its next tool call; new sessions start
  with the mode in Settings > Session. The menu's "Default for new sessions…" opens that setting.
- **Prompt suggestions:** if you turn them on, the message box offers a likely next message after each turn. Tab
  takes it.
- **Appearance:** light, dark or synced with the computer, a color theme for each, an accent color, fonts and sizes
  for chat text, code and the terminal, code colors, line spacing and accessibility, with a live preview. See
  [Appearance](#appearance).
- **Commands (Ctrl+K, Cmd+K on a Mac):** type to find any action (new session, undo, compact, stop, transcript
  view, theme, a Settings section, the panels), a recent session, a project, a new chat in a project, or a bookmark.

## Transcript view

Settings > Session > Default transcript view sets how much of a session you see. Each choice there has a small
picture of what it shows. A session can have a view of its own: pick one under Transcript view in the session's ⋯
menu, or press Ctrl+O (Cmd+O on a Mac) to step the open session to the next view.
Either way the session keeps that view when you open it again, and a short note says which view is on. With no
session open, Ctrl+O changes the default instead. A bot's chats, its tasks and its routines' runs open in Focused
unless you pick another view for them.

| View | Shows |
| --- | --- |
| **Focused** | Only your messages and the agent's final reply to each one, without tool calls, steps or reasoning. While a turn runs, its latest reply shows. Errors, calls waiting for your approval and routines a bot suggests still show. |
| **Normal** | Your messages and the agent's replies in full. Each run of tool calls is folded into one row ("Ran 3 commands, used edit_file") that opens to list the calls; a call waiting for your approval opens it by itself. |
| **Thinking** | Normal, plus the model's reasoning, where the provider shows it, as a "Thought" block you can fold. Tool calls stay folded. |
| **Verbose** | Every tool call opened, with its arguments and output, the reasoning, retries, the notes the harness writes for the model, and the status line after each model turn. Use it to see why the agent did something. |

Reasoning shows when the provider sends readable text: Anthropic, Vertex and Bedrock thinking, and OpenAI reasoning
summaries. Encrypted or redacted reasoning has nothing to show. `openai-chat` servers that stream reasoning (DeepSeek, OpenRouter) show it while it streams, but don't keep it in the transcript, so a resumed session shows none. Resumed sessions show their reasoning too, as long
as `keep_reasoning` is on (the default). Switching views only changes what is shown; nothing is sent again.

## The title bar

The app draws its own title bar across the top of the window, in place of the system's. The bar is split to match
the columns under it, so each piece sits over what it belongs to:

- over the rail, Leeway's mark (on a Mac, the window's red, yellow and green buttons take its place);
- over the sidebar, when it is open, **Conversations** with its **+** and ⋯ buttons;
- over the chat, the session's own bar: its **title**, starting where the chat starts, then the **⋯** button with the
  session's menu (below) and the **bookmark** button: this session's bookmarked replies, in the order they came. Pick
  one and the chat scrolls to that reply and highlights it. See [Bookmarks](#bookmarks). Near its right end is what
  the session has cost so far, threads and subagents included, once it has cost anything; with the spend limit on, it
  is shown against the limit (see [Spend limit](#spend-limit)). At its right end is the
  session's **Activity** button, which slides the activity drawer over the chat (see [Activity](#activity)) and, while the side panel isn't open, the
  **side panel** button. On a page (Projects, Bookmarks, Review) this piece shows the page's
  name instead;
- over the panel on the right, when it is open, the tabs of the views open in it (see [Workbenches](#workbenches)),
  then **+**, which opens another view, the panel's own buttons and a close button. When the tabs don't fit, the
  row scrolls sideways.

On Windows and Linux the minimise, maximise and close buttons sit at the right end of the bar, over the panel when it
is open. Drag any empty part of the bar to move the window, and double-click it to maximise.
The web app (`leeway serve`) has the same bar at the top of the page, without the window buttons.

The session's folder, id and source folders are in the activity drawer, and its model is in the message box (see
[Picking the model](#picking-the-model)). The title starts as the
first line of your first message; after the first reply, one small call on the session's model writes a short title
("Fix flaky login test") in its place, once per session, counted in the session's cost. If that call fails, the first
line stays and the next turn tries again. Turn it off in Settings > Session > Session titles. Older sessions get a
title the next time you talk in them.

The ⋯ button beside the title opens the session's menu:

- **Rename:** edit the title in place; Enter keeps it, Escape leaves it as it was. A title you type is never replaced
  by the model's, also when you rename a session while a turn is running.
- **Pin** or **Unpin:** pinned sessions are listed under Pinned at the top of the sidebar, and the title bar shows the
  pin too.
- **Fork into a new session:** a copy of the whole conversation to try something else in; the original stays as it
  is. See [Sessions](sessions.md#forking).
- **Transcript view:** Normal, Thinking or Verbose for this session; the default from Settings is marked. See
  [Transcript view](#transcript-view).
- **Archive** or **Bring back:** hides the session from the lists without deleting it; it stays open.
- **Delete…:** asks first, then deletes the session's directory (its transcript, logs and undo history) for good.
  Files the agent changed in the working folder stay as they are. The open session can't be deleted while a turn
  runs; stop it first. A new chat opens in the same place.

A new session has no saved copy until its first message, so until then only the transcript view can be changed.

The pin, the archive mark and the chosen view are kept in `~/.leeway/projects.json` (`pinned_sessions`,
`archived_sessions`, `session_views`); the title is in the session's `.state/meta.json`, with `title_by` saying
whether the model or you wrote it.

## Reply actions

When a turn finishes, a row of small buttons appears under its last reply:

- **Copy** copies the reply as Markdown. The arrow beside it has **Copy as plain text** (headings, emphasis, link
  marks and code fences taken out; tables as tab-separated lines) and **Copy message and reply** (your message, then
  the reply).
- **Hook stats** opens a small table of the hooks that ran in that turn: each hook by name (a plugin's name,
  "config.json hooks", or the app's own tool approval), when it ran (session start, before or after a tool, after
  each model call), how many times, how long it took in all and at most, and how many tool calls it blocked. Only hooks that
  have something to do for an event are counted. Under it, each hook command that ran is listed with its event,
  where it comes from (and "in the background" for an `async` hook), its exit code, how long it took and its result
  (ok, blocked, failed, timed out, or cancelled when the session ended before a background hook did), with the
  first line of stderr when it didn't succeed. Turns from before this version have no stats.
- **Fork** starts a new session holding the conversation up to and including that reply, and opens it. The new
  session is titled "<title> (fork)"; the original session is unchanged. A reply that compaction has folded into a
  summary can't be forked at; fork from a later one. Fork is refused while a turn is running.
- **Bookmark** saves the reply. The button fills in when the reply is bookmarked; pressing it again takes the
  bookmark off.

### Bookmarks

**Bookmarks** in the command list (Ctrl+K) opens every saved reply, newest first, in the main column: the session's title and
project, when you saved it, the start of your message and the reply itself (long ones are cut short until you press
Show all). Search looks through the replies, the messages, and the session titles and projects. **Open** resumes the
session and scrolls to the reply; **Copy** copies it; the bin takes the bookmark off. A bookmark keeps its own copy of
the reply, so it stays readable after the session is archived or deleted (Open is then greyed out).

Bookmarks are kept in `~/.leeway/bookmarks.json`, so the desktop and web apps share them.

## Message actions

Hover one of your messages for two buttons under it (hidden while a turn runs):

- **Copy** copies the message.
- **Edit** turns the message into a box where you change it (Escape or **Cancel** leaves it as it was), with two ways
  to send it again:
  - **Fork** starts a new session holding the conversation up to just before that message, titled "<title> (fork)",
    and sends the changed message there. The original session is unchanged.
  - **Edit in place** sends it in this session instead: the message and everything after it are dropped, for the
    model too, and the files the agent changed since are put back as they were before it, as
    [undo](sessions.md#undo) does. Where the undo history has no copy of them (a fork, or a session run with
    `leeway -p`), the files stay as they are and a note says so.

  A message that compaction has folded into a summary can't be edited.

To fork the whole conversation instead, pick **Fork into a new session** in the session menu (the ⋯ beside the
title) or the command palette, or send `/fork`. See [Sessions](sessions.md#forking).

## Session settings

Settings > Session has the choices about sessions:

- **Default transcript view:** Focused, Normal, Thinking or Verbose, as above. A session with a view of its own keeps it.
- **Session titles:** on by default: after the first reply, the model names the session (see
  [The title bar](#the-title-bar)). Off keeps the first line of the first message as the title.
- **Transcript width:** Narrow, Medium (the default) or Wide: how wide messages and the message box run. Wide suits
  long code lines and tables.
- **Prompt suggestions:** off by default. When on, after each finished turn the model is asked for a likely next
  message, which shows greyed out in the empty message box; Tab takes it, typing anything ignores it. Each
  suggestion is one small extra model call on the cheapest selected model, when it is cheaper than the session's
  (see [the models file](subagents.md#the-models-file)), counted in the session's cost. When there is none, or it
  can't be reached or fails, the session's own model makes that suggestion. The terminal's full-screen view follows the same setting.
- **Permissions:** Auto-approve (the default), Approve all or Ask every time, as in the message box's
  picker. Auto-approve's check is one small model call per tool call, counted in the session's cost. New sessions start with it, and open sessions follow it straight away unless you picked their own mode in the message box. Commands run with your permissions in the working folder, inside the sandbox when it's on (Settings › Sandbox; see [Security](security.md#the-sandbox)).
- **Spend limit:** off by default. See [Spend limit](#spend-limit).
- **Max context:** the model's limit (the default), or 32K, 64K, 128K, 200K or 400K tokens. Every session compacts
  before its context would pass it, bots, threads, scheduled runs and sessions on SSH hosts included, and the session
  bar and the activity drawer count free space against it. It is kept with the spend limit in
  `~/.leeway/spend/limits.json`. See [Context cap](configuration.md#context-cap).
- **Worktrees folder:** where sessions make their own git worktrees (see [Worktrees](sessions.md#worktrees)).
  Empty is `~/.leeway/worktrees`. Each SSH host has its own, in Settings > SSH hosts.
- **Archive inactive sessions:** Never (the default), or after 7, 30 or 90 days without activity. Sessions are
  checked when the app starts and when you save Settings. The open session is never archived, and archived sessions
  are kept: tick Show archived chats in the sidebar's ⋯ menu, or pick Archived on a project's page, to see them and
  bring one back.

### Spend limit

The session's bar shows what the session has cost so far (threads and subagents included), updated as replies come
in; a session that has cost nothing, such as a new one or one on a ChatGPT sign-in, shows nothing. Click the figure to
see what it is made of (below).

Tick **Stop each session at a limit** in Settings > Session to set:

- **Per session:** stop a session when what it has cost reaches this many US dollars.
- **Warn me at:** 50, 75, 80 (the default) or 90% of the limit.

While the limit is on, the session's bar shows its cost against the limit, with a thin bar under it. Near the limit it
says **Near limit**; at the limit it turns solid and says **Limit reached**, and the turn stops with a message saying
so. Click it to see what the cost is made of (model turns, subagents, prompt suggestions, the session title,
Auto-approve checks, compaction), the tokens read from and written to the prompt cache, and whether the cost came
from the provider or from prices. **Change limit** (or **Set a limit**, while it is off) opens these settings.

The limit is kept in `~/.leeway/spend/limits.json` and is read before every model call, so a change applies to open
sessions and scheduled runs straight away. Raising or turning off the limit lets a stopped session go on with your
next message.

The check runs before each call, so the call that crosses the limit still finishes. A subagent's cost is added to its
session when the subagent finishes, and the subagent itself stops at what is left of the session's limit. A model
with no known price, whose provider doesn't report cost either, can't be counted (see [Providers](providers.md#cost)).
The old **Stop at cost** model setting becomes the per-session limit the first time the app opens.

## Activity

The Activity button at the right of the session's own bar, over the chat (Ctrl+Alt+B, Cmd+Alt+B on a Mac), slides
the activity drawer in over the right side of the chat; the button, the X in the drawer or Esc puts it away. It shows
only this session's details. The panel on the right of the window is the side panel (see
[Workbenches](#workbenches)), so the drawer and the side panel can be open together. A new chat has no activity
until its first message starts the session, so until then the button is greyed out. It has five parts, each of which
folds, in this order: what changes every turn first, the session's own facts next, and the notes it keeps for later
sessions last.

- **Context:** how much of the context window is in use, and what it is made of: the system prompt, the built-in
  tools, MCP tools, MCP server instructions, memory files (`AGENTS.md` and `MEMORY.md`), skills, the environment
  note, and the messages, then the auto-compact buffer and the free space. Under it are lists of the MCP tools,
  skills, built-in tools and custom agents, each with its size. Leeway has no custom agents yet, so that list is
  empty.
- **Session:** the session's ID, its working folder (by name; point at it for the whole path) and when it started.
- **Sources:** the project's source folders, which the agent reads besides its working folder, each by name with
  where it is after it.
- **Instructions:** each `AGENTS.md` sent at the start of the session, yours (`~/.leeway/AGENTS.md`), the project's
  (the working folder, its git root and each source folder) or a workbench's, by name with a size tag such as
  "~190 tokens". The info icon after the name says which kind it is, for example workbench instructions sent with
  the first message.
- **Memory files:** every file in the [memory folder](configuration.md#memory), `MEMORY.md` first, with its size.
  Files the agent created or changed in this session are tagged, and files it removed are listed struck through.
  The info icon after a name says what the file is and, for a changed file, in which turn. With no memory files,
  the part says only that the agent keeps notes there that later sessions read.

Each row is one line. Folders have open and copy buttons, which show when you point at the row.

Clicking a memory or instruction file opens it in a window of its own, however long it is, as a Markdown preview
(other files as plain text), with its kind and size and buttons to edit it, copy its text and open the folder it's
in. **Edit** swaps the preview for the file's text; **Save** (Ctrl+S, Cmd+S on a Mac) writes the file, and Cancel or
Escape leaves it as it was. Only the session's own memory files and the instruction files it was sent can be saved,
and only files that are already there. An instruction file shows what was sent with the first message; an edit to it
reaches new sessions, not this one. A memory file is read from the memory folder when you open it, so it shows the
file as it is now, up to 4 MB, and the panel's sizes update when you save it.

The sizes are estimates at about four characters a token, counted on the text Leeway sends; the provider's own count
for the last request is shown under the bar, and it is usually somewhat higher. The auto-compact buffer is the part
of the window kept free so [compaction](configuration.md#compaction) can run: the window less the compaction
threshold, shown only when compaction is on. Free space needs `context_window` in config.json. The panel is brought up
to date when a turn ends, after undo or compaction, and when a session opens; it doesn't change during a turn. Before
the first message of a new session, MCP servers haven't started, so their tools are not counted yet.

Opening a folder is the desktop app's: the web app (`leeway serve`) may be used from another computer, so there the
buttons copy paths only. The app opens only the open session's own folders (the working, source, session and memory
folders, those holding the instructions sent, and folders inside them). The side panel's views have the same buttons on the
files they list.

## Workbenches

**Settings > Workbenches** lists the [workbenches](workbenches.md) that ship with Leeway (Dev and Research) and any
you have installed, one line each. None is installed until you install it. Install and Uninstall are on each line;
`leeway workbench install ./folder` installs your own. Installing one turns it on nowhere: a project picks one installed workbench, or none, in
its New project dialog (**Workbench**), and the project's sessions get it. The pick can't be changed later: the Edit
dialog and the project page only show it. A chat with no project gets no workbench, so none of a workbench's tools,
skills or instructions.

Each installed workbench that ships an MCP server gets its own section in Settings, under Workbenches. **Settings >
Research** has alphaXiv's **API key** (Save, or Remove once one is kept), with a link to alphaXiv's page on getting
one. The key serves every project that picks Research.

The side panel button at the right of the title bar shows or hides the side panel on the right of the session. Every
session has one. The panel shows views as tabs in its bar. Open one with **+** in the bar or the strip of icons down
the panel's right edge: first the app's **Files** (the session's folders, with a preview or an editor for each file)
and **Terminal**, then after a line the views of the session's workbench, such as Dev's Changes or Research's
Library, Experiments and Papers. The keys editors use open the app's views from anywhere in the session, and pressed
again on the view hide the panel: Ctrl+Shift+E **Files** and Ctrl+\`
**Terminal** (Cmd+Shift+E on a Mac; the terminal key is ⌃\` there too). The strip's tips and Ctrl+K show
them. The maximise button in the panel's bar hides the chat so the panel fills the window. Each file opened from Files, each file diff opened from Git and each terminal gets a tab of its
own (see [The side panel](workbenches.md#the-side-panel)). Panels refresh when the panel opens, after each tool call
and when a turn ends. Installing a workbench while a new, empty session in a project that picks it is open restarts
that session so the workbench shows at once; sessions with messages keep what they started with.

Dev's **Changes** view shows the uncommitted changes, all the changes against the base branch, or two sides compared,
with the changed files beside the diff: a click shows one file's diff, a double click every file's one after another.
Its menus hold the file list's place, side by side, word wrap, hide whitespace, group by folder and highlight changed
words. See [The `review` view](workbenches.md#review).

## Quitting the app

The desktop app's backend runs in Leeway's daemon, a process of its own on this computer that the app starts when it
opens. Quitting the app (or closing its window) leaves the daemon running, so:

- a turn that is running goes on, and one waiting for your yes waits until you open the app again;
- threads, background sessions and bots' tasks keep working;
- terminals keep their shells and output;
- [scheduled sessions](scheduled.md) run on their times;
- SSH hosts stay connected.

Open the app again and it shows them as they are, with what happened while it was closed. Each window connected to
the daemon has its own open session; a chat open in two of them is the same chat in both, and a message sent in one
shows in the other. Voice mode ends when the
app quits.

## Restarting the computer

While **Settings > Session > Start at login** is on (it is unless you turn it off), the daemon starts when you log in,
without the app: a launch agent on macOS (`~/Library/LaunchAgents/dev.leeway.daemon.plist`), an autostart entry on
Linux (`~/.config/autostart/dev.leeway.daemon.desktop`) and a `Leeway` value under
`HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Run` on Windows. Turning it off removes the entry.

The daemon keeps the chats with a turn running in `~/.leeway/turns`. When the computer restarts (or the daemon is
ended) in the middle of a turn, the daemon that starts next carries each one on from where it stopped, in the
background, with the permissions it had: the model is told that Leeway stopped, and a tool call that the stop cut off
counts as failed. Scheduled sessions run again on their times.

## Updating the app

**Settings** shows Leeway's version at the foot of its list of sections. In an app installed from a release, **Check
for updates** under it looks for a newer release; **Install** downloads it, checks its signature, installs it and opens
Leeway again. On Linux this works for the AppImage and the `.deb` (which asks for your password to install). An app
built from source doesn't offer updates.

For Linux installer downloads, see [Linux desktop release signing](linux-release-signing.md) for manual OpenPGP
verification, which is separate from the Tauri updater.

If **Check for updates** is missing in an older macOS release, download and install a signed Leeway disk image built
after the updater-key compilation fix ships, from the official GitHub releases, once. Older macOS builds were
compiled without the updater verification key; they cannot bootstrap the fix through in-app updates. Updating the
app this way does not require removing the `~/.leeway` data folder. The updater checks only when you choose
**Check for updates**, and installs only when you choose **Install**.

When you update or rebuild the app, the next one you open starts a daemon of its own build, and the old daemon hands
its chats over to it. Each turn running in the old daemon finishes the step it is on (a command that runs, say), stops
before its next model call, and goes on in the new daemon once the old one has ended; a turn waiting for your yes asks
again in the new one. The old daemon starts nothing new, finishes the scheduled runs it has, and then ends.

The daemon writes to `~/.leeway/logs`, like the app (its lines are marked `daemon`), and what it prints goes to
`~/.leeway/logs/daemon.log`.

## Logs

**Settings > Session > Logs and telemetry** turns [session traces](sessions.md#session-traces) on or off (off until you turn them on) and sets how
many days of [app log](sessions.md#the-app-log) files are kept, in `~/.leeway/logs`. The log is kept at info; start
the app with `--debug` for debug lines too.
Since the desktop app has no terminal, what it runs into (an MCP server that didn't start, a crash, an error in the
window itself) is kept there.

## Plugins

**Settings > Plugins** holds the plugins every session gets; a project's settings hold the ones only its sessions get
(see [What it does](#what-it-does)). Both show one list of every plugin the added marketplaces offer, with a search
box that matches a plugin's name, description, skills, commands and agents, All or Installed (it opens on Installed
when something is installed, and on All after you add a marketplace), and a marketplace filter. A marketplace that
can't be read says why under the list. Each installed
plugin shows its version and what it holds beside its name, and its switch turns it on or off for new sessions at
once, Leeway's own plugins too. **Add marketplace** adds one (GitHub `owner/repo`, a git address, a
folder or a `marketplace.json` address) and lists the added ones with Update and Remove; **Add plugin** installs from a
folder, `owner/repo`, a git address or `npm:package`. Clicking a plugin shows its skills, commands, agents, tools, MCP servers and hooks, and anything in
it that Leeway doesn't run, with Install, on or off, Update and Uninstall. A plugin with hooks lists the commands they
run, and **Stop hooks** turns them off. Changes apply to new sessions. See [Plugins and marketplaces](plugins.md).

**Settings > Skills** lists the skills every new session is told about: your own (in `~/.leeway/skills`, which the
folder button opens) and those the plugins bring, with a search box. A project's own skills and its workbench's are on
the project's page, under **Skills**. Type `/name` in the message box to use one.

## The sidebar

A thin rail of icons runs down the left edge. Pointing at an icon shows its name. **Expand**, at the foot, widens
the rail so each icon's name shows beside it, and **Collapse** narrows it again; the app keeps the choice. From the
top:

- **Conversations** shows the chat with the sidebar (below) beside it, and is lit while the sidebar is open. On the
  chat it opens and closes the sidebar, which is closed when the app opens; Ctrl+B (Cmd+B on macOS) does the same. The
  sidebar shows only with the chat, not on the other pages. The sidebar's + starts a new chat.
- **Projects** opens the projects page in the main column.
- **Side panel views:** with a session open, one button for each view of its workbench (such as Research's Library)
  opens that view on the right; pressing it again closes it. Dev's Changes, and the app's Files and Terminal, are
  only in the side panel.
- **Expand**, **Theme** and **Settings** sit at the bottom. The command list (Ctrl+K, Cmd+K on a Mac) opens with its
  keys and also has [Bookmarks](#bookmarks).

The sidebar lists your chats the way you file them, top to bottom:

- **Pinned:** chats you pinned, wherever they belong.
- **Sections:** named groups you make, such as Work or Side projects, in the order you choose. Each holds projects.
- **Projects:** the projects in no section.
- **Other chats:** chats that belong to no project.

Each project lists its chats under it, newest first (five, then Show more), and folds away with a click. Every chat
shows its name and, on the right, its status: a spinner while a turn runs in it, a green dot when a turn ended since
you last had it open, and nothing when it is idle. Pointing at the chat swaps the status for its ⋯ menu, which has
**Rename** (in place: Enter keeps it, Escape drops it), **Pin**, **Archive** and **Delete** (after asking). Hovering a project shows + for a new chat in it and its ⋯ menu, which also
has **Open project** and **Move to section**. Drag a project onto a section to file it there, or onto Projects to
take it out. A section's ⋯ menu has New project here, Rename, Move up, Move down and Remove (its projects stay, in
no section).

The status covers runs the window didn't start too: a scheduled run, another window or `leeway serve`, or the terminal
app working in the same session. The app looks for running chats every few seconds. A turn you stop yourself isn't
news; a reply, a stop on a limit or an error is. Opening the chat (or having it on screen when the turn ends) marks it
seen, and that is kept in the session's folder, so it lasts across restarts and is the same in the desktop app and the
web app. Clicking the chat that is open, from a page, goes back to it without starting it over, so a running turn
keeps going.

A fork is listed under the session it came from, slightly indented and marked with a fork icon; the group sits where
its most recently used session would be. A fork whose original is gone, or isn't in the same list, shows on its own.
The title bar of a fork says **Forked from** and the original's title; click it to open the original. If the
original was deleted, it says so.

The + at the top makes a new chat in a folder, a new project or a new section; the ⋯ beside it shows archived chats
too, or opens the projects page. The search box filters chats and projects by name as you type.

## Projects

A project has a name, a description (optional), one **working folder**, any number of **source folders** and one
**workbench** or none. **New project** asks for them in steps: the name and description, then the computer and the
folders on it (see [SSH hosts](hosts.md)), then the workbench and section; **Edit** shows them all at once.

- The working folder is where the project's sessions start: the agent's working directory, where commands run.
- The source folders are where the project's code lives. A session in the project is told about each one in its
  first message, along with each one's `AGENTS.md`, and reads and changes them as the task needs. The working folder
  can be one of them, or a separate scratch folder.
- The workbench, picked from the installed ones when the project is created, gives the project's sessions its tools,
  skills, instructions and side panel views (see [Workbenches](#workbenches)). With none, they get the files and
  terminals every session has. It can't be changed later; for another workbench, make another project.

A project's page lists its chats, with a search box and Active, Archived and All views. Tick chats (or the box above
the list for every chat shown) to **Archive**, **Bring back** or **Delete** them together; deleting asks first. Pointing at a chat
shows its own **Archive** (or **Bring back**) and **Delete** buttons and the ⋯ menu the sidebar has, in place of the
status mark the sidebar shows (spinner or green dot). Beside the list, the **Details** panel shows the working folder and the
source folders (with copy buttons, and in the desktop app open buttons), the section and the workbench, with Edit.
Its **Network** row picks what the project's commands can reach while the sandbox is on: as in Settings, off,
allowed sites (a list of its own) or on. A Security project lists its in-scope targets and the ones kept out. A
project on an SSH host runs its commands under the host's own settings, so the row isn't offered there.
The menu on a project, on its page, its card or in the sidebar, has:

- **New chat:** a session in the project's working folder, told about its source folders.
- **Edit:** change the name or the folders. The [workbench](#workbenches) is shown but can't be changed. Sessions
  already started keep the folders they started with.
- **Pin** or **Unpin:** pinned projects come first on the projects page, and show under Pinned.
- **Move to section:** file the project under a section, or under none.
- **Archive all chats:** hides the project's chats from the lists. Nothing is deleted, and "Show archived" brings
  them back.
- **Archive** or **Restore:** an archived project leaves the active list and shows under Archived.
- **Remove:** deletes the project, after asking. Its chats are kept as ordinary sessions.

The projects page shows every project as a card, with New project, a search box and Active, Pinned, Archived and
All views. The search matches project names and folders, and the titles of their chats; a card lists the chats that
match, and clicking one opens it.

Projects are kept in `~/.leeway/projects.json` (or `$LEEWAY_HOME/projects.json`), with the sections (`sections`, in
order; a project's `section` is a section's id) and the list of archived sessions; each session's `.state/meta.json` records the project it belongs to. Folders are stored with their kind:
`{"kind": "local", "path": ...}`, or `{"kind": "ssh", "host": ..., "path": ...}` for a folder on another computer,
picked with the project dialog's **Computer** (this computer or an SSH host) and its folder browser. A project on another computer gets terminals there; its sessions can't run
there yet (see [Hosts](hosts.md)). In the CLI, `leeway projects` lists them, `leeway sections` makes and
files sections, and `leeway --project NAME` starts a session in one (see the [CLI reference](cli.md)).

Bots are projects with a purpose. They have their own page, opened from the rail, and their own part of the sidebar,
and don't show among the projects (see [Bots](bots.md)).

## Terminals

Every session has terminals, with or without a workbench (see [Terminals](workbenches.md#terminals)): each is a tab in
the side panel, opened
with **+ > New terminal** or the terminal icon on the panel's right edge. Ctrl+\` (⌃\` on a Mac) shows one from
anywhere in the session, with a first shell when there is none, and pressed on a terminal hides the panel; Ctrl+K has **Show or hide the terminals** and **New terminal**.

- **Where:** in the project's working folder when the session belongs to a project, else in the session's working
  folder (for a chat with no project, the folder it was started in). For a project on another computer, the shell runs there, in Leeway's program on that computer, and keeps
  running when the connection drops or you quit the app (see [Hosts](hosts.md)); its tab shows the host.
- **Tabs:** one tab per terminal in the panel's bar. Close a tab with its ×, or a middle click; that stops its
  shell (a terminal on another computer only while that computer is connected). Up to 16 terminals can run at once
  on this computer, and 16 more on each SSH host.
- **Room:** drag the panel's left edge to make it wider. Terminals keep running while another tab shows, the panel
  is closed, or you switch sessions or pages. In the web app, a reloaded page finds its terminals again, with their
  recent output (room for the scrollback lines set in Settings > Appearance > Terminal, 1 to 16 MB). A terminal that
  has printed more than that comes back as its screen and up to 2,000 lines above it, so a full-screen program such as
  vim or htop shows as it is, with the keys and mouse it asked for.
- **Quitting:** in the desktop app, terminals on this computer keep running when you quit (see
  [Quitting the app](#quitting-the-app)), and open again with their recent output when you reopen the app. They end
  when you close their tab, their shell exits, or you log out or restart the computer.
- **Keys:** everything you type goes to the shell, Ctrl+K and Ctrl+B included; only the side panel's keys (Ctrl+\`, Ctrl+Shift+E)
  stay the window's. On
  Windows and Linux, Ctrl+Shift+C copies the selection, and on Windows Ctrl+C does too while text is selected (as in
  Windows Terminal; with nothing selected it stops the program); pasting is the usual Ctrl+V (Cmd+V on a Mac).
- **Looks:** like the computer's own terminal app, on the window's light or dark background. The colors your shell
  and its programs pick are drawn as picked; only Increase contrast adjusts the ones that would be hard to read. See
  [Appearance](#appearance) for the Terminal settings.
- **Links:** addresses a program prints, and the links it marks as links (OSC 8), open with Cmd+click on a Mac and
  Ctrl+click elsewhere, in your own browser.
- **Find:** Cmd+F on a Mac, Ctrl+Shift+F elsewhere, searches the screen and its scrollback. Enter finds the next match
  up, Shift+Enter the next one down, Escape closes it.
- **Copying from programs:** a program can copy to the clipboard the way vim, tmux and programs over SSH do (OSC 52).
  Programs can't read the clipboard.
- **Pictures:** pictures programs print as sixel or iTerm's inline images show in the terminal.
- **New terminals:** + > New terminal opens in the folder the terminal in front is in, when its shell says where it is
  (OSC 7; zsh with oh-my-zsh, fish and macOS's shells do); otherwise in the project's folder.
- **Prompts and icons:** box lines, blocks and Powerline separators are drawn to fill their cells, emoji take two
  cells, and the Nerd Font icons that prompt themes print (oh-my-zsh, powerlevel10k, starship) come from the bundled
  Symbols Nerd Font when the terminal's font lacks them, so these prompts need no font installed. A Nerd Font picked
  in Settings > Appearance > Terminal draws its own icons.

The shell is your own: `$SHELL` on macOS and Linux (or the account's shell when the app has no `$SHELL`; a login
shell on a Mac), PowerShell on Windows, and your login shell on another computer. It starts the way it does in your
own terminal app, so your startup files set `PATH`, the prompt and the rest. It is told it runs in a 256-color,
true-color xterm (`TERM=xterm-256color`, `COLORTERM=truecolor`, `TERM_PROGRAM=Leeway`), and what the app itself was
started with stays out: another terminal's variables (iTerm's, tmux's, VS Code's), an activated virtualenv, conda or
direnv, `npm run` and `cargo run` variables, and an AppImage's own folders. On a Mac a terminal starts from the `PATH`
a Mac's Terminal starts from, not the one the app read at startup, so macOS's `path_helper` doesn't move Homebrew's
folders behind the system's. In the web app, anyone with the address `leeway serve` printed can use the terminals, as
they can the agent's own commands.

## Appearance

Settings (Ctrl+, or Cmd+,) lists its sections down the left side and shows the chosen one on the right:
General (Default model, Session (see [Session settings](#session-settings)), Appearance), Models (Providers) and Extensions (Plugins (see [Plugins](#plugins)), Workbenches
(see [Workbenches](#workbenches))). On a narrow window the list shrinks to icons.
Appearance shows its choices on the left and, on the right, a preview of a session (a message, a folded tool row,
a reply with a heading, a list and code, a terminal and the message box) drawn in the look being picked; its own
Light and Dark switch shows the other mode without changing the window. It has:

- **Appearance style:** Classic (the default) uses the existing solid UI, with an optional warm, slate or plum
  background. Glassmorphism uses translucent rounded panels over a choice of local Mauve sunset, Blue hour or
  Forest mist wallpapers. Each layout remembers its own background. The palette, accent and fonts remain separate
  choices. Increase contrast, Reduce transparency, or the system's reduced transparency preference turns off
  the glass effect without forgetting that choice; browsers that cannot blur use solid panes instead.
- **Theme:** Mode is Light, Dark or Sync with OS (follows the computer's light or dark mode); the button near the
  bottom of the rail steps through the three. **Light theme** (Leeway Light, Paper, Mist, Solarized Light) and
  **Dark theme** (Leeway Dark, Graphite, Midnight, Nord, Solarized Dark) pick the colors for each mode. **Accent**
  (Mono, the default, Blue, Violet, Green, Orange or Rose) colors the main buttons, switches, ticks, links, focus
  rings, selected text, the Leeway mark and the open chat's line in the sidebar, in a shade for light and for dark.
- **Text:** the chat font and size, for messages and the box you type in: Inter (the default), IBM Plex Sans,
  Source Serif, the system's sans-serif or serif, or any font installed on the computer, by name, at 13 to 22 px
  (15 by default). Line spacing: Compact, Normal or Relaxed.
- **Code:** the code font and size, for code blocks, commands and tool output: JetBrains Mono (the default), IBM
  Plex Mono, the system's monospace, or any installed font, by name, at 11 to 20 px (13 by default). Code colors are
  chosen separately for light and dark: Monochrome (the theme's own greys, the default), Quiet color, Vivid, or High
  contrast.
- **Terminal:** terminals take the sixteen colors and cursor of the computer's own terminal app (macOS Terminal's
  Basic colors, Windows Terminal's Campbell colors, or on Linux GNOME Terminal's colors) on the theme's background.
  Colors too faint on that background are darkened or lightened until they read (more so with Increase contrast),
  and the cursor stops blinking with Reduce motion. The choices:
  - **Terminal font:** Terminal default (the system terminal's own font: SF Mono on a Mac, Cascadia Mono on Windows,
    the desktop's monospace on Linux), Same as code, JetBrains Mono, IBM Plex Mono or any installed font, with a size
    from 10 to 20 px (13 by default).
  - **Scrollback:** how many lines each terminal keeps to scroll back through: 1,000, 5,000, 10,000 (the default),
    50,000 or 100,000. Open terminals change straight away.
  - **Character set:** the set the terminal reads what programs print in and sends typing in: Unicode (UTF-8, the
    default) or an older one (Western, Central European, Cyrillic, Greek, Turkish, Japanese, Korean or Chinese
    sets). A character the set can't hold is typed as `?`. When the app's environment names no locale (an app
    opened from a Mac's Finder or Dock), a UTF-8 terminal gets `LANG=en_US.UTF-8` on a Mac or `LANG=C.UTF-8` on
    Linux, as macOS Terminal does, so the shell prints accents and symbols instead of escapes. Shells on a Windows
    computer always use UTF-8, so there another set only changes terminals on SSH hosts.
- **Accessibility:** Increase contrast (darker secondary text and stronger borders) and Reduce motion: System (the
  default: animations, unless the computer's own reduce-motion setting is on), On (no animations and no blinking
  terminal cursor) or Off (animations even when the computer asks for less motion). Settings saved when Reduce motion
  was a tick box keep their choice: ticked is On, unticked is System. The animations are short (a fifth of a second at
  most): menus, tooltips and dialogs grow out of what opened them and fade away, the sidebar, panels and activity
  slide, folds slide open and shut, pages, settings sections and workbench tabs fade in, and new messages and steps
  ease into the chat once, as they arrive (a streaming reply doesn't move).

Changes show as you make them, in the window and the preview. Save keeps them; Cancel puts the old look back.

The look, the transcript view and width, where canvases open, panel widths and tabs, folded groups and
review layouts are the window's own choices: each window keeps them in its own storage, not in `desktop.json`, so the
desktop app and the web app each keep theirs. Choices that older versions kept in `desktop.json` are copied into each
window the first time it starts; the next save sets them aside in the file, under `old_window_choices`, where only a
window that hasn't taken them yet reads them. What you have typed
in a chat's message box and not sent is kept per chat in the same storage, so it is there again after switching chats
or restarting; sending clears it, and so does deleting the chat. Nothing secret is kept there. The bundled fonts ship inside both binaries (about 400 KB, Latin characters), so they look the same on every system and
need no network; text in other scripts falls back to the system's fonts.

MCP servers in `config.json` and plugin folders work as they do in the CLI.

## Web app

```sh
leeway serve                     # opens http://127.0.0.1:4870/#token=... in your browser
leeway serve --port 0 --no-browser   # any free port
```

The web app is the same window, served by the `leeway` binary, so it needs no webview or installer: useful on Linux
without WebKitGTK, over SSH with a forwarded port, or to keep a session open in a browser tab. It shares settings,
saved keys and sessions with the desktop app.

Its sessions run in Leeway's daemon: the desktop app's when that runs, so a chat open in the app and in a browser is
one chat, live in both, and it keeps running when `leeway serve` stops. When the desktop app's daemon isn't running,
`leeway serve` starts one; once the desktop app opens (or is updated), the web app moves to the app's daemon. Each
browser tab is a window of its own, with its own open chat, kept through a reload.

It runs on port 4870 unless you give `--port`. The browser keeps the web app's own choices (its look, panel widths,
unsent messages) per address, so a fixed port keeps them between runs. When 4870 is taken, it says so and runs on
another port, where those choices start fresh; `--port 0` asks for any free port.

The server listens on `127.0.0.1` unless you tell it otherwise. The address it prints carries a key. Opening it
signs that browser in and takes the key out of the address bar; a browser opened without it asks for the key once.
After that the browser keeps a cookie and opens straight into the app. Requests whose `Host` or `Origin` is another
site are refused, so other web pages open in the same browser can't drive the agent. Anyone who has the key can, so
keep it to yourself. After five wrong keys, each next try waits longer, up to 15 minutes.

The key is kept in `~/.leeway/web-key`, readable by you only, so the address stays the same between runs. Settings >
Web app, in the web app or the desktop app, lists the signed-in browsers with when each was last used, and signs one
or all of them out. A browser unused for 90 days is signed out. `leeway serve --new-key` makes a new key and signs out
every browser.

### Use it from other devices

Over [Tailscale](https://tailscale.com) or [Cloudflare Mesh](https://developers.cloudflare.com/cloudflare-one/), the
web app opens on your phone, tablet or another computer. Your other device needs the same network and the address
`leeway serve` prints.

```sh
leeway serve --listen tailscale --no-browser   # http://100.x.y.z:4870/#token=...
leeway serve --listen mesh --no-browser        # this computer's Cloudflare Mesh address
leeway serve --listen tailscale --listen localhost
```

`--listen` takes `tailscale`, `mesh`, `localhost`, or one of this computer's addresses on those networks. It refuses
every other address, the local network's included: the server speaks plain HTTP, so it listens only where the
network keeps the traffic private.

For HTTPS and a name, put a proxy in front and let the web app answer to the proxy's name with `--allow-host`:

```sh
# Tailscale: https://mybox.tail1234.ts.net on your tailnet
leeway serve --no-browser --allow-host mybox.tail1234.ts.net
tailscale serve --bg 4870

# Cloudflare Tunnel: https://leeway.example.com
leeway serve --no-browser --allow-host leeway.example.com
cloudflared tunnel run --url http://127.0.0.1:4870 leeway
```

Then open the name with the key from the printed address, `https://mybox.tail1234.ts.net/#token=...`. A
Cloudflare tunnel's name can be reached from the whole internet; put a Cloudflare Access policy on it, so only you
get as far as the page.

Two things differ from the desktop app: the folder button asks for a path instead of showing a picker, and "Sign in
with ChatGPT" opens the browser on the computer running `leeway serve`.

## Build and run

The app is a workspace member, but it needs a system webview, so a plain `cargo build` or `cargo test` at the root
leaves it out. Build the window's front end first (it is compiled into the app and into `leeway serve`; without it
`leeway serve` shows a page that says to build it), then the app by name:

```sh
(cd apps/desktop/ui && npm ci && npm run build)   # the front end, into apps/desktop/ui/dist
cargo run -p leeway-desktop                     # debug build, opens the window
cargo build --release -p leeway-desktop         # binary: target/release/leeway-desktop
cargo test -p leeway-desktop                    # the app's own tests
```

The app's build doesn't rebuild the front end. When `apps/desktop/ui/src` changed after the last `npm run build`
(after a pull, say), cargo warns that the build carries an older window; run `npm run build` there and build again.

Install what Tauri needs on your system first ([full list](https://tauri.app/start/prerequisites/)):

- **Linux (Debian or Ubuntu):**

  ```sh
  sudo apt install libwebkit2gtk-4.1-dev build-essential curl wget file libxdo-dev libssl-dev \
                   libayatana-appindicator3-dev librsvg2-dev libdbus-1-dev libasound2-dev
  ```

- **macOS:** the Xcode command line tools (`xcode-select --install`).
- **Windows:** the WebView2 runtime (preinstalled on Windows 11) and the MSVC build tools.
- **Everywhere:** Node.js 22 or newer, for the front end.

While working on the window, `cargo tauri dev` in `apps/desktop` starts Vite's dev server (`npm run dev` in
`apps/desktop/ui`, on port 5173) and opens the app on it, so changes to the front end show without a rebuild. For the
web app, run `leeway serve --port 4870 --no-browser` in one terminal and `npm run dev` there in another, then open
`http://localhost:5173/` with the `#token=...` part of the address `leeway serve` printed. Vite passes `/api`, `/auth`
and `/media` on to `leeway serve` (another port: set `LEEWAY_PORT` for `npm run dev`).

## Installers

To make installers, install the Tauri CLI, build the front end, and bundle from the app's directory:

```sh
cargo install tauri-cli --version "^2" --locked
(cd apps/desktop/ui && npm ci && npm run build)
cd apps/desktop && cargo tauri build
```

This builds every format the platform supports (`.deb`, `.rpm` and AppImage on Linux, `.app` and `.dmg` on macOS,
`.msi` on Windows) under `target/release/bundle/`. For one format, pass `--bundles`, for example
`cargo tauri build --bundles deb`.

## macOS

A Mac build needs a Mac (Apple's SDK is only licensed for Apple hardware), either your own or a macOS runner.

### On your Mac

macOS 11 or newer:

```sh
xcode-select --install                                    # Apple's command line tools, once
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh   # Rust, if you don't have it
rustup target add aarch64-apple-darwin x86_64-apple-darwin
cargo install tauri-cli --version "^2" --locked

(cd apps/desktop/ui && npm ci && npm run build)           # the window's front end
cargo run -p leeway-desktop                               # try it straight away
cd apps/desktop && cargo tauri build --target universal-apple-darwin --bundles app,dmg
open ../../target/universal-apple-darwin/release/bundle/dmg   # Leeway_0.1.0_universal.dmg is here
```

The universal build runs on Apple silicon and Intel Macs. For one architecture only, drop `--target` (or use
`aarch64-apple-darwin` or `x86_64-apple-darwin`); the output is then under `target/release/bundle/`.

### On GitHub

The "Desktop app build and release" workflow, started by hand from the Actions tab on `main`, builds installers for
Linux, macOS (universal `.dmg`) and Windows and publishes them as a GitHub Release. See
[Builds and releases](development.md#builds-and-releases).

### First launch

Release builds are signed with a Developer ID and notarized by Apple when the repository has the Apple secrets
listed at the top of the workflow file, and then open like any other app. Each release's notes say how its Mac app
is signed. A downloaded copy that is ad-hoc signed, or signed but not notarized, is blocked by Gatekeeper on its first
launch (a build you made on your own Mac opens normally). After dragging Leeway to Applications, either open it once,
then go to System Settings > Privacy & Security and press "Open Anyway", or clear the download flag in Terminal:

```sh
xattr -dr com.apple.quarantine /Applications/Leeway.app
```

### Notifications on macOS

Leeway.app asks to send notifications the first time it opens, and is then listed under System Settings >
Notifications, where you can change how they show. Run the app from Leeway.app for this: the bare binary from
`cargo run` or `cargo build` has no bundle, so its notifications show under Terminal.

### Keys and PATH on macOS

An app opened from Finder doesn't see variables set in your shell profile, so an `OPENAI_API_KEY` exported in
`~/.zshrc` is not picked up: save the key in Settings instead. The app does take `PATH` from your login shell at
startup, so the agent's bash finds Homebrew and other tools the way your terminal does.

## Picking the model

The model picker sits under the message box, on the right, and shows the model the open session uses, grouped by
provider. It offers:

- the session's own model, first;
- the model Settings picks for new sessions;
- the `models` list in `~/.leeway/config.json` (`"provider/model"` strings, the same list [ACP](cli.md#editors-acp) editors pick
  from);
- the models ticked on each provider's page in Settings > Providers, under the provider's name and with the model's
  display name where it has one;
- for a provider with none ticked, its default model, once it is ready: its key is saved in the app or set in the environment, or, for
  `chatgpt`, you are signed in. Cloud providers (Bedrock, Vertex AI, Azure OpenAI) need settings of their own, so
  they appear only through the lists above.

A pick takes effect from the session's next model call, also in a session that has not sent its first message yet,
and is saved with the session, so it is still picked when you open the session again. When the pick changes the
provider, the session drops the API base URL and key variable it had and takes the ones in your settings if they
are for the new provider. The picker is unavailable while a turn runs. To use a model the picker doesn't list, tick
it in Settings > Providers.

## Providers and models

Settings > Providers lists the providers you have added in Leeway: those with settings of their own, a key saved in
the app, or a sign-in. A key in the environment or cloud credentials alone don't add one; until something is added,
Providers and Default model show **No providers yet** with **Add provider**. **Add provider** offers a custom endpoint, for any address that
speaks the OpenAI Chat Completions, OpenAI Responses or Anthropic Messages API (a company gateway, LiteLLM, vLLM, a
model you host), and the services Leeway knows. Both open one form:

- **Name**, shown in the model picker; a custom endpoint's ID is made from it.
- **Speaks**: the API a custom endpoint speaks. A known service keeps its own.
- **Base URL**: filled in for a known service, and yours to change, for example to go through a company proxy.
  Empty it to go back to the service's own.
- **API key**: pasted and saved in the app, or the name of an environment variable that holds it.
- **Headers** sent with every request, the model list too. `$NAME` reads a saved key or an environment variable;
  the lock keeps a value in the app's key store, with config.json naming it as `$LEEWAY_...`.
- **Models**: discovered from the API (asked once a day), or entered yourself.

**Test connection** asks the API for its models with what the form holds, before anything is saved. The form
writes the provider to `providers` in `~/.leeway/config.json` (see [Your own providers](providers.md#your-own-providers)).
A provider's page shows its address, key and headers with **Edit**, and **Remove**: a custom endpoint is deleted
with the keys saved for it, and a known service goes back off the list until you add it again.

Its models come from the provider's API, kept for a day (Refresh fetches them again), or, with **Enter them
yourself**, from a table of your own: ID, the name the picker shows, context window and price per million tokens,
where an empty detail is filled from Leeway's notes. A gateway with a long list, like OpenRouter, opens on its
popular models (the ticked ones and each well-known maker's newest), and the search looks through the whole list. A
model the list doesn't show can be added under it. The ticked
models are the ones the message box's picker offers; until you tick any, it offers the provider's default model.
The table shows context size, output limit and price per million tokens, and, when you open a model, everything known
about it (cached and long-prompt prices, whether it reasons, calls tools and reads images, and where the details
came from). See [Model lists](providers.md#model-lists) for where each detail comes from. Providers, keys and ticks
are saved as you make them.

Settings > Default model picks the one model new chats and threads start with, from the models in the picker across
the added providers, and its reasoning effort when the model has levels. Each chat can still switch with the picker
beside Send. There are no fast, standard or deep subagent models in the app: subagents run on the session's model.
These picks are saved with the dialog's Save; a key is saved straight away.

## Settings and keys

Settings made in the app are kept in `~/.leeway/desktop.json`. The model settings apply to new sessions, on top of
`~/.leeway/config.json`, the way flags do in the CLI. A resumed session keeps the settings it was started with, and
the model picked for it in the message box.

An API key entered in the app is saved, encrypted, in `~/.leeway/desktop-keys.json` (see [security](security.md#where-keys-are-kept)), under the name
of the variable it stands for (`OPENAI_API_KEY`, `ANTHROPIC_API_KEY`, or the one set in "Key variable"). The app
hands keys to the providers in memory and never puts them in the environment, so commands the model runs can't
read them. A key already set in the environment works too, and the Settings panel says where each key comes from. A saved key wins over the environment's.

## How it's built

| File | Role |
|------|------|
| `crates/leeway-app/src/backend.rs` | The commands the window calls: the `Backend` and settings, with the commands by area in `backend/` (the open chat, sessions, projects, bots, artifacts, panels, workbenches, providers and models, MCP, review comments, forks, terminals, SSH hosts, schedules) and the web app's dispatch in `backend/dispatch.rs` |
| `crates/leeway-app/src/worker.rs` | One thread per open session that owns the `Agent` and sends its events to the window |
| `crates/leeway-app/src/history.rs` | Turns a saved transcript into chat entries when a session is resumed, and finds where to fork at a reply |
| `crates/leeway-app/src/bookmarks.rs` | `bookmarks.json`: saved replies |
| `crates/leeway-app/src/settings.rs` | `desktop.json` and `desktop-keys.json` |
| `crates/leeway-app/src/web/` | The web server behind `leeway serve`, and in `access.rs` the addresses it may listen on, the names it answers to and its key, in `devices.rs` the signed-in browsers, and in `engine.rs` its link to the daemon |
| `crates/leeway-app/src/daemon.rs` | Leeway's daemon, which runs the desktop app's backend in a process of its own, and the app's connection to it |
| `crates/leeway-app/src/hub.rs` | The apps connected to a daemon, and the events kept for an app that connects again |
| `crates/leeway-app/src/endpoint.rs` | The socket (on Windows, the local port and token) a daemon takes connections on |
| `crates/leeway-app/src/turns.rs` | The turns a daemon has running, kept so the next daemon carries them on after a restart |
| `crates/leeway-app/src/login.rs` | Starting the daemon at login (Settings > Session > Start at login) |
| `apps/desktop/src/main.rs` | The `call` command that passes the window's commands to the daemon, the commands only the app runs (dialogs, notifications, links, the island), and the plugin `catalog()` |
| `apps/desktop/src/shellpath.rs` | On macOS, reads `PATH` from the login shell at startup |
| `apps/desktop/src/talk.rs` | Talking to a bot from anywhere: the menu bar's (tray's) menu of bots, the shortcut for the primary bot, and the island window, placed by its style and place on the screen under the pointer (see [Talking to a bot](bots.md#talking-to-a-bot)) |
| `crates/leeway-app/build.rs` | Embeds the built front end (`apps/desktop/ui/dist`) in the binary for `leeway serve` |
| `apps/desktop/ui/` | The window: a React 19 app in TypeScript, built with Vite (`package.json`, with exact versions in `package-lock.json`) |
| `apps/desktop/ui/src/lib/transport.ts` | The one place that talks to the backend: Tauri's `invoke` (through `call`, to the daemon) and events in the app, `POST /api/<command>` and the `/api/events` stream in a browser |
| `apps/desktop/ui/src/store/` | The window's state in Zustand stores: `app/` (sessions, transcript, pages, panels, split by area, with `events.ts` where backend events land and `index.ts` gathering what the window imports), `workbench.ts` (the workbench panel) and `toast.ts` |
| `apps/desktop/ui/src/components/` | The screens: `shell/` (title bar, rail, sidebar), `chat/` (transcript, reply actions, message box), `pages/` (projects, bookmarks), `side/` (activity drawer and its file window, workbench panel and views), `settings/` (one file per section, Plugins included; React Hook Form and Zod), `dialogs/` (project dialog, command list, confirm) and `ui/` (buttons, menus, dialogs on Radix UI) |
| `apps/desktop/ui/src/styles/index.css` | Tailwind CSS, the colour variables for each theme, Markdown and code styles |
| `apps/desktop/ui/public/fonts/` | The bundled fonts, each with its SIL Open Font License |
| `apps/desktop/tauri.conf.json` | Window, security policy and bundle settings |

The look lives in `src/styles/index.css` as CSS variables: colours (`--bg`, `--surface`, `--text`, `--text-2`,
`--text-3`, `--border`...) for each theme, which Tailwind's `bg-surface`, `text-text-2` and so on refer to, and
`--font-chat`, `--font-code`, `--size-chat`, `--size-code`, `--leading` and `--measure` (the chat width), which
`src/lib/appearance.ts` sets from the Appearance and Session settings. A new theme is another block of colour
variables. Code colors are blocks of `--code-*` variables, one for each palette and theme
(`[data-code="vivid"][data-scheme="dark"]`); a new palette is two more blocks and an entry in `CODE_THEMES` in
`appearance.ts`. The window keeps its own choices with `src/lib/persisted.ts` (one key and version for each value, read
by `load` or the `usePersisted` hook) and unsent messages with `src/lib/drafts.ts`; `src/store/ui.ts` holds the look,
the transcript view and width and the panel choices. A new Settings section is a pane in `src/components/settings/` and an entry in
`SECTIONS` in `sections.ts`, with its pane added in `SettingsDialog.tsx`.

The backend registers its own `Hook` (the same extension point plugins use) to report the meter and to hold tool
calls for approval. To offer another compiled-in plugin in the desktop app, add it to `catalog()` in
`apps/desktop/src/main.rs` and as a dependency in `apps/desktop/Cargo.toml`; the web app uses the CLI's catalog. A
plugin folder needs no rebuild. See [Extending](extending.md).

### Windows Microsoft Store

The [Store MSIX scaffold](windows-store-msix.md) is a separate manual candidate packaging path. It records
the owner-provided Partner Center identity and requires Windows runtime validation before any submission. The ordinary GitHub
MSI/EXE installer and updater are unchanged.
