# Scheduled sessions

A scheduled session is a task Leeway runs on its own, again and again: every hour at :15, every morning at 9, every
weekday at 18:00, or on the 1st and 15th of each month. Each run is an ordinary session, so you can open it afterwards, read
what the agent did, and carry on talking to it.

## What a schedule holds

| Field | What it does |
|-------|--------------|
| Title and description | How the schedule shows in the app and in `leeway schedule list`. |
| Instructions | What the agent is asked to do on each run. Leeway adds a short line in front saying which run this is, that nobody is watching, and what its permission mode does. |
| Project | The project the run works in (its folders, workbench and model). Without one, it runs in your home folder, with no workbench. |
| Model | `provider/model`, or Default for the model in Settings. |
| Repeat | Hourly at a minute past the hour, daily at a time, weekly on the days you pick at a time, or monthly on the dates you pick at a time (a date past the month's end runs on its last day). From the command line a schedule can also have several times a day, or run every so many minutes. |
| Permissions | **Auto-approve** runs everything but destructive steps (deleting, discarding or wiping something, or a step that can't be taken back), which wait. The run is marked "Needs you" until you allow or decline the call on the schedule's page, then carries on. **Approve all** runs every tool call. (A session can also ask before every call; a schedule can't, since nobody watches its run.) |

Times are on the computer's own clock, and follow it through daylight-saving changes.

The schedules are kept in `~/.leeway/schedules.json`, with the last 100 runs of each.
Older run rows rolling off this list do not delete the run's conversation or a routine task's outcome receipt. A
verified completed routine task stays resolved independently of the schedule history; completing it does not stop
future scheduled occurrences.

A schedule can also belong to a bot, as one of its [routines](bots.md#routines): it runs in the bot, as a thread of
its chat, and reports there.

## What runs them

Schedules run while something that runs them is running: Leeway's daemon (which the desktop app starts, which keeps
running after you quit the app, and which starts when you log in while **Settings > Session > Start at login** is on,
see [Quitting the app](desktop.md#quitting-the-app)), `leeway serve`, or `leeway scheduler run`. They share the file,
so only one of them starts a given run. Without the desktop app, `leeway scheduler install` sets up
`leeway scheduler run` to start when you log in (a systemd user service on Linux, a launch agent on macOS, a logon task
on Windows); `leeway scheduler uninstall` takes it away again.

Times are not made up later. When nothing was running schedules at a run's time (the computer was off, or asleep),
that time is skipped and shows in the runs as missed; a run up to 10 minutes late still counts as on time.

A schedule in a project on an [SSH host](hosts.md) runs there, started from this computer: both have to be on at
its time, and a run due while the host isn't connected shows as missed. Once started, a run keeps going there if the
connection drops, and shows its result when the host connects again.

A run that is still going when its next time comes is not started twice: the next time is marked skipped.
If whatever ran it closes partway, the run is marked as stopped once a scheduler notices, a few minutes later.

## In the app

The rail's **Scheduled** button opens the list of schedules, with each one's next run, and a note when nothing is
running them. From there you can make, edit, pause, resume, run now or remove a schedule, and stop a run that is going.
Making or editing one takes two steps: the task (title, description, instructions, project, model and permissions),
then the cadence, with the next few run times shown as you pick. **Ends** on the cadence step is **Never** or **On** a
date and time: nothing runs after it, and the schedule shows as ended. Edit it to set a later end, or Never, and it
runs again.
**Recommend schedule** asks the model for one schedule drawn from your recent chats (the last 12 you started, not
scheduled runs, threads or bots' chats), leaving out what an existing schedule already covers. It opens in the same
dialog, filled in, and nothing is made until you press **Create schedule**. The call goes to the cheapest selected model
when it is cheaper than the one new sessions use, else to that one. Chats in projects on SSH hosts aren't read yet.
A schedule's page lists its runs, with Allow and Decline on a run that is waiting for you; click a finished run to
open its session. In the sidebar, the **Scheduled** group holds each
schedule's run sessions, apart from project chats.

## From the command line

```
leeway schedule add --name nightly --instructions "Run the tests and summarise failures" \
  --project app --every day --at 02:00 --permissions auto
leeway schedule list
leeway schedule show nightly
leeway schedule edit nightly --every weekdays --at 09:00,17:00
leeway schedule edit nightly --ends 2027-01-31T18:00   # --ends "" takes the end away
leeway schedule run nightly        # runs it now and waits
leeway schedule pause nightly
leeway schedule remove nightly
```

`--every` takes `hour` (with `--at :15` for the minute past the hour), `day`, `weekdays`, `weekends`, days such as
`mon,thu`, dates of the month such as `month:1,15`, or an interval such as `30m` or `2h`.
See `leeway schedule --help` for every option.
