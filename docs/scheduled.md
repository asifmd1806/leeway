# Scheduled sessions

A scheduled session is a task Leeway runs on its own, again and again: every morning at 9, every weekday at 18:00,
on the 1st of each month, or every 30 minutes. Each run is an ordinary session, so you can open it afterwards, read
what the agent did, and carry on talking to it.

## What a schedule holds

| Field | What it does |
|-------|--------------|
| Name and description | How the schedule shows in the app and in `leeway schedule list`. |
| Instructions | What the agent is asked to do on each run. Leeway adds a short line in front saying which run this is, that nobody is watching, and what the permission set allows. |
| Project or folder | Where the run works: a project from the app (its folders, workbenches and model), or a plain folder. |
| Model | `provider/model`, or empty for the project's or your default. |
| Repeat | Every N minutes or hours (5 minutes at least), daily, weekdays, chosen days of the week, or a day of the month (a day past the month's end runs on its last day). Daily, weekly and monthly schedules can have several times a day. |
| Time zone | An IANA name such as `Asia/Kolkata`. New schedules use the computer's own zone. Times follow the zone's clock through daylight-saving changes. |
| Permission set | **Every tool** runs without asking; **Only these** allows the tools you tick and, for the shell, only commands that start with the words you list; **No tools** lets the agent only reply. A run can also stop at a cost limit and a number of model calls. Nobody is there to answer, so a tool that isn't allowed is refused and the agent is told why. |
| Missed runs | What happens when Leeway wasn't running at a run's time: **Run once** catches up with a single run (however many were missed), **Skip** waits for the next time. A run up to 10 minutes late still counts as on time. |

The schedules are kept in `~/.leeway/schedules.json`, with the last 100 runs of each.

## What runs them

Schedules run while something that runs them is open: the desktop app, `leeway serve`, or `leeway scheduler run`.
They share the file, so only one of them starts a given run. To have schedules run when the app is closed,
`leeway scheduler install` sets up `leeway scheduler run` to start when you log in (a systemd user service on Linux,
a launch agent on macOS, a logon task on Windows); `leeway scheduler uninstall` takes it away again.

A run that is still going when its next time comes is not started twice: the next time is marked skipped.
If whatever ran it closes partway, the run is marked as stopped once a scheduler notices, a few minutes later.

## In the app

The rail's **Scheduled** button opens the list of schedules, with each one's next run, and a note when nothing is
running them. From there you can make, edit, pause, resume, run now or remove a schedule, and stop a run that is going.
A schedule's page lists its runs; click one to open its session. In the sidebar, the **Scheduled** group holds each
schedule's run sessions, apart from project chats.

## From the command line

```
leeway schedule add --name nightly --instructions "Run the tests and summarise failures" \
  --folder ~/code/app --every day --at 02:00 --permissions allow --allow bash --allow-command "cargo test"
leeway schedule list
leeway schedule show nightly
leeway schedule edit nightly --every weekdays --at 09:00,17:00
leeway schedule run nightly        # runs it now and waits
leeway schedule pause nightly
leeway schedule remove nightly
```

`--every` takes `30m`, `2h`, `day`, `weekdays`, `weekends`, days such as `mon,thu`, or `month:15`.
See `leeway schedule --help` for every option.
