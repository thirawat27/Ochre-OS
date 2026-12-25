import sys,os,json,socket,subprocess,time,shutil,re,threading,argparse
from PIL import Image
a=argparse.ArgumentParser(); a.add_argument('f'); a.add_argument('--keep',action='store_true'); a.add_argument('--conf',default=''); a.add_argument('-t',type=int,default=60); a.add_argument('--iso',default='desk'); a.add_argument('--real',action='store_true'); a.add_argument('--stick',action='store_true'); a.add_argument('--disk',default='home.qcow2'); a.add_argument('--smp',default='4'); a.add_argument('--accel',default='tcg,thread=multi,tb-size=512')
a.add_argument('--gpu',default='virtio-gpu-pci,xres=1360,yres=768'); o=a.parse_args()
T=os.path.dirname(os.path.abspath(__file__)).replace('\\','/'); E=os.environ.get('ESP','esp'); Q='C:/Program Files/qemu'; W,H=1360,768

import queue
S=1 if o.real else 16; REC=[False]; Z=queue.Queue(maxsize=300)
class Tk:
    time=staticmethod(time.time)
    @staticmethod
    def sleep(x): time.sleep(x*(S if REC[0] else WAIT))
def packer():
    while True:
        j=Z.get()
        if j is None: return
        f,b=j; h,w,_,d=b.split(b'\n',3); x,y=map(int,w.split()); Image.frombytes('RGB',(x,y),d[-x*y*3:]).save(f,compress_level=1)
WAIT=1 if o.real else 4
name=os.path.splitext(os.path.basename(o.f))[0]; OUT=f'{T}/out/{name}'; shutil.rmtree(OUT,ignore_errors=True); os.makedirs(OUT)
def fp():
    s=socket.socket(); s.bind(('127.0.0.1',0)); p=s.getsockname()[1]; s.close(); return p
p1,p2=fp(),fp(); log=OUT+'/serial.log'; home=T+'/'+o.disk; va=OUT+'/vars.fd'
shutil.copy(Q+'/share/edk2-i386-vars.fd',va)
c=[Q+'/qemu-system-x86_64.exe','-machine','q35','-cpu','max','-vga','none','-drive',f'if=pflash,format=raw,unit=0,file={Q}/share/edk2-x86_64-code.fd,readonly=on','-drive',f'if=pflash,format=raw,unit=1,file={va}',
'-accel',o.accel,'-smp',o.smp,'-m','1G','-device',o.gpu,'-device','qemu-xhci,id=xhci','-device','usb-kbd,bus=xhci.0','-device','usb-tablet,bus=xhci.0',
'-drive',f'file={T}/{o.iso}-{"real" if o.real else "slow"}.iso,media=cdrom,if=none,id=cd0,format=raw,readonly=on','-device','ide-cd,drive=cd0,bus=ide.2,bootindex=0','-drive',f'file={home},format=qcow2,if=none,id=home'+('' if o.keep else ',snapshot=on'),'-device','virtio-blk-pci,drive=home',
'-netdev','user,id=n0,restrict=on','-device','virtio-net-pci,netdev=n0','-audiodev','none,id=snd0','-device','intel-hda','-device','hda-output,audiodev=snd0','-rtc','base=2026-12-28T03:24:00','-display','none','-monitor','none','-no-reboot','-serial','file:'+log,
'-qmp',f'tcp:127.0.0.1:{p1},server=on,wait=off','-qmp',f'tcp:127.0.0.1:{p2},server=on,wait=off']
if o.stick: c+=['-drive',f'file=fat:rw:{T}/stick/files,format=raw,if=none,id=stick','-device','usb-storage,drive=stick,bus=xhci.0']
p=subprocess.Popen(c,stderr=open(OUT+'/qemu.txt','w'),creationflags=0x08000000); t0=time.time(); open(OUT+'/pid','w').write(str(p.pid))
class M:
    def __init__(s,port):
        for _ in range(100):
            try: s.c=socket.create_connection(('127.0.0.1',port)); break
            except OSError: time.sleep(.1)
        s.c.setsockopt(socket.IPPROTO_TCP,socket.TCP_NODELAY,1); s.f=s.c.makefile('rw'); s.f.readline(); s('qmp_capabilities')
    def __call__(s,e,**k):
        s.f.write(json.dumps({'execute':e,'arguments':k})+'\n'); s.f.flush()
        while True:
            r=json.loads(s.f.readline())
            if 'event' in r: continue
            if 'error' in r: print(e,r['error'])
            return r.get('return')
q=M(p1); q2=M(p2); mx,my=680,380
def ev(*e): q('input-send-event',events=list(e))
def move(x,y):
    global mx,my; mx,my=float(x),float(y)
    ev({'type':'abs','data':{'axis':'x','value':int(mx*32767/(W-1))+1}},{'type':'abs','data':{'axis':'y','value':int(my*32767/(H-1))+1}})
def glide(x,y,ms=600):
    x0,y0=mx,my; t=time.time(); d=int(ms)/1000*(S if REC[0] else 1)
    while True:
        u=min(1,(time.time()-t)/d); e=u*u*(3-2*u); move(x0+(float(x)-x0)*e,y0+(float(y)-y0)*e)
        if u>=1: break
        time.sleep(.02)
def btn(b,d): ev({'type':'btn','data':{'down':d,'button':b}})
def k1(k,d): ev({'type':'key','data':{'down':d,'key':{'type':'qcode','data':k}}})
def key(ks,hold=.03):
    for k in ks: k1(k,True)
    Tk.sleep(hold)
    for k in reversed(ks): k1(k,False)
SH={'^':'6','%':'5','{':'bracket_left','}':'bracket_right','@':'2','#':'3','!':'1','<':'comma',':':'semicolon','|':'backslash','>':'dot','&':'7','"':'apostrophe','?':'slash','_':'minus','+':'equal','*':'8','$':'4','(':'9',')':'0','~':'grave_accent'}
SY={'\\':'backslash','[':'bracket_left',']':'bracket_right',' ':'spc','-':'minus','=':'equal','.':'dot',',':'comma','/':'slash','\n':'ret',"'":'apostrophe',';':'semicolon'}
def typ(t,g=.03):
    for ch in t:
        if ch in SH: key(['shift',SH[ch]])
        else: k=SY.get(ch.lower(),ch.lower()); key(['shift',k] if ch.isupper() else [k])
        Tk.sleep(g)
def text():
    try: return open(log,encoding='utf-8',errors='replace').read()
    except OSError: return ''
pos=0
def wait(w,t=None):
    global pos; e=time.time()+(t or o.t)
    while time.time()<e and p.poll() is None:
        i=text().find(w,pos)
        if i>=0: pos=i+len(w); print(f'{time.time()-t0:6.1f}s {w}'); return
        time.sleep(.05)
    raise SystemExit('NOT SEEN '+w)
def shot(n): f=f'{OUT}/{n}.ppm'; q('screendump',filename=f); Image.open(f).save(f[:-4]+'.png'); os.remove(f)
on=None
def recorder(n,fps):
    d=f'{OUT}/{n}'; os.makedirs(d); t=time.time(); i=0; ts=[]; last=None; f=f'{OUT}/{n}.ppm'
    while on==n:
        s=time.time(); q2('screendump',filename=f); b=open(f,'rb').read()
        if b!=last: Z.put((f'{d}/{i:05}.png',b)); ts.append(round((s-t)/S,4)); i+=1; last=b
        time.sleep(max(0,.03-(time.time()-s)))
    ts.append(round((time.time()-t)/S,4)); json.dump(ts,open(d+'/times.json','w'))
th=None
def stop():
    global on,th
    if th: on=None; th.join(); th=None; REC[0]=False
def do(lines):
    global on,th
    for l in lines:
        l=l.strip()
        if not l or l[0]=='#': continue
        w,_,r=l.partition(' '); g=r.split()
        if w=='wait': wait(r)
        elif w=='sleep': Tk.sleep(int(r)/1000)
        elif w=='key': key(r.split('+'))
        elif w=='type': typ(r)
        elif w=='slow': typ(r,.09)
        elif w=='run': typ(r); key(['ret']); Tk.sleep(.6)
        elif w=='open': key(['meta_l']); Tk.sleep(1.2); typ(r); Tk.sleep(.5); key(['ret']); wait('wm: '+r+' is on the screen'); Tk.sleep(2.5)
        elif w=='prep': do(['wait desktop: ready','sleep 3000'])
        elif w=='slowmo': do(['open settings','move 760 400','sleep 500','wheel 20','sleep 1500','wheel 20','sleep 2500','click 712 483','sleep 1000','shot mo','key alt+f4','sleep 1200','move 700 380'])
        elif w=='move': move(*g)
        elif w=='glide': glide(*g)
        elif w in('click','rclick','dclick'):
            if g: move(*g); Tk.sleep(.08)
            for _ in range(2 if w[0]=='d' else 1): btn('right' if w[0]=='r' else 'left',True); Tk.sleep(.05); btn('right' if w[0]=='r' else 'left',False); Tk.sleep(.05)
        elif w=='down': btn('left',True)
        elif w=='up': btn('left',False)
        elif w=='wheel':
            for _ in range(abs(int(r))): b='wheel-down' if int(r)>0 else 'wheel-up'; btn(b,True); btn(b,False); Tk.sleep(.06)
        elif w in('press','release'): k1(r,w=='press')
        elif w=='shot': shot(r)
        elif w=='rec': stop(); on=g[0]; th=threading.Thread(target=recorder,args=(g[0],float(g[1]) if len(g)>1 else 20)); REC[0]=True; th.start()
        elif w=='stop': stop()
        else: print('?',l)
pk=[threading.Thread(target=packer) for _ in range(3)]; [x.start() for x in pk]
try: do(open(o.f,encoding='utf8').read().split('\n'))
finally:
    stop()
    try: shot('last'); 
    except Exception as e: print(e)
    if o.keep:
        try: q('system_powerdown'); p.wait(20)
        except Exception as e: print('off',e)
    if p.poll() is None:
        try: q('quit')
        except Exception: pass
    [Z.put(None) for _ in pk]; [x.join() for x in pk]
    p.wait(10); print(open(OUT+'/qemu.txt',errors='replace').read()[-500:]); print('\n'.join(text().split('\n')[-6:]))
    for d in os.listdir(OUT):
        if os.path.isdir(OUT+'/'+d): n=len(os.listdir(OUT+'/'+d))-1; ts=json.load(open(f'{OUT}/{d}/times.json')); print(d,n,'frames',ts[-1],'s')
