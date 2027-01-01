"""Production App geometry regression, using the existing synthetic spaces_app fixture.

Build before/after with the same fixture and separate LEEWAY_FIXTURE_OUT directories:
  LEEWAY_FIXTURE_OUT=/tmp/leeway-chrome npm exec vite -- build --config tests/browser/spaces_app.config.ts
  LEEWAY_FIXTURE_OUT=/tmp/leeway-chrome CHROMIUM_PATH=/path/to/chromium python tests/browser/window_chrome.py
Optional LEEWAY_CHROME_BASELINE=1 captures the old strip instead of asserting the fix.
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
baseline = os.environ.get("LEEWAY_CHROME_BASELINE") == "1"


def measure(page):
    nav = page.get_by_role("navigation", name="Leeway")
    rail = nav.locator("..")
    bar = rail.locator(":scope > [data-tauri-drag-region=deep]")
    title = page.locator("header.appearance-chrome")
    expect(nav).to_be_visible()
    return rail, bar, title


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


def mac_glass(page, width=84, chat=True):
    rail, bar, title = measure(page)
    page.wait_for_function(f"Math.abs(document.querySelector('nav[aria-label=Leeway]').parentElement.getBoundingClientRect().width - {width}) <= 1")
    rb, bb = rail.bounding_box(), bar.bounding_box()
    near(rb["width"], width)
    near(rb["y"], 6)
    assert page.locator(".glass-window-titlebar").count() == 0
    # All three simulated native dots (x=16..78, y=15..29) lie inside one header, with no pane border between them.
    assert bb["x"] < 16 and bb["x"] + bb["width"] > 78, bb
    assert bb["y"] < 15 and bb["y"] + bb["height"] > 29, bb
    nav = page.get_by_role("navigation", name="Leeway")
    assert nav.bounding_box()["y"] >= bb["y"] + bb["height"] - 1
    assert page.get_by_role("button", name="Conversations", exact=True).bounding_box()["y"] > 29
    if chat:
        near(title.bounding_box()["y"], bb["y"])
        assert title.bounding_box()["x"] >= rb["x"] + rb["width"]
    assert page.get_by_role("button", name="Minimise", exact=True).count() == 0
    assert page.get_by_role("button", name="Close", exact=True).count() == 0
    print(f"mac Glass rail {rb}, header {bb}")
    return rail, bar, title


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

        page = open_page("mac")
        rail, bar, title = measure(page)
        if baseline:
            expect(page.locator(".glass-window-titlebar")).to_be_visible()
            near(rail.bounding_box()["y"], 44)
            near(rail.bounding_box()["width"], 52)
            screenshot(page, "mac-glass-before-browser-simulation.png")
            print("Baseline: separate 38px strip; application panes begin at y=44.")
        else:
            mac_glass(page)
            # Waiting and notifications belong in the bottom utility group, not with global navigation.
            nav = page.get_by_role("navigation", name="Leeway")
            scheduled = nav.get_by_role("button", name="Scheduled", exact=True)
            waiting = nav.get_by_role("button", name="Nothing waits on you", exact=True)
            notifications = nav.get_by_role("button", name="Notifications", exact=True)
            expand = nav.get_by_role("button", name="Expand", exact=True)
            ys = [button.bounding_box()["y"] for button in (scheduled, waiting, notifications, expand)]
            assert ys[0] < ys[1] < ys[2] < ys[3] and ys[1] > 450, ys
            waiting.click()
            expect(page.get_by_role("menu").get_by_text("Nothing waits on you.", exact=True)).to_be_visible()
            page.keyboard.press("Escape")
            notifications.click()
            expect(page.get_by_role("menu").get_by_text("No notifications.", exact=True)).to_be_visible()
            page.keyboard.press("Escape")
            screenshot(page, "mac-glass-after-browser-simulation.png")
            page.get_by_role("button", name="Expand", exact=True).click()
            mac_glass(page, 184)
            screenshot(page, "mac-glass-expanded-browser-simulation.png")
            page.get_by_role("button", name="Collapse", exact=True).click()
            mac_glass(page)
            page.evaluate("fixtureFullscreen(true)")
            page.wait_for_function("document.querySelector('nav[aria-label=Leeway]').parentElement.getBoundingClientRect().width <= 53")
            near(rail.bounding_box()["y"], 6)
            near(rail.bounding_box()["width"], 52)
            near(title.bounding_box()["y"], 7)
            assert page.locator(".glass-window-titlebar").count() == 0
            page.evaluate("fixtureFullscreen(false)")
            mac_glass(page)
            page.evaluate("fixtureChromePanels(false, false)")
            expect(page.get_by_role("complementary", name="Chats and Spaces")).to_have_count(0)
            mac_glass(page)
            # Side panel maximised replaces the chat with its own header on the rail's right side.
            page.evaluate("fixtureChromePanels(false, true, true)")
            expect(page.get_by_role("complementary", name="Side panel", exact=True)).to_be_visible()
            mac_glass(page, chat=False)
            panel = page.get_by_role("complementary", name="Side panel", exact=True)
            near(panel.bounding_box()["y"], 6)
            assert panel.bounding_box()["x"] >= rail.bounding_box()["x"] + rail.bounding_box()["width"]
            page.evaluate("fixtureChromePanels(true, false)")
            page.evaluate("fixtureAppearance('classic')")
            expect(page.locator("html")).to_have_attribute("data-appearance", "classic")
            page.wait_for_function("document.querySelector('nav[aria-label=Leeway]').parentElement.getBoundingClientRect().width <= 53")
            near(rail.bounding_box()["width"], 52)
            near(rail.bounding_box()["y"], 0)
            plate = bar.locator("[data-tauri-drag-region=deep]")
            expect(plate).to_be_visible()
            near(plate.bounding_box()["width"], 96)
            page.evaluate("fixtureAppearance('glass')")
            mac_glass(page)
            for platform in ("windows", "linux", "web"):
                other = open_page(platform, page)
                r, b, t = measure(other)
                near(r.bounding_box()["width"], 52)
                near(r.bounding_box()["y"], 6)
                near(t.bounding_box()["y"], b.bounding_box()["y"])
                assert other.locator(".glass-window-titlebar").count() == 0
                expect(other.get_by_role("button", name="Minimise", exact=True)).to_have_count(0 if platform == "web" else 1)
            print("PASS: Mac normal/expanded/fullscreen, hidden sidebar/maximised panel, Classic plate, Windows/Linux and no-window web chrome.")
        assert not errors, errors
        browser.close()
finally:
    server.terminate()
    server.wait(timeout=10)
