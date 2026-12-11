# Plans

For work of a few steps, the agent keeps a **plan**: a short list of steps, each not started, in progress or done. It
keeps it with the `update_plan` tool, sending the whole list each time, and ticks steps off as it goes. You see the
plan above the chat; for a [thread](threads.md), the session that started it sees how far it is.

## Where it is kept

The plan is a file in the session's folder, `.state/plan.json`, not a message in the transcript. Compaction and edits
to `transcript.json` can't drop it, and the agent is shown it again when they may have:

- with each message you send, while steps are still open;
- before the next call after compaction or an edit of the transcript.

When steps stay open through 10 tool calls without an update, the agent is reminded to tick what is done or change the
plan. Notes like these are shown in the Verbose view only.

Undo puts the plan back as it was before the message you take back. Forking a session copies its plan; forking from an
earlier reply starts without one.

## Rules

- At most 20 steps, a few words each (longer steps are cut at 200 characters).
- At most one step in progress at a time.
- An empty list removes the plan.

Subagents don't get the tool. Turn it off for every session with `"plan": false` in `config.json`.

## In the app

- **Above the chat**: the plan, with "3 of 5" and a bar. In a thread, the brief it was started with sits above the
  plan as its goal, instead of as the first message.
- **Scrolled down**: the card shrinks to one line with the goal, the step in progress and how far it is. Click it to
  open it again.
- **Done**: once every step is ticked and the turn ended (or, in a thread without a plan, once it replied), the card
  folds to one line.
- **Chat**: the agent's `update_plan` calls show only in the Verbose view (or while one waits for your approval).
- **Thread rows**: the parent's row for each thread and the header's Threads list show "3 of 5" and, while the thread
  works, the step it is on.

The command line's JSON output has a `plan` event each time the plan changes, and ACP clients get a `plan` update.
