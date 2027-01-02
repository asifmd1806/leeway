"""Real-component browser regression for installed workbench choices and project/bot memory races.
After npm ci: LEEWAY_FIXTURE_OUT=/tmp/leeway-workbench-memory-fixture npm exec vite -- build --config tests/browser/workbench_memory.config.ts
Then: CHROMIUM_PATH=/usr/bin/chromium LEEWAY_FIXTURE_OUT=/tmp/leeway-workbench-memory-fixture python tests/browser/workbench_memory.py
Synthetic backend only; requires Python Playwright.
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
url = f"http://127.0.0.1:{port}/tests/browser/workbench_memory.html"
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
                                    args=["--no-sandbox", "--disable-dev-shm-usage", "--single-process", "--no-zygote",
                                          "--use-gl=angle", "--use-angle=swiftshader"])
        page = browser.new_page(viewport={"width": 1400, "height": 900}, reduced_motion="reduce")
        errors = []
        page.on("pageerror", lambda err: errors.append(str(err)))
        page.goto(url, wait_until="domcontentloaded", timeout=150000)
        page.wait_for_function("window.fixturePending?.('A') > 0 && window.fixturePending?.('BA') > 0", timeout=90000)
        full = page.get_by_role("region", name="Full memory")
        compact = page.get_by_role("region", name="Compact memory")
        expect(full.get_by_text("Loading…", exact=True)).to_be_visible()
        page.evaluate("fixtureSetProject('B'); fixtureSetBot('BB')")
        page.wait_for_function("fixturePending('B') > 0 && fixturePending('BB') > 0")
        page.evaluate("fixtureResolveMemory('B', ['b.md']); fixtureResolveMemory('BB', ['bb.md'])")
        expect(full.get_by_text("b.md", exact=True)).to_be_visible()
        expect(compact.get_by_text("bb.md", exact=True)).to_be_visible()
        page.evaluate("fixtureResolveMemory('A', ['stale-project.md']); fixtureResolveMemory('BA', ['stale-bot.md'])")
        page.wait_for_timeout(150)
        expect(full.get_by_text("stale-project.md", exact=True)).to_have_count(0)
        expect(compact.get_by_text("stale-bot.md", exact=True)).to_have_count(0)
        expect(full.get_by_text("b.md", exact=True)).to_be_visible()
        expect(compact.get_by_text("bb.md", exact=True)).to_be_visible()

        # Real bot file read + write, with the captured bot ID; then an ID switch closes its editor and clears old data.
        compact.get_by_role("button", name="bb.md", exact=False).click()
        dialog = page.get_by_role("dialog")
        expect(dialog.get_by_text("Content for BB/bb.md")).to_be_visible()
        expect(dialog.get_by_text("Memory", exact=True)).to_be_visible()
        dialog.get_by_role("button", name="Edit", exact=True).click()
        dialog.get_by_role("textbox", name="Text of bb.md").fill("updated bot")
        dialog.get_by_role("button", name="Save", exact=True).click()
        page.wait_for_function("fixtureCalls().some(c => c.action === 'memory_save' && c.args.project === 'BB' && c.args.path === 'bb.md' && c.args.text === 'updated bot')")
        page.evaluate("fixtureSetBot('BC')")
        expect(dialog).to_have_count(0)
        expect(compact.get_by_text("bb.md", exact=True)).to_have_count(0)
        page.wait_for_function("fixturePending('BC') > 0")
        page.evaluate("fixtureResolveMemory('BC', [], 'all', false)")
        expect(compact.get_by_text("Memory is off in Settings.")).to_be_visible()

        # Existing project file retains its facts, read/save route and reload after close; old reload cannot win.
        full.get_by_role("button", name="b.md", exact=False).click()
        expect(dialog.get_by_text("Content for B/b.md")).to_be_visible()
        expect(dialog.get_by_text("Memory · 12 tokens")).to_be_visible()
        dialog.get_by_role("button", name="Close", exact=True).click()
        page.wait_for_function("fixturePending('B') === 1")
        full.get_by_role("button", name="b.md", exact=False).click()
        expect(dialog.get_by_text("Content for B/b.md")).to_be_visible()
        dialog.get_by_role("button", name="Close", exact=True).click()
        page.wait_for_function("fixturePending('B') === 2")
        page.evaluate("fixtureResolveMemory('B', ['latest.md'], 'last')")
        expect(full.get_by_text("latest.md", exact=True)).to_be_visible()
        page.evaluate("fixtureResolveMemory('B', ['old.md'], 'first')")
        page.wait_for_timeout(150)
        expect(full.get_by_text("old.md", exact=True)).to_have_count(0)
        expect(full.get_by_text("latest.md", exact=True)).to_be_visible()

        # New file begins in edit mode with no memory_read for its absent path.
        full.get_by_role("button", name="New memory file").click()
        full.get_by_role("textbox", name="File name").fill("new-note")
        full.get_by_role("button", name="Create", exact=True).click()
        field = dialog.get_by_role("textbox", name="Text of new-note.md")
        expect(field).to_have_value("")
        field.fill("new project note")
        dialog.get_by_role("button", name="Save", exact=True).click()
        page.wait_for_function("fixtureCalls().some(c => c.action === 'memory_save' && c.args.project === 'B' && c.args.path === 'new-note.md' && c.args.text === 'new project note')")
        assert not page.evaluate("fixtureCalls().some(c => c.action === 'memory_read' && c.args.path === 'new-note.md')")
        page.evaluate("fixtureSetProject('C')")
        expect(dialog).to_have_count(0)
        expect(full.get_by_text("latest.md", exact=True)).to_have_count(0)
        expect(full.get_by_text("Loading…", exact=True)).to_be_visible()
        page.wait_for_function("fixturePending('C') > 0")
        page.evaluate("fixtureRejectMemory('C')")
        expect(full.get_by_text("Error: memory unavailable")).to_be_visible()

        # Locked existing workbench retains raw selection while loading; gets the catalog title when loaded.
        page.evaluate("fixtureProjectDialog('locked', 'installed')")
        expect(dialog.get_by_text("installed", exact=True)).to_be_visible()
        page.wait_for_function("fixtureCatalogPending() > 0")
        page.evaluate("fixtureResolveCatalog()")
        expect(dialog.get_by_text("Installed Lab", exact=True)).to_be_visible()
        expect(dialog.get_by_role("combobox", name="Workbench")).to_have_count(0)
        dialog.get_by_role("button", name="Save", exact=True).click()
        page.wait_for_function("fixtureCreated().some(c => c.cmd === 'update_project')")
        assert not page.evaluate("fixtureCreated().find(c => c.cmd === 'update_project').args.edit.hasOwnProperty('workbench')")
        expect(dialog).to_have_count(0)

        # Uninstalled locked selection remains displayed; error fallback does not reset the underlying form value.
        page.evaluate("fixtureCatalogMode('error'); fixtureProjectDialog('locked-error', 'old-workbench')")
        expect(dialog.get_by_text("old-workbench (not installed)")).to_be_visible()
        expect(dialog.get_by_role("combobox", name="Workbench")).to_have_count(0)
        dialog.get_by_role("button", name="Cancel", exact=True).click()
        expect(dialog).to_have_count(0)

        # Real project creation offers None, installed title and name fallback, never uninstalled entries.
        page.evaluate("fixtureCatalogMode('success'); fixtureWorkdirDefaults('/unrelated/current-chat', '/unrelated/last-chat'); fixtureProjectDialog(null)")
        dialog.get_by_placeholder("Billing").fill("Test project")
        dialog.get_by_role("button", name="Next", exact=True).click()
        folder = dialog.get_by_role("textbox", name="Working folder")
        choose_folder = dialog.get_by_role("button", name="Choose the working folder")
        expect(folder).to_have_value("")
        expect(dialog.get_by_text("Choose an existing folder on this computer.", exact=False)).to_be_visible()
        if os.environ.get("LEEWAY_SCREENSHOTS"):
            page.screenshot(path=str(Path(os.environ["LEEWAY_SCREENSHOTS"]) / "space-location-blank.png"))
        dialog.get_by_role("button", name="Next", exact=True).click()
        expect(dialog.get_by_text("Choose the working folder.", exact=True)).to_be_visible()
        expect(folder).to_have_value("")
        choose_folder.click()
        page.wait_for_function("fixtureFolderPending() === 1")
        assert page.evaluate("fixtureFolderCalls().at(-1).start === null")
        page.evaluate("fixtureResolveFolder(null)")
        expect(folder).to_have_value("")
        choose_folder.click()
        page.wait_for_function("fixtureFolderPending() === 1")
        page.evaluate("fixtureResolveFolder('/demo/new')")
        expect(folder).to_have_value("/demo/new")
        expect(dialog.get_by_text("Choose the working folder.", exact=True)).to_have_count(0)
        if os.environ.get("LEEWAY_SCREENSHOTS"):
            page.screenshot(path=str(Path(os.environ["LEEWAY_SCREENSHOTS"]) / "space-location-selected.png"))
        dialog.get_by_role("button", name="Next", exact=True).click()
        dialog.get_by_role("button", name="Back", exact=True).click()
        expect(folder).to_have_value("/demo/new")
        dialog.get_by_role("button", name="Next", exact=True).click()
        choice = dialog.get_by_role("radiogroup", name="Workbench")
        expect(choice).to_be_visible()
        expect(page.get_by_role("radio", name="None", exact=True)).to_be_visible()
        expect(page.get_by_role("radio", name="Installed Lab", exact=True)).to_be_visible()
        expect(page.get_by_role("radio", name="fallback-name", exact=True)).to_be_visible()
        expect(page.get_by_role("radio", name="Not Installed", exact=True)).to_have_count(0)
        page.get_by_role("radio", name="fallback-name", exact=True).click()
        dialog.get_by_role("button", name="Next", exact=True).click()
        expect(dialog.get_by_text("Choose tools")).to_be_visible()
        expect(dialog.get_by_text("workspace-skill · Workspace", exact=True)).to_be_visible()
        assert page.evaluate("fixtureInventoryCalls().every(c => c.workdir.kind === 'local' && c.workdir.path === '/demo/new')")
        expect(dialog.get_by_role("checkbox", name="Select Scoped plugin")).to_be_visible()
        expect(dialog.get_by_role("checkbox", name="Select Disabled plugin")).to_have_count(0)
        expect(dialog.get_by_role("checkbox", name="Select Global plugin")).not_to_be_checked()
        expect(dialog.get_by_role("checkbox", name="Select workspace-skill · Workspace")).not_to_be_checked()
        dialog.get_by_role("checkbox", name="Select workspace-skill · Built-in").check()
        dialog.get_by_role("checkbox", name="Select workspace-skill · Workspace").check()
        expect(dialog.get_by_role("checkbox", name="Select workspace-skill · Built-in")).not_to_be_checked()
        expect(dialog.get_by_role("checkbox", name="Select Broken plugin")).to_have_count(0)
        dialog.get_by_role("checkbox", name="Select Scoped plugin").check()
        dialog.get_by_role("button", name="Create Space", exact=True).click()
        page.wait_for_function("fixtureCreated().some(c => c.cmd === 'create_space_with_resources' && c.args.draft.workbench === 'fallback-name')")
        assert page.evaluate("fixtureCreated().find(c => c.cmd === 'create_space_with_resources').args.plugins.join(',')") == "scoped@local"
        assert page.evaluate("fixtureCreated().find(c => c.cmd === 'create_space_with_resources').args.skills[0].origin") == "project"
        assert page.evaluate("(() => { const d=fixtureCreated().find(c=>c.cmd==='create_space_with_resources').args.draft; return !('section' in d) && !('kind' in d); })()")
        page.wait_for_function("fixtureCreated().some(c => c.cmd === 'open_space_primary' && c.args.id === 'created')")
        expect(dialog).to_have_count(0)
        assert page.evaluate("fixtureCreated().filter(c => c.cmd === 'create_space_with_resources').length") == 1

        # The independent Space model does not create synthetic remote projects.
        before_inventory = page.evaluate("fixtureInventoryCalls().length")
        before_creation = page.evaluate("fixtureCreated().length")
        # Even with an empty current-chat path, the previous global setting is not a Space default.
        page.evaluate("fixtureWorkdirDefaults('', '/unrelated/last-chat'); fixtureProjectDialog(null)")
        dialog.get_by_placeholder("Billing").fill("Remote Space")
        dialog.get_by_role("button", name="Next", exact=True).click()
        expect(folder).to_have_value("")
        folder.fill("/demo/local-only")
        dialog.get_by_role("button", name="Add a source folder").click()
        dialog.get_by_role("textbox", name="Source folder").fill("/demo/source")
        choose_folder.click()
        page.wait_for_function("fixtureFolderPending() === 1")
        assert page.evaluate("fixtureFolderCalls().at(-1).start === '/demo/local-only'")
        dialog.get_by_role("combobox", name="Computer").click()
        page.get_by_role("option", name="research-node", exact=False).click()
        expect(folder).to_have_value("")
        expect(dialog.get_by_role("textbox", name="Source folder")).to_have_count(0)
        # A late local native picker answer may not become the selected remote path.
        page.evaluate("fixtureResolveFolder('/demo/stale-local')")
        expect(folder).to_have_value("")
        folder.fill("/srv/research")
        dialog.get_by_role("button", name="Next", exact=True).click()
        expect(dialog.get_by_text("Remote Space creation is not available yet. Choose this computer.", exact=True)).to_be_visible()
        assert page.evaluate("fixtureInventoryCalls().length") == before_inventory
        assert page.evaluate("fixtureCreated().length") == before_creation
        assert not page.evaluate("fixtureCreated().some(c => c.cmd === 'create_project')")
        dialog.get_by_role("combobox", name="Computer").click()
        page.get_by_role("option", name="This computer", exact=True).click()
        expect(folder).to_have_value("")
        expect(dialog.get_by_text("Remote Space creation is not available yet. Choose this computer.", exact=True)).to_have_count(0)
        # The native picker may still answer after the wizard was cancelled; a fresh wizard starts empty.
        choose_folder.click()
        page.wait_for_function("fixtureFolderPending() === 1")
        dialog.get_by_role("button",name="Cancel",exact=True).click()
        expect(dialog).to_have_count(0)
        page.evaluate("fixtureProjectDialog(null)")
        dialog.get_by_placeholder("Billing").fill("Fresh Space")
        dialog.get_by_role("button", name="Next", exact=True).click()
        page.evaluate("fixtureResolveFolder('/demo/closed-draft')")
        expect(folder).to_have_value("")
        dialog.get_by_role("button",name="Cancel",exact=True).click()
        expect(dialog).to_have_count(0)
        assert page.evaluate("fixtureCreated().filter(c => c.cmd === 'open_space_primary').length") == 1

        # Actual bot wizard shows loading, then the same installed choices and sends the selected value.
        page.evaluate("fixtureCatalogMode('defer'); fixtureBotDialog()")
        dialog.get_by_role("button", name="Skip portrait").click()
        dialog.get_by_placeholder("Scout", exact=True).fill("Installed bot")
        dialog.locator("textarea").fill("Test purpose")
        dialog.get_by_role("button", name="Next", exact=True).click()
        dialog.get_by_role("button", name="Next", exact=True).click()
        expect(dialog.get_by_text("Loading…", exact=True)).to_be_visible()
        page.wait_for_function("fixtureCatalogPending() > 0")
        page.evaluate("fixtureResolveCatalog()")
        choice = dialog.get_by_role("combobox", name="Workbench")
        expect(choice).to_be_visible()
        choice.click()
        expect(page.get_by_role("option", name="fallback-name", exact=True)).to_be_visible()
        expect(page.get_by_role("option", name="Not Installed", exact=True)).to_have_count(0)
        page.get_by_role("option", name="Installed Lab", exact=True).click()
        dialog.get_by_role("button", name="Create bot", exact=True).click()
        page.wait_for_function("fixtureCreated().some(c => c.cmd === 'create_bot' && c.args.workbench === 'installed')")
        expect(dialog).to_have_count(0)

        # A failed catalog lookup still offers None, without changing the form's initial value.
        page.evaluate("fixtureCatalogMode('error'); fixtureBotDialog()")
        dialog.get_by_role("button", name="Skip portrait").click()
        dialog.get_by_placeholder("Scout", exact=True).fill("Test bot")
        dialog.locator("textarea").fill("Test purpose")
        dialog.get_by_role("button", name="Next", exact=True).click()
        dialog.get_by_role("button", name="Next", exact=True).click()
        choice = dialog.get_by_role("combobox", name="Workbench")
        expect(choice).to_be_visible()
        choice.click()
        expect(page.get_by_role("option", name="None", exact=True)).to_be_visible()
        expect(page.get_by_role("option")).to_have_count(1)
        page.get_by_role("option", name="None", exact=True).click()
        dialog.get_by_role("button", name="Create bot", exact=True).click()
        page.wait_for_function("fixtureCreated().some(c => c.cmd === 'create_bot' && c.args.workbench === null)")
        assert not errors, errors
        print("PASS: actual project/bot memory views, stale switch/reload, file routes & edit semantics, real project and bot workbench dialogs")
        browser.close()
finally:
    server.terminate()
    server.wait(timeout=15)
