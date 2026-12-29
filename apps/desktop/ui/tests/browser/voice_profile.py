"""Real voice UI, synthetic backend, no microphone or provider calls.
Build: LEEWAY_FIXTURE_OUT=/tmp/leeway-voice-profile-fixture npm exec vite -- build --config tests/browser/voice_profile.config.ts
Run: CHROMIUM_PATH=/path/to/chromium python tests/browser/voice_profile.py
"""
import os
import threading
from functools import partial
from http.server import ThreadingHTTPServer, SimpleHTTPRequestHandler
from playwright.sync_api import sync_playwright, expect
server = ThreadingHTTPServer(("127.0.0.1", 0), partial(SimpleHTTPRequestHandler, directory=os.environ.get("LEEWAY_FIXTURE_OUT", "/tmp/leeway-voice-profile-fixture")))
threading.Thread(target=server.serve_forever, daemon=True).start()
try:
    with sync_playwright() as p:
        browser = p.chromium.launch(executable_path=os.environ.get("CHROMIUM_PATH"), headless=True, args=["--no-sandbox", "--disable-dev-shm-usage", "--single-process", "--no-zygote", "--disable-gpu"])
        page = browser.new_page(viewport={"width": 1280, "height": 800}, reduced_motion="reduce")
        errors = []
        page.on("pageerror", lambda e: errors.append(str(e)))
        page.goto(f"http://127.0.0.1:{server.server_port}/tests/browser/voice_profile.html")
        page.wait_for_timeout(500)
        page.evaluate("window.fixtureStart()")
        profile = page.get_by_role("region", name="Voice call profile")
        expect(profile.get_by_text("Connecting", exact=True)).to_be_visible()
        expect(profile.get_by_label("Call duration")).to_have_text("0:00")
        expect(profile.get_by_role("button", name="Cancel call")).to_be_visible()
        page.evaluate("""window.fixtureVoice({connecting:false, transcript:[{speaker:'user',text:'Can you review the training plan?'},{speaker:'bot',text:'Yes. Let’s begin with the data pipeline.'}], hearing:'What should I test first?', saying:'Start with a small baseline.', speaking:true, level:0.7})""")
        expect(profile.get_by_text("Can you review the training plan?")).to_be_visible()
        expect(profile.get_by_text("Start with a small baseline.")).to_be_visible()
        expect(profile.get_by_text("What should I test first?")).to_be_visible()
        expect(profile.get_by_role("button", name="End call")).to_be_focused()
        page.wait_for_function("document.querySelector('[aria-label=\"Call duration\"]').textContent !== '0:00'")
        if os.environ.get("LEEWAY_SCREENSHOTS"):
            profile.screenshot(path=os.environ["LEEWAY_SCREENSHOTS"], animations="disabled", timeout=90000)
        profile.get_by_role("button", name="Stop speaking").click()
        assert page.evaluate("window.fixtureCalls().hushes") == 1
        page.evaluate("window.fixtureVoice({connecting:true,hearing:'',saying:'',speaking:false})")
        expect(profile.get_by_text("Reconnecting", exact=True)).to_be_visible()
        assert profile.get_by_label("Call duration").inner_text() != "0:00"
        profile.get_by_role("button", name="End call").click()
        expect(profile).not_to_be_visible()
        assert page.evaluate("window.fixtureCalls().stops") == 1
        page.evaluate("window.fixtureStart('dot')")
        page.get_by_role("button", name="Open call profile").click()
        expect(profile.get_by_text("Connecting", exact=True)).to_be_visible()
        expect(profile.get_by_label("Call duration")).to_have_text("0:00")
        expect(profile.get_by_text("Can you review the training plan?")).not_to_be_visible()
        profile.get_by_role("button", name="Cancel call").click()
        assert page.evaluate("window.fixtureCalls().stops") == 2
        assert not errors, errors
        print("Voice profile, live/settled speakers, elapsed duration, reconnect, End, hush, and compact expansion passed.")
        browser.close()
finally:
    server.shutdown()
