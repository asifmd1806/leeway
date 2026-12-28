"""Optional browser integration test for the real built UI; synthetic local backend records only.
Run npm run build, then with Python Playwright installed:
CHROMIUM_PATH=/path/to/chromium python tests/browser/bot_wizard.py
Set LEEWAY_SCREENSHOTS to save screenshots in a chosen directory.
"""
from pathlib import Path
from urllib.parse import urlparse
import mimetypes,time,os,tempfile
from playwright.sync_api import sync_playwright
root=Path(__file__).resolve().parents[2]/'dist'
out=Path(os.environ.get('LEEWAY_SCREENSHOTS',tempfile.mkdtemp(prefix='leeway-wizard-')));out.mkdir(parents=True,exist_ok=True)
now=int(time.time())
names=['Atlas','Lumen','Ember','Sprout','Orbit','Echo','Prism','Bolt']
bots=[dict(id=n.lower(),name=n,kind='bot',workdir={'kind':'local','path':'/demo/'+n.lower()},sources=[],pinned=False,archived=False,chats=1,archived_chats=0,last_active=now,model='openai/gpt-5',picture={'kind':'icon','name':'avatar-'+n.lower()},permissions='allow_safe',paused=False,purpose='Coordinate research, projects and tasks.',chat='chat-'+n.lower(),dismissed=[]) for n in names]
info=dict(version='0.1.234',home='/demo',settings={'provider':'openai','model':'gpt-5','last_workdir':'/demo'},effective={'provider':'openai','model':'gpt-5'},providers=[{'id':'openai','name':'OpenAI','key':'saved','models':['gpt-5']}],plugins=[],keys={},chatgpt={'signed_in':True},legacy_ui={'appearance':{'style':'glass','theme':'light','glass_background':'sunset'}})
created=[]
updated=[]
def route(r):
 path=urlparse(r.request.url).path
 if path=='/auth/status': return r.fulfill(json={'signed_in':True})
 if path.startswith('/api/'):
  cmd=path.split('/')[-1]
  if cmd=='create_bot':
   payload=r.request.post_data_json
   created.append(payload)
   bot={**bots[0],**payload,'id':'demo-new','chat':'chat-demo-new','workdir':payload.get('workdir') or {'kind':'local','path':'/demo/new'}}
   bots.append(bot)
   return r.fulfill(json=bot)
  if cmd=='update_bot':
   payload=r.request.post_data_json;updated.append(payload)
   bot=next(b for b in bots if b['id']==payload['id'])
   bot.update(payload)
   return r.fulfill(json=bot)
  if cmd=='get_bot':
   return r.fulfill(json=bots[0])
  if cmd=='bot_chat':return r.fulfill(json=None)
  if cmd=='events':return r.fulfill(status=200,content_type='text/event-stream',body='data: {}\n\n')
  v={'get_app_info':info,'list_bots':bots,'list_projects':[],'list_sessions':[],'list_sections':[],'list_workbenches':{'workbenches':[{'name':'dev','title':'Dev','installed':True}]},'configured_models':[],'notifications':{'items':[],'unread':0},'schedules':{'schedules':[],'runs':[]},'artifacts':{'artifacts':[],'missing':[],'jobs':[],'done':[],'now':now}}.get(cmd,[])
  return r.fulfill(json=v)
 f=root/path.lstrip('/')
 if path=='/': f=root/'index.html'
 if f.is_file():return r.fulfill(path=str(f),content_type=mimetypes.guess_type(str(f))[0] or 'application/octet-stream')
 return r.fulfill(status=404,body='Not found')
def open_new(browser,w,h):
 p=browser.new_page(viewport={'width':w,'height':h},device_scale_factor=1,reduced_motion='reduce')
 p.route('**/*',route);p.goto('http://preview.leeway.test/',wait_until='domcontentloaded')
 p.wait_for_timeout(1200)
 p.get_by_role('button',name='Expand',exact=True).click()
 p.get_by_role('button',name='Bots',exact=True).click()
 p.get_by_role('button',name='New bot',exact=True).first.click()
 p.get_by_placeholder('Scout',exact=True).fill('Nimbus')
 p.locator('textarea').fill('Research emerging models and deliver clear, verified insights.')
 return p
with sync_playwright() as p:
 browser=p.chromium.launch(executable_path=os.environ.get('CHROMIUM_PATH'),headless=True,args=['--no-sandbox','--disable-dev-shm-usage','--single-process','--no-zygote','--use-gl=angle','--use-angle=swiftshader'])
 page=open_new(browser,1500,1000)
 errors=[];page.on('pageerror',lambda e:errors.append(str(e)))
 page.screenshot(path=str(out/'leeway-wizard-01-bot.png'),animations='disabled')
 page.get_by_role('button',name='Next',exact=True).click()
 page.get_by_role('heading',name='Choose your bot’s icon').wait_for()
 assert page.locator('input[type=radio][aria-label$=" avatar"]').count()==64
 page.screenshot(path=str(out/'leeway-wizard-02-icons.png'),animations='disabled')
 # Clicking outside should not dismiss.
 page.mouse.click(20,20)
 assert page.get_by_role('dialog').is_visible()
 search=page.get_by_role('searchbox',name='Search icons')
 search.fill('developer laptop')
 assert page.locator('input[type=radio][aria-label$=" avatar"]').count()>=1
 page.locator('label').filter(has=page.get_by_role('radio',name='Echo avatar')).click()
 assert page.get_by_role('radio',name='Echo avatar').is_checked()
 search.press('Enter')
 assert page.get_by_role('heading',name='Choose your bot’s icon').is_visible()
 page.screenshot(path=str(out/'leeway-wizard-03-search.png'),animations='disabled')
 search.fill('gibberish-xyz')
 assert page.get_by_text('No matching icons').is_visible()
 page.get_by_role('button',name='Show all icons').click()
 assert page.get_by_role('radio',name='Echo avatar').is_checked()
 page.get_by_role('button',name='Knowledge',exact=True).click()
 assert page.locator('input[type=radio][aria-label$=" avatar"]').count()==8
 page.get_by_role('button',name='Next',exact=True).click()
 page.get_by_role('heading',name='Where will it work?').wait_for()
 page.screenshot(path=str(out/'leeway-wizard-04-location.png'),animations='disabled')
 page.get_by_role('button',name='Back',exact=True).click()
 assert page.get_by_role('radio',name='Echo avatar').is_checked()
 page.get_by_role('button',name='Back',exact=True).click()
 assert page.get_by_placeholder('Scout',exact=True).input_value()=='Nimbus'
 assert page.locator('textarea').input_value().startswith('Research emerging')
 page.get_by_role('button',name='Next',exact=True).click();page.get_by_role('button',name='Next',exact=True).click();page.get_by_role('button',name='Next',exact=True).click()
 page.get_by_role('button',name='Create bot',exact=True).click()
 page.wait_for_timeout(800)
 assert created[-1]['picture']=={'kind':'icon','name':'avatar-echo'},created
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
 edit.screenshot(path=str(out/'leeway-wizard-06-edit.png'),animations='disabled')
 edit.get_by_role('button',name='Apply icon',exact=True).click()
 edit.wait_for_timeout(700)
 assert updated[-1]['picture']=={'kind':'icon','name':'avatar-botanist'},updated
 print('Settings edit committed only on Apply',updated[-1])
 mobile=page
 mobile.get_by_role('button',name='Bots',exact=True).click()
 mobile.get_by_role('button',name='New bot',exact=True).first.click()
 mobile.get_by_placeholder('Scout',exact=True).fill('Mobile bot')
 mobile.locator('textarea').fill('A small-screen demonstration.')
 mobile.set_viewport_size({'width':390,'height':844})
 mobile.get_by_role('button',name='Next',exact=True).click()
 mobile.get_by_role('heading',name='Choose your bot’s icon').wait_for()
 bounds=mobile.get_by_role('dialog').bounding_box()
 assert bounds['x']>=0 and bounds['width']<=390,bounds
 assert mobile.get_by_role('button',name='Next',exact=True).is_visible()
 footer=mobile.get_by_role('button',name='Next',exact=True).bounding_box()
 assert footer['y']+footer['height']<=844,footer
 scrolls=mobile.get_by_role('dialog').evaluate("d=>[...d.querySelectorAll('*')].filter(e=>/auto|scroll/.test(getComputedStyle(e).overflowY)&&e.scrollHeight>e.clientHeight+2).length")
 assert scrolls==1,scrolls
 assert mobile.locator('.bot-wizard-step').evaluate("e=>getComputedStyle(e).animationName")=='none'
 mobile.screenshot(path=str(out/'leeway-wizard-05-mobile.png'),animations='disabled')
 print('Mobile bounds',bounds)
 browser.close()
