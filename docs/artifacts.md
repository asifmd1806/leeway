# Artifacts

An **artifact** is a file the agent made or kept in a chat that you can look at: a screenshot, an image, a screen
recording, a sound, a PDF, a page, or any other file it saves for you. Each chat keeps its own artifacts in its folder,
and the app lists them in the side panel's **Artifacts** view and in its project's **Artifacts** tab.

## How a file becomes one

- **Picked up**: after each round of tool calls, image, video, audio and PDF files that the calls created or changed
  in the working folder or the session's `tmp/` folder are kept, and so are documents the calls created there:
  Markdown, CSV and TSV, HTML, and office files (Word, Excel, PowerPoint, OpenDocument, RTF, EPUB). A document
  that was there before the round isn't picked up when the agent edits it, so a project's own README stays out, and
  code, plain text and logs are only kept when the agent saves them. Leeway skips hidden folders and build or package
  folders (`node_modules`, `target`, `dist` and the like), and keeps at most 50 files at a time. The agent is told
  which files it kept, by id.
- **Saved**: the agent keeps any file with `artifact_save`, and can give it a title. Saving a file that was picked up
  gives it the new title.
- **Written**: a page the agent writes with the canvas tools is a [canvas](canvas.md), an artifact of kind `canvas`.

The same file kept twice is one artifact: its id comes from its contents (a canvas keeps its id as it changes). Files up to 100 MB are copied into the
session, so they stay as they were; a bigger file stays where it is and the artifact points at it.

## Agent tools

| Tool | What it does |
|---|---|
| `artifact_save` | Keeps a file as an artifact: `path`, and optionally `title` and `kind`. |
| `artifact_list` | Lists the chat's artifacts, newest first: id, kind, title, size, and an image's size in pixels. With `scope: "project"`, also those of the project's other chats and threads, with the chat each came from. |
| `artifact_read` | Opens artifacts by id, the chat's own or another chat's in the project. Images are shown to the model (at most 4 at a time, png, jpeg, gif or webp); pages and text files come back as text. |

The tools sit beside the others; a command can write to the session's `tmp/` folder (also `$TMPDIR`) inside the
[sandbox](sandbox.md). Subagents don't get them, and nothing they make is picked up.

## Sharing in a project

Every artifact made in a project's chats and threads belongs to the project. Any chat of the project can list and read
them, but only the chat that made an artifact keeps or removes it. The [sandbox](sandbox.md) lets commands read other
chats' artifact folders and write to none of them, since Leeway's own folder is never writable. A chat with no project
has only its own.

## In the app

- **Chat**: the chat doesn't show kept files, and the artifact tool calls show only in the Verbose view (or while
  one waits for your approval).
- **Side panel**: the Artifacts view (in the + menu and the icons on the right) lists this chat's artifacts, then
  those of the project's other chats, with a search and a kind filter; each opens in a tab of its own. Another chat's
  artifact can't be removed from here, and **Go to chat** opens the chat that made it. Media a chat is still having
  made (see Studio's media jobs in [workbenches.md](workbenches.md)) shows at the top, with **Cancel**.
- **Project page**: **Chats / Artifacts** switches to a grid of every artifact in the project, with a search, a kind
  filter and the chat that made each. One opens in the same viewer. Projects on an SSH host don't list theirs yet.
- **Viewer**: images (fit or actual size), video and audio players, PDFs (below), pages (shown without scripts or
  anything from the network) and other files. A file the window can't play opens in your computer's own app with
  **Open in default app**; **Show in folder** shows the file. The window plays what its engine can: on Linux, MP4
  video needs the system's video codecs.

### PDF viewer

Every PDF the window shows, an artifact or a file opened from Files, opens in Leeway's own viewer (PDF.js), so it
looks the same on macOS, Windows and Linux.

- Pages draw as you scroll to them. **Show pages** lists them small down the side; the page box jumps to a page.
- Zoom with **-** and **+**, the zoom list (Fit width or a percentage) or Ctrl/Cmd and `+`, `-` and `0`.
- **Find** (or Ctrl/Cmd+F) searches the text, with the count of matches and Enter or the arrows to step through them.
- Select text to **Copy** it, or **Ask in chat**, which puts it in the message box as a quote with the PDF's name and
  page.
- PDFs over 64 MB don't open here; **Open in default app** still does.

The desktop app reads the files through its own `leeway-media` address, which serves only files on a chat's
artifacts list. The [web app](desktop.md#web-app) serves them under `/media/`, for its own tab only.

## Settings

Settings > Session > Artifacts, for new sessions:

- **Pick up new files automatically** (`artifacts_auto`)
- **Show images to the agent** (`artifact_images`)
- **Open the side panel on a new canvas** (the window's own setting)
- **Copy files into the chat up to** a size in MB (`artifact_copy_max_mb`)

Turn the tools off with `"artifacts": false` in `config.json`.

## Files

```
artifacts/index.json   the list: id, kind, title, where the file came from, size, who made it and when
artifacts/files/       the copies, as <id>.<ext>
artifacts/canvases/    canvases, as <id>.json
```
