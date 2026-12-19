---
name: browser
description: Open, read and act on web pages with the browser tools, on this computer or on an SSH host, and what to do when no browser is installed there.
---

# The browser

The browser tools (`browser_navigate`, `browser_snapshot`, `browser_click`, `browser_type`, `browser_scroll`,
`browser_screenshot` and the rest) drive the browser installed on the computer this chat runs on: this computer, or
the SSH host when the project lives on one. Leeway brings no browser of its own.

## Opening a page

1. Call `browser_navigate` with the address. It finds a browser and starts it: Chrome, Chromium, Edge or Brave
   (driven over the Chrome DevTools Protocol), else Firefox (driven over WebDriver BiDi). With a screen it opens in a
   window; on an SSH host it runs without one. Either way the person sees the tab in the side panel.
2. Read the page with `browser_snapshot`, and act on it with the refs that gives (`e3`): `browser_click`,
   `browser_type`, `browser_select`, `browser_press_key`, `browser_scroll`. Take a picture with `browser_screenshot`.
3. Sites the person blocked in Settings > Browser don't open, whichever browser runs.

To see which browsers a computer has, run one of these in its terminal:

- Linux: `command -v google-chrome google-chrome-stable chromium chromium-browser microsoft-edge brave-browser firefox firefox-esr`
- macOS: `ls /Applications | grep -iE 'chrome|chromium|edge|brave|firefox'`
- Windows (PowerShell): `Get-Command chrome, msedge, brave, firefox -ErrorAction SilentlyContinue`

## When no browser is found

A browser tool says so when the computer has no browser Leeway can run, or only one it can't use (a Snap, or one
too old). Then:

1. Stop and tell the person: no browser was found on this computer (name the SSH host when it's one), and ask
   whether to install one. Name the browser and the exact command you'd run.
2. Install nothing until they say yes. Their yes covers that one install, on that computer.
3. With their yes, run the command, then call `browser_navigate` again.
4. If the command needs `sudo` and `sudo -n true` fails (it wants a password), don't wait on a prompt: give the
   person the command to run themselves, and try again once they say it's done.

Commands, by system (pick the first that fits):

- Debian: `sudo apt-get install -y chromium`, or `sudo apt-get install -y firefox-esr`
- Ubuntu (x86_64): `curl -fsSLo /tmp/chrome.deb https://dl.google.com/linux/direct/google-chrome-stable_current_amd64.deb && sudo apt-get install -y /tmp/chrome.deb`.
  Ubuntu's own `chromium` and `firefox` packages are Snaps, which Leeway can't use.
- Fedora, RHEL: `sudo dnf install -y chromium`, or `sudo dnf install -y firefox`
- Arch: `sudo pacman -S --noconfirm chromium`
- Alpine: `sudo apk add chromium`
- macOS: `brew install --cask google-chrome`, or `brew install --cask firefox`
- Windows: `winget install -e --id Google.Chrome`, or `winget install -e --id Mozilla.Firefox`

## Good to know

- Each project keeps its own sign-ins and cookies (or one set for everything, as Settings > Browser says), in a
  profile of Leeway's own, never the person's own browser profile.
- In Firefox, `browser_emulate` can't switch a page between light and dark, and `browser_network` gives no response
  bodies.
