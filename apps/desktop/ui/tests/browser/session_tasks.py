"""Optional real-component polling integration test using the Vite server started by this script.
Run after npm ci: CHROMIUM_PATH=/path/to/chromium python tests/browser/session_tasks.py
For a bundled (faster-loading) fixture, first run
LEEWAY_FIXTURE_OUT=/tmp/leeway-session-task-fixture npm exec vite -- build --config tests/browser/session_tasks.config.ts
then set LEEWAY_FIXTURE_OUT to the same folder when running this script.
Requires Python Playwright. Only synthetic backend records are used.
"""
from pathlib import Path
import os
import socket
import subprocess
import sys
import time
import urllib.request
from playwright.sync_api import sync_playwright

root = Path(__file__).resolve().parents[2]
with socket.socket() as s:
    s.bind(("127.0.0.1", 0))
    port = s.getsockname()[1]
dist = os.environ.get("LEEWAY_FIXTURE_OUT")
command = ([sys.executable, "-m", "http.server", str(port), "--bind", "127.0.0.1", "--directory", dist]
           if dist else ["npm", "run", "dev", "--", "--host", "127.0.0.1", "--port", str(port)])
server = subprocess.Popen(
    command,
    cwd=root, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
)
url = f"http://127.0.0.1:{port}/tests/browser/session_tasks.html"
try:
    for attempt in range(90):
        try:
            urllib.request.urlopen(url, timeout=1).close()
            break
        except OSError:
            time.sleep(1)
    else:
        raise RuntimeError("Vite server did not start")
    with sync_playwright() as p:
        browser = p.chromium.launch(
            executable_path=os.environ.get("CHROMIUM_PATH"), headless=True,
            args=["--no-sandbox", "--disable-dev-shm-usage", "--single-process", "--no-zygote",
                  "--use-gl=angle", "--use-angle=swiftshader"],
        )
        page = browser.new_page(viewport={"width": 1280, "height": 860}, reduced_motion="reduce")
        errors = []
        page.on("pageerror", lambda exc: errors.append(str(exc)))
        page.goto(url, wait_until="domcontentloaded", timeout=150000)
        button = page.get_by_role("button", name="Mark as done", exact=True)
        button.wait_for(timeout=90000)
        reads = lambda: page.evaluate("window.__fixtureReads()")
        times = lambda: page.evaluate("window.__fixtureTimes()")
        head = page.get_by_role("region", name="Task chat")
        assert head.get_by_text("1 of 2", exact=True).is_visible()
        assert not head.get_by_role("button", name="Next task").is_disabled()
        # A slow browser startup may let multiple 3-second periods pass before the head is ready.
        # Consecutive reads must still be separated by at least one interval, never stacked on mount.
        page.wait_for_timeout(3200)
        observed = times()
        assert len(observed) >= 2, observed
        assert all(b - a >= 2900 for a, b in zip(observed, observed[1:])), observed
        print("Observed shared polling timestamps:", observed, flush=True)
        before = reads()
        button.click()
        button.wait_for(state="hidden")
        assert reads() > before, reads()
        assert head.get_by_text("Complete", exact=True).is_visible()
        task_list = page.get_by_role("region", name="Task list")
        task_list.get_by_role("button", name="Resolved · 2").click()
        assert task_list.get_by_text("Review implementation").is_visible()
        page.get_by_role("button", name="Hide task views").click()
        final = reads()
        page.wait_for_timeout(3500)
        assert reads() == final, reads()
        assert not errors, errors
        print("Actual BotTasks + ChatTab/TaskHead/TaskDone: periodic shared reads, task completion reflected in both views, and no polls after unmount.", flush=True)
        browser.close()
finally:
    server.terminate()
    server.wait(timeout=15)
