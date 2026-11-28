"""Narrow root-cause probe: Composition completion versus desktop blur onset."""
import ctypes as c
from ctypes import wintypes as w
import json,os,runpy,subprocess,tempfile,time,sys
from pathlib import Path
import numpy as np
from PIL import Image
import tkinter as tk

rootdir=Path(__file__).resolve().parents[1]
out=rootdir/'verification'/('glass-diagnosis-'+sys.argv[1] if len(sys.argv)>1 else 'glass-diagnosis');out.mkdir(parents=True,exist_ok=True)
base=runpy.run_path(str(rootdir/'scripts/capture-ui.py'))
grab=runpy.run_path(str(rootdir/'scripts/qa-frames.py'))
u=base['USER'];original=w.POINT();u.GetCursorPos(c.byref(original))
work=w.RECT();u.SystemParametersInfoW(48,0,c.byref(work),0)
center=round(work.left+(work.right-work.left)*.35)
root=tk.Tk();root.overrideredirect(True);root.attributes('-topmost',True)
root.geometry(f'800x440{center-400:+d}{work.top:+d}')
canvas=tk.Canvas(root,width=800,height=440,highlightthickness=0);canvas.pack()
for x in range(0,800,12):canvas.create_rectangle(x,0,x+12,440,fill='#eeeeee' if x//12%2 else '#222222',outline='')
root.update()
g=grab['Grabber']((center-400,work.top,center+400,work.top+440))
frames=[];p=None
try:
 with tempfile.TemporaryDirectory(prefix='NieoLand-glass-cause-') as profile:
  data=Path(profile)/'NieoLand';data.mkdir()
  (data/'config.json').write_text(json.dumps({'island':{'edge':'top','pos':.35,'expand_mode':'hover','hover_expand_ms':120,'collapse_delay_ms':0},'media':{'auto_show':False,'lyrics':False}}),encoding='utf-8')
  env=dict(os.environ,LOCALAPPDATA=profile, NIEOLAND_DATA_DIR=str(Path(profile) / "NieoLand"),NIEOLAND_TRACE_GLASS='1',NIEOLAND_TRACE_FRAME='1')
  base['move'](center+600,600)
  with (out/'trace.log').open('wb') as log:
   p=subprocess.Popen([str(rootdir/'target/debug/nieoland.exe'),'--eframe-resident'],env=env,stderr=log,creationflags=subprocess.CREATE_NO_WINDOW)
   until=time.monotonic()+15
   handle=None
   while time.monotonic()<until:
    found=base['windows']('nieoland',p.pid)
    if found:handle=found[0][0];break
    root.update();time.sleep(.02)
   if not handle:raise RuntimeError('window not created')
   # Actual window region: the background cannot claim points far outside the island.
   backdrop=None
   @base['WNDENUM']
   def find(hwnd,_):
    pid=w.DWORD();u.GetWindowThreadProcessId(hwnd,c.byref(pid));name=c.create_unicode_buffer(128);u.GetClassNameW(hwnd,name,128)
    if pid.value==p.pid and name.value=='DaozaiGlassBackdrop':
     globals()['backdrop']=hwnd
    return True
   u.EnumWindows(find,0)
   time.sleep(.4)
   base['move'](center,work.top+15)
   start=time.perf_counter()
   while time.perf_counter()-start<1.2:
    stamp=time.perf_counter();raw=g.grab();frames.append((stamp,raw,base['rectangle'](handle)))
    root.update();time.sleep(.002)
   base['move'](center+600,600)
   time.sleep(.4)
finally:
 if p and p.poll() is None:p.terminate();p.wait(timeout=5)
 base['move'](original.x,original.y);g.close();root.destroy()
report=[]
for i,(stamp,raw,rect) in enumerate(frames):
 pixels=np.frombuffer(raw,dtype=np.uint8).reshape(440,800,4)[:,:,:3]
 # A blank part of Home, away from text and the media buttons.
 contrast=float(pixels[240:252,180:260].mean(axis=2).std())
 item={'ms':(stamp-frames[0][0])*1000,'height':rect[3]-rect[1],'contrast':contrast};report.append(item)
 if i%3==0:Image.frombytes('RGB',(800,440),raw,'raw','BGRX').save(out/f'frame-{i:03d}.png')
(out/'samples.json').write_text(json.dumps(report,indent=2),encoding='utf-8')
print('diagnosis captures',len(report),'in',report[-1]['ms'],'ms')
