# Bots

A bot is a project with a purpose: one place you talk to for one ongoing job, such as watching competitors or filing
receipts. Each bot has a name, a picture, a purpose, a home folder on this computer or an SSH host, a workbench or none,
and a model. Bots know each other and can send each other work.

## In the app

The **Bots** button on the left rail opens the Bots page: a card for each bot with its picture, name, purpose, where it
runs and its workbench, a search box and **New bot**. Bots also show in the sidebar under **Bots**, above the projects,
and the sidebar's + menu and Ctrl+K both have **New bot**. Clicking a bot card opens its page: its name, purpose, **Open chat**, and its Memory, Library and Settings tabs. The bot's row in the sidebar
opens its chat, with its tasks on the right (see [Tasks](#tasks)). The row
shows the chat's state as a chat row does: a hand while it waits on you, a spinner while it works, a dot when it said
something since you last looked.

**New bot** asks in three steps:

1. **Bot:** the name, a picture (the name's first letter in one of three tones; Settings can set an image) and the purpose.
2. **Location:** the computer, this computer or one of the hosts in Settings > SSH hosts, each with how its connection
   stands, and the home folder there. Left empty, the home folder is `~/leeway-bots/<name>`; it is made if it doesn't
   exist. A bot is made on a host while the host is connected.
3. **Details:** the workbench (fixed once the bot exists, as for any project) and the model, or the default model.

The card's ⋯ menu has **Open chat** and **Remove**. Removing a bot asks first and also removes its routines; its home
folder and its chats are kept.
Bots don't show on the projects page or in the Projects part of the sidebar.

## One chat

A bot has one conversation, which never needs a new chat. It starts as soon as the bot is made: the bot reads its
purpose and greets you with what it understood its job to be, a few things you can ask it, and the one thing it needs
to know to start, if any. That first ask from the app shows only in the Verbose view. A bot made with `leeway bot add`
greets you the first time you open it in the app. When the bot's chat is deleted, the bot gets a new one with a new
greeting: at once if the chat was open, else the next time you open the bot.

A bot's chat, its tasks and its routines' runs open in the Focused [transcript view](desktop.md#transcript-view): your
messages and the bot's final replies only. Pick another view in the chat's ⋯ menu or with Ctrl+O.

A bot talks with you the way people talk: a sentence or two, the answer first, in plain sentences with no Markdown,
lists or tables, whether you type or speak. It sends work that fits another bot to that bot, answers quick things itself
and hands longer work to [threads](threads.md) of its chat, which run in the background and report back. In a bot these
threads are called **tasks**. The chat's **Tasks** button lists them, routine runs included; picking one opens it in the
side panel beside the chat, where you can read it, write to it or stop it. When the chat gets long, compaction folds the
older part into a summary, so it stays one conversation.

Opening a bot's chat opens its side panel too, on a tab named after the bot. It lists the bot's **Routines** (+ adds
one), its **Memory** files (click one to read it, or Edit it) and its **Artifacts** (what its chat, tasks and routine
runs kept; the list scrolls). Files and Terminal are in the same panel.

Every session of a bot, its chat and its threads, is told who the bot is, in a few lines added to its system prompt:

- its name and its purpose, in your words;
- the other bots, by name and purpose, and that it can send one of them work with `message_bot` (see below);
- for the primary bot, that you may bring it anything and its first job is to send it to the right bot: it does only
  what no other bot covers, and splits a request with parts for several bots;
- to read the purpose as its job (what to watch or make, from which sources, in what form, how often) and its limits,
  such as "don't send", as rules;
- to check the other bots first, and send work that fits one of them to it rather than do it itself, before it starts
  a task, since its tasks can't send work to other bots;
- to do quick things itself, in the same turn (about five tool calls or fewer, nothing to follow later), and start a
  task only for longer work, work that runs while you keep talking, or work you'll want to follow or come back to;
- to draft anything that sends, posts, buys, books or deletes outside this computer, and ask first;
- to keep your rules and preferences in its memory folder, change or remove one when you say to correct or forget it,
  and check current data before acting on a remembered fact;
- to suggest a routine for work that should repeat, and pass on what matters in routine reports;
- to keep replies short.

A thread gets only who it works for and the purpose's limits. The block is built each time a session opens, so a new
bot shows up in the others' lists.

## Bots working together

Bots don't share memory, but each bot's chat knows the other bots' names and purposes and can send one of them a
request with the `message_bot` tool. The request becomes a thread of the other bot's chat, titled with the asking
bot's name, and runs as that bot: its purpose, memory, home folder, model and permission setting. The thread is told
another bot asked, not you, so it keeps to its purpose's limits and asks you where its purpose says to. When the
thread's turn ends, its reply goes back to the asking bot's chat as a report ("Report from Scout: ..."), and the
other bot's chat gets a note of it with its next turn. A follow-up to the same work goes to the same thread. In the
asking bot's chat the request shows as one row, **Asked** and the bot, with **Open**; the thread also shows in the
other bot's **Tasks** list.

### Bots on different computers

Bots on this computer and bots on your SSH hosts send each other work the same way, in every direction: from here to
a host, from a host to here, and from one host to another. Leeway on this computer carries it: the request becomes a
thread of the other bot's chat on its own computer, and the report comes back to the asking bot's chat on its
computer. A follow-up to the same work goes to the same thread there. The asking bot's list marks the bots on another
computer, so it knows their answers can take a little longer.

- **A host that isn't connected:** a bot on this computer that asks a bot on that host hears at once that nothing was
  sent, and tells you. A bot on a host writes its request down on the host; it goes out when Leeway on this computer
  connects to that host. If the bot it names doesn't exist or its chat hasn't started, the asking bot gets a report
  saying so.
- **Answers for a host that isn't connected:** a report for a bot on such a host is kept on this computer and handed
  over when the host connects, for up to a week.
- **Leeway closed:** work between computers waits until you open Leeway again. Bots on a host keep running what they
  already started.

Each computer keeps what is waiting to go out in `~/.leeway/bot-mail.jsonl`, and this computer keeps the reports
waiting for a host in `~/.leeway/bot-mail-held.json`. A host is given this computer's settings and keys only in
memory, as for its chats.

Once you have a bot, one bot is always the **primary bot**: your chief of staff, the one the shortcut and the menu
bar talk to. The first bot you make becomes it. Pick another with **Primary bot** at the top of the Bots page (shown
once there are two bots) or **Primary bot** in that bot's Settings; the one that was primary stops being it. The
primary bot's own switch can't be turned off: pick another bot instead. When you remove the primary bot, the first of
the others you made becomes it, and the question before removing says which. With no bots, there is none, and the
shortcut has no one to talk to.

The primary bot is the one to talk to for all of them: it sends each request, or each part of one, to the bot it fits,
and does only what no other bot covers. It comes first on the Bots page, with a "primary" tag. Pausing it stops only its
routines; you can still talk to it.

## Talking to a bot

Voice mode talks to a bot out loud on a speech-to-speech model: OpenAI's Realtime models or Google's Gemini Live
models, from the providers added in Settings > Providers. Pick the model and its voice in Settings > Voice; the first
time voice mode starts without one, the panel asks which to use. You can talk to a bot from anywhere:

- **In a local bot's chat:** the phone button in the chat header starts a live voice call with that bot. The
  tooltip notes that the conversation is saved in chat. Cancel while connecting or press the end-call button to stop.
- **In the window:** the small pill at the top centre of the window, with the primary bot's picture, starts a
  conversation with it.
- **From any app:** press the shortcut (⇧⌘L on a Mac, Ctrl+Shift+L elsewhere) to talk to the primary bot. Change the
  shortcut under **Talk to primary bot** in Settings > Voice: click the box and press the new keys. Keys the
  system or other apps already use are refused, with a line saying which.
- **From the menu bar** (the tray on Windows and Linux): Leeway's icon lists "Talk to" your primary bot, then every
  other bot; pick one to talk to it.

However it starts, the conversation shows in a panel over the whole screen, on the screen the pointer is on, above
Leeway and every other app. The panel shows your words as they are heard and the bot's reply as it says it. The
speaker button stops it speaking; the stop button ends the conversation. **Panel style** in Settings > Voice picks how
it looks: Notch (black, joined to the screen's edge; over the menu bar on a Mac), Rounded (a floating panel in
Leeway's light or dark look) or Dot (a small pill with the bot's picture while you talk, grown into a panel for the
reply). **Panel place** picks Top centre, Top right or Bottom centre, above the taskbar or dock. A Mac starts with
Notch, other computers with Rounded, both at the top centre.

Voice mode runs in the bot's one chat, the same conversation you type in: starting it switches the chat to the
speech-to-speech model, both sides of the conversation show there as they are said, and the bot's tools run as in any
turn. Anything you type while it runs is answered out loud. Stopping it switches the chat back to the model it used
before, and you can pick any other model for it from the model menu under the message box. One conversation runs at
a time. See [Voice calls, typed messages and dictation](voice-call-sessions.md) for the planned separation of calls
from ordinary chat.

### Who does the work

The speech-to-speech model is the bot's voice: it gets the bot's instructions, its memory (`MEMORY.md`), its skills,
the chat so far and the bot's tools, and answers quick questions itself. When it calls a tool, the tool runs in the
bot's chat, exactly as in a typed turn, and the result goes back to the model, which says what came of it. Work that
fits another bot goes to that bot, and work of more than about five tool calls goes to a task: the bot starts a thread, which runs the bot's own agent loop on the model the
chat used before voice mode (its text model), and the bot tells you when it reports back. So a quick "what's on my
calendar" is answered at once, and "go through this week's invoices and file the overdue ones" becomes a task you can
follow in the **Tasks** tab while you keep talking.

### Speech-to-speech models from your providers

Settings > Voice lists the speech-to-speech models of the providers you added:

- **OpenAI** and **Google Gemini API**, on their own addresses: their Realtime and Live models.
- **Any provider that speaks OpenAI's API** (`openai-chat`, `openai-responses` or `azure-openai`), such as a company
  gateway or Azure OpenAI: the models you list for it in `config.json` whose names have `realtime`, `native-audio` or
  `-live` in them. A Gemini Live model listed on a gateway connects to Google's Live API through that gateway.

Voice mode connects the way the provider's other calls do: at its `api_base`, with its key or `api_key_command`, and
with its `headers` and `headers_command`, through the same proxy. The address it opens is the provider's address with
`/realtime` after it for OpenAI's API (`https://llm.example.com/openai/v1` becomes
`wss://llm.example.com/openai/v1/realtime?model=gpt-realtime`), and the part before the API version followed by
`/ws/google.ai.generativelanguage.VERSION.GenerativeService.BidiGenerateContent` for Gemini's. The key goes as
`Authorization: Bearer …`, as the provider's other calls send it; Google's own address takes it in the address, and
Azure OpenAI in `api-key`.

For example, talking through a company gateway that signs in with a token from a command and wants the organization
and project in headers. In `~/.leeway/config.json`:

```json
{
  "providers": {
    "work-gateway": {
      "type": "openai-responses",
      "label": "Work gateway",
      "api_base": "https://llm.example.com/openai/v1",
      "api_key_command": "acme-cli auth print-token",
      "headers": {"OpenAI-Organization": "org-acme", "OpenAI-Project": "proj-voice"},
      "models": ["gpt-realtime", "gpt-realtime-mini", "gemini-live-2.5-flash"]
    }
  }
}
```

Then pick **Work gateway / gpt-realtime** in Settings > Voice, or set it in `~/.leeway/desktop.json`:

```json
{
  "voice": {"model": "work-gateway/gpt-realtime", "voice": "marin"}
}
```

Azure OpenAI works the same way, with your deployment of a realtime model listed under its name:

```json
{
  "providers": {
    "azure-openai": {
      "api_base": "https://my-resource.openai.azure.com",
      "api_key_env": "AZURE_OPENAI_API_KEY",
      "models": ["gpt-realtime"]
    }
  }
}
```

### Dropped connections and refusals

When the connection drops, or the provider ends a long session, voice mode connects again on its own: the panel shows
it starting, the new connection carries on from what was said, and the microphone stays open. A reply that was
playing stops. After three tries in a row that fail, the conversation ends with the reason.

When the provider turns down the key, the panel says so and names the provider (for example "Work gateway turned down
the API key: …"); a key from `api_key_command` is asked for again the next time. When it doesn't offer the model, the
panel says which model, so you can pick another in Settings > Voice. Either way, the chat goes back to its text model.

What you type or say to a bot while it is working goes into its conversation at once and the bot reads it before its
next step. A bot's chat has no message queue, whatever **Enter while the agent works** is set to. Each message is saved in the bot's chat as soon as you send it and shows there on its own, whether you typed it in the chat or the side panel or said it in the voice panel.

## Tasks

A bot's tasks are the threads of its chat: what it handed off itself, its routine runs, requests from other bots and
tasks you add. They show in the **Tasks** tab of the chat's side panel, which is always there and comes first. The
chat opens on it however you open it, and it can't be closed.

- **All:** a box at the top starts a task with your words; it runs as a thread of the bot's chat and reports there,
  like the bot's own. Below it, three groups that fold: **Important** (every open task), **Suggested** (the routines
  the bot suggested, with **Start**) and **Resolved** (completed tasks, folded at first). Each task shows
  its title, how long ago it last changed, where it stands (Working, Waiting on you, Ready for review, Blocked, Failed or
  Stopped) and its latest line. Clicking one opens it in a tab beside the list. The filter button shows only the
  tasks in the states you tick, and the search button finds tasks by title. The Board view button next to Search
  switches between this list and columns for Working, Waiting on you, Ready for review, Blocked, Failed, Stopped and Complete.
  Each card opens the same task, and both layouts use the same search and filter. The board is a view, not another
  task workflow: cards follow the task's live status and aren't moved by dragging. The window remembers each bot's
  layout.
- **Suggested:** the routines the bot suggested in its chat that you haven't added or dismissed, with **Start** and a
  cross to dismiss.
- **Scheduled:** the bot's routines, with **New routine** (see below).

A new task attempt declares its outcome with `task_outcome` before its final report. The requested result, once
verified and delivered, completes the task automatically; the conversation and artifacts remain available even if
unread. An agent cites the actual reply or successful tool-output receipts for its current attempt. Leeway checks that
evidence, the task's execution state, and outstanding permissions/work before it records a completion. This is a
contract about the requested outcome, not a universal formal proof that arbitrary model-generated work is correct.

- **Ready for review** means the person explicitly asked for review, or a finished deliverable needs a decision before
  a consequential next step. A review-only request can be accepted. If further work remains, reply with the decision
  so the task can continue; acceptance doesn't grant permission to run a tool.
- **Waiting on you** is an actual tool permission request or a concrete missing answer, not an unread report.
- **Blocked** includes an outcome that couldn't be verified, an unavailable dependency, or an uncertain external effect.
  A failed or uncertain action isn't automatically retried or marked successful. Reconcile it before repeating it.

A new instruction starts a new attempt; older evidence remains in its task. Existing older tasks without lifecycle
receipts retain their previous behavior rather than being retrospectively marked successful. Completion of a routine
run's task is separate from the schedule's future occurrences.

## Routines

A routine is work a bot does on a schedule, such as "every Monday at 9 AM, sum up what competitors shipped". It is a
[scheduled session](scheduled.md) that belongs to a bot: a title, instructions, when it repeats (times only) and,
for a routine that is for a while only, when it ends.

- **Making one:** **New routine** in the bot's Scheduled view asks for the title and instructions, then when it repeats. The bot can
  also suggest one in its chat with the `suggest_routine` tool: a **Suggested routine** card shows the title, how often
  it repeats, its end if the bot gave one, and the instructions, with **Add** and **Dismiss**. Nothing runs until you press Add. A dismissed card
  folds to one line and stays dismissed. The bot can't add a routine itself.
- **Runs:** each run is a thread of the bot's chat, titled with the routine's name and the date. Nobody is watching it,
  so it does the work and ends with a short report; the report goes to the bot's chat, which tells you what matters.
  Runs follow the bot's permission setting (see Settings). Missed times are skipped, and so are times while the bot
  is paused.
- **Ending:** a routine with an end stops running after it and shows an "ended" tag. Edit it to run it again.
- **Removing:** **Delete** on the routine's page, or ask the bot in its chat ("stop the nightly check"). The bot
  removes it with the `remove_routine` tool, by its name; Leeway asks you to confirm first, unless the bot's
  permission setting is **Always allow**. It removes only its own routines, and its past runs stay in the chat. A bot
  on an SSH host can't remove its routines from there: delete them on this computer.
- **Failures:** after 3 failed runs in a row the routine pauses, and the bot tells you in its chat.
- **Scheduled view:** in the bot's Tasks tab, each routine with how often it repeats and when it runs next. A row opens
  the routine's page, with its runs, **Run now**, **Edit**, **Pause** and **Delete**.
- **Scheduled page:** routines are listed under their bot's name, after the other schedules; the sidebar's Scheduled
  part leaves them out.

## Memory

A bot keeps its own memory in its project's memory folder, `~/.leeway/projects/ID/memory`. Bots share nothing: what a
bot knows about the others is their names and purposes. `MEMORY.md` there is read at the start of every session of the
bot, its chat, threads and routine runs. When you give the bot a rule it saves it and says so; tell it to forget or
correct one and it changes the file.

The bot page's **Memory** tab lists the files, `MEMORY.md` first, beside the open file. **Edit** changes it by hand.

## Library

The bot page's **Library** tab holds the artifacts its chat, threads and routine runs kept, newest first, with a search
and a kind filter, as on a project's Artifacts tab. Each shows which chat or run made it.

## Notifications

A bot can send you a notification with its `notify` tool: a title, a line of detail, a priority and an optional group.
**Urgent** ones go out at once (at most 3 a bot an hour; the rest count as normal), **normal** ones wait for the bot's
digest, and **low** ones only go in the list. The bell on the left rail counts what you haven't read and lists the
last 30 days; opening a bot's chat marks its notifications read. **Settings > Notifications** sets **Digest every**,
**At most per hour** across all bots, and each bot's **All**, **Urgent only** or **Off**.

The desktop app or a `leeway serve` page shows them. With neither open, `leeway scheduler run` (the login service)
shows them itself. A bot on an SSH host keeps its notifications on the host, which never shows them; this computer
picks them up while the host is connected, and what came in while it wasn't goes out as one digest per bot.

## Bots on an SSH host

A bot made on a host runs there, as a project on a host does: its chat, threads, commands, browser, memory, library
and routine runs are the host's, through the host's relay. Leeway makes the bot's own copy on the host, a bot there,
and hands it this computer's settings and model keys (kept in memory there, never written to the host's disk), each
change you make in the bot's Settings, and the other bots' names and purposes. While the host isn't connected the bot
shows "offline" with a dimmed picture, and its chat can't be opened.

Its routines are kept on this computer, as any routine. This computer starts each run and the host carries it out, so
both computers must be on; a run due while the host isn't connected is missed. The host never starts a routine by
itself. (Older versions had a **Keep running when this computer is off** setting that let the host run them alone; it
is gone, and a host clears what it kept for it the next time Leeway connects.)

## Settings

The bot page's **Settings** tab, in sections:

- **Bot:** the name, the picture (a tone for its first letter, or **Choose image**, which makes the image 128 pixels
  square), the purpose and **Primary bot**. Each saves as you leave the field.
- **Runs on:** the computer, home folder and workbench, fixed when the bot was made, and, for a bot on a host, **Keep
  running** (when this computer is off).
- **Permissions:** one setting for the bot's chat, threads and routine runs. **Allow safe, ask otherwise** (the
  default) works as Auto-approve does: it asks only before destructive steps. **Always allow** asks about
  nothing, as Bypass does. A change applies to its open chats and threads at once. The message box of the bot's chat
  and threads shows the setting by these names, and its picker offers only these two, for that one session.
- **Model:** the model its new chats and threads start on, or the default model.

The page's header has **Pause** (then **Resume**) and **Delete** beside **Open chat**, on every tab. A paused bot's
routines don't run (Run now still works), and it shows a "paused" tag and a dimmed picture. Delete asks first and
removes it as the ⋯ menu's Remove does.

## In the CLI

| Command | What it does |
|---------|--------------|
| `leeway bot list` | Every bot: name, id and purpose. |
| `leeway bot show BOT` | One bot, by name or id: purpose, home folder, workbench, model and number of chats. |
| `leeway bot add NAME --purpose TEXT [--folder DIR] [--workbench NAME] [--model PROVIDER/MODEL] [--tone 0-2]` | Make a bot. |
| `leeway bot remove BOT` | Remove a bot and its routines. Its home folder and chats are kept. |
| `leeway schedule add ... --bot BOT` | Make a routine of a bot (the other `schedule` commands work on it too). |

## Files

A bot is an entry in `~/.leeway/projects.json` with `"kind": "bot"`, plus `~/.leeway/projects/ID/bot.json`, which holds
its picture (`{"kind": "letter", "tone": 0}`, or `{"kind": "image", "data": "data:image/png;base64,..."}`), purpose,
`permissions` (`allow_safe` or `always_allow`), `paused` and `primary` (each left out when false), `chat`, the id of its one chat, and `dismissed`, the suggested routines you dismissed. A bot on a host
has an `ssh` folder in `projects.json`, and its copy on the host also has `roster`, the other bots it knows of.
Notifications are kept in `~/.leeway/notifications.json`.
Routines are in `~/.leeway/schedules.json` with `"bot": ID`, on this computer only. Keys a newer Leeway adds to `bot.json` are kept when an older
one saves it.

### Local channels and threads

Open **Channels** directly from the navigation rail (or command palette), independently of the Bots page, to browse named local channels, post messages and reply in threads. Create a channel using the + button in its sidebar; the dialog takes only a name and optional description. Afterwards, **Channel details** lets you manage local bot membership independently. The person is always included. Each channel has a stable ID, chronological history, and its own threads. Replies are saved with their root message ID.

Plain posts and membership changes never wake bots. Type @ in either message composer and select
one or more channel members from autocomplete. Only selected tokens authorize recipients; deleting or
editing a mention removes its authority, and pasted/unselected names remain ordinary text. Select
@channel to explicitly notify the displayed snapshot of active local members; changed membership is
rejected before dispatch. Overlaps are deduplicated. Replies are optional unless the sender checks
**Require response**. An optional recipient can decline by returning the exact NO_CHANNEL_REPLY
convention; it is recorded as no reply, not posted as a bot message. If a required recipient supplies
no reply, fails, or stops, the request shows a status rather than a fabricated response.

Each member has an existing bot task/session, reserved with its stable ID in one durable message
operation before dispatch. Duplicate operations reuse the same identities; uncertain dispatch is
visible and never automatically replayed. The selected bots' normal parent chat reports remain.
Only the explicit channel message and response policy are submitted, not private bot memory or
channel history. The first eligible, genuine result is saved in the task and reconciled once into the
originating thread as an ordinary bot-authored reply. Open the task for full output. Private steering,
transcript edits, subsequent private turns and forks do not publish their content. Do not delete a task
before its result is observed. Legacy single-target records remain readable. Cross-host dispatch,
general bot-authored posts, and automatic task resumption are outside this feature.

### Bot avatars

Choose from 64 illustrated, bundled PNG portraits in New bot or the bot's Settings. These original portraits work offline and use stable names, so the selected picture stays with the bot. Letters, existing icons and personal uploaded images remain available.


### Channel conversation and inbox

Selected inline mentions are conversation events, not automatically created task cards. They are stored in the channel log as durable ordered per-bot receipts. Active local members receive one claimed event at a time, across channels; independent bots can respond concurrently. A worker completion drains the next event; the app's background inbox check also resumes queued (never claimed) events. A claimed or interrupted event with an ambiguous outcome is not replayed automatically. Pending/failed required responses are reported truthfully.

Each interaction is a hidden, one-turn session of the addressed bot, with its configured identity and permission mode and bounded public context from the originating thread. It does not copy the bot's private chat, automatically load private memory or read unrelated threads. Follow-ups can understand earlier public replies without creating a task; this is semantic thread continuity, not a persistent conversation session. The channel description supplies the public discussion purpose. Normal access controls still apply to tools.

A bot should answer naturally when asked or useful, skip unnecessary acknowledgments, and avoid excessive emoji. It may choose explicit silence or one supported emoji reaction if a response is optional; requiring response asks for text. Reactions are individually persisted, scoped to the addressed message, and a required-response failure is never represented as a fabricated answer. The person can toggle a standard reaction as well.

For meaningful work only, the conversation's `channel_task` tool lists, starts or updates actual tasks belonging to that same bot/channel/root thread. New tasks belong to the bot's normal task board and their normal reports go to the bot's chat. Channel interactions do not read private task transcripts; unrelated task IDs are refused. Task reports are not automatically published into the channel; the bot can respond to a later addressed message with scoped status. Legacy explicit channel-task records remain readable and unchanged.

Only local active selected members receive events; ordinary discussion still never wakes a bot, and selected recipients are snapshotted/validated exactly as before.
