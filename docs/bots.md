# Bots

A bot is a project with a purpose: one place you talk to for one ongoing job, such as watching competitors or filing
receipts. Each bot has a name, a picture, a purpose, a home folder on this computer, a workbench or none, and a model.
Routines, memory, artifacts, the browser and bots handing work to each other come in later releases.

## In the app

The **Bots** button on the left rail opens the Bots page: a card for each bot with its picture, name, purpose, where it
runs and its workbench, a search box and **New bot**. Bots also show in the sidebar under **Bots**, above the projects,
and the sidebar's + menu and Ctrl+K both have **New bot**. Clicking a bot opens its newest chat, or a new one.

**New bot** asks in three steps:

1. **Bot:** the name, a picture (the name's first letter in one of three tones) and the purpose.
2. **Location:** the computer (this computer only, for now) and the home folder. Left empty, the home folder is
   `~/leeway-bots/<name>`; it is made if it doesn't exist.
3. **Details:** the workbench (fixed once the bot exists, as for any project) and the model, or the default model.

The card's ⋯ menu has **Open chat** and **Remove**. Removing a bot asks first; its home folder and its chats are kept.
Bots don't show on the projects page or in the Projects part of the sidebar.

## In the CLI

| Command | What it does |
|---------|--------------|
| `leeway bot list` | Every bot: name, id and purpose. |
| `leeway bot show BOT` | One bot, by name or id: purpose, home folder, workbench, model and number of chats. |
| `leeway bot add NAME --purpose TEXT [--folder DIR] [--workbench NAME] [--model PROVIDER/MODEL] [--tone 0-2]` | Make a bot. |
| `leeway bot remove BOT` | Remove a bot. Its home folder and chats are kept. |

## Files

A bot is an entry in `~/.leeway/projects.json` with `"kind": "bot"`, plus `~/.leeway/projects/ID/bot.json`, which holds
its picture (`{"kind": "letter", "tone": 0}`) and purpose. Keys a newer Leeway adds to `bot.json` are kept when an older
one saves it.
