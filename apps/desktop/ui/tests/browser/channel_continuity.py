"""Optional actual desktop-web UI check. Run npm run build; install Python Playwright; set
CHROMIUM_PATH to Chromium and optionally LEEWAY_SCREENSHOTS for fixture-only screenshots."""
from pathlib import Path
from http.server import ThreadingHTTPServer, SimpleHTTPRequestHandler
from urllib.parse import urlparse
import json, os, tempfile, threading, time
from playwright.sync_api import sync_playwright

root=Path(__file__).resolve().parents[2]/"dist"
out=Path(os.environ.get("LEEWAY_SCREENSHOTS",tempfile.mkdtemp(prefix="leeway-channel-")));out.mkdir(parents=True,exist_ok=True)
now=time.time()
bots=[dict(id=i,name=n,kind="bot",workdir={"kind":"local","path":"/demo/"+i},sources=[],pinned=False,archived=False,chats=1,archived_chats=0,last_active=now,model="openai/gpt-5",picture={"kind":"icon","name":"avatar-"+i},permissions="allow_safe",paused=False,purpose="Help the user with research.",chat="chat-"+i,dismissed=[]) for i,n in [("atlas","Atlas"),("lumen","Lumen")]]
info=dict(version="0.1.234",home="/demo",settings={"provider":"openai","model":"gpt-5","last_workdir":"/demo"},effective={"provider":"openai","model":"gpt-5"},providers=[{"id":"openai","name":"OpenAI","key":"saved","models":["gpt-5"]}],plugins=[],keys={},chatgpt={"signed_in":True},legacy_ui={"appearance":{"style":"glass","theme":"light","glass_background":"sunset"}})
room={"id":"research","name":"research","description":"Use primary sources and keep discussion concise.","participants":["atlas","lumen"],"messages":[
 {"id":"root-1","author":"person","text":"@Atlas What did we decide about the next research sprint?","t":now-300,"mentions":{"targets":["atlas"],"required":True,"channel":False},"assignments":[{"bot":"atlas","task":"hidden-event-1","interaction":True,"delivery":"submitted","outcome":"done"}]},
 {"id":"reply-1","author":"atlas","text":"We’ll compare benchmark reproducibility first. Lumen can review the evaluation dataset once we have the baseline.","t":now-270,"parent_id":"root-1","source_message":"root-1"},
 {"id":"follow-1","author":"person","text":"@Atlas good, let’s start with the open dataset.","t":now-240,"parent_id":"root-1","mentions":{"targets":["atlas"],"required":False,"channel":False},"assignments":[{"bot":"atlas","task":"hidden-event-2","interaction":True,"delivery":"submitted","outcome":"reacted"}],"reactions":[{"bot":"atlas","emoji":"👍"}]},
 {"id":"reply-2","author":"lumen","text":"The public dataset is available. I’ll document the source and split criteria.","t":now-210,"parent_id":"root-1"},
 {"id":"root-2","author":"person","text":"Unrelated discussion: tomorrow’s design review.","t":now-180}
]}
toggles=[]
class Server(SimpleHTTPRequestHandler):
 def __init__(self,*args,**kwargs): super().__init__(*args,directory=str(root),**kwargs)
 def log_message(self,*args): pass
 def send_json(self,data):
  body=json.dumps(data).encode();self.send_response(200);self.send_header("Content-Type","application/json");self.send_header("Content-Length",str(len(body)));self.end_headers();self.wfile.write(body)
 def do_GET(self):
  path=urlparse(self.path).path
  if path=="/auth/status":return self.send_json({"signed_in":True})
  return super().do_GET()
 def do_POST(self):
  cmd=urlparse(self.path).path.split("/")[-1]; n=int(self.headers.get("Content-Length","0"));payload=json.loads(self.rfile.read(n) or b"{}")
  if cmd=="events":
   body=b"data: {}\n\n";self.send_response(200);self.send_header("Content-Type","text/event-stream");self.send_header("Content-Length",str(len(body)));self.end_headers();self.wfile.write(body);return
  if cmd=="toggle_bot_channel_reaction":
   toggles.append(payload);m=next(m for m in room["messages"] if m["id"]==payload["message"])
   reactions=m.setdefault("reactions",[]);r={"bot":"person","emoji":payload["emoji"]}
   if r in reactions:reactions.remove(r)
   else:reactions.append(r)
   return self.send_json(room)
  return self.send_json({"get_app_info":info,"list_bots":bots,"list_projects":[],"list_sessions":[],"list_sections":[],"list_bot_channels":[room],"notifications":{"items":[],"unread":0},"schedules":{"schedules":[],"runs":[]},"list_workbenches":{"workbenches":[]},"configured_models":[]}.get(cmd,[]))
server=ThreadingHTTPServer(("127.0.0.1",0),Server)
threading.Thread(target=server.serve_forever,daemon=True).start()
with sync_playwright() as p:
 browser=p.chromium.launch(executable_path=os.environ.get("CHROMIUM_PATH"),headless=True,args=["--no-sandbox","--single-process","--no-zygote","--use-gl=angle","--use-angle=swiftshader"])
 page=browser.new_page(viewport={"width":1500,"height":1000},reduced_motion="reduce")
 page.set_default_timeout(120000);errors=[];page.on("pageerror",lambda e:errors.append(str(e)))
 page.goto(f"http://127.0.0.1:{server.server_port}/",wait_until="commit",timeout=120000)
 page.get_by_role("button",name="Expand",exact=True).click()
 page.get_by_role("button",name="Channels",exact=True).click()
 page.get_by_role("button",name="Open thread with 3 replies").click()
 thread=page.get_by_role("complementary",name="Thread")
 assert thread.get_by_text("We’ll compare benchmark reproducibility first.",exact=False).is_visible()
 assert page.get_by_role("button",name="Linked tasks").count()==0
 assert thread.get_by_text("Unrelated discussion:",exact=False).count()==0
 chip=thread.get_by_role("button",name="👍 reaction, 1 person or bot")
 assert chip.is_visible();chip.click()
 thread.get_by_role("button",name="👍 reaction, 2 people or bots").wait_for()
 assert toggles[-1]=={"id":"research","message":"follow-1","emoji":"👍"}
 thread.get_by_role("button",name="👍 reaction, 2 people or bots").click()
 thread.get_by_role("button",name="👍 reaction, 1 person or bot").wait_for()
 assert not errors,errors
 print("Channel thread, hidden link, reaction toggle and isolation UI passed",toggles,flush=True)
 thread.get_by_role("button",name="👍 reaction, 1 person or bot").click()
 thread.get_by_role("button",name="👍 reaction, 2 people or bots").wait_for()
 page.screenshot(path=str(out/"channel-thread-continuity.png"),animations="disabled",timeout=180000)
 browser.close()
