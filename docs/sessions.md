# Sessions

Every session is a directory under `~/.leeway/sessions/<id>/` (or `$LEEWAY_HOME/sessions/`). Everything a run needs
or produces is in it, so a session can be resumed, inspected or edited with ordinary tools. The CLI and the desktop
app use the same directories, so either can resume a session the other started.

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
log/outputs/         the full output of every tool call
log/result.md        how the last headless run ended: status, summary and evaluations
.state/meta.json     the session's id, directory, status, title and meter
.state/transcript.last_good.json   the last transcript the API accepted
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

## Resuming

`leeway -c` continues the most recently used session started in the current directory, and `leeway --resume <id>`
resumes any session. A resumed session uses its own `config.json`, with your `~/.leeway/config.json` underneath it
and the flags you pass on top.

Tool calls left without a result, after an interrupt or a crash, each get an error result when the session is
resumed, and the model is told to re-run them if it still needs them.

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
