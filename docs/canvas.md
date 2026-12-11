# Canvases

A **canvas** is a page the agent writes for you: a plan, a report, notes, a design or any other document worth
reading as a page rather than in a reply. It is made of blocks, which the agent changes one at a time as the work goes
on, and the app shows it read-only in the side panel, beside the chat.

A canvas is an [artifact](artifacts.md) of kind `canvas`, so it stays with the chat that wrote it, shows in the side
panel's Artifacts view and the project's Artifacts tab, and the project's other chats can read it.

## Blocks

| Block | Fields |
|---|---|
| `markdown` | `text` |
| `callout` | `tone` (`info`, `pass`, `warn` or `fail`) and `text` |
| `checklist` | `items`: each `text`, `state` (`todo`, `doing`, `done`, `pass`, `fail` or `skip`) and optionally `evidence` |
| `table` | `columns` and `rows`, or `artifact`: a CSV or TSV artifact |
| `facts` | `items`: each `label` and `value` |
| `code` | `text` and optionally `lang` |
| `plan` | none: shows the chat's live [plan](plan.md) |
| `image`, `video`, `audio`, `file` | `artifact` (an artifact id) or `path` (a file, kept as an artifact first), and optionally `caption` |

A table's `Status` (or `State`) column shows each row's state with its mark when it is one of done, running, queued,
failed or skipped. Any block but `markdown` can have a short `title`. Every block gets a short id (`b1`, `b2`…) that stays, a version `v`
that goes up each time the block changes, and `by`, who changed it last. Checklist items get ids too (`i1`, `i2`…).

The Research workbench's [experiments](workbenches.md#the-research-workbench) are pages of the same blocks, kept
with a project rather than a chat.

## Agent tools

| Tool | What it does |
|---|---|
| `canvas_write` | Makes a canvas: `title`, `blocks`, and optionally `kind` (`plan`, `report`, `notes`, `design` or `doc`) and `template`. With `canvas`, writes over one of the chat's canvases; blocks that give their old `id` keep it. |
| `canvas_edit` | Changes blocks of one of the chat's canvases with a list of `ops`: `insert`, `update`, `replace_text`, `move`, `delete` and `check` (a checklist item's state). The ops apply in order, all or none. An op can give `v`, the version of the block the agent read, so a block that changed since isn't overwritten. |
| `canvas_read` | Reads a canvas, the chat's or another chat's in the project: an outline (a line for each block, with its id and version), or with `ids` or `full` the blocks themselves. |

Another chat's canvas is read-only: `canvas_write` and `canvas_edit` refuse it. Subagents don't get the tools, and
neither does a chat with `"canvas": false` or `"artifacts": false` in `config.json`.

## In the app

- **Chat**: no card. The canvas tool calls show only in the Verbose view (or while one waits for your approval).
- **Side panel**: a new canvas opens in a tab of its own, and the tab follows each edit. Media blocks play there, and
  open in the artifact viewer when clicked.
- **Artifacts**: canvases are listed with the chat's other artifacts, under the kind filter's **Canvases**.

Settings > Session > Artifacts > **Open the side panel on a new canvas** turns off opening the tab on its own.

## Files

```
artifacts/canvases/<id>.json   the page: id, title, kind, version, blocks
```

The canvas's entry in `artifacts/index.json` keeps its id when the page changes; its hash and `updated` change with
every write.
