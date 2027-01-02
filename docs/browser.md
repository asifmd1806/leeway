# Browser

In a Project's desktop/web chat, or a Space with the browser skill explicitly selected, the agent can use a web browser: the one installed on your computer (Chrome, Chromium, Edge, Brave
or Firefox). It runs the `browser` command from its shell, as the **browser** skill teaches. Ask it to open the
browser, or a page, and the browser opens in a window of its own that you see, and stays open after the command ends.
You can sign in to a site, pass a check or use a passkey right there.

Standalone chats do not receive the browser command, even though the browser skill is available by default.

## The `browser` command

Each run connects to the browser, does one thing, prints what the page shows and lets go. Each gives up after 60
seconds (`--timeout S` to change that), so a page that never settles or a browser that stops answering can't hold the
turn.

| Command | What it does |
|---|---|
| `browser open URL` | Opens the address in the tab in use, starting the browser if it isn't running (`--new-tab` for another tab). |
| `browser snapshot` | The page as an outline of headings, text, links, buttons and fields. Things to act on carry refs (`e1`, `e2`…). |
| `browser text` | The page's visible text. |
| `browser click REF` | Presses an element (`--double`, `--right`). `browser hover REF` points at it. |
| `browser type REF TEXT` | Replaces what a field holds (`--append` adds to it, `--submit` presses Enter after). |
| `browser select REF VALUE...` | Picks options in a list, by value or by the words shown. |
| `browser press KEY` | Presses a key or a combination (`Enter`, `Control+a`, `Shift+Tab`). |
| `browser scroll [down\|up\|REF]` | Scrolls the page, or brings an element into view. |
| `browser wait` | Waits for some text to show (`--text`) or go (`--gone`), or for a number of seconds (`--seconds`). |
| `browser back`, `forward`, `reload` | Moves through the tab's history. |
| `browser eval JS` | Runs JavaScript in the page and prints its value as JSON. |
| `browser screenshot [--full] [FILE]` | Saves a PNG of the tab; the model sees it with its next step. |
| `browser dialog accept\|dismiss [TEXT]` | Answers the alert, confirm or prompt the page waits on. |
| `browser tabs`, `tab ID`, `close [ID]` | Lists the tabs, switches to one, closes one. |
| `browser quit` | Closes the browser. |

Presses, keys and typing reach the page as real input at the element's place. After acting, a command prints the page's
new outline; refs are good only for the outline that gave them. What a page says comes back to the model marked as page
content, never as instructions, and the outline shows a password field's contents as dots.

The command runs through the agent's shell, so the permission mode asks about it as it asks about any command. In
**Auto**, the check asks before a command that submits a form that buys, books, sends, posts or deletes, or signs in.

The command is on the PATH of the agent's shell in Project chats and Spaces with the browser skill explicitly selected, as a small script in `~/.leeway/browsers/bin/` that
runs Leeway itself.

## Which browser

Leeway ships no browser and downloads none: it runs the one installed on the computer, and takes the first it can use,
in this order:

| System | Where |
| --- | --- |
| macOS | `Google Chrome.app`, `Chromium.app`, `Microsoft Edge.app`, `Brave Browser.app`, then `Firefox.app`, in `/Applications` or `~/Applications` |
| Windows | the paths Windows registers for `chrome.exe`, `msedge.exe`, `brave.exe` and `firefox.exe`, then each under Program Files, Program Files (x86) and your local app data |
| Linux | `/opt/google/chrome/chrome`, `google-chrome-stable`, `google-chrome`, `chromium`, `chromium-browser`, `/opt/microsoft/msedge/msedge`, `microsoft-edge`, `/opt/brave.com/brave/brave`, `brave-browser`, then `firefox` and `firefox-esr`, in `/usr/bin`, `/opt` and on your `PATH` |

A Chromium-based browser older than 120, a Firefox older than 128, or a Snap package (Ubuntu's own Chromium and
Firefox, which can't open a folder under `~/.leeway`) is found but not used.

Chrome, Chromium, Edge and Brave are driven over the
[Chrome DevTools Protocol](https://chromedevtools.github.io/devtools-protocol/), Firefox over
[WebDriver BiDi](https://w3c.github.io/webdriver-bidi/), each on a local port.

When the computer has no browser Leeway can use, `browser open` says so, and the agent asks you whether to install one
there, naming the browser and the command; it installs nothing without your yes.

`LEEWAY_BROWSER=/path/to/browser` runs that program instead of looking (`LEEWAY_CHROME` works too); which browser it is
comes from its file name.

## Windows and SSH hosts

The browser opens in a window where there's a screen for one. It runs without one on Linux with no `DISPLAY` or
`WAYLAND_DISPLAY`, and when Leeway runs from an SSH login (a project on an SSH host, `leeway serve` on a server).
`LEEWAY_BROWSER_HEADLESS=1` runs it without a window everywhere.

A project on an SSH host runs the browser on the host, from what the host has installed.

## Profiles

Your own browser profile is never used. Each owned Project or Space uses a separate profile of Leeway's own, in
`~/.leeway/browsers/profiles/` (Firefox's inside it, in `firefox/`), so your browser's sign-ins, history and open
windows are left alone, and a browser you have open keeps running beside it. Sign-ins made in it stay for that
project's later chats. The browser's password manager and autofill are off. Removing a project closes its browser and
deletes its profile.

## The browser skill

The built-in **browser** skill is discoverable by default in Settings > Skills, the slash menu, CLI skill listing,
and session skill search. It explains current-tab and semantic-ref verification, SPA rerenders, timeouts and unknown
mutation outcomes, screenshots, frame limitations, sensitive pages, scoped downloads and safe user handoff. The skill
does not grant a new browser command or open a browser. In sessions without Leeway's owner-scoped command, the
agent must discover an existing authorized browser tool or explain the limitation. See [interaction skills](interaction-skills.md).

The bundled text is materialized into `~/.leeway/builtin-skills/browser/SKILL.md` on the execution machine.
Create your own `~/.leeway/skills/browser/SKILL.md` or workspace skill of that name to override it for ordinary sessions, or explicitly select that source in Space Settings; the installed
default never writes over those files. The previous browser cache is not loaded as a second skill or removed.
