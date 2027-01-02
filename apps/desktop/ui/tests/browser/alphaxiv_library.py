"""Actual production App's Research Library with a local synthetic backend. Reuses spaces_app.html.
Build: LEEWAY_FIXTURE_OUT=/tmp/leeway-research-fixture npm exec vite -- build --config tests/browser/spaces_app.config.ts
Run: CHROMIUM_PATH=/path/to/chromium LEEWAY_FIXTURE_OUT=/tmp/leeway-research-fixture python tests/browser/alphaxiv_library.py
"""
from pathlib import Path
import os
import re
import socket
import subprocess
import sys
import time
import urllib.request
from playwright.sync_api import sync_playwright, expect

with socket.socket() as sock:
    sock.bind(("127.0.0.1", 0))
    port = sock.getsockname()[1]
server = subprocess.Popen(
    [sys.executable, "-m", "http.server", str(port), "--bind", "127.0.0.1", "--directory", os.environ["LEEWAY_FIXTURE_OUT"]],
    stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
)
url = f"http://127.0.0.1:{port}/tests/browser/spaces_app.html?alphaxiv=1"
screens = os.environ.get("LEEWAY_SCREENSHOTS")
try:
    for _ in range(50):
        try:
            urllib.request.urlopen(url, timeout=1).close()
            break
        except OSError:
            time.sleep(0.2)
    else:
        raise RuntimeError("fixture did not start")
    with sync_playwright() as p:
        browser = p.chromium.launch(executable_path=os.environ.get("CHROMIUM_PATH"), headless=True,
                                    args=["--no-sandbox", "--disable-dev-shm-usage", "--single-process", "--no-zygote", "--disable-gpu"])
        page = browser.new_page(viewport={"width": 1440, "height": 900}, reduced_motion="reduce")
        errors = []
        page.on("pageerror", lambda err: errors.append(err.stack or str(err)))
        page.goto(url, wait_until="domcontentloaded", timeout=120000)
        page.get_by_role("navigation", name="Open a view").get_by_role("button", name="Library", exact=True).click()
        expect(page.get_by_role("button", name="My Library", exact=True)).to_have_attribute("aria-pressed", "true")
        expect(page.get_by_text("Existing local paper", exact=True)).to_be_visible()
        assert page.evaluate("fixtureCalls().filter(c=>c.cmd==='library' && c.args.action.startsWith('alphaxiv')).length") == 0
        page.get_by_role("button", name="alphaXiv", exact=True).click()
        expect(page.get_by_label("alphaXiv folder")).to_have_value("reading")
        assert page.evaluate("fixtureCalls().filter(c=>c.cmd==='library' && c.args.action==='alphaxiv_folders').length") == 1
        title = "Byte Latent Transformer: Patches Scale Better Than Tokens"
        expect(page.get_by_text(title, exact=True)).to_be_visible()
        expect(page.get_by_text("Showing 3 of 52 papers")).to_be_visible()
        expect(page.get_by_role("button", name="Import My reading notes (private)", exact=True)).to_have_count(0)
        if screens:
            page.screenshot(path=str(Path(screens) / "alphaxiv-saved-glass.png"))
        page.get_by_role("button", name=f"Open {title} on alphaXiv", exact=True).click()
        assert page.evaluate("fixtureCalls().filter(c=>c.cmd==='open_link').at(-1).args.url") == "https://www.alphaxiv.org/abs/2412.09871"
        page.get_by_label("alphaXiv folder").select_option("completed")
        expect(page.get_by_text("No papers in this folder.", exact=True)).to_be_visible()
        page.get_by_label("alphaXiv folder").select_option("reading")

        search = page.get_by_role("searchbox", name="Find a paper on alphaXiv")
        search.fill("Byte Latent Transformer")
        page.get_by_role("button", name="Find", exact=True).click()
        expect(page.get_by_text(title, exact=True)).to_be_visible()
        expect(page.get_by_text("Results for “Byte Latent Transformer”", exact=True)).to_be_visible()
        if screens:
            page.screenshot(path=str(Path(screens) / "alphaxiv-search-glass.png"))
        search.fill("missing")
        page.get_by_role("button", name="Find", exact=True).click()
        expect(page.get_by_text("No paper matches.")).to_be_visible()
        search.fill("slow")
        page.get_by_role("button", name="Find", exact=True).click()
        page.get_by_role("button", name="Back to saved papers").click()
        page.wait_for_timeout(900)
        expect(page.get_by_label("alphaXiv folder")).to_be_visible()
        expect(page.get_by_text("Results for “slow”", exact=True)).to_have_count(0)
        page.get_by_role("button", name=f"Import {title}", exact=True).click()
        expect(page.get_by_text("This paper has no PDF yet.")).to_be_visible()
        assert page.evaluate("fixtureCalls().filter(c=>c.cmd==='library'&&c.args.action==='alphaxiv_import').at(-1).args.args.space") == "northstar"
        # Close the imported paper tab; re-open the Library via its existing workbench tab.
        page.get_by_role("tab", name="Library", exact=True).click()
        # The local library shows the new import and existing data.
        if page.get_by_role("button", name="alphaXiv", exact=True).get_attribute("aria-pressed") == "true":
            page.get_by_role("button", name="My Library", exact=True).click()
        expect(page.get_by_text("Existing local paper", exact=True)).to_be_visible()
        expect(page.get_by_role("button", name=re.compile("^" + re.escape(title)))).to_be_visible()
        second = "A Research Notebook on Efficient Language Models"
        page.get_by_role("button", name="alphaXiv", exact=True).click()
        expect(page.get_by_role("button", name=f"Import {second}", exact=True)).to_be_visible()
        page.get_by_role("button", name=f"Import {second}", exact=True).click()
        page.get_by_role("button", name="My Library", exact=True).click()
        expect(page.get_by_role("button", name=re.compile("^" + re.escape(second)))).to_be_visible()
        expect(page.get_by_role("tab", name="Library", exact=True)).to_have_attribute("aria-selected", "true")

        expect(page.get_by_text("Added to the library. PDF unavailable.", exact=True)).to_have_count(0, timeout=10000)
        page.evaluate("fixtureAlphaMode('auth')")
        page.get_by_role("button", name="alphaXiv", exact=True).click()
        expect(page.get_by_role("alert").filter(has_text="Settings > Research")).to_be_visible()
        expect(page.get_by_role("button", name="Research settings", exact=True)).to_be_visible()
        if screens:
            page.screenshot(path=str(Path(screens) / "alphaxiv-auth-glass.png"))
        page.get_by_role("button", name="Research settings", exact=True).click()
        settings = page.get_by_role("dialog")
        expect(settings.get_by_text("alphaXiv", exact=True)).to_be_visible()
        settings.get_by_role("button", name="Close settings", exact=True).click()
        page.evaluate("fixtureAlphaMode('offline')")
        page.get_by_role("button", name="Retry", exact=True).click()
        expect(page.get_by_role("alert").filter(has_text="Check the connection")).to_be_visible()
        page.evaluate("fixtureAlphaMode('empty')")
        page.get_by_role("button", name="Retry", exact=True).click()
        expect(page.get_by_text("No saved folders on alphaXiv.")).to_be_visible()
        page.evaluate("fixtureAlphaMode('connected')")
        page.get_by_role("button", name="Refresh alphaXiv library", exact=True).click()
        expect(page.get_by_role("button", name=f"Open {title}", exact=True)).to_be_visible()
        page.evaluate("fixtureAppearance('classic')")
        page.set_viewport_size({"width": 1100, "height": 780})
        if screens:
            page.screenshot(path=str(Path(screens) / "alphaxiv-saved-classic.png"))
        assert not errors, errors
        print("PASS: actual App Library local data, saved folders, title search/empty/stale, explicit import and open, auth/offline/retry, no automatic calls.")
        browser.close()
finally:
    server.terminate()
    server.wait(timeout=10)
