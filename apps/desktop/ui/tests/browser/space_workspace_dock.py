"""Browser regression for the production floating dock using synthetic project-scoped IPC.
Run after npm ci:
LEEWAY_FIXTURE_OUT=/tmp/leeway-space-workspace-dock-fixture npm exec vite -- build --config tests/browser/space_workspace_dock.config.ts
CHROMIUM_PATH=/path/to/chromium LEEWAY_FIXTURE_OUT=/tmp/leeway-space-workspace-dock-fixture python tests/browser/space_workspace_dock.py
The fixture reads no real sessions, project folders, credentials or memory.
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
dist = os.environ.get("LEEWAY_FIXTURE_OUT")
command = ([sys.executable, "-m", "http.server", str(port), "--bind", "127.0.0.1", "--directory", dist]
           if dist else ["npm", "run", "dev", "--", "--host", "127.0.0.1", "--port", str(port)])
server = subprocess.Popen(command, cwd=root, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
url = f"http://127.0.0.1:{port}/tests/browser/space_workspace_dock.html"

try:
    for attempt in range(90):
        try:
            urllib.request.urlopen(url, timeout=1).close()
            break
        except OSError:
            time.sleep(1)
    else:
        raise RuntimeError("Fixture server did not start")
    with sync_playwright() as p:
        browser = p.chromium.launch(executable_path=os.environ.get("CHROMIUM_PATH"), headless=True,
            args=["--no-sandbox", "--disable-dev-shm-usage", "--single-process", "--no-zygote",
                  "--use-gl=angle", "--use-angle=swiftshader"])
        page = browser.new_page(viewport={"width": 1440, "height": 900}, reduced_motion="reduce")
        errors = []
        page.on("pageerror", lambda error: errors.append(str(error)))
        page.goto(url, wait_until="domcontentloaded", timeout=150000)
        dock = page.get_by_role("group", name="Space tools")
        dock.wait_for(timeout=90000)
        memory = dock.get_by_role("button", name="Memory", exact=True)
        composer = page.get_by_role("textbox", name="Chat composer")
        initial = composer.bounding_box()
        db = dock.bounding_box()
        frame = page.locator(".space-workspace-tools").bounding_box()
        assert abs(db["y"] + db["height"]/2 - frame["y"] - frame["height"]/2) < 3, (db, frame)
        assert dock.bounding_box()["width"] == 46
        page.evaluate("fixtureTheme('glass','dark')")
        dock.get_by_role("button", name="Space tools", exact=True).click()
        hub = page.get_by_role("dialog", name="Space tools", exact=True)
        expect(hub.get_by_role("button", name="Memory Saved notes")).to_be_visible()
        hub.get_by_role("button", name="Memory Saved notes").click()
        panel = page.get_by_role("dialog", name="Memory", exact=True)
        row = panel.get_by_role("button", name="experiment-constraints.md", exact=False)
        expect(row).to_be_visible()
        expect(panel.locator(":scope > footer")).to_have_count(0)
        expect(panel.get_by_text("Scope: this Space", exact=False)).to_have_count(0)
        assert not any(c["action"] == "memory_read" for c in page.evaluate("fixtureCalls()")), "Memory list must not read entries until selected"
        expect(memory).to_have_attribute("aria-expanded", "true")
        assert composer.bounding_box() == initial, (composer.bounding_box(), initial)
        pb, db = panel.bounding_box(), dock.bounding_box()
        assert pb["x"] + pb["width"] < db["x"], (pb, db)
        aligned = max(frame["y"], min(frame["y"] + frame["height"] - pb["height"], db["y"] + (db["height"] - pb["height"])/2))
        assert abs(pb["y"] - aligned) < 3, (pb, db)
        if os.environ.get("LEEWAY_DOCK_SCREENSHOTS"):
            dest = Path(os.environ["LEEWAY_DOCK_SCREENSHOTS"]); dest.mkdir(parents=True, exist_ok=True)
            page.screenshot(path=str(dest / "space-dock-glass-open.png"))
        page.keyboard.press("Escape")
        expect(panel).to_have_count(0)
        expect(memory).to_be_focused()
        expect(memory).to_have_attribute("aria-expanded", "false")
        composer.fill("Draft remains here")
        if os.environ.get("LEEWAY_DOCK_SCREENSHOTS"):
            page.screenshot(path=str(dest / "space-dock-glass-closed.png"))
        memory.click()
        expect(row).to_be_visible()
        row.click()
        editor = page.get_by_role("dialog", name="experiment-constraints.md")
        expect(editor.get_by_text("Fixed token budget", exact=True)).to_be_visible()
        editor.get_by_role("button", name="Edit", exact=True).click()
        expect(editor.get_by_role("textbox", name="Text of experiment-constraints.md")).to_have_value("- Same architecture and tokenizer\n- Fixed token budget\n- Held-out evaluation\n- Do not scale compute yet")
        editor.get_by_role("textbox", name="Text of experiment-constraints.md").fill("A scoped edit.")
        # Connectivity changes reflect refreshProjects while retaining the same project/session editor.
        page.evaluate("fixtureConnectivity('A', true)")
        draft = editor.get_by_role("textbox", name="Text of experiment-constraints.md")
        expect(draft).to_have_value("A scoped edit.")
        before = len(page.evaluate("fixtureCalls()"))
        editor.get_by_role("button", name="Save").click()
        expect(draft).to_have_value("A scoped edit.")
        assert len(page.evaluate("fixtureCalls()")) == before, "Known offline save must not dispatch to any machine"
        expect(editor.get_by_role("button", name="Close", exact=True)).to_be_disabled()
        page.evaluate("fixtureConnectivity('A', false)")
        expect(draft).to_have_value("A scoped edit.")
        # Dirty FileDialog takes Escape; the floating panel remains open.
        page.keyboard.press("Escape")
        expect(editor).to_be_visible()
        editor.get_by_role("button", name="Save").click()
        expect(editor.get_by_text("A scoped edit.")).to_be_visible()
        editor.get_by_role("button", name="Close", exact=True).click()
        expect(row).to_be_visible()
        row.click()
        expect(editor.get_by_text("A scoped edit.", exact=True)).to_be_visible()
        editor.get_by_role("button", name="Close", exact=True).click()
        calls = page.evaluate("fixtureCalls()")
        assert any(call["action"] == "memory_save" and call["args"] == {"space": "A", "path": "experiment-constraints.md", "text": "A scoped edit."} for call in calls), calls
        dock.get_by_role("button", name="Canvas", exact=True).click()
        canvas = page.get_by_role("dialog", name="Canvas", exact=True)
        expect(canvas.get_by_text("Experiment outline", exact=True)).to_be_visible()
        expect(canvas.get_by_text("Space-scoped", exact=False)).to_have_count(0)
        expect(canvas.get_by_text("Dataset notes", exact=True)).to_have_count(0)
        canvas_row = canvas.get_by_role("button", name="Experiment outline", exact=False)
        canvas_row.click()
        canvas_preview = page.get_by_role("dialog", name="Experiment outline", exact=True)
        expect(canvas_preview.get_by_text("Canvas plan content.", exact=True)).to_be_visible()
        page.evaluate("fixtureArtifactRevision(3)")
        expect(canvas_preview.get_by_text("Updated canvas content.", exact=True)).to_be_visible()
        page.evaluate("fixtureActivity(true)")
        expect(page.locator(".space-workspace-dock")).to_be_hidden()
        expect(canvas_preview.get_by_text("Updated canvas content.", exact=True)).to_be_visible()
        page.evaluate("fixtureActivity(false)")
        expect(page.locator(".space-workspace-dock")).to_be_visible()
        if os.environ.get("LEEWAY_DOCK_SCREENSHOTS"):
            page.screenshot(path=str(dest / "space-dock-canvas-modal.png"))
        page.keyboard.press("Escape")
        expect(canvas_preview).to_have_count(0)
        expect(canvas_row).to_be_focused()
        dock.get_by_role("button", name="Artifacts", exact=True).click()
        artifacts = page.get_by_role("dialog", name="Artifacts", exact=True)
        expect(artifacts.get_by_text("Dataset notes", exact=True)).to_be_visible()
        expect(artifacts.get_by_text("Space-scoped", exact=False)).to_have_count(0)
        expect(artifacts.get_by_text("Experiment outline", exact=True)).to_have_count(0)
        page.evaluate("fixtureArtifactRevision(1)")
        expect(artifacts.get_by_text("New dataset artifact", exact=True)).to_have_count(0)
        page.evaluate("fixtureArtifactRevision(2)")
        expect(artifacts.get_by_text("New dataset artifact", exact=True)).to_be_visible()
        artifact_row = artifacts.get_by_role("button", name="Dataset notes", exact=False)
        artifact_row.click()
        artifact_preview = page.get_by_role("dialog", name="Dataset notes", exact=True)
        expect(artifact_preview.get_by_text("Artifact file content.", exact=True)).to_be_visible()
        if os.environ.get("LEEWAY_DOCK_SCREENSHOTS"):
            page.screenshot(path=str(dest / "space-dock-artifact-modal.png"))
        artifact_preview.get_by_role("button", name="Close", exact=True).click()
        expect(artifact_preview).to_have_count(0)
        expect(artifact_row).to_be_focused()
        dock.get_by_role("button", name="Skills & plugins", exact=True).click()
        skills = page.get_by_role("dialog", name="Skills & plugins", exact=True)
        expect(skills.get_by_text("Local skill", exact=True)).to_be_visible()
        expect(skills.get_by_text("Space plugin", exact=True)).to_be_visible()
        expect(skills.get_by_text("this Space", exact=True)).to_have_count(0)
        expect(skills.get_by_text("Unselected skill", exact=True)).to_have_count(0)
        expect(skills.get_by_text("Unselected plugin", exact=True)).to_have_count(0)
        skills.get_by_role("button", name="Add skill", exact=True).click()
        expect(skills.get_by_role("button", name="Unselected skill", exact=True)).to_be_visible()
        skills.get_by_role("button", name="Add skill", exact=True).click()
        expect(skills.get_by_text("Unselected skill", exact=True)).to_have_count(0)
        page.evaluate("fixtureDetachSkill()")
        expect(skills.get_by_text("Local skill", exact=True)).to_have_count(0)
        expect(skills.get_by_text("Space plugin", exact=True)).to_be_visible()
        expect(skills.get_by_text("0 skills", exact=True)).to_have_count(0)
        expect(skills.get_by_text("No skills.", exact=True)).to_have_count(0)
        dock.get_by_role("button", name="Space settings", exact=True).click()
        settings = page.get_by_role("dialog", name="Project Northstar settings", exact=True)
        expect(settings.get_by_role("navigation", name="Space settings").get_by_role("button")).to_have_count(4)
        settings.get_by_role("button", name="Models", exact=True).click()
        models = page.get_by_role("dialog", name="Models", exact=False)
        expect(models.get_by_role("button", name="Back to Space settings")).to_be_visible()
        models.get_by_role("button", name="Back to Space settings").click()
        expect(settings).to_be_visible()
        expect(page.locator(".space-workspace-panel")).to_have_count(0)
        page.keyboard.press("Escape")
        expect(settings).to_have_count(0)
        expect(dock.get_by_role("button", name="Space settings", exact=True)).to_be_focused()
        # An obsolete response cannot populate a newly selected Space.
        page.evaluate("fixtureHold('A')")
        memory.click()
        page.wait_for_function("fixturePending('A') > 0")
        page.evaluate("fixtureSwitch('B')")
        expect(panel).to_have_count(0)
        memory.click()
        notes = panel.get_by_role("button", name="notes.md", exact=False)
        expect(notes).to_be_visible()
        page.evaluate("fixtureResolve('A')")
        expect(panel.get_by_text("stale.md", exact=True)).to_have_count(0)
        notes.click()
        second_editor = page.get_by_role("dialog", name="notes.md", exact=True)
        expect(second_editor.get_by_text("Second Space only.", exact=True)).to_be_visible()
        second_editor.get_by_role("button", name="Close", exact=True).click()
        expect(composer).to_have_value("Draft remains here")
        page.evaluate("fixtureTheme('classic','light')")
        if os.environ.get("LEEWAY_DOCK_SCREENSHOTS"):
            page.screenshot(path=str(dest / "space-dock-classic-open.png"))
        page.set_viewport_size({"width": 770, "height": 650})
        pb, db = panel.bounding_box(), dock.bounding_box()
        assert pb["x"] >= 300 and pb["x"] + pb["width"] < db["x"], (pb, db)
        page.evaluate("fixtureSwitch('remote')")
        before = len(page.evaluate("fixtureCalls()"))
        dock.get_by_role("button", name="Skills & plugins", exact=True).click()
        expect(skills.get_by_text("This Space's machine is offline.", exact=False)).to_be_visible()
        assert len(page.evaluate("fixtureCalls()")) == before, "Unsupported remote inventory must not fall back to local IPC"
        memory.click()
        expect(panel.get_by_text("This Space's machine is offline.", exact=False)).to_be_visible()
        expect(panel.get_by_text("host-notes.md", exact=True)).to_have_count(0)
        assert len(page.evaluate("fixtureCalls()")) == before, "Unsupported remote memory must not issue IPC"
        page.evaluate("fixtureSwitch('offline')")
        before = len(page.evaluate("fixtureCalls()"))
        memory.click()
        expect(panel.get_by_text("This Space's machine is offline.", exact=False)).to_be_visible()
        assert len(page.evaluate("fixtureCalls()")) == before, "Offline resource panel issued unexpected IPC"
        page.evaluate("fixtureSwitch('bot')")
        expect(dock).to_have_count(0)
        assert not errors, errors
        print("Production workspace dock: direct resource opening, actual Space settings modal and model defaults, scoped memory edit & save, Escape/focus, stale-response rejection, Classic/Glass and narrow geometry, remote/offline guards, Bot exclusion passed.")
        browser.close()
finally:
    server.terminate()
    server.wait(timeout=15)
