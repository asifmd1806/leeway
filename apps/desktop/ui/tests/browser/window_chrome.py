"""Production App geometry regression, using the existing synthetic spaces_app fixture.

Build before/after with the same fixture and separate LEEWAY_FIXTURE_OUT directories:
  LEEWAY_FIXTURE_OUT=/tmp/leeway-chrome npm exec vite -- build --config tests/browser/spaces_app.config.ts
  LEEWAY_FIXTURE_OUT=/tmp/leeway-chrome CHROMIUM_PATH=/path/to/chromium python tests/browser/window_chrome.py
Optional LEEWAY_CHROME_SCREENSHOTS=/tmp/review records 1440×900 browser-only simulations.
No native AppKit window or real user workspace is accessed. Mock circles are screenshot annotations only.
"""
from pathlib import Path
import os
import socket
import subprocess
import sys
import time
import urllib.request
from playwright.sync_api import sync_playwright, expect

root = Path(__file__).resolve().parents[2]
with socket.socket() as s:
    s.bind(("127.0.0.1", 0))
    port = s.getsockname()[1]
server = subprocess.Popen([sys.executable, "-m", "http.server", str(port), "--bind", "127.0.0.1",
                           "--directory", os.environ["LEEWAY_FIXTURE_OUT"]], cwd=root,
                          stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
url = f"http://127.0.0.1:{port}/tests/browser/spaces_app.html"
out = os.environ.get("LEEWAY_CHROME_SCREENSHOTS")


def measure(page):
    nav = page.get_by_role("navigation", name="Leeway")
    rail = nav.locator("..")
    title = page.locator("header[aria-label='Window controls']")
    expect(nav).to_be_visible()
    expect(title).to_have_count(1)
    expect(title).to_be_visible()
    assert title.get_attribute("data-tauri-drag-region") == "deep"
    assert rail.locator(":scope > [data-tauri-drag-region=deep]").count() == 0
    assert page.locator("header[data-tauri-drag-region=deep]").count() == 1
    return rail, title


def near(value, expected):
    assert abs(value - expected) <= 1, (value, expected)


def screenshot(page, name, lights=True):
    if not out:
        return
    dest = Path(out)
    dest.mkdir(parents=True, exist_ok=True)
    # Model only the documented/native-coordinate footprint, never inject controls into production UI.
    if lights:
        page.evaluate("""() => {
          const layer = document.createElement('div'); layer.id = 'simulated-native-controls';
          layer.setAttribute('aria-hidden','true');
          layer.style.cssText = 'position:fixed;inset:0;pointer-events:none;z-index:10000';
          ['#ff6159','#ffbe2f','#29ca42'].forEach((color,i)=>{
            const dot=document.createElement('span');
            dot.style.cssText=`position:absolute;left:${16+i*24}px;top:15px;width:14px;height:14px;border-radius:50%;background:${color};border:1px solid #0002`;
            layer.appendChild(dot);
          });
          const badge=document.createElement('span');
          badge.textContent='Browser simulation · native controls annotated';
          badge.style.cssText='position:absolute;right:12px;bottom:12px;border:1px solid #ffffff30;background:#151521;color:#ddd;font:11px system-ui;border-radius:5px;padding:5px 8px';
          layer.appendChild(badge); document.body.appendChild(layer);
        }""")
    page.evaluate("document.fonts.ready")
    page.mouse.move(800, 600)
    page.screenshot(path=str(dest / name), animations="disabled")
    page.evaluate("document.getElementById('simulated-native-controls')?.remove()")


def shared_header(page, width=52, glass=True, lights=True):
    rail, title = measure(page)
    page.wait_for_function(f"Math.abs(document.querySelector('nav[aria-label=Leeway]').parentElement.getBoundingClientRect().width - {width}) <= 1")
    rb, hb = rail.bounding_box(), title.bounding_box()
    near(rb["width"], width)
    near(hb["height"], 32)
    near(hb["x"], 6 if glass else 0)
    near(hb["y"], 6 if glass else 0)
    near(hb["width"], 1428 if glass else 1440)
    near(rb["y"], hb["y"] + hb["height"] + (2 if glass else 0))
    toolbar = page.locator("header[aria-label='Session toolbar']")
    if toolbar.is_visible():
        tb = toolbar.bounding_box()
        assert tb["x"] >= rb["x"] + rb["width"] - 1, (tb, rb)
        assert tb["y"] >= rb["y"], (tb, rb)
        assert tb["height"] >= 35, tb
        assert toolbar.get_attribute("data-tauri-drag-region") is None
    # The conversation/sidebar and workbench toolbars are below the sole window description, not competing titlebars.
    for panel in page.get_by_role("complementary", name="Chats list").all() + page.get_by_role("complementary", name="Spaces list").all() + page.get_by_role("complementary", name="Side panel", exact=True).all():
        if panel.is_visible():
            assert panel.bounding_box()["y"] >= rb["y"] - 1
            assert panel.locator(":scope > [data-tauri-drag-region=deep]").count() == 0
    assert page.locator(".glass-window-titlebar").count() == 0
    padding = title.evaluate("(el) => parseFloat(getComputedStyle(el).paddingLeft)")
    near(padding, 96 if lights else 12)
    if lights:
        # The native footprint (simulated, x=16..78 and y=15..29) is wholly within the one top row.
        assert hb["x"] < 16 and hb["x"] + hb["width"] > 78, hb
        assert hb["y"] < 15 and hb["y"] + hb["height"] > 29, hb
        for button in title.get_by_role("button").all():
            if button.is_visible():
                assert button.bounding_box()["x"] >= 96, button.bounding_box()
    nav = page.get_by_role("navigation", name="Leeway")
    waiting = nav.get_by_role("button", name="1 waiting on you", exact=True)
    notifications = nav.get_by_role("button", name="Notifications", exact=True)
    conversations = nav.get_by_role("button", name="Chats", exact=True)
    scheduled = nav.get_by_role("button", name="Scheduled", exact=True)
    expand = nav.get_by_role("button", name="Collapse" if width == 184 else "Expand", exact=True)
    spaces = nav.get_by_role("button", name="Spaces", exact=True)
    bots = nav.get_by_role("button", name="Bots", exact=True)
    ys = [button.bounding_box()["y"] for button in (conversations, spaces, bots, scheduled, waiting, notifications, expand)]
    assert rb["y"] <= ys[0] and all(a < b for a, b in zip(ys, ys[1:])), ys
    near(ys[4] - ys[3], ys[3] - ys[2])
    near(ys[5] - ys[4], ys[4] - ys[3])
    icons = nav.locator("svg.navigation-icon")
    assert icons.count() == 9
    assert len(set(icons.evaluate_all("(els) => els.map(e => getComputedStyle(e).color)"))) >= 6
    near(ys[0], rb["y"] + 8)
    print(f"Shared header {hb}, rail {rb}, native footprint reserved={lights}")
    return rail, title


try:
    for _ in range(90):
        try:
            urllib.request.urlopen(url, timeout=1).close()
            break
        except OSError:
            time.sleep(1)
    else:
        raise RuntimeError("fixture server did not start")
    with sync_playwright() as p:
        browser = p.chromium.launch(executable_path=os.environ.get("CHROMIUM_PATH"), headless=True,
            args=["--no-sandbox", "--disable-dev-shm-usage", "--single-process", "--no-zygote", "--disable-gpu"])
        errors = []

        def open_page(platform, page=None):
            if page is None:
                page = browser.new_page(viewport={"width": 1440, "height": 900}, reduced_motion="reduce")
                page.on("pageerror", lambda err: errors.append(err.stack or str(err)))
            page.goto(f"{url}?chrome={platform}", wait_until="domcontentloaded", timeout=150000)
            expect(page.get_by_role("navigation", name="Leeway")).to_be_visible(timeout=90000)
            expect(page.locator("html")).to_have_attribute("data-appearance", "glass")
            return page

        if os.environ.get("LEEWAY_UPDATE_ONLY"):
            # Real WindowTitleBar/Popover/Settings and actual monitor. Only updater responses/events are synthetic.
            page = browser.new_page(viewport={"width": 1440, "height": 900}, reduced_motion="reduce")
            page.on("pageerror", lambda err: errors.append(err.stack or str(err)))
            page.goto(f"{url}?chrome=mac&update=1", wait_until="domcontentloaded", timeout=150000)
            header = page.locator("header[aria-label='Window controls']")
            chip = header.get_by_role("button", name="Update available: Leeway 0.1.309")
            expect(chip).to_be_visible(timeout=90000)
            expect(page.get_by_text("Leeway 0.1.309 is available to install.", exact=True)).to_be_visible()
            assert page.evaluate("fixtureCalls().filter(c => c.cmd === 'update_check').length") == 1
            assert page.evaluate("fixtureCalls().filter(c => c.cmd === 'update_install').length") == 0
            screenshot(page, "update-available-glass.png")
            page.evaluate("fixtureShowToolbarBot()")
            chip.click()
            popup = page.get_by_role("dialog", name="App update", exact=True)
            expect(popup.get_by_role("heading", name="Leeway 0.1.309")).to_be_visible()
            expect(popup.get_by_text("Synthetic release notes for browser verification.", exact=False)).to_be_visible()
            expect(popup.get_by_text("Installing restarts Leeway.", exact=True)).to_be_visible()
            screenshot(page, "update-popover-glass.png")
            popup.get_by_role("button", name="Later", exact=True).click()
            expect(popup).to_have_count(0); expect(chip).to_be_visible()
            # A real reload retains only notification history, never treats a cached version as an installable offer.
            page.reload(wait_until="domcontentloaded", timeout=150000)
            expect(chip).to_be_visible(timeout=90000)
            assert page.evaluate("fixtureCalls().filter(c => c.cmd === 'update_check').length") == 1
            expect(page.get_by_text("Leeway 0.1.309 is available to install.", exact=True)).to_have_count(0)
            assert page.evaluate("localStorage.getItem('leeway.update.notified.0.1.309')") == "1"
            # Settings and header use one offer; release notes are plain text and a successful no-notes check is honest.
            page.evaluate("fixtureUpdateNotes(null)")
            page.get_by_role("navigation", name="Leeway").get_by_role("button", name="Settings", exact=True).click()
            settings = page.get_by_role("dialog", name="Settings", exact=True)
            settings.get_by_role("button", name="Check for updates", exact=True).click()
            page.wait_for_function("fixtureCalls().filter(c => c.cmd === 'update_check').length === 2")
            expect(settings.get_by_role("button", name="Install 0.1.309", exact=True)).to_be_visible()
            settings.get_by_role("button", name="Close settings", exact=True).click()
            chip.click(); expect(popup.get_by_text("Release notes are not included with this update.")).to_be_visible()
            popup.get_by_role("button", name="Later", exact=True).click()
            # Actual install flow uses only synthetic IPC. Never send an installer or restart the user machine.
            chip.click(); popup.get_by_role("button", name="Install update", exact=True).click()
            page.wait_for_function("fixtureCalls().some(c => c.cmd === 'update_install' && c.args.version === '0.1.309')")
            expect(popup.get_by_role("progressbar", name="Update download")).to_be_visible()
            page.evaluate("fixtureUpdateProgress({done:42,total:100})")
            expect(popup.get_by_role("progressbar", name="Update download")).to_have_attribute("aria-valuenow", "42")
            expect(popup.get_by_text("Downloading… 42%", exact=True)).to_be_visible()
            screenshot(page, "update-download-progress.png")
            popup.get_by_role("button", name="Later", exact=True).click()
            downloading = header.get_by_role("button", name="Downloading update: Leeway 0.1.309")
            expect(downloading).to_be_visible(); downloading.click()
            expect(popup.get_by_role("progressbar", name="Update download")).to_have_attribute("aria-valuenow", "42")
            page.evaluate("fixtureUpdateReject('Synthetic network interruption. Try again.')")
            expect(popup.get_by_role("alert")).to_contain_text("Synthetic network interruption")
            expect(popup.get_by_role("button", name="Retry install")).to_be_visible()
            screenshot(page, "update-download-error.png")
            popup.get_by_role("button", name="Later", exact=True).click(); expect(chip).to_be_visible()
            page.evaluate("fixtureAppearance('classic')")
            expect(page.locator("html")).to_have_attribute("data-appearance", "classic")
            chip.click(); screenshot(page, "update-popover-classic.png"); page.keyboard.press("Escape")
            # Narrow desktop window with real custom controls, no overlapping header buttons.
            page.set_viewport_size({"width":760,"height":600})
            page.goto(f"{url}?chrome=windows&update=1", wait_until="domcontentloaded", timeout=150000)
            expect(chip).to_be_visible(timeout=90000)
            boxes = [b.bounding_box() for b in header.get_by_role("button").all() if b.is_visible()]
            bounds = header.bounding_box()
            assert all(x["x"] >= bounds["x"] and x["x"] + x["width"] <= bounds["x"] + bounds["width"]+1 for x in boxes), boxes
            for i, box in enumerate(boxes):
                for other in boxes[i+1:]:
                    assert box["x"] + box["width"] <= other["x"]+1 or other["x"] + other["width"] <= box["x"]+1, (box, other)
            chip.click(); expect(popup.get_by_role("heading", name="Leeway 0.1.309")).to_be_visible()
            screenshot(page, "update-popover-narrow-windows.png", lights=False)
            page.goto(f"{url}?chrome=windows&update=off", wait_until="domcontentloaded", timeout=150000)
            page.wait_for_function("fixtureCalls().some(c => c.cmd === 'update_offered')")
            expect(chip).to_have_count(0)
            assert page.evaluate("fixtureCalls().filter(c => c.cmd === 'update_check' || c.cmd === 'update_install').length") == 0
            assert not errors, errors
            browser.close()
            print("PASS: actual main App startup, one announcement across reload, Settings, header popover, Later, version-bound fake install, progress/error, Classic/Glass, narrow and unsupported build.")
            sys.exit(0)

        page = open_page("mac")
        rail, title = shared_header(page)
        toolbar = page.locator("header[aria-label='Session toolbar']")
        expect(toolbar.get_by_role("heading", name="Primary conversation")).to_be_visible()
        expect(title.get_by_role("heading", name="Primary conversation")).to_have_count(0)
        assert page.get_by_role("button", name="Minimise", exact=True).count() == 0
        assert page.get_by_role("button", name="Close", exact=True).count() == 0
        # Attention utilities follow Scheduled and retain their popovers and keyboard dismissal.
        nav = page.get_by_role("navigation", name="Leeway")
        waiting = nav.get_by_role("button", name="1 waiting on you", exact=True)
        notifications = nav.get_by_role("button", name="Notifications", exact=True)
        expand = nav.get_by_role("button", name="Expand", exact=True)
        waiting.click()
        expect(page.get_by_role("menu").get_by_text("bash Review", exact=True)).to_be_visible()
        page.keyboard.press("Escape")
        notifications.click()
        expect(page.get_by_role("menu").get_by_text("No notifications.", exact=True)).to_be_visible()
        page.keyboard.press("Escape")
        screenshot(page, "mac-glass-shared-header-browser-simulation.png")
        expand.click()
        shared_header(page, 184)
        expect(waiting).to_contain_text("Waiting on you")
        expect(notifications).to_contain_text("Notifications")
        waiting.click()
        expect(page.get_by_role("menu").get_by_text("bash Review", exact=True)).to_be_visible()
        page.keyboard.press("Escape")
        notifications.click()
        expect(page.get_by_role("menu").get_by_text("No notifications.", exact=True)).to_be_visible()
        page.keyboard.press("Escape")
        screenshot(page, "mac-glass-expanded-browser-simulation.png")
        page.get_by_role("button", name="Collapse", exact=True).click()
        shared_header(page)
        page.evaluate("fixtureFullscreen(true)")
        expect(title).to_have_css("padding-left", "12px")
        shared_header(page, lights=False)
        page.evaluate("fixtureFullscreen(false)")
        expect(title).to_have_css("padding-left", "96px")
        shared_header(page)
        page.evaluate("fixtureChromePanels(false, false)")
        expect(page.get_by_role("complementary", name="Chats list")).to_have_count(0)
        expect(page.get_by_role("complementary", name="Spaces list")).to_have_count(0)
        shared_header(page)
        # Maximising the workbench must not hide the one shared window header or add another.
        page.evaluate("fixtureChromePanels(false, true, true)")
        panel = page.get_by_role("complementary", name="Side panel", exact=True)
        expect(panel).to_be_visible()
        shared_header(page)
        expect(toolbar).to_be_hidden()
        expect(title.get_by_role("button", name="Activity panel", exact=True)).to_have_count(0)
        assert panel.bounding_box()["x"] >= rail.bounding_box()["x"] + rail.bounding_box()["width"]
        page.evaluate("fixtureChromePanels(true, false)")
        page.evaluate("fixtureAppearance('classic')")
        expect(page.locator("html")).to_have_attribute("data-appearance", "classic")
        shared_header(page, glass=False)
        screenshot(page, "mac-classic-shared-header-browser-simulation.png")
        page.evaluate("fixtureAppearance('glass')")
        shared_header(page)
        # The lighter Glass window strip reveals wallpaper; its brand and controls remain readable on their own surfaces.
        for _ in range(3):
            if page.locator("html").get_attribute("data-scheme") == "light":
                break
            page.get_by_role("button", name="Theme", exact=True).click()
        expect(page.locator("html")).to_have_attribute("data-scheme", "light")
        shared_header(page)
        strip_rgba = title.evaluate("""(el) => getComputedStyle(el).backgroundColor.match(/[\\d.]+/g).map(Number)""")
        assert len(strip_rgba) == 4 and strip_rgba[3] == 0, strip_rgba
        rgba = title.locator("[data-window-brand]").evaluate("""(el) => getComputedStyle(el).backgroundColor.match(/[\\d.]+/g).map(Number)""")
        assert len(rgba) >= 3 and min(rgba[:3]) > 180 and (len(rgba) == 3 or rgba[3] > 0), rgba
        screenshot(page, "mac-glass-light-shared-header-browser-simulation.png")
        page.evaluate("fixtureShow('page')")
        expect(toolbar.get_by_text("Spaces", exact=True)).to_be_visible()
        shared_header(page)
        # A genuine bot session owns its cost, call, Tasks, Activity and side panel actions.
        page.evaluate("fixtureShowToolbarBot()")
        expect(toolbar.get_by_role("heading", name="Atlas", exact=True)).to_be_visible()
        for name in ("Start voice call (conversation saved in chat)", "Tasks", "Session cost $0.42 / $5.00. Show details", "Activity panel", "Side panel"):
            expect(toolbar.get_by_role("button", name=name, exact=True)).to_be_visible()
            expect(title.get_by_role("button", name=name, exact=True)).to_have_count(0)
        talk = title.get_by_role("button", name="Talk to Atlas", exact=True)
        expect(talk).to_be_visible()
        assert talk.bounding_box()["y"] + talk.bounding_box()["height"] <= toolbar.bounding_box()["y"]
        screenshot(page, "mac-bot-session-toolbar-light-browser-simulation.png")
        page.evaluate("fixtureTheme('dark')")
        expect(page.locator("html")).to_have_attribute("data-scheme", "dark")
        screenshot(page, "mac-bot-session-toolbar-browser-simulation.png")
        # Settings category icons share the semantic palette; the row selection remains separate.
        nav.get_by_role("button", name="Settings", exact=True).click()
        settings = page.get_by_role("dialog", name="Settings")
        expect(settings).to_be_visible()
        categories = settings.get_by_role("navigation", name="Settings sections")
        category_icons = categories.locator("svg.navigation-icon")
        assert category_icons.count() >= 12
        colors_dark = category_icons.evaluate_all("(els) => els.map(e => getComputedStyle(e).color)")
        assert len(set(colors_dark)) >= 6
        notifications_icon = categories.get_by_role("button", name="Notifications", exact=True)
        notifications_icon.click()
        expect(notifications_icon).to_have_attribute("aria-current", "page")
        screenshot(page, "mac-colorful-settings-dark-browser-simulation.png")
        settings.get_by_role("button", name="Close settings", exact=True).click()
        expect(settings).to_have_count(0)
        page.evaluate("fixtureTheme('light')")
        expect(page.locator("html")).to_have_attribute("data-scheme", "light")
        nav.get_by_role("button", name="Settings", exact=True).click()
        expect(settings).to_be_visible()
        category_icons = settings.get_by_role("navigation", name="Settings sections").locator("svg.navigation-icon")
        colors_light = category_icons.evaluate_all("(els) => els.map(e => getComputedStyle(e).color)")
        assert len(set(colors_light)) >= 6 and colors_light != colors_dark
        screenshot(page, "mac-colorful-settings-light-browser-simulation.png")
        settings.get_by_role("button", name="Close settings", exact=True).click()
        expect(settings).to_have_count(0)
        page.evaluate("fixtureTheme('dark')")
        expect(page.locator("html")).to_have_attribute("data-scheme", "dark")
        spend = toolbar.get_by_role("button", name="Session cost $0.42 / $5.00. Show details", exact=True)
        spend.click()
        expect(page.get_by_text("This session", exact=True)).to_be_visible()
        page.keyboard.press("Escape")
        activity = toolbar.get_by_role("button", name="Activity panel", exact=True)
        activity.click()
        expect(activity).to_have_attribute("aria-pressed", "true")
        expect(page.get_by_text("Activity", exact=True)).to_be_visible()
        activity.click()
        tasks = toolbar.get_by_role("button", name="Tasks", exact=True)
        tasks.click()
        expect(page.get_by_role("complementary", name="Side panel", exact=True)).to_be_visible()
        # The local toolbar may wrap on a narrow main pane, but never spills into the side panel.
        page.set_viewport_size({"width": 1100, "height": 750})
        expect(tasks).to_be_visible()
        for name in ("Tasks", "Activity panel", "Start voice call (conversation saved in chat)"):
            bb = toolbar.get_by_role("button", name=name, exact=True).bounding_box()
            tb = toolbar.bounding_box()
            assert tb["x"] <= bb["x"] and bb["x"] + bb["width"] <= tb["x"] + tb["width"] + 1, (bb, tb)
        screenshot(page, "mac-bot-session-toolbar-narrow-browser-simulation.png")
        page.set_viewport_size({"width": 1440, "height": 900})
        for platform in ("windows", "linux", "web"):
            other = open_page(platform, page)
            _, header = shared_header(other, lights=False)
            expect(header.get_by_role("button", name="Minimise", exact=True)).to_have_count(0 if platform == "web" else 1)
            other.evaluate("fixtureChromePanels(false, true, true)")
            expect(other.get_by_role("complementary", name="Side panel", exact=True)).to_be_visible()
            shared_header(other, lights=False)
            expect(other.get_by_role("button", name="Minimise", exact=True)).to_have_count(0 if platform == "web" else 1)
            if platform != "web":
                header.get_by_role("button", name="Maximise", exact=True).click()
                expect(header.get_by_role("button", name="Restore", exact=True)).to_be_visible()
        print("PASS: native 32px window strip and in-pane session toolbar with 52/184px navigation, Mac fullscreen/Classic, hidden sidebar/maximised workbench, Windows/Linux controls and browser web chrome.")
        assert not errors, errors
        browser.close()
finally:
    server.terminate()
    server.wait(timeout=10)
