"""Actual production App entry fixture with a synthetic backend. No user workspace or provider.
Build: LEEWAY_FIXTURE_OUT=/tmp/leeway-spaces-app-fixture npm exec vite -- build --config tests/browser/spaces_app.config.ts
Run: CHROMIUM_PATH=/usr/bin/chromium LEEWAY_FIXTURE_OUT=/tmp/leeway-spaces-app-fixture python tests/browser/spaces_app.py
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
dist = os.environ["LEEWAY_FIXTURE_OUT"]
server = subprocess.Popen([sys.executable, "-m", "http.server", str(port), "--bind", "127.0.0.1", "--directory", dist], cwd=root, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
url = f"http://127.0.0.1:{port}/tests/browser/spaces_app.html"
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
        page = browser.new_page(viewport={"width": 1440, "height": 900}, reduced_motion="reduce")
        errors = []
        page.on("pageerror", lambda err: errors.append(err.stack or str(err)))
        page.goto(url, wait_until="domcontentloaded", timeout=150000)
        dock = page.get_by_role("group", name="Space tools")
        expect(dock).to_be_visible(timeout=90000)
        header = page.locator("header.appearance-chrome")
        assert dock.bounding_box()["y"] >= header.bounding_box()["y"] + header.bounding_box()["height"]
        expect(page.get_by_text("Quality comparison", exact=True)).to_be_visible()
        memory = dock.get_by_role("button", name="Memory", exact=True)
        message = page.get_by_role("combobox", name="Message")
        message.fill("A draft that must stay intact")
        memory.click()
        dlg = page.get_by_role("dialog", name="Memory")
        entry = dlg.get_by_role("button", name="experiment-constraints.md", exact=False)
        expect(entry).to_be_visible()
        assert dlg.bounding_box()["x"] < dock.bounding_box()["x"]
        assert not page.evaluate("fixtureCalls().some(c => c.cmd === 'project_page' && c.args.action === 'memory_read')")
        entry.click()
        viewer = page.get_by_role("dialog", name="experiment-constraints.md", exact=True)
        expect(viewer.get_by_text("Fixed token budget for northstar")).to_be_visible()
        viewer.get_by_role("button", name="Edit", exact=True).click()
        draft = viewer.get_by_role("textbox", name="Text of experiment-constraints.md")
        draft.fill("Unsaved memory draft")
        # Both modifier variants of the actual window shortcut hide the dock without unmounting its editor.
        page.keyboard.press("Control+Alt+b")
        expect(page.locator(".space-workspace-dock")).to_be_hidden()
        expect(draft).to_have_value("Unsaved memory draft")
        expect(viewer.get_by_role("button", name="Close", exact=True)).to_be_disabled()
        page.keyboard.press("Escape")
        expect(draft).to_have_value("Unsaved memory draft")
        page.keyboard.press("Meta+Alt+b")
        expect(page.locator(".space-workspace-dock")).to_be_visible()
        expect(draft).to_have_value("Unsaved memory draft")
        viewer.get_by_role("button", name="Cancel", exact=True).click()
        expect(viewer.get_by_text("Fixed token budget for northstar")).to_be_visible()
        viewer.get_by_role("button", name="Close", exact=True).click()
        expect(viewer).to_have_count(0)
        page.keyboard.press("Escape")
        expect(dlg).to_have_count(0)
        expect(memory).to_be_focused()
        memory.click()
        dock.get_by_role("button", name="Artifacts", exact=True).click()
        expect(page.get_by_role("dialog", name="Artifacts")).to_be_visible()
        page.keyboard.press("Escape")
        expect(message).to_have_value("A draft that must stay intact")
        assert page.evaluate("fixtureCurrent() === 'primary-northstar'")
        out = os.environ.get("LEEWAY_SCREENSHOTS")
        if out:
            message.focus()
            page.mouse.move(500, 600)
            page.screenshot(path=str(Path(out) / "spaces-dock-closed.png"))
            memory.click()
            expect(entry).to_be_visible()
            page.screenshot(path=str(Path(out) / "spaces-dock-memory-list.png"))
            entry.click()
            expect(viewer.get_by_text("Fixed token budget for northstar")).to_be_visible()
            page.screenshot(path=str(Path(out) / "spaces-dock-memory-direct.png"))
            viewer.get_by_role("button", name="Close", exact=True).click()
        else:
            memory.click()
        page.evaluate("fixtureShow('notebook')")
        expect(dlg).to_have_count(0)
        dock.get_by_role("button", name="Memory", exact=True).click()
        expect(entry).to_be_visible()
        entry.click()
        expect(viewer.get_by_text("Fixed token budget for notebook")).to_be_visible()
        expect(viewer.get_by_text("Fixed token budget for northstar")).to_have_count(0)
        viewer.get_by_role("button", name="Close", exact=True).click()
        dock.get_by_role("button", name="Space settings", exact=True).click()
        settings = page.get_by_role("dialog", name="Research notebook settings", exact=True)
        expect(settings.get_by_role("heading", name="Model defaults", exact=True)).to_be_visible()
        expect(page.locator(".space-workspace-panel")).to_have_count(0)
        if out:
            page.screenshot(path=str(Path(out) / "spaces-settings-modal.png"))
        page.keyboard.press("Escape")
        expect(settings).to_have_count(0)
        page.evaluate("fixtureShow('bot')")
        expect(dock).to_have_count(0)
        page.evaluate("fixtureShow('none')")
        expect(dock).to_have_count(0)
        page.evaluate("fixtureShow('page')")
        expect(dock).to_have_count(0)
        # Only one visible workspace entry; the old channel data and internal route remain intact.
        rail = page.get_by_role("navigation", name="Leeway")
        expect(rail.get_by_role("button", name="Spaces", exact=True)).to_have_count(1)
        for old in ("Projects", "Channels", "Legacy channels"):
            expect(rail.get_by_role("button", name=old, exact=True)).to_have_count(0)
        expect(page.get_by_role("heading", name="Spaces", exact=True)).to_be_visible()
        expect(page.get_by_role("link").filter(has_text="Project Northstar")).to_be_visible()
        if out:
            page.screenshot(path=str(Path(out) / "spaces-only-rail.png"))
        expect(page.get_by_role("button", name="Open legacy channels", exact=True)).to_have_count(0)
        page.keyboard.press("Control+k")
        commands = page.get_by_role("dialog", name="Commands", exact=True)
        expect(commands.get_by_role("option", name="Spaces", exact=True)).to_be_visible()
        expect(commands.get_by_role("option", name="New Space", exact=True)).to_be_visible()
        for old in ("Projects", "New project", "Channels"):
            expect(commands.get_by_role("option", name=old, exact=True)).to_have_count(0)
        expect(commands.get_by_text("Projects", exact=True)).to_have_count(0)
        page.keyboard.press("Escape")
        page.evaluate("fixtureOpenLegacyChannels()")
        channels = page.get_by_role("navigation", name="Channels", exact=True)
        expect(channels.get_by_role("button", name="Existing discussion", exact=True)).to_be_visible()
        expect(page.get_by_text("Historical channel note", exact=True)).to_be_visible()
        rail.get_by_role("button", name="Spaces", exact=True).click()
        expect(page.get_by_role("heading", name="Spaces", exact=True)).to_be_visible()
        page.evaluate("fixtureShow('northstar')")
        page.get_by_role("button", name="Open primary conversation in Project Northstar").click()
        page.wait_for_function("fixtureCurrent() === 'primary-northstar'")
        assert page.evaluate("fixtureCalls().some(c=>c.cmd==='open_space_primary' && c.args.id==='northstar')")
        expect(dock).to_be_visible()
        page.evaluate("fixtureAppearance('classic')")
        expect(page.locator("html")).to_have_attribute("data-appearance", "classic")
        expect(dock).to_be_visible()
        page.evaluate("fixtureShow('northstar')")
        assert page.evaluate("fixtureCurrent() === 'ordinary'")
        expect(dock).to_be_visible()
        # Distinct unsaved ordinary chats in the same Space use distinct workers even with null IDs.
        page.evaluate("fixtureNewChat()")
        assert page.evaluate("fixtureCurrent() === null")
        first_worker = page.evaluate("fixtureWorker()")
        memory.click()
        entry.click()
        viewer.get_by_role("button", name="Edit", exact=True).click()
        draft.fill("Draft from first unsaved conversation")
        page.evaluate("fixtureNewChat()")
        assert page.evaluate("fixtureCurrent() === null")
        assert page.evaluate("fixtureWorker()") != first_worker
        expect(viewer).to_have_count(0)
        # Send a real first message through the composer. Its backend session event is deliberately delayed.
        message.fill("First message in this new Space chat")
        message.press("Enter")
        page.wait_for_function("fixtureCalls().some(c => c.cmd === 'send_message' && c.args.text === 'First message in this new Space chat')")
        assert page.evaluate("fixtureCurrent() === null")
        memory.click()
        entry.click()
        viewer.get_by_role("button", name="Edit", exact=True).click()
        draft.fill("Preserved across initial session assignment")
        active_worker = page.evaluate("fixtureWorker()")
        page.evaluate("fixturePersist()")
        page.wait_for_function("fixtureCurrent() === 'newly-saved'")
        assert page.evaluate("fixtureWorker()") == active_worker
        expect(draft).to_have_value("Preserved across initial session assignment")
        # The production reload event may replace the worker for the same durable conversation.
        page.evaluate("fixtureReload()")
        page.wait_for_function(f"fixtureWorker() !== {active_worker}")
        assert page.evaluate("fixtureCurrent() === 'newly-saved'")
        expect(draft).to_have_value("Preserved across initial session assignment")
        page.keyboard.press("Escape")
        expect(draft).to_have_value("Preserved across initial session assignment")
        viewer.get_by_role("button", name="Save", exact=True).click()
        expect(viewer.get_by_text("Preserved across initial session assignment", exact=True)).to_be_visible()
        assert page.evaluate("fixtureCalls().some(c => c.cmd === 'project_page' && c.args.action === 'memory_save' && c.args.args.project === 'northstar' && c.args.args.path === 'experiment-constraints.md' && c.args.args.text === 'Preserved across initial session assignment')")
        viewer.get_by_role("button", name="Close", exact=True).click()
        assert not errors, errors
        browser.close()
        print("PASS: actual App Space primary route, dock position, memory scope, Escape/focus, standalone/Bot/page exclusion, Classic and ordinary conversations.")
finally:
    server.terminate()
    server.wait(timeout=10)
