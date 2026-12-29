"""Real compact Island with synthetic voice backend; no mic/provider.
Build: npm exec vite -- build --config tests/browser/voice_island.config.ts
Run: CHROMIUM_PATH=/path/to/chromium python tests/browser/voice_island.py
Optional LEEWAY_SCREENSHOTS directory.
"""
import os
from pathlib import Path
import threading
from functools import partial
from http.server import ThreadingHTTPServer, SimpleHTTPRequestHandler
from playwright.sync_api import sync_playwright, expect
server = ThreadingHTTPServer(("127.0.0.1", 0), partial(SimpleHTTPRequestHandler, directory=os.environ.get("LEEWAY_FIXTURE_OUT", "/tmp/leeway-voice-island-fixture")))
threading.Thread(target=server.serve_forever, daemon=True).start()
try:
    with sync_playwright() as p:
        browser = p.chromium.launch(executable_path=os.environ.get("CHROMIUM_PATH"), headless=True, args=["--no-sandbox","--disable-dev-shm-usage","--single-process","--no-zygote","--disable-gpu"])
        page = browser.new_page(viewport={"width": 1280, "height": 800}, reduced_motion="reduce")
        errors=[]
        page.on("pageerror", lambda e: errors.append(str(e)))
        page.goto(f"http://127.0.0.1:{server.server_port}/tests/browser/voice_island.html")
        page.wait_for_timeout(500)
        panel=page.get_by_role("region", name="Voice call", exact=True)
        page.evaluate("window.fixtureStart('notch','top-centre')")
        expect(panel.get_by_text("Connecting",exact=True)).to_be_visible()
        expect(panel.get_by_label("Call duration")).to_have_text("0:00")
        expect(panel.get_by_role("button",name="Cancel call")).to_be_visible()
        assert panel.locator("img").count()==0
        page.evaluate("""window.fixtureVoice({connecting:false, transcript:[{speaker:'user',text:'Earlier message'},{speaker:'bot',text:'Let us start with the data.'}], hearing:'What should I test first?', level:0.7})""")
        expect(panel.get_by_text("What should I test first?")).to_be_visible()
        expect(panel.get_by_text("Earlier message")).not_to_be_visible()
        page.wait_for_function("document.querySelector('[aria-label=\"Call duration\"]').textContent !== '0:00'")
        for level in (0.1,0.45,0.9,0.3,0.65):
            page.evaluate(f"window.fixtureVoice({{level:{level}}})")
            page.wait_for_timeout(120)
        assert panel.bounding_box()["height"]<110,panel.bounding_box()
        if os.environ.get("LEEWAY_SCREENSHOTS"):
            out=Path(os.environ["LEEWAY_SCREENSHOTS"]);out.mkdir(parents=True,exist_ok=True)
            panel.locator("..").screenshot(path=str(out/"voice-notch-listening.png"), animations="disabled")
        page.evaluate("""window.fixtureVoice({transcript:[{speaker:'user',text:'What should I test first?'}],hearing:'',saying:'Start with a small baseline.',speaking:true,level:0.2})""")
        expect(panel.get_by_text("Start with a small baseline.")).to_be_visible()
        expect(panel.get_by_text("You",exact=True)).to_be_visible()
        assert panel.get_by_text("Atlas",exact=True).count()==2
        for level in (0.2,0.5,0.8,0.4,0.7):
            page.evaluate(f"window.fixtureVoice({{level:{level}}})")
            page.wait_for_timeout(120)
        if os.environ.get("LEEWAY_SCREENSHOTS"):
            panel.locator("..").screenshot(path=str(out/"voice-notch-speaking.png"), animations="disabled")
        # Long partial and settled text must retain the same newest visible words.
        long_text = "OLD PREFIX " + "early material " * 200 + "実験 FINAL TAIL 🧪"
        page.evaluate("(text) => window.fixtureVoice({saying:text})", long_text)
        tail = panel.locator("[data-transcript-tail]").last
        expect(tail).to_contain_text("実験 FINAL TAIL 🧪")
        assert "OLD PREFIX" not in tail.inner_text()
        def final_words_are_visible():
            return tail.evaluate("""el => {
                const text = el.firstElementChild.firstChild;
                const range = document.createRange();
                range.setStart(text, text.length - 'FINAL TAIL 🧪'.length);
                range.setEnd(text, text.length);
                const box = el.getBoundingClientRect();
                return Array.from(range.getClientRects()).every(r => r.top >= box.top - 1 && r.bottom <= box.bottom + 1);
            }""")
        assert final_words_are_visible()
        page.evaluate("(text) => window.fixtureVoice({saying:'',transcript:[{speaker:'bot',text}]})", long_text)
        expect(panel.locator("[data-transcript-tail]")).to_have_count(1)
        expect(tail).to_contain_text("実験 FINAL TAIL 🧪")
        assert final_words_are_visible()
        assert panel.bounding_box()["height"]<110
        panel.get_by_role("button",name="Stop speaking").click()
        assert page.evaluate("window.fixtureCalls().hushes")==1
        page.evaluate("window.fixtureVoice({connecting:true,hearing:'',saying:'',speaking:false})")
        expect(panel.get_by_text("Reconnecting",exact=True)).to_be_visible()
        assert panel.get_by_label("Call duration").inner_text()!="0:00"
        panel.get_by_role("button",name="End call").click()
        expect(panel).not_to_be_visible()
        assert page.evaluate("window.fixtureCalls().stops")==1
        for style, place in [("notch","bottom-centre"),("rounded","top-right"),("dot","top-centre")]:
            page.evaluate(f"window.fixtureStart('{style}','{place}')")
            expect(panel.get_by_text("Connecting",exact=True)).to_be_visible()
            expect(panel.get_by_label("Call duration")).to_have_text("0:00")
            expect(panel.get_by_text("What should I test first?")).not_to_be_visible()
            if style=="notch":
                assert "island-shape-bottom" in panel.locator("..").get_attribute("class")
            elif style=="rounded":
                assert "bg-bg" in panel.locator("..").get_attribute("class")
            assert panel.locator("img").count()==0
            if os.environ.get("LEEWAY_SCREENSHOTS") and style=="rounded":
                panel.locator("..").screenshot(path=str(out/"voice-rounded-top-right.png"),animations="disabled")
            if os.environ.get("LEEWAY_SCREENSHOTS") and style=="notch":
                panel.locator("..").screenshot(path=str(out/"voice-notch-bottom.png"),animations="disabled")
            panel.get_by_role("button",name="Cancel call").click()
            expect(panel).not_to_be_visible()
        assert page.evaluate("window.fixtureCalls().stops")==4
        assert page.evaluate("window.fixtureCalls().sizes.length")>2
        assert not errors,errors
        print("Compact notch: elapsed, actual levels, latest two speech rows, no avatar, end/hush, reconnect, style/placement classes and fit requests passed.")
        browser.close()
finally:
    server.shutdown()
