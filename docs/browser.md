# Browser

In a project's chat, the agent and you can use a web browser. Pages open in Chrome (the one on your computer, or one
Leeway downloads), run without a window, and show live in a **Browser** tab in the side panel. The agent can also
browse in [your own Chrome](#your-own-chrome), with your sign-ins, through Leeway's extension. Open one with **+ > New browser tab**, or with the globe on the
panel's right edge. Ctrl+Shift+B (Cmd+Shift+B on a Mac) shows the last browser tab, or opens one when there is none, and
pressed on a browser tab hides the panel. The agent's browser tools open tabs too, and those join the panel's bar. Chats with no project have
no browser for now.

The tab has back, forward, reload and an address bar. Your clicks, scrolling, typing and paste go to the page. Tabs
belong to their chat and outlive the panel tab that shows them; the page streams only while its tab is shown.

## Turning it off

**Settings > Browser > Use the browser** is on unless you turn it off. Off, the agent has no browser tools, the side
panel offers no browser tab (and Ctrl+Shift+B says it is off), open tabs and Chrome close, and no Chrome is downloaded;
the rest of the pane hides. Chats already running lose the tools at their next request, and a call the model still
makes is refused. The switch, with the site list, JavaScript and profile settings, applies to projects on SSH hosts too
(the app hands them its settings); only the Chrome pick stays each computer's own.

## Who has the tab

While the agent works in a tab, a strip under the address bar reads **Leeway is using this tab** with what it is doing,
and the element it acts on is outlined on the page. Press **Take control**, or click or type in the page, and the strip
reads **You have control**: the agent's next action in that tab waits (up to 15 minutes, or until you stop the turn)
until you press **Hand back**. Taking control partway through an action (typing a long text, say) stops it there; the
agent hears what was done and that you took over, once you hand back. A card asking to allow a browser action waits
until you hand back too.

A confirm or prompt a page shows waits in a bar above the page, for you (OK, Cancel) or the agent (`browser_dialog`) to
answer. Alerts are read and closed by themselves, and leaving a page goes ahead.

## In a window

Some sites need a real window: passkeys, security keys, and checks that won't pass without one. The tab's **⋯** menu
has **Open in a window**: that profile's Chrome starts again with a window of its own, and its tabs move to it at the
pages they showed, signed in as before (with `leeway serve`, the window opens on the computer that runs it). The panel
keeps showing them. **Back to the panel** (same menu), or closing the window, puts them back without one.

## Files

**Downloads.** A file a page downloads goes to the chat's own folder, `downloads/` inside the chat's session folder
(a name already there gets a number). Each download can be up to 200 MB; a bigger one is stopped. You see "Downloaded
name" when one is done; the agent hears of it with the tool that started it, and `browser_downloads` lists them and
copies one into the project. Downloads pass the site list like everything else a page loads.

**Uploads.** A page's file picker never opens out of sight: Leeway catches it. When you press something in the page that
asks for files, the desktop app's own file picker opens, and what you pick goes to the page (in `leeway serve`, the
page's picker closes empty). The agent uploads with `browser_upload`, which takes files only from the project's
folder and the chat's downloads.

## Chrome

**Settings > Browser > Chrome** picks which Chrome the browser runs:

- **Your Chrome**: the Chrome you use every day, through Leeway's extension (see [Your own Chrome](#your-own-chrome)).
- **This computer**: the Google Chrome or Chromium already installed. Nothing is downloaded.
- **Download**: [Chrome for Testing](https://googlechromelabs.github.io/chrome-for-testing/), Google's build of
  Chrome for automation, downloaded in the background (about 150 MB) into `~/.leeway/browsers/chrome/`. Leeway checks
  once a day for a newer Stable build. A new version is used from the next tab; the last two versions are kept.
  Downloads come only from `storage.googleapis.com` and are checked against the CRC32C checksum Google's storage sends
  with them. A tab opened before the download is done shows its progress.

Beside the switch is the Chrome in use: its version, the download's progress, or a **Download** button while it isn't
downloaded. The pick is saved as `"chrome": "extension"`, `"system"` or `"download"` under `browser` in `~/.leeway/config.json`. Until
you pick, the switch shows what the browser runs anyway: the Chrome on this computer when it can use it, else a
download.

Leeway looks for an installed Chrome here, and takes the first it can use:

| System | Where |
| --- | --- |
| macOS | `Google Chrome.app`, then `Chromium.app`, in `/Applications` or `~/Applications` |
| Windows | the path Windows registers for `chrome.exe`, then `Google\Chrome\Application\chrome.exe` under Program Files, Program Files (x86) and your local app data, then Chromium there |
| Linux | `/opt/google/chrome/chrome`, `google-chrome-stable`, `google-chrome`, `chromium` and `chromium-browser` in `/usr/bin` and on your `PATH` |

It reads the version without opening a window (the app's `Info.plist` on macOS, the version folder beside `chrome.exe`
on Windows, `--version` on Linux). A Chrome older than 120, or Ubuntu's Snap Chromium (which can't open a folder under
`~/.leeway`), is shown in Settings with the reason and not used. When the Chrome on this computer can't be used, a
Chrome Leeway downloaded earlier stands in; with none, the browser says why and points to Settings.

With **This computer** or **Download**, your own Chrome profile is never used. Whichever of the two runs, each Leeway
profile is a folder of its own in `~/.leeway/browsers/profiles/`, passed to Chrome as `--user-data-dir`, so your
Chrome's sign-ins, history and open windows are left alone, and a Chrome you have open keeps running beside it.

A project on an SSH host runs the agent's browser on the host, with the same default: the host's own Chrome when it can,
else one Leeway downloaded there, else it downloads one there, unless the host's own `config.json` names a pick.

`LEEWAY_CHROME=/path/to/chrome` runs another Chrome instead of either (for tests); `LEEWAY_BROWSER_NO_DOWNLOAD=1` turns
the background download off.

On Linux, Leeway runs a downloaded Chrome once to check it starts, and if a library is missing, the error names the
package to install (for example `libnss3`).

Leeway talks to Chrome over the [Chrome DevTools Protocol](https://chromedevtools.github.io/devtools-protocol/): on a
pipe on Linux and macOS, on a local port on Windows. Each profile runs one Chrome, closed after ten minutes with no
tabs and when the app quits.

## Your own Chrome

With **Your Chrome** picked, the agent browses in the Chrome you use every day: its tabs open there, signed in to the
sites you're signed in to, and sites that turn away a browser run by a program see your Chrome as it is. The agent's
tools, the side panel's live picture, the site list, downloads and uploads work as they do in Leeway's own Chrome.

**Setting it up.** Pick **Your Chrome** in Settings > Browser > Chrome (or run `leeway browser extension`). Leeway
writes its extension to `~/.leeway/chrome-extension/` and registers itself with Chrome so the extension can reach it.
Then, in Chrome:

1. Open `chrome://extensions` and turn on **Developer mode** (top right).
2. Press **Load unpacked** and pick `~/.leeway/chrome-extension` (Settings shows the full path, with a button to copy it).
3. To let the agent upload files into pages, open the extension's **Details** and turn on **Allow access to file
   URLs**.

Settings reads **Connected** once Chrome has the extension running; `leeway browser` says the same. Chrome 125 or later
is needed. Chromium, Microsoft Edge and Brave work the same way, when they're installed before you pick Your Chrome.

**Using it.** The agent's tabs open in your last-used Chrome window, in a tab group named **Leeway**, and Chrome shows
a bar saying Leeway is debugging the browser while the agent drives them. The agent sees and acts only in the tabs it
opened and the ones those open (a link to a new window, a popup); your other tabs stay out of its reach. Pressing
**Cancel** on Chrome's bar, or closing one of the agent's tabs, takes that tab from the agent. A tab's **⋯** menu has
**Show in Chrome**, which brings it to the front there. When the chat is done with them, or Leeway quits, the tabs stay
open in Chrome and Leeway stops driving them.

Every project's chats share your Chrome's sign-ins, so **Profiles** and **Clear** don't apply to it. A file a page
downloads saves where your Chrome saves files, and the chat's `downloads/` gets a copy.

With the extension not connected (Chrome closed, or the extension off), the browser says so and points to Settings;
pick **This computer** or **Download** there to go back to Leeway's own Chrome. A project on an SSH host keeps using a
Chrome on the host.

**How it connects.** Chrome starts the Leeway program as the extension's
[native messaging host](https://developer.chrome.com/docs/extensions/develop/concepts/native-messaging) (named
`dev.leeway.chrome`, registered for the extension's id only). That program listens on a loopback port, written with a
token in `~/.leeway/run/chrome-extension.json`, readable by you only; the desktop app and `leeway` in a terminal each
connect there with the token. The extension drives its tabs with Chrome's
[`chrome.debugger`](https://developer.chrome.com/docs/extensions/reference/api/debugger), which speaks the same
DevTools Protocol Leeway uses with its own Chrome. The registration names the Leeway program that set it up; after
moving Leeway, open Settings > Browser (or run `leeway browser extension`) to register it again. After updating Leeway,
press the extension's reload button in `chrome://extensions` to run its new version.

## Sites

**Settings > Browser > Sites** is either:

- **Allow all except blocked**: every site opens except those on the blocked list, or
- **Block all except allowed**: only sites on the allowed list open.

A site is written as `example.com` (the site and its subdomains), `*.example.com` (subdomains only), `example.com/docs`
(that path and below) or `localhost:3000` (one port). The list is enforced inside Chrome, so it covers links, redirects,
popups, frames and everything a page loads, not only addresses typed in the bar. A blocked page shows in the tab, and the
agent is told the site is blocked.

Always:

- `localhost` and `127.0.0.1` open (dev servers, and remote ports forwarded over SSH).
- Cloud metadata addresses (`169.254.169.254`, `metadata.google.internal`) are blocked.
- Addresses on the local network (`192.168.*`, `10.*` and the like, also when a name resolves to one) are blocked
  unless **Allow local network** is on, or, with **Block all except allowed**, the address is on the allowed list.
- `file:` pages open only inside the chat's folder; `chrome:` and other browser pages don't open.

## Profiles

**Settings > Browser > Profiles**: **One per project** (the default) gives each project its own cookies, sign-ins and
cache, in `~/.leeway/browsers/profiles/`; **One for everything** shares one profile across projects. Chrome's password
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
| `browser_snapshot` | The page as an outline of headings, text, links, buttons and fields, from Chrome's accessibility tree. Links, buttons and fields carry refs (`e1`, `e2`…). |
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
confirm or prompt), `browser_window` (open in a window, back to the panel, or show in your own Chrome), `browser_choose_files` (the person's files
for a page's picker; the desktop app only), `browser_data` and `browser_clear` (a project's browser data, or the shared
profile's), `browser_download` (Download) and `browser_extension` (set up Your Chrome, and read whether it's
connected). Changes arrive as `browser_tab`, `browser_closed`, `browser_frame`,
`browser_download` (a file a page downloaded) and `browser_install` events.
