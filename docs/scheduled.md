# Scheduled sessions

A scheduled session is a task Leeway runs on its own, again and again: every morning at 9, every weekday at 18:00,
on the 1st of each month, or every 30 minutes. Each run is an ordinary session, so you can open it afterwards, read
what the agent did, and carry on talking to it.

## What a schedule holds

| Field | What it does |
|-------|--------------|
| Name and description | How the schedule shows in the app and in `leeway schedule list`. |
| Instructions | What the agent is asked to do on each run. Leeway adds a short line in front saying which run this is, that nobody is watching, and what its permission mode does. |
| Project | The project the run works in (its folders, workbenches and model). Without one, it runs in your home folder. |
| Model | `provider/model`, or empty for the project's or your default. |
| Repeat | Hourly (every 15 or 30 minutes, or every 1 to 12 hours), daily, weekly on the days you pick, or monthly on a day (a day past the month's end runs on its last day), at a time of day. From the command line a schedule can also have several times a day. |
| Permissions | **Auto-approve** has the model check each tool call against the instructions: safe calls run, and a risky one waits. The run is marked "Needs you" until you allow or decline the call on the schedule's page, then carries on. **Bypass all permissions** runs every tool call. (A session can also ask before every call; a schedule can't, since nobody watches its run.) |

Times are on the computer's own clock, and follow it through daylight-saving changes.

The schedules are kept in `~/.leeway/schedules.json`, with the last 100 runs of each.

## What runs them

Schedules run while something that runs them is open: the desktop app, `leeway serve`, or `leeway scheduler run`.
They share the file, so only one of them starts a given run. To have schedules run when the app is closed,
`leeway scheduler install` sets up `leeway scheduler run` to start when you log in (a systemd user service on Linux,
a launch agent on macOS, a logon task on Windows); `leeway scheduler uninstall` takes it away again.

Times are not made up later. When nothing was running schedules at a run's time, that time is skipped and shows in
the runs as missed; a run up to 10 minutes late still counts as on time. So keep Leeway open, or install the
scheduler, for runs you rely on.

A run that is still going when its next time comes is not started twice: the next time is marked skipped.
If whatever ran it closes partway, the run is marked as stopped once a scheduler notices, a few minutes later.

## In the app

The rail's **Scheduled** button opens the list of schedules, with each one's next run, and a note when nothing is
running them. From there you can make, edit, pause, resume, run now or remove a schedule, and stop a run that is going.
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
leeway schedule run nightly        # runs it now and waits
leeway schedule pause nightly
leeway schedule remove nightly
```

`--every` takes `30m`, `2h`, `day`, `weekdays`, `weekends`, days such as `mon,thu`, or `month:15`.
See `leeway schedule --help` for every option.
