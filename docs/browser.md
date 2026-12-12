# Browser

In a project's chat, the agent and you can use a web browser. Pages open in Leeway's own Chrome, run without a window,
and show live in a **Browser** tab in the side panel. Open one with **+ > New browser tab**, or with the globe on the
panel's right edge. The agent's browser tools open tabs too, and those join the panel's bar. Chats with no project have
no browser for now.

The tab has back, forward, reload and an address bar. Your clicks, scrolling, typing and paste go to the page. Tabs
belong to their chat and outlive the panel tab that shows them; the page streams only while its tab is shown.

## Chrome

Leeway runs [Chrome for Testing](https://googlechromelabs.github.io/chrome-for-testing/), Google's build of Chrome
for automation. It isn't bundled: Leeway downloads it in the background on first start (about 150 MB), into
`~/.leeway/browsers/chrome/`, and checks once a day for a newer Stable build. A new version is used from the next tab;
the last two versions are kept. Downloads come only from `storage.googleapis.com` and are checked against the CRC32C
checksum Google's storage sends with them. A tab opened before the download is done shows its progress.

**Settings > Browser > Chrome** picks **Leeway's Chrome** (the default) or **Installed Chrome**, the one installed on
this computer. Either way, the other is the fallback. `LEEWAY_CHROME=/path/to/chrome` overrides both;
`LEEWAY_BROWSER_NO_DOWNLOAD=1` turns the download off.

On Linux, Leeway runs a downloaded Chrome once to check it starts, and if a library is missing, the error names the
package to install (for example `libnss3`).

Leeway talks to Chrome over the [Chrome DevTools Protocol](https://chromedevtools.github.io/devtools-protocol/): on a
pipe on Linux and macOS, on a local port on Windows. Each profile runs one Chrome, closed after ten minutes with no
tabs and when the app quits.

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
manager and autofill are off in every profile.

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

What a page says comes back to the model marked as page content, never as instructions.

## Commands

The window drives tabs with `browser_tabs`, `browser_open`, `browser_adopt` (a new chat's tabs go to the chat once it
has an id), `browser_close`, `browser_go`, `browser_show` and `browser_hide` (start and stop the live picture),
`browser_input` (mouse, keys and text) and `browser_download` (Download now). Changes arrive as `browser_tab`,
`browser_closed`, `browser_frame` and `browser_install` events.
