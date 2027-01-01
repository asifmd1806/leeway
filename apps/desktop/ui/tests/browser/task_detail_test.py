"""Task-detail appearance regression using the real App and a synthetic bot.

Build: LEEWAY_FIXTURE_OUT=/tmp/leeway-task-detail-fixture npm exec vite -- build --config tests/browser/task_detail_test.config.ts
Run: CHROMIUM_PATH=/usr/bin/chromium LEEWAY_FIXTURE_OUT=/tmp/leeway-task-detail-fixture python tests/browser/task_detail_test.py
Optional: LEEWAY_SCREENSHOTS=/tmp/screenshots captures the fixture in each mode.
"""
from pathlib import Path
import json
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
dist = os.environ["LEEWAY_FIXTURE_OUT"]
server = subprocess.Popen(
    [sys.executable, "-m", "http.server", str(port), "--bind", "127.0.0.1", "--directory", dist],
    cwd=root, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
)
url = f"http://127.0.0.1:{port}/tests/browser/task_detail_test.html"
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
        browser = p.chromium.launch(
            executable_path=os.environ.get("CHROMIUM_PATH"), headless=True,
            args=["--no-sandbox", "--disable-dev-shm-usage", "--single-process", "--no-zygote", "--disable-gpu"],
        )
        page = browser.new_page(viewport={"width": 1440, "height": 900}, reduced_motion="reduce")
        errors = []
        page.on("pageerror", lambda error: errors.append(str(error)))
        page.goto(url, wait_until="domcontentloaded", timeout=150000)
        previous = page.get_by_role("button", name="Previous task", exact=True)
        next_task = page.get_by_role("button", name="Next task", exact=True)
        expect(previous).to_be_visible(timeout=90000)
        expect(page.get_by_role("button", name="Quality comparison", exact=True)).to_be_visible()
        expect(page.get_by_text("1 of 2", exact=True)).to_be_visible()
        expect(previous).to_be_disabled()
        expect(next_task).to_be_enabled()
        screenshots = os.environ.get("LEEWAY_SCREENSHOTS")
        if screenshots:
            Path(screenshots).mkdir(parents=True, exist_ok=True)
        for mode in ["glass", "classic"]:
            page.evaluate("fixtureAppearance(" + json.dumps(mode) + ")")
            page.wait_for_function("document.documentElement.dataset.appearance === " + json.dumps(mode))
            background = previous.evaluate(
                """e => {
                    const header = e.closest("div.border-b");
                    return {
                        header: getComputedStyle(header).backgroundColor,
                        pane: getComputedStyle(header.closest(".appearance-pane")).backgroundColor,
                    };
                }"""
            )
            print(mode, background)
            if mode == "glass":
                assert background["header"] == "rgba(0, 0, 0, 0)", background
                assert background["pane"] != "rgba(0, 0, 0, 0)", background
            else:
                assert background["header"] == "rgb(14, 14, 14)", background
            if screenshots:
                page.screenshot(path=str(Path(screenshots) / f"task-detail-{mode}.png"))
        title = page.get_by_role("button", name="Quality comparison", exact=True)
        title.click()
        expect(title).to_have_attribute("aria-expanded", "false")
        title.click()
        expect(title).to_have_attribute("aria-expanded", "true")
        next_task.click()
        expect(page.get_by_role("button", name="Dataset documentation", exact=True)).to_be_visible()
        expect(page.get_by_text("2 of 2", exact=True)).to_be_visible()
        expect(previous).to_be_enabled()
        expect(next_task).to_be_disabled()
        expect(page.get_by_text("Ready for review", exact=True)).to_be_visible()
        page.get_by_role("button", name="Mark as done", exact=True).click()
        expect(page.get_by_text("Complete", exact=True)).to_be_visible()
        previous.click()
        expect(title).to_be_visible()
        assert not errors, errors
        browser.close()
finally:
    server.terminate()
    server.wait()
