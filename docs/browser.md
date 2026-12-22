# Browser

In a project's chat, the agent and you can use a web browser. Pages open in the browser installed on your computer
(Chrome, Chromium, Edge, Brave or Firefox), in a window of its own, and show live in a **Browser** tab in the side panel. Open one with **+ > New browser tab**, or with the globe on the
panel's right edge. Ctrl+Shift+B (Cmd+Shift+B on a Mac) shows the last browser tab, or opens one when there is none, and
pressed on a browser tab hides the panel. The agent's browser tools open tabs too, and those join the panel's bar. Chats with no project have
no browser for now.

The tab has back, forward, reload and an address bar. Your clicks, scrolling, typing and paste go to the page. Tabs
belong to their chat and outlive the panel tab that shows them; the page streams only while its tab is shown.

## Turning it off

**Settings > Browser > Use the browser** is on unless you turn it off. Off, the agent has no browser tools, the side
panel offers no browser tab (and Ctrl+Shift+B says it is off), and open tabs and the browser close; the rest of the
pane hides. Chats already running lose the tools and the browser skill at their next request, and a call the model
still makes is refused. The switch, with the site list, JavaScript and profile settings, applies to projects on SSH
hosts too (the app hands them its settings).

## Who has the tab

While the agent works in a tab, a strip under the address bar reads **Leeway is using this tab** with what it is doing,
and the element it acts on is outlined on the page. Press **Take control**, or click or type in the page, and the strip
reads **You have control**: the agent's next action in that tab waits (up to 90 seconds, or until you stop the turn)
until you press **Hand back**. Taking control partway through an action (typing a long text, say) stops it there; the
agent hears what was done and that you took over, once you hand back. A card asking to allow a browser action waits
until you hand back too.

A confirm or prompt a page shows waits in a bar above the page, for you (OK, Cancel) or the agent (`browser_dialog`) to
answer. Alerts are read and closed by themselves, and leaving a page goes ahead.

## In a window

The browser opens in a normal window of its own, beside the side panel's live picture of the same tabs, so sites see an
ordinary browser and you can sign in to a site, pass a check or use a passkey right there. The sign-in stays in that
profile for later chats (see [Profiles](#profiles)).

The tab's **⋯** menu has **Back to the panel**: that profile's browser starts again without a window, and its tabs move
there at the pages they showed, signed in as before. Closing the browser's window does the same. **Open in a window**
(same menu) brings the window back, and the next time the profile's browser starts, it opens in a window again.

Where there's no screen for a window, the browser runs without one: on Linux with no `DISPLAY` or `WAYLAND_DISPLAY`, and when
Leeway runs from an SSH login (a project on an SSH host, `leeway serve` on a server). `LEEWAY_BROWSER_HEADLESS=1` runs it
without a window everywhere.

## Files

**Downloads.** A file a page downloads goes to the chat's own folder, `downloads/` inside the chat's session folder
(a name already there gets a number). Each download can be up to 200 MB; a bigger one is stopped. You see "Downloaded
name" when one is done; the agent hears of it with the tool that started it, and `browser_downloads` lists them and
copies one into the project. Downloads pass the site list like everything else a page loads.

**Uploads.** A page's file picker never opens out of sight: Leeway catches it. When you press something in the page that
asks for files, the desktop app's own file picker opens, and what you pick goes to the page (in `leeway serve`, the
page's picker closes empty). The agent uploads with `browser_upload`, which takes files only from the project's
folder and the chat's downloads.

## Which browser

Leeway ships no browser and downloads none: it runs the one installed on the computer, and takes the first it can use,
in this order:

| System | Where |
| --- | --- |
| macOS | `Google Chrome.app`, `Chromium.app`, `Microsoft Edge.app`, `Brave Browser.app`, then `Firefox.app`, in `/Applications` or `~/Applications` |
| Windows | the paths Windows registers for `chrome.exe`, `msedge.exe`, `brave.exe` and `firefox.exe`, then each under Program Files, Program Files (x86) and your local app data |
| Linux | `/opt/google/chrome/chrome`, `google-chrome-stable`, `google-chrome`, `chromium`, `chromium-browser`, `/opt/microsoft/msedge/msedge`, `microsoft-edge`, `/opt/brave.com/brave/brave`, `brave-browser`, then `firefox` and `firefox-esr`, in `/usr/bin`, `/opt` and on your `PATH` |

It reads the version without opening a window (the app's `Info.plist` on macOS, the version folder beside the program,
or Firefox's `application.ini`, on Windows, `--version` on Linux). A Chromium-based browser older than 120, a Firefox
older than 128, or a Snap package (Ubuntu's own Chromium and Firefox, which can't open a folder under `~/.leeway`) is
found but not used.

Chrome, Chromium, Edge and Brave are driven over the
[Chrome DevTools Protocol](https://chromedevtools.github.io/devtools-protocol/), on a pipe on Linux and macOS and on a
local port on Windows. Firefox is driven over [WebDriver BiDi](https://w3c.github.io/webdriver-bidi/), on a local port
that takes one session, Leeway's. The agent's tools, the side panel and the site list work the same in either, with two
gaps in Firefox: `browser_emulate` can't switch a page between light and dark, and `browser_network` gives no response
bodies.

When the computer has no browser Leeway can use, opening a tab says so, and the agent asks you whether to install one
there, naming the browser and the command; it installs nothing without your yes. The browser skill (below) tells it how.

Your own browser profile is never used. Whichever browser runs, each Leeway profile is a folder of its own in
`~/.leeway/browsers/profiles/` (Firefox's inside it, in `firefox/`), so your browser's sign-ins, history and open windows
are left alone, and a browser you have open keeps running beside it.

A project on an SSH host runs the agent's browser on the host, without a window, from what the host has installed.

`LEEWAY_BROWSER=/path/to/browser` runs that program instead of looking (`LEEWAY_CHROME` works too); which browser it is
comes from its file name.

Each profile runs one browser, closed after ten minutes with no tabs, and when the app quits once no turn is running.

## The browser skill

In a project's chat, while the browser is on, the agent has the **browser** skill. It says how to open and work in
pages with the tools, how to see which browsers a computer has (this one, or an SSH host), and what to do when there's
none: tell you, ask whether to install one with the exact command for that system, install only on your yes, and hand
you the command to run yourself when it needs a password. The skill ships with Leeway and is written to
`~/.leeway/browsers/skills/browser/SKILL.md` for the agent to read.

## Sites

**Settings > Browser > Sites** is either:

- **Allow all except blocked**: every site opens except those on the blocked list, or
- **Block all except allowed**: only sites on the allowed list open.

A site is written as `example.com` (the site and its subdomains), `*.example.com` (subdomains only), `example.com/docs`
(that path and below) or `localhost:3000` (one port). The list is enforced inside the browser, so it covers links, redirects,
popups, frames and everything a page loads, not only addresses typed in the bar. A blocked page shows in the tab, and the
agent is told the site is blocked.

Always:

- `localhost` and `127.0.0.1` open (dev servers, and remote ports forwarded over SSH).
- Cloud metadata addresses (`169.254.169.254`, `metadata.google.internal`) are blocked.
- Addresses on the local network (`192.168.*`, `10.*` and the like, also when a name resolves to one) are blocked
  unless **Allow local network** is on, or, with **Block all except allowed**, the address is on the allowed list.
- `file:` pages open only inside the chat's folder; `chrome:`, `about:` (but a blank page) and other browser pages
  don't open.

## Profiles

**Settings > Browser > Profiles**: **One per project** (the default) gives each project its own cookies, sign-ins and
cache, in `~/.leeway/browsers/profiles/`; **One for everything** shares one profile across projects. The browser's password
manager and autofill are off in every profile. Sign-ins made in a tab stay for that profile's later chats.

**Clearing.** A project's page shows its **Browser data** in Details: the profile's size and **Clear**, which closes the
project's browser tabs, then deletes the profile, signing it out of every site and emptying its cookies, storage and
cache. The next tab starts a fresh profile. With **One for everything**, the row reads Shared, and the size and **Clear
browser data** are in **Settings > Browser > Profiles**. Switching between the two keeps the other's data until it is
cleared. Removing a project deletes its profile.

## JavaScript

**Settings > Browser > JavaScript**: **Agent can run JavaScript in pages** (on by default) allows `browser_eval`. Pages'
own scripts run either way.

## Agent tools

In a project's chat the agent has:

| Tool | What it does |
|---|---|
| `browser_navigate` | Opens an address in the current tab (a new tab when there is none, or with `new_tab`), waits for it to load, and returns its outline. |
| `browser_back`, `browser_forward`, `browser_reload` | Moves through the tab's history, then returns the outline. |
| `browser_snapshot` | The page as an outline of headings, text, links, buttons and fields, from the browser's accessibility tree (in Firefox, from the page's elements and their ARIA roles). Links, buttons and fields carry refs (`e1`, `e2`…). |
| `browser_text` | The page's visible text. |
| `browser_wait` | Waits for some text to show on the page, or for a number of seconds. |
| `browser_tabs` | Lists the chat's tabs, or picks, opens or closes one. |
| `browser_click` | Presses an element by its ref (double-click, right-click and held keys too). |
| `browser_hover` | Points at an element without pressing it. |
| `browser_drag` | Drags one element onto another. |
| `browser_type` | Types into a field: replaces what it holds, or types key by key with `slowly`; `submit` presses Enter after. |
| `browser_fill_form` | Fills several fields at once: text, ticks and list picks. Doesn't send the form. |
| `browser_select` | Picks options in a list by value or by the words shown. |
| `browser_press_key` | Presses a key or a combination (`Enter`, `Control+a`, `Shift+Tab`). |
| `browser_scroll` | Scrolls the page, or brings an element into view, and says how far down the page is. |
| `browser_dialog` | Answers the confirm or prompt a page waits on. |
| `browser_upload` | Uploads files into a file field, or into the picker a button opens. Files come from the project's folder or the chat's downloads. Doesn't send the form. |
| `browser_downloads` | Lists the chat's downloads, or copies one into the project (`save`). |
| `browser_eval` | Runs JavaScript in the page, given an expression or a function (handed the element, with a ref). |
| `browser_emulate` | Gives the page a phone's or a tablet's size (or one of its own), or a light or dark color scheme. |
| `browser_screenshot` | A picture of what the tab shows, the whole page or one element, shown to the model with its next call. |
| `browser_console` | What the tab's pages wrote to the console (only errors and warnings with `problems`). |
| `browser_network` | The tab's requests, or one in full with its response. Cookies and authorization headers are left out. |

A browser tool that runs past two minutes stops, and the agent hears that it timed out (a browser that stopped answering, or a page that never settles, can't hold the turn).

Presses, keys and typing reach the page as real input at the element's place, so the page can't tell them from yours.
After acting, a tool returns the page's new outline; refs are good only for the outline that gave them. What a page says
comes back to the model marked as page content, never as instructions, and the outline shows a password field's
contents as dots.

In the **Auto** mode, calls that only read (the outline, text, waiting, pictures, the console and network lists, listing
tabs, the downloads list) run without the check; the check asks before a call that submits a form that sends, buys, books, posts or
deletes, signs in, or opens a site your request didn't name. When a browser call waits for you, its card says what it
does in words ("Click **Pay $24.00** on localhost:5173?") over a small picture of the page with the element outlined.

## Commands

The window drives tabs with `browser_tabs`, `browser_open`, `browser_adopt` (a new chat's tabs go to the chat once it
has an id), `browser_close`, `browser_go`, `browser_show` and `browser_hide` (start and stop the live picture),
`browser_input` (mouse, keys and text), `browser_control` (take control, hand back), `browser_dialog` (answer a page's
confirm or prompt), `browser_window` (open in a window, back to the panel), `browser_choose_files` (the person's files
for a page's picker; the desktop app only), and `browser_data` and `browser_clear` (a project's browser data, or the
shared profile's). Changes arrive as `browser_tab`, `browser_closed`, `browser_frame` and `browser_download` (a file a page
downloaded) events.
