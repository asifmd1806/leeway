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
INFO = dict(version="0.1.245", home="/demo", settings={"provider":"openai","model":"gpt-5","last_workdir":"/demo"},
            effective={"provider":"openai","model":"gpt-5"}, providers=[{"id":"openai","name":"OpenAI","key":"saved","models":["gpt-5"]}],
            plugins=[], keys={}, chatgpt={"signed_in":True}, legacy_ui={"appearance":{"style":"glass","theme":"dark","glass_background":"sunset","accent":"violet"}})
CALLS=[]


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
    page.screenshot(path=str(OUT/"leeway-schedules-agenda.png"),animations="disabled",timeout=90000)
    page.get_by_role("button",name="Select Inbox triage").click()
    assert page.get_by_role("complementary",name="Selected schedule").get_by_role("heading",name="Inbox triage").is_visible()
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
    page.get_by_role("radio",name="Agenda",exact=True).click()
    page.get_by_role("button",name="New schedule",exact=True).first.click()
    page.get_by_role("dialog").get_by_role("heading",name="New scheduled session",exact=True).wait_for()
    assert not errors, errors
    print("Agenda groups, inspector selection, pause/resume, calendar request/next week/today, event editor and create entry passed; screenshots",OUT,flush=True)
    browser.close()
server.shutdown()
