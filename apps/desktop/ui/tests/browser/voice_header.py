"""Actual header/composer voice UI smoke test. Synthetic backend; no microphone/provider call.
Compile fixture: LEEWAY_FIXTURE_OUT=/tmp/leeway-voice-header-fixture npm exec vite -- build --config tests/browser/voice_header.config.ts
Then: LEEWAY_FIXTURE_OUT=/tmp/leeway-voice-header-fixture CHROMIUM_PATH=/path/to/chromium python tests/browser/voice_header.py
Requires Python Playwright.
"""
from functools import partial
from http.server import ThreadingHTTPServer, SimpleHTTPRequestHandler
import os
import threading
from playwright.sync_api import sync_playwright

server = ThreadingHTTPServer(("127.0.0.1",0),partial(SimpleHTTPRequestHandler,directory=os.environ.get("LEEWAY_FIXTURE_OUT","/tmp/leeway-voice-header-fixture")))
threading.Thread(target=server.serve_forever,daemon=True).start()
try:
    with sync_playwright() as p:
        browser=p.chromium.launch(executable_path=os.environ.get("CHROMIUM_PATH"),headless=True,args=["--no-sandbox","--disable-dev-shm-usage","--single-process","--no-zygote","--use-gl=angle","--use-angle=swiftshader"])
        page=browser.new_page(viewport={"width":1280,"height":800},reduced_motion="reduce")
        errors=[]
        page.on("pageerror",lambda error:errors.append(str(error)))
        page.goto(f"http://127.0.0.1:{server.server_port}/tests/browser/voice_header.html",wait_until="domcontentloaded",timeout=90000)
        label="Start voice call (conversation saved in chat)"
        start=page.get_by_role("button",name=label,exact=True)
        start.wait_for(timeout=90000)
        assert page.locator("header[aria-label='Session toolbar']").get_by_role("button",name=label,exact=True).count()==1
        assert page.locator("header[aria-label='Window controls']").get_by_role("button",name="Talk to Atlas",exact=True).is_visible()
        assert page.locator("footer").get_by_role("button",name=label,exact=True).count()==0
        assert page.locator("footer").get_by_role("combobox",name="Message",exact=True).is_visible()
        assert page.get_by_role("button",name="Talk to Atlas",exact=True).is_visible()
        start.click()
        page.get_by_role("button",name="Cancel voice call",exact=True).click()
        start.click()
        page.evaluate("window.fixtureLive()")
        end=page.get_by_role("button",name="End voice call",exact=True)
        assert end.get_attribute("aria-pressed")=="true"
        end.click()
        assert page.evaluate("window.fixtureCalls()")=={"starts":["atlas","atlas"],"stops":2}
        for switch in ["Task fixture","Remote fixture","Project fixture"]:
            page.get_by_role("button",name=switch,exact=True).click()
            assert start.count()==0,switch
        page.get_by_role("button",name="Bot fixture",exact=True).click()
        start.wait_for()
        assert not errors,errors
        print("Voice call starts/cancels/ends in header, no composer Talk button, global Talk retained, no call on task/remote/project fixture.",flush=True)
        browser.close()
finally:
    server.shutdown()
