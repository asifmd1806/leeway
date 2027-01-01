"""Browser smoke test of the built schedules UI with synthetic local backend records.

The product's upcoming_week uses the Rust recurrence engine; these deterministic fixture occurrences test only UI wiring.
Run npm run build, then CHROMIUM_PATH=/path/to/chromium python tests/browser/schedules_agenda.py.
Set LEEWAY_SCREENSHOTS to save actual application screenshots.
"""
from datetime import datetime, timedelta, timezone
from http.server import ThreadingHTTPServer, SimpleHTTPRequestHandler
from pathlib import Path
from urllib.parse import urlparse
import json
import os
import re
import tempfile
import threading
import time
from playwright.sync_api import sync_playwright

ROOT = Path(__file__).resolve().parents[2] / "dist"
OUT = Path(os.environ.get("LEEWAY_SCREENSHOTS", tempfile.mkdtemp(prefix="leeway-schedules-")))
OUT.mkdir(parents=True, exist_ok=True)
# Monday, 9:02 AM, a stable fictional scheduling context (server's clock, not the viewer's real time).
NOW = datetime(2026, 12, 28, 9, 2, tzinfo=timezone.utc)
MON = NOW.replace(hour=0, minute=0)
TS = lambda d: int(d.timestamp())
BOTS = [
    dict(id=id, name=name, kind="bot", workdir={"kind": "local", "path": f"/demo/{id}"}, sources=[], pinned=False,
         archived=False, chats=1, archived_chats=0, last_active=TS(NOW), model="openai/gpt-5", picture={"kind": "icon", "name": icon},
         permissions="allow_safe", paused=paused, purpose="Coordinate accurate, useful work.", chat=f"chat-{id}", dismissed=[])
    for id, name, icon, paused in [
        ("research", "Research Bot", "avatar-atlas", False), ("ops", "Ops Bot", "avatar-echo", False),
        ("models", "ML Platform", "avatar-orbit", False), ("release", "Release Bot", "avatar-bolt", False),
        ("writer", "Project Agent", "avatar-prism", False), ("resting", "Resting Bot", "avatar-botanist", True),
    ]
]

def at(day, hour, minute=0):
    return MON + timedelta(days=day, hours=hour, minutes=minute)


def schedule(id, name, description, bot, due, when, paused=False, ended=False):
    return dict(id=id, name=name, description=description, instructions=description, bot=bot, project=bot, when=when,
                permissions={"mode": "auto"}, paused=paused, ended=ended, created=TS(NOW)-86400*10, updated=TS(NOW),
                next_run=TS(due) if due else None, describe="", allows="Auto-approve", runs=[dict(id=f"last-{id}", due=TS(NOW)-86400,
                started=TS(NOW)-86400, finished=TS(NOW)-86300, status="done", trigger="schedule", summary="Completed the previous check.")])


SCHEDULES = [
    schedule("daily", "Daily research review", "Scan key sources and summarize new findings.", "research", at(0, 9, 30), {"every": "daily", "times": ["09:30"]}),
    schedule("inbox", "Inbox triage", "Process new messages and surface actions.", "ops", at(0, 12), {"every": "daily", "times": ["12:00"]}),
    schedule("registry", "Model registry check", "Validate registered models and report changes.", "models", at(1, 9), {"every": "daily", "times": ["09:00"]}),
    schedule("release", "Release verification", "Run post-release checks and summarize results.", "release", at(1, 14), {"every": "weekly", "days": ["tue", "thu"], "times": ["14:00"]}),
    schedule("weekly", "Weekly project summary", "Compile progress, risks and next steps.", "writer", at(4, 10), {"every": "weekly", "days": ["fri"], "times": ["10:00"]}),
    schedule("backup", "Workspace backup", "Check recent workspace artifacts.", None, at(6, 18), {"every": "weekly", "days": ["sun"], "times": ["18:00"]}),
    schedule("paused", "Cost review", "Review API usage and flag unexpected costs.", "ops", None, {"every": "daily", "times": ["16:00"]}, paused=True),
    schedule("botpaused", "Quiet research", "Collect the latest references.", "resting", at(0, 14), {"every": "daily", "times": ["14:00"]}),
]
# Intentionally long instructions, an ended routine with no instructions, and one approval-waiting run.
SCHEDULES[0]["instructions"] = "Review the latest research sources.\nSummarize important findings and cite original papers.\nFlag anything requiring follow-up.\n" + "Additional guidance for a thorough research review. " * 50 + "\nEnd of the long instructions."
SCHEDULES[2]["runs"].append(dict(id="running-registry", due=TS(NOW), started=TS(NOW), status="running", trigger="manual", waiting={"tool":"bash", "what":"check synthetic catalog", "reason":"Fixture approval required"}))
SCHEDULES.append(schedule("ended", "Finished campaign", "", "ops", None, {"every":"daily", "times":["08:00"]}, ended=True))
SCHEDULES[-1]["runs"] = []
INFO = dict(version="0.1.245", home="/demo", settings={"provider":"openai","model":"gpt-5","last_workdir":"/demo"},
            effective={"provider":"openai","model":"gpt-5"}, providers=[{"id":"openai","name":"OpenAI","key":"saved","models":["gpt-5"]}],
            plugins=[], keys={}, chatgpt={"signed_in":True}, legacy_ui={"appearance":{"style":"glass","theme":"dark","glass_background":"sunset","accent":"violet"}})
CALLS=[]

def wait_call(action, args):
    deadline=time.monotonic()+10
    while (action,args) not in CALLS and time.monotonic()<deadline:
        time.sleep(0.02)
    assert (action,args) in CALLS, (action,args,CALLS)


def week(offset):
    # Explicit synthetic fixture times; not a second production recurrence implementation.
    events={"daily":[(i,9,30) for i in range(7)], "inbox":[(i,12,0) for i in range(7)],
            "registry":[(i,9,0) for i in range(1 if offset==0 else 0,7)], "release":[(1,14,0),(3,14,0)],
            "weekly":[(4,10,0)], "backup":[(6,18,0)]}
    rows=[]
    for day in range(7):
        date=MON+timedelta(days=offset*7+day)
        occ=[]
        for item in SCHEDULES:
            if item["paused"] or item["ended"] or item["bot"]=="resting":
                continue
            for d,h,m in events.get(item["id"],[]):
                if d==day:
                    due=TS(date+timedelta(hours=h,minutes=m))
                    if due>=TS(NOW): occ.append({"schedule":item["id"],"due":due})
        rows.append({"date":date.date().isoformat(),"occurrences":sorted(occ,key=lambda r:r["due"]),"truncated":False})
    return dict(offset=offset,today=MON.date().isoformat(),timezone="UTC",days=rows)


class Server(SimpleHTTPRequestHandler):
    def __init__(self,*args,**kwargs): super().__init__(*args,directory=str(ROOT),**kwargs)
    def log_message(self,*args): pass
    def json(self,value):
        blob=json.dumps(value).encode(); self.send_response(200); self.send_header("Content-Type","application/json"); self.send_header("Content-Length",str(len(blob))); self.end_headers(); self.wfile.write(blob)
    def do_GET(self):
        path=urlparse(self.path).path
        if path=="/auth/status": return self.json({"signed_in":True})
        return super().do_GET()
    def do_POST(self):
        path=urlparse(self.path).path
        payload=json.loads(self.rfile.read(int(self.headers.get("Content-Length","0"))) or b"{}")
        cmd=path.split("/")[-1]
        if cmd=="events":
            blob=b'data: {}\n\n'; self.send_response(200); self.send_header("Content-Type","text/event-stream"); self.end_headers(); self.wfile.write(blob); self.wfile.flush(); time.sleep(10); return
        if cmd=="schedules":
            action=payload.get("action"); args=payload.get("args",{}); CALLS.append((action,args))
            if action=="list": return self.json(dict(schedules=SCHEDULES,runners=[],timezone="UTC",now=TS(NOW)))
            if action=="upcoming_week": return self.json(week(args.get("offset",0)))
            if action=="preview": return self.json(dict(describe="every day",next=[TS(at(1,9)),TS(at(2,9)),TS(at(3,9))],ends=None))
            if action in ["pause","resume"]:
                row=next(s for s in SCHEDULES if s["id"]==args["key"]); row["paused"]=action=="pause"
                row["next_run"]=None if row["paused"] else TS(at(0,12)); return self.json(row)
            if action=="run_now": return self.json({"run":"test-run"})
            if action in ["answer","stop"]:
                row=next(s for s in SCHEDULES if s["id"]==args["key"])
                run=next(r for r in row["runs"] if r["id"]==args["run"])
                if action=="answer": run.pop("waiting",None)
                else: run["stop"]=True
                return self.json({"ok":True})
        records={"get_app_info":INFO,"list_bots":BOTS,"list_projects":[],"list_sessions":[],"list_sections":[],"list_workbenches":{"workbenches":[]},"configured_models":[],"notifications":{"items":[],"unread":0},"artifacts":{"artifacts":[],"missing":[],"jobs":[],"done":[],"now":TS(NOW)}}
        return self.json(records.get(cmd, []))


server=ThreadingHTTPServer(("127.0.0.1",0),Server)
threading.Thread(target=server.serve_forever,daemon=True).start()
with sync_playwright() as p:
    browser=p.chromium.launch(executable_path=os.environ.get("CHROMIUM_PATH"),headless=True,args=["--no-sandbox","--disable-dev-shm-usage","--single-process","--no-zygote","--use-gl=angle","--use-angle=swiftshader"])
    page=browser.new_page(viewport={"width":1500,"height":1000},device_scale_factor=1,reduced_motion="reduce")
    errors=[]; page.on("pageerror",lambda e: errors.append(e.stack or str(e)))
    page.goto(f"http://127.0.0.1:{server.server_port}/",wait_until="domcontentloaded")
    page.get_by_role("button",name="Expand",exact=True).click()
    page.get_by_role("button",name="Scheduled",exact=True).click()
    page.get_by_role("heading",name="Schedules",exact=True).wait_for()
    page.get_by_role("region",name="Upcoming agenda").wait_for()
    assert page.get_by_role("radio",name="Agenda",exact=True).get_attribute("aria-checked")=="true"
    assert page.get_by_role("region",name="Today",exact=True).get_by_role("button",name="Select Daily research review").is_visible()
    assert page.get_by_role("region",name="Tomorrow",exact=True).get_by_role("button",name="Select Model registry check").is_visible()
    assert page.get_by_role("region",name="This week",exact=True).get_by_role("button",name="Select Weekly project summary").is_visible()
    assert page.get_by_role("region",name="Not upcoming",exact=True).get_by_role("button",name="Select Quiet research").is_visible()
    assert page.get_by_role("complementary",name="Selected schedule").get_by_role("heading",name="Daily research review").is_visible()
    inspector=page.get_by_role("complementary",name="Selected schedule")
    assert inspector.get_by_role("tab",name="Instructions").get_attribute("aria-selected")=="true"
    full=inspector.get_by_role("button",name="Read full instructions",exact=True)
    full.wait_for()
    preview=inspector.get_by_role("tabpanel").locator("p").first
    assert preview.evaluate("(el)=>el.scrollHeight>el.clientHeight")
    assert preview.evaluate("(el)=>getComputedStyle(el).webkitLineClamp")=="3"
    full.click()
    less=inspector.get_by_role("button",name="Show less",exact=True)
    assert less.get_attribute("aria-expanded")=="true"
    assert preview.evaluate("(el)=>el.scrollHeight>=el.clientHeight")
    page.screenshot(path=str(OUT/"leeway-routine-expanded-glass.png"),animations="disabled",timeout=90000)
    less.click()
    full.wait_for()
    inspector.get_by_role("button",name="More for Daily research review").click()
    assert page.get_by_role("menuitem",name="Delete",exact=True).is_visible()
    assert page.get_by_role("menuitem",name="Edit",exact=True).count()==0
    page.keyboard.press("Escape")
    inspector.get_by_role("button",name="Edit Daily research review",exact=True).click()
    page.get_by_role("dialog").get_by_role("heading",name="Edit Daily research review",exact=True).wait_for()
    page.get_by_role("button",name="Cancel",exact=True).click()
    inspector.get_by_role("tab",name=re.compile("Runs")).click()
    assert inspector.get_by_role("tab",name=re.compile("Runs")).get_attribute("aria-selected")=="true"
    assert inspector.get_by_text("Completed the previous check.",exact=True).is_visible()
    inspector.get_by_role("tab",name="Instructions").click()
    page.screenshot(path=str(OUT/"leeway-schedules-agenda.png"),animations="disabled",timeout=90000)
    page.get_by_role("button",name="Select Inbox triage").click()
    assert page.get_by_role("complementary",name="Selected schedule").get_by_role("heading",name="Inbox triage").is_visible()
    assert inspector.get_by_role("button",name="Read full instructions",exact=True).count()==0
    page.get_by_role("switch",name="Pause Inbox triage").click()
    page.get_by_role("switch",name="Resume Inbox triage").wait_for()
    assert ("pause",{"key":"inbox"}) in CALLS
    page.get_by_role("switch",name="Resume Inbox triage").click()
    page.get_by_role("switch",name="Pause Inbox triage").wait_for()
    page.get_by_role("radio",name="Calendar",exact=True).click()
    cal=page.get_by_role("region",name="Upcoming calendar")
    event=cal.get_by_role("button",name="Edit Daily research review at",exact=False)
    event.first.wait_for()
    assert event.count()==7
    assert not cal.get_by_role("button",name="Edit Quiet research at",exact=False).count()
    assert ("upcoming_week",{"offset":0}) in CALLS
    page.get_by_text("Inbox triage runs again:",exact=False).wait_for(state="hidden")
    page.screenshot(path=str(OUT/"leeway-schedules-calendar.png"),animations="disabled",timeout=90000)
    page.get_by_role("button",name="Next week",exact=True).click()
    cal.get_by_text("Jan 4",exact=False).first.wait_for()
    assert ("upcoming_week",{"offset":1}) in CALLS
    page.get_by_role("button",name="Today",exact=True).click()
    event.first.wait_for()
    event.first.click()
    dialog=page.get_by_role("dialog")
    dialog.get_by_role("heading",name="Edit Daily research review",exact=True).wait_for()
    page.screenshot(path=str(OUT/"leeway-schedules-calendar-edit.png"),animations="disabled",timeout=90000)
    dialog.get_by_role("button",name="Cancel",exact=True).click()
    inspector.get_by_role("heading",name="Daily research review",exact=True).wait_for()
    inspector.get_by_role("button",name="Read full instructions",exact=True).wait_for()
    page.screenshot(path=str(OUT/"leeway-routine-calendar-active-glass.png"),animations="disabled",timeout=90000)
    # Paused schedule keeps manual run. Only automatic runs resume.
    page.get_by_role("button",name="Select Cost review",exact=True).click()
    assert inspector.get_by_role("button",name="Run Cost review now",exact=True).is_visible()
    assert inspector.get_by_role("button",name="Resume Cost review",exact=True).is_visible()
    assert inspector.get_by_role("region",name="Automatic schedule").get_by_text("Paused",exact=True).is_visible()
    page.screenshot(path=str(OUT/"leeway-routine-paused-glass.png"),animations="disabled",timeout=90000)
    inspector.get_by_role("button",name="Run Cost review now",exact=True).click()
    wait_call("run_now",{"key":"paused"})
    page.get_by_text("Cost review is running.",exact=False).wait_for(state="hidden")
    # The selected ended routine has manual Run now, no pause/resume, and no empty Instructions tab.
    page.get_by_role("button",name="Select Finished campaign",exact=True).click()
    assert inspector.get_by_role("button",name="Run Finished campaign now",exact=True).is_visible()
    assert inspector.get_by_role("button",name=re.compile("Pause|Resume")).count()==0
    assert inspector.get_by_role("tab",name="Instructions",exact=True).count()==0
    assert inspector.get_by_role("region",name="Runs").get_by_text("No runs. It has ended.",exact=True).is_visible()
    page.screenshot(path=str(OUT/"leeway-routine-ended-glass.png"),animations="disabled",timeout=90000)
    inspector.get_by_role("button",name="Run Finished campaign now",exact=True).click()
    wait_call("run_now",{"key":"ended"})
    page.get_by_text("Finished campaign is running.",exact=False).wait_for(state="hidden")
    calendar_run=cal.get_by_role("button",name="Edit Model registry check at",exact=False).first
    calendar_run.click()
    page.get_by_role("dialog").get_by_role("heading",name="Edit Model registry check",exact=True).wait_for()
    page.get_by_role("dialog").get_by_role("button",name="Cancel",exact=True).click()
    assert inspector.get_by_role("tab",name=re.compile("Runs")).get_attribute("aria-selected")=="true"
    assert inspector.get_by_role("button",name="Stop Model registry check's run",exact=True).is_visible()
    assert inspector.get_by_role("button",name="Run Model registry check now",exact=True).count()==0
    assert inspector.get_by_text("Fixture approval required",exact=False).is_visible()
    page.screenshot(path=str(OUT/"leeway-routine-running-glass.png"),animations="disabled",timeout=90000)
    inspector.get_by_role("button",name="Allow",exact=True).click()
    wait_call("answer",{"key":"registry","run":"running-registry","allow":True})
    inspector.get_by_role("button",name="Stop Model registry check's run",exact=True).click()
    wait_call("stop",{"key":"registry","run":"running-registry"})
    inspector.get_by_role("button",name="Stop Model registry check's run",exact=True).wait_for()
    assert inspector.get_by_role("button",name="Stop Model registry check's run",exact=True).is_disabled()
    page.get_by_role("radio",name="Agenda",exact=True).click()
    page.get_by_role("button",name="New schedule",exact=True).first.click()
    page.get_by_role("dialog").get_by_role("heading",name="New scheduled session",exact=True).wait_for()
    assert not errors, errors
    # Verify the same real view in Classic Light using a fresh user preference context.
    browser.close()
    INFO["legacy_ui"]["appearance"]={"style":"classic","theme":"light","accent":"violet"}
    browser=p.chromium.launch(executable_path=os.environ.get("CHROMIUM_PATH"),headless=True,args=["--no-sandbox","--disable-dev-shm-usage","--single-process","--no-zygote","--use-gl=angle","--use-angle=swiftshader"])
    classic=browser.new_page(viewport={"width":1500,"height":1000},device_scale_factor=1,reduced_motion="reduce")
    classic.on("pageerror", lambda e: errors.append(e.stack or str(e)))
    classic.goto(f"http://127.0.0.1:{server.server_port}/",wait_until="domcontentloaded")
    classic.get_by_role("button",name="Expand",exact=True).click()
    classic.get_by_role("button",name="Scheduled",exact=True).click()
    classic.get_by_role("radio",name="Calendar",exact=True).click()
    classic.get_by_role("region",name="Upcoming calendar").wait_for()
    cpanel=classic.get_by_role("complementary",name="Selected schedule")
    cpanel.get_by_role("heading",name="Daily research review").wait_for()
    cpanel.get_by_role("button",name="Read full instructions").wait_for()
    assert classic.locator("html").get_attribute("data-appearance")=="classic"
    assert classic.locator("html").get_attribute("data-scheme")=="light"
    classic.screenshot(path=str(OUT/"leeway-routine-calendar-classic.png"),animations="disabled",timeout=90000)
    assert not errors, errors
    print("Agenda/calendar, compact routine inspector, long/short/empty instructions, menu, history, manual paused/ended runs, approval/stop, Classic and Glass passed; screenshots",OUT,flush=True)
    browser.close()
server.shutdown()
