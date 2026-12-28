"""Actual ReviewPage, ChangesView and FileDiffTab integration test with synthetic backend records.
Compile fixture: LEEWAY_FIXTURE_OUT=/tmp/leeway-review-primitives-fixture npm exec vite -- build --config tests/browser/review_primitives.config.ts
Then: LEEWAY_FIXTURE_OUT=/tmp/leeway-review-primitives-fixture CHROMIUM_PATH=/path/to/chromium python tests/browser/review_primitives.py
Requires Python Playwright.
"""
from functools import partial
from http.server import ThreadingHTTPServer, SimpleHTTPRequestHandler
import os, threading
from playwright.sync_api import sync_playwright

class Quiet(SimpleHTTPRequestHandler):
    def log_message(self,*args):
        pass

server=ThreadingHTTPServer(("127.0.0.1",0),partial(Quiet,directory=os.environ.get("LEEWAY_FIXTURE_OUT","/tmp/leeway-review-primitives-fixture")))
threading.Thread(target=server.serve_forever,daemon=True).start()
try:
    with sync_playwright() as p:
        browser=p.chromium.launch(executable_path=os.environ.get("CHROMIUM_PATH"),headless=True,args=["--no-sandbox","--disable-dev-shm-usage","--single-process","--no-zygote","--use-gl=angle","--use-angle=swiftshader"])
        page=browser.new_page(viewport={"width":1420,"height":860},reduced_motion="reduce")
        errors=[]
        page.on("pageerror",lambda error:errors.append(str(error)))
        def open_route(route):
            page.goto(f"http://127.0.0.1:{server.server_port}/tests/browser/review_primitives.html?route={route}",wait_until="domcontentloaded",timeout=90000)
        def calls(path):
            return page.evaluate("(path)=>window.fixtureReviewCalls().filter(x=>x.path===path)",path)
        def card(path):
            return page.locator(f'section[data-file="{path}"]')
        def assert_root():
            observers=page.evaluate("window.fixtureReviewObservers()")
            assert observers and all(o["scrollRoot"] and o["margin"]=="600px 0px 600px 0px" for o in observers),observers
        def scroll_to_file(path):
            # Nearby placeholders expand as diffs arrive; keep the target visible while that layout settles.
            target=card(path)
            for _ in range(35):
                target.evaluate("(el)=>el.scrollIntoView({block: 'center', behavior: 'instant'})")
                if calls(path): break
                page.wait_for_timeout(200)
            target.locator(".review-code").filter(has_text="new fixture line").wait_for(timeout=90000)
        def toggle(card_or_page):
            card_or_page.get_by_role("button",name="Show the whole file",exact=True).click()
            card_or_page.get_by_role("button",name="Show only the changes",exact=True).click()
        open_route("review")
        first=card("00-first.txt")
        first.locator(".review-code").filter(has_text="new fixture line").wait_for(timeout=90000)
        assert first.get_by_text("+0",exact=True).is_visible()
        assert first.get_by_text("−3",exact=True).is_visible()
        assert card("01-binary.bin").get_by_role("button",name="Show the whole file",exact=True).count()==0
        assert_root()
        assert not calls("40-fixture.txt"),calls("40-fixture.txt")
        toggle(first)
        page.wait_for_function("window.fixtureReviewCalls().filter(x=>x.path==='00-first.txt').length===3")
        assert [c["context"] for c in calls("00-first.txt")]==[3,1000000,3]
        error=card("02-error.txt")
        error.scroll_into_view_if_needed()
        error.get_by_text("Synthetic diff read failed",exact=False).wait_for()
        page.wait_for_timeout(700)
        assert len(calls("02-error.txt"))==1,calls("02-error.txt")
        scroll_to_file("40-fixture.txt")
        assert len(calls("40-fixture.txt"))==1
        before=len(page.evaluate("window.fixtureReviewCalls()"))
        page.get_by_role("button",name="Begin fixture comparison").click()
        page.wait_for_timeout(500)
        assert len(page.evaluate("window.fixtureReviewCalls()"))==before
        page.get_by_role("button",name="Finish fixture comparison").click()
        page.wait_for_function("window.fixtureReviewCalls().some(x=>x.target==='new-feature')")
        print("ReviewPage lazy root, no old comparison load, binary, errors and whole-file actions passed.",flush=True)
        open_route("changes")
        page.locator(".review-code").filter(has_text="new fixture line").wait_for(timeout=90000)
        assert page.get_by_text("+0",exact=True).count()==0
        toggle(page)
        page.wait_for_function("window.fixtureReviewCalls().filter(x=>x.path==='00-first.txt').length===3")
        page.locator('button[title="00-first.txt"]').dblclick()
        card("00-first.txt").wait_for()
        assert_root()
        assert not calls("40-fixture.txt")
        scroll_to_file("40-fixture.txt")
        assert len(calls("40-fixture.txt"))==1
        print("ChangesView selected file and all-files lazy root, compact zero policy and actions passed.",flush=True)
        open_route("file")
        page.locator(".review-code").filter(has_text="new fixture line").wait_for(timeout=90000)
        assert page.get_by_text("+0",exact=True).is_visible()
        page.get_by_role("radio",name="Whole file",exact=True).click()
        page.wait_for_function("window.fixtureReviewCalls().some(x=>x.context===1000000)")
        assert len(calls("00-first.txt"))==2
        open_route("review&fallback=1")
        card("03-fixture.txt").locator(".review-code").filter(has_text="new fixture line").wait_for(timeout=90000)
        assert len(calls("03-fixture.txt"))==1
        assert not page.evaluate("window.fixtureReviewObservers()")
        assert not errors,errors
        print("FileDiffTab counts/eager read/segmented actions and no-observer fallback passed.",flush=True)
        browser.close()
finally:
    server.shutdown()
