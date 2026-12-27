# Threads

A session can hand a piece of work to a **thread**: a session of its own that works in the background while you go on
talking to the session that started it (its parent). Each time a thread's turn ends, its last reply goes back to the
parent as a report, and the parent takes it in with a turn of its own. You can open a thread, write to it, approve its
tool calls and stop it, like any session.

Threads run in the desktop and web apps. The command line and terminal app don't run them, so their sessions don't get
the thread tools.

## Threads and subagents

Both are sessions that get a job written out and work with the same tools in the same folder. They differ in who waits:

| | Subagent | Thread |
|-|----------|--------|
| Runs | inside the parent's turn; the parent waits for it | in the background; the parent goes on |
| You see it | no | yes: open it, write to it, stop it |
| Comes back with | its final reply, as the tool's result | a report each time its turn ends, which wakes the parent |
| Good for | a quick job whose answer is all the parent needs | work you may want to follow, steer or come back to |

The agent picks one or the other; see [Subagents](subagents.md) for how it picks the model and effort, which threads use too.

## What the parent gets

Four tools:

- `start_thread`: a title, the task written out (the thread sees none of the conversation) and, if it likes, a model and effort from the [models file](subagents.md#the-models-file).
- `message_thread`: more work, an answer to a thread's question, or a change of plan. A thread that is working takes
  the message in before its next step; one that finished starts a new turn with it.
- `list_threads`: each thread's state, unread messages, how far its plan is and the start of its last report.
- `read_thread`: the messages since the parent last read the thread (its replies, and what you and the parent wrote
  to it), or all of them. Reading moves the parent's mark, so the next read starts where this one ended.

A parent turn starts with one line per thread when anything changed since it last looked, so the parent knows where
its threads stand without keeping every report. When you write in a thread, the parent hears about it on its next
turn, without being woken.

Threads don't get these tools, so only the session you talk to starts threads.

## States

| State | Means |
|-------|-------|
| starting | made, its first turn not started yet |
| working | a turn is running |
| waiting on you | a tool call waits for your approval |
| done | its last turn ended with a reply |
| stopped | you stopped it, or a limit did |
| failed | its last turn ended with an error |

Threads are saved like any session and come back after a restart. A thread that was working when the app closed shows
as stopped; message it to go on.

## Approvals

A thread's tool calls follow the permission mode the parent picked in the message box, or Settings when it picked
none. A call that needs you waits in the thread, and the apps count everything that waits on you, in every session,
thread and scheduled run.

## In the app

- **Threads button** (session header; **Tasks** in a bot's chat, see [bots](bots.md#tasks)): how many threads the session started, with each one's state, last report and
  time. Pick one to open it in a tab of the side panel, beside the chat; the square stops its turn.
- **A conversation in the side panel**: the same chat view as the main one, narrower: its goal card, messages, steps,
  cards and the actions under them, read again every few seconds while it works, and the same message box (plus menu,
  computer, model, permission mode), which writes to it without leaving the chat you have open. Its model and
  permission mode are its own. A call that waits on you is answered in the main view: **Open to answer** opens it
  there. Any other chat can open the same way: **Open in side panel** in its ⋯ menu.
- **Thread of** (a thread's header): back to the session that started it.
- **Waiting on you**: a count in the header while something waits, and a hand on the left rail, always there. Both
  list every waiting tool call; pick one to open where it is answered. A chat's row in the sidebar shows a hand while it
  or one of its threads waits.
- **Notifications**: a system notification for each new call that waits on you, unless it is the chat you have open.
  The web app asks the browser's permission first.
- **In the chat**: the parent shows a row for each thread it started and a card for each report, each with **Open**,
  which opens the thread in the side panel; a thread shows its parent's messages apart from yours.
- **Goal and plan**: a thread shows the brief it was started with above the chat, with its [plan](plan.md); the
  parent's rows and the Threads list show how far the plan is ("3 of 5") and the step it is on.

## Your word wins

A thread tells its parent's messages from yours. When they differ, it does what you said and says so in its next
report.

## Cost

What threads spend counts towards the parent's [spend limit](desktop.md#spend-limit) and `max_cost_usd`: one limit covers the parent
and all its threads.

## Folders

Threads work in the parent's folder: its own git worktree, when it has one (see [Worktrees](sessions.md#worktrees)).
The parent is told not to give two threads the same files.

## Opening another session

Opening another session no longer stops the one you leave: a turn that is running goes on in the background, and its
session shows its live state when you open it again.


### Local delivery durability

A report or note is kept in the receiving session's inbox until its message and receipt ID have been written to the
transcript and last-good transcript. A crash before the receipt retains the inbox record; if the process stops after
transcript persistence but before acknowledgement, the next read recognizes the receipt instead of inserting the report
again. Each inbox write and acknowledgement uses atomic replacement and a file lock. This protects delivery into the
local transcript, not exactly-once model or tool execution. A process stopping after acknowledgement can still require
resuming the chat to act on its saved report. The cross-host report relay below extends local receipt handling; requests do not acquire those guarantees.

### Cross-host report delivery

With an upgraded app and relay, a report remains in its source outbox until the recipient durably accepts it into
its inbox. An operation ID (distinct from the task ticket) is carried across retries and namespaced by the source
relay key. Recipient transcript saves retain those IDs, so a repeat after a lost acknowledgement does not add the
same report or trigger another model turn. This is durable receipt, not exactly-once execution. A crash after receipt
and before model execution can still require a user to resume the chat. Deliberate session deletion, transcript
rewinds, changing relay identity, or files restored independently are outside these guarantees.

Offline hosts and failed receipts are retried by the existing polling loop after reconnect. Reports for missing
chats remain in the source outbox with a warning for diagnosis; they no longer expire silently after seven days.
Old held reports are imported into the durable outbox. Old relays must be upgraded before the new app delivers
mail; the app does not fall back to the old destructive take endpoint. An old app using that endpoint still has
the old loss window.

Initial and follow-up remote requests still use the old destructive handoff and are not automatically replayed:
a request may already have started even if the reply was lost. A failure report means delivery could not be
confirmed, not that no work happened. Durable, idempotent remote request acceptance remains separate work.
