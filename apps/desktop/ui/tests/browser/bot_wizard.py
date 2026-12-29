"""Optional browser integration test for the real built UI; synthetic local backend records only.
Run npm run build, then with Python Playwright installed:
CHROMIUM_PATH=/path/to/chromium python tests/browser/bot_wizard.py
Set LEEWAY_SCREENSHOTS to save screenshots in a chosen directory.
"""
from pathlib import Path
from urllib.parse import urlparse
import mimetypes,time,os,tempfile,json,threading
from http.server import ThreadingHTTPServer,SimpleHTTPRequestHandler
from playwright.sync_api import expect, sync_playwright
root=Path(__file__).resolve().parents[2]/'dist'
out=Path(os.environ.get('LEEWAY_SCREENSHOTS',tempfile.mkdtemp(prefix='leeway-wizard-')));out.mkdir(parents=True,exist_ok=True)
now=int(time.time())
names=['Atlas','Lumen','Ember','Sprout','Orbit','Echo','Prism','Bolt']
bots=[dict(id=n.lower(),name=n,kind='bot',workdir={'kind':'local','path':'/demo/'+n.lower()},sources=[],pinned=False,archived=False,chats=1,archived_chats=0,last_active=now,model='openai/gpt-5',picture={'kind':'icon','name':'avatar-'+n.lower()},permissions='allow_safe',paused=False,purpose='Coordinate research, projects and tasks.',chat='chat-'+n.lower(),dismissed=[]) for n in names]
info=dict(version='0.1.234',home='/demo',settings={'provider':'openai','model':'gpt-5','last_workdir':'/demo'},effective={'provider':'openai','model':'gpt-5'},providers=[{'id':'openai','name':'OpenAI','key':'saved','models':['gpt-5']}],plugins=[],keys={},chatgpt={'signed_in':True},legacy_ui={'appearance':{'style':'glass','theme':'light','glass_background':'sunset'}})
created=[]
updated=[]
class DemoServer(SimpleHTTPRequestHandler):
 def __init__(self,*args,**kwargs): super().__init__(*args,directory=str(root),**kwargs)
 def log_message(self,*args): pass
 def json(self,v):
  blob=json.dumps(v).encode();self.send_response(200);self.send_header('Content-Type','application/json');self.send_header('Content-Length',str(len(blob)));self.end_headers();self.wfile.write(blob)
 def do_GET(self):
  path=urlparse(self.path).path
  if path=='/auth/status': return self.json({'signed_in':True})
  if path.startswith('/api/'): return self.api(path.split('/')[-1],{})
  if path=='/events': return self.events()
  return super().do_GET()
 def do_POST(self):
  path=urlparse(self.path).path
  size=int(self.headers.get('Content-Length','0')); payload=json.loads(self.rfile.read(size) or b'{}')
  return self.api(path.split('/')[-1],payload)
 def events(self):
  blob=b'data: {}\n\n'; self.send_response(200);self.send_header('Content-Type','text/event-stream');self.send_header('Content-Length',str(len(blob)));self.end_headers();self.wfile.write(blob)
 def api(self,cmd,payload):
  if cmd=='create_bot':
   created.append(payload)
   bot={**bots[0],**payload,'id':'demo-new','chat':'chat-demo-new','workdir':payload.get('workdir') or {'kind':'local','path':'/demo/new'}}
   bots.append(bot)
   return self.json(bot)
  if cmd=='update_bot':
   updated.append(payload)
   bot=next(b for b in bots if b['id']==payload['id'])
   bot.update(payload)
   return self.json(bot)
  if cmd=='get_bot':return self.json(bots[0])
  if cmd=='bot_chat':return self.json(None)
  if cmd=='events':return self.events()
  v={'get_app_info':info,'list_bots':bots,'list_projects':[],'list_sessions':[],'list_sections':[],'list_workbenches':{'workbenches':[{'name':'dev','title':'Dev','installed':True}]},'configured_models':[],'notifications':{'items':[],'unread':0},'schedules':{'schedules':[],'runs':[]},'artifacts':{'artifacts':[],'missing':[],'jobs':[],'done':[],'now':now}}.get(cmd,[])
  return self.json(v)
server=ThreadingHTTPServer(('127.0.0.1',0),DemoServer)
threading.Thread(target=server.serve_forever,daemon=True).start()
url=f'http://127.0.0.1:{server.server_port}/'
def open_new(browser,w,h):
 p=browser.new_page(viewport={'width':w,'height':h},device_scale_factor=1,reduced_motion='reduce')
 p.goto(url,wait_until='domcontentloaded')
 p.wait_for_timeout(1200)
 p.get_by_role('button',name='Expand',exact=True).click()
 p.get_by_role('button',name='Bots',exact=True).click()
 p.get_by_role('button',name='New bot',exact=True).first.click()
 return p
with sync_playwright() as p:
 browser=p.chromium.launch(executable_path=os.environ.get('CHROMIUM_PATH'),headless=True,args=['--no-sandbox','--disable-dev-shm-usage','--single-process','--no-zygote','--use-gl=angle','--use-angle=swiftshader'])
 page=open_new(browser,1500,1000)
 errors=[];page.on('pageerror',lambda e:errors.append(e.stack or str(e)))
 page.get_by_role('heading',name='Choose your bot’s portrait').wait_for()
 assert page.locator('input[type=radio][aria-label$=" avatar"]').count()==64
 page.wait_for_function("Array.from(document.querySelectorAll('fieldset img')).slice(0,24).every(i => i.complete && i.naturalWidth > 0)", timeout=90000)
 print('64 choices visible in DOM; top images loaded',flush=True)
 page.screenshot(path=str(out/'leeway-simple-02-icons.png'),animations='disabled',timeout=90000)
 # Clicking outside should not dismiss.
 page.mouse.click(20,20)
 assert page.get_by_role('dialog').is_visible()
 search=page.get_by_role('searchbox',name='Search icons')
 search.fill('developer laptop')
 assert page.locator('input[type=radio][aria-label$=" avatar"]').count()>=1
 page.locator('label').filter(has=page.get_by_role('radio',name='Echo avatar')).click()
 assert page.get_by_role('radio',name='Echo avatar').is_checked()
 search.press('Enter')
 assert page.get_by_role('heading',name='Choose your bot’s portrait').is_visible()
 page.screenshot(path=str(out/'leeway-simple-03-search.png'),animations='disabled',timeout=90000)
 search.fill('gibberish-xyz')
 assert page.get_by_text('No matching icons').is_visible()
 page.get_by_role('button',name='Show all icons').click()
 assert page.get_by_role('radio',name='Echo avatar').is_checked()
 assert page.locator('input[type=radio][aria-label$=" avatar"]').count()==64
 assert page.get_by_role('button',name='Knowledge',exact=True).count()==0
 page.get_by_role('button',name='Next',exact=True).click()
 page.get_by_role('heading',name='Make the bot your own').wait_for()
 assert page.get_by_placeholder('Scout',exact=True).input_value()=='Echo'
 assert 'software' in page.locator('textarea').input_value()
 assert 'Flag work outside this focus' not in page.locator('textarea').input_value()
 assert "user's explicit direction" not in page.locator('textarea').input_value()
 # The selected illustration takes roughly one quarter of the dialog, not the compact gallery card size.
 portrait=page.get_by_role('dialog').locator('img[src$="/echo.png"]')
 for width in (1500,420):
  page.set_viewport_size({'width':width,'height':1000})
  page.wait_for_timeout(200)
  box=portrait.bounding_box()
  modal=page.get_by_role('dialog').bounding_box()
  assert box and modal and 0.23 <= box['width']/modal['width'] <= 0.28,(width,box,modal)
  assert abs(box['height']-box['width'])<2,(width,box)
  assert page.get_by_role('dialog').evaluate('(el) => el.scrollWidth <= el.clientWidth'),width
  print(f'Portrait at viewport {width}: {box["width"]:.1f}px / modal {modal["width"]:.1f}px',flush=True)
  if width==420:
   page.screenshot(path=str(out/'leeway-portrait-identity-narrow.png'),animations='disabled',timeout=90000)
 page.set_viewport_size({'width':1500,'height':1000})
 page.wait_for_timeout(200)
 page.screenshot(path=str(out/'leeway-portrait-identity-suggested.png'),animations='disabled',timeout=90000)

 # A manually edited name survives selection of another portrait, but its untouched purpose follows the new role.
 page.get_by_placeholder('Scout',exact=True).fill('Nimbus')
 page.get_by_role('button',name='Change portrait',exact=True).press('Enter')
 expect(page.get_by_role('heading',name='Choose your bot’s portrait')).to_be_focused()
 page.get_by_role('searchbox',name='Search icons').fill('botanist')
 page.locator('label').filter(has=page.get_by_role('radio',name='Botanist avatar')).click()
 page.get_by_role('button',name='Next',exact=True).click()
 assert page.get_by_placeholder('Scout',exact=True).input_value()=='Nimbus'
 assert 'plant biology' in page.locator('textarea').input_value()
 assert page.get_by_role('button',name='Use suggested name').is_visible()

 # Both deliberately edited fields survive selecting a different icon and navigating back and forth.
 purpose='Research emerging models and deliver clear, verified insights.'
 page.locator('textarea').fill(purpose)
 page.get_by_role('button',name='Back',exact=True).press('Enter')
 expect(page.get_by_role('heading',name='Choose your bot’s portrait')).to_be_focused()
 page.get_by_role('searchbox',name='Search icons').fill('developer laptop')
 page.locator('label').filter(has=page.get_by_role('radio',name='Echo avatar')).click()
 page.get_by_role('button',name='Next',exact=True).click()
 assert page.get_by_placeholder('Scout',exact=True).input_value()=='Nimbus'
 assert page.locator('textarea').input_value()==purpose
 assert page.get_by_role('button',name='Use suggested purpose').is_visible()
 page.screenshot(path=str(out/'leeway-portrait-identity-customized.png'),animations='disabled',timeout=90000)
 page.get_by_role('button',name='Next',exact=True).click()
 page.get_by_role('heading',name='Where will it work?').wait_for()
 page.screenshot(path=str(out/'leeway-simple-04-location.png'),animations='disabled',timeout=90000)
 page.get_by_role('button',name='Back',exact=True).click()
 assert page.get_by_placeholder('Scout',exact=True).input_value()=='Nimbus'
 assert page.locator('textarea').input_value()==purpose
 page.get_by_role('button',name='1 Portrait',exact=True).press('Enter')
 expect(page.get_by_role('heading',name='Choose your bot’s portrait')).to_be_focused()
 assert page.get_by_role('radio',name='Echo avatar').is_checked()
 page.get_by_role('button',name='Next',exact=True).click()
 page.get_by_role('button',name='Next',exact=True).click()
 page.get_by_role('button',name='Next',exact=True).click()
 page.get_by_role('button',name='Create bot',exact=True).click()
 page.wait_for_timeout(800)
 assert created[-1]['picture']=={'kind':'icon','name':'avatar-echo'},created
 assert created[-1]['name']=='Nimbus' and created[-1]['purpose']==purpose,created
 assert not errors,errors
 print('Desktop flow passed, create payload',created[-1], 'errors',errors)
 edit=page
 edit.get_by_role('button',name='Bots',exact=True).click()
 edit.get_by_role('button',name='More for Atlas').click()
 edit.get_by_role('menuitem',name='Settings',exact=True).click()
 edit.get_by_role('button',name='Change icon',exact=True).click()
 edit.get_by_role('dialog').get_by_role('searchbox',name='Search icons').fill('botanist')
 edit.locator('label').filter(has=edit.get_by_role('radio',name='Botanist avatar')).click()
 assert not updated,updated
 edit.screenshot(path=str(out/'leeway-simple-05-edit.png'),animations='disabled',timeout=90000)
 edit.get_by_role('button',name='Apply icon',exact=True).click()
 edit.wait_for_timeout(700)
 assert updated[-1]['picture']=={'kind':'icon','name':'avatar-botanist'},updated
 print('Settings edit committed only on Apply',updated[-1])

 # Optional portrait: no name or role guessed and no submission when simply going to the next screen.
 edit.get_by_role('button',name='Bots',exact=True).click()
 edit.get_by_role('button',name='New bot',exact=True).first.click()
 edit.get_by_role('button',name='Skip portrait').click()
 edit.get_by_role('heading',name='Make the bot your own').wait_for()
 assert edit.get_by_placeholder('Scout',exact=True).input_value()==''
 assert edit.locator('textarea').input_value()==''
 edit.get_by_role('button',name='Cancel',exact=True).click()
 assert len(created)==1,created
 assert not errors,errors
 print('Portrait skip and untouched identity verified, no extra creation')
 browser.close()
