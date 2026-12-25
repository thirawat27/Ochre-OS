# Sample files for the film: songs, a short film, pictures, texts. All made here.
import numpy as np, subprocess, os, json, datetime, shutil
from PIL import Image, ImageDraw, ImageFilter
R=44100; S='stick/files/'; G='gen/'; W3='../w-three/'
for d in ['Music','Videos','Pictures','Documents','Desktop','weather']: os.makedirs(S+d,exist_ok=True)
def ff(*a): subprocess.run(['ffmpeg','-v','error','-y',*a],check=True,creationflags=0x08000000)
def cover(n,cols,seed):
    r=np.random.default_rng(seed); im=Image.new('RGB',(1200,1200),cols[0]); d=ImageDraw.Draw(im); x=np.arange(0,1201,8)
    sx,sy=r.integers(300,900),r.integers(260,420); d.ellipse((sx-130,sy-130,sx+130,sy+130),fill=cols[1])
    for i,c in enumerate(cols[2:]):
        y=470+i*165+sum(r.uniform(12,55)/(k+1)*np.sin(x/1200*np.pi*2*(k+1)*r.uniform(.5,1.2)+r.uniform(0,6)) for k in range(3))
        d.polygon([(0,1200)]+list(zip(x.tolist(),y.tolist()))+[(1200,1200)],fill=c)
    im.resize((600,600),Image.LANCZOS).save(G+n+'.jpg',quality=93)
def song(n,title,seed,roots,bpm,secs,album='Layers'):
    r=np.random.default_rng(seed); N=R*secs; o=np.zeros(N+R*4); b=60/bpm
    def add(t,f,l,v,k):
        i=int(t*R); m=int(l*R); t0=np.arange(m)/R
        if i+m>len(o): return
        if k=='p': s=np.sin(2*np.pi*f*t0)*np.exp(-3.2*t0)+.35*np.sin(4*np.pi*f*t0)*np.exp(-5*t0)+.12*np.sin(6*np.pi*f*t0)*np.exp(-8*t0)
        else: s=sum(np.sin(2*np.pi*f*(1+e)*t0) for e in(-.002,0,.002))/3*np.minimum(1,np.minimum(t0/.7,(l-t0)/.7))
        o[i:i+m]+=v*s
    q=0; sc=[0,3,5,7,10,12,15,17]
    while q*b*4<secs-4:
        rt=roots[q%len(roots)]; T=q*b*4; e=.5+.5*np.sin(q/7)
        for j in(0,7,12,15): add(T,rt*2**(j/12),b*4.6,.10,'s')
        add(T,rt/2,b*4,.22,'s')
        for h in range(8):
            if r.random()<.45+.4*e: add(T+h*b/2,rt*2*2**(sc[r.integers(8)]/12),1.6,.10+.14*r.random(),'p')
        if q>3:
            for h in range(4):
                m=int(.12*R); i=int((T+h*b)*R); t0=np.arange(m)/R; o[i:i+m]+=.3*np.sin(2*np.pi*55*t0*(1+np.exp(-40*t0)))*np.exp(-25*t0)
        q+=1
    o=o[:N]; o*=np.minimum(1,np.minimum(np.arange(N)/R/1.5,(N-np.arange(N))/R/3)); o=o/abs(o).max()*.8
    (o*32767).astype('<i2').tofile(G+'s.raw')
    ff('-f','s16le','-ar','44100','-ac','1','-i',G+'s.raw','-i',G+n+'.jpg','-map','0','-map','1','-c:v','copy','-ac','2','-c:a','libmp3lame','-b:a','160k','-id3v2_version','3','-metadata','title='+title,'-metadata','artist=The Umbers','-metadata','album='+album,'-disposition:v','attached_pic',S+'Music/'+title+'.mp3')
cover('a',['#f7d9a6','#fff3d6','#eab05c','#d9822b','#b5501f','#6e2b1c'],3)
cover('b',['#bfe3df','#ffffff','#7cc4bd','#2f9d97','#17696a','#0d3b40'],5)
cover('c',['#2b2140','#ffd9a0','#4b3570','#7c4b86','#b85f7a','#1d1630'],8)
song('a','Red Ochre',1,[110,87.3,130.8,98],84,174); song('b','Tide Pool',2,[98,116.5,87.3,130.8],72,203); song('c','Evening Clay',4,[103.8,92.5,138.6,123.5],90,158)
# The film: dunes, a low sun, birds.
FW,FH,F=960,540,24; L=F*30
p=subprocess.Popen(['ffmpeg','-v','error','-y','-f','rawvideo','-pix_fmt','rgb24','-s',f'{FW}x{FH}','-r',str(F),'-i','-','-c:v','libx264','-profile:v','main','-pix_fmt','yuv420p','-crf','21','-g','48',G+'v.mp4'],stdin=subprocess.PIPE,creationflags=0x08000000)
yy=np.linspace(0,1,FH)[:,None,None]; x=np.arange(0,FW*2+1,8)
def dune(px,i,amp,base): return base+amp*(np.sin(px/ (230+60*i)+i*2.1)+.45*np.sin(px/(97+20*i)+i*4.4))
cols=[(226,150,88),(204,112,58),(166,76,44),(110,46,36),(58,26,30)]
for f in range(L):
    u=f/L; top=np.array([92,86,140])*(1-u)+np.array([50,40,92])*u; low=np.array([255,206,140])*(1-u)+np.array([250,150,104])*u
    im=Image.fromarray(np.broadcast_to(top+(low-top)*np.clip(yy*1.7,0,1),(FH,FW,3)).astype(np.uint8)).resize((FW*2,FH*2)); d=ImageDraw.Draw(im,'RGBA')
    sx,sy=1240-120*u,420+190*u
    for r,a in((230,22),(170,34),(118,255)): d.ellipse((sx-r,sy-r,sx+r,sy+r),fill=(255,236,190,a))
    for i,c in enumerate(cols):
        y=dune(x+f*(1.2+i*2.2),i,34+i*7,620+i*95); d.polygon([(0,FH*2)]+list(zip(x.tolist(),y.tolist()))+[(FW*2,FH*2)],fill=tuple(int(v*(1-.25*u)) for v in c))
    for b in range(5):
        bx,by=300+b*62+f*2.1,250+abs(b-2)*34+12*np.sin(f/30+b); w=16+10*np.sin(f/4+b); d.line([(bx-26,by-w+8),(bx,by+6),(bx+26,by-w+8)],fill=(50,30,50,255),width=5,joint='curve')
    im=im.resize((FW,FH),Image.LANCZOS)
    if f==60: im.resize((1280,720),Image.LANCZOS).save(S+'Pictures/Dunes.jpg',quality=92)
    p.stdin.write(im.tobytes())
p.stdin.close(); p.wait()
ff('-i',G+'v.mp4','-i',S+'Music/Evening Clay.mp3','-map','0:v','-map','1:a','-t','30','-c:v','copy','-c:a','aac','-b:a','128k','-metadata','title=Dunes','-movflags','+faststart',S+'Videos/Dunes.mp4')
for w in ['agate','lagoon','pigment','strata','basalt','chalk']:
    im=Image.open(W3+f'assets/wallpapers/{w}.png').convert('RGB'); im.thumbnail((1600,1000),Image.LANCZOS); im.save(S+f'Pictures/{w.title()}.jpg',quality=92)
A='texts/'
for n in ['Garden.txt','Layers.html','Shopping.txt']: shutil.copy(A+n,S+'Documents/'+n)
open(S+'Documents/Welcome.txt','w',newline='\n',encoding='utf8').write('''Welcome to Ochre OS

A desktop system written in Rust, from the kernel to the programs.

Things to try
  1. Press the Windows key and type the name of a program.
  2. Hold Alt and press Tab to see all open windows.
  3. Drag a window to the left or right edge of the screen.
  4. Open Settings and choose another colour.

สวัสดีครับ ระบบนี้อ่านและเขียนภาษาไทยได้
''')
open(S+'Documents/Trip.txt','w',newline='\n').write('A weekend at the coast\n\nWe take the early train on Friday and walk along the cliffs.\nThe red and yellow layers are best in the evening light.\n\n')
# A forecast with invented numbers, from today of the film on.
D=datetime.date(2026,12,28); 
def fc(la,lo,t,off,tz,codes,rh,wind):
    j=json.load(open(W3+'userland/apps/weather/tests/forecast.json',encoding='utf8')); j.update(latitude=la,longitude=lo,utc_offset_seconds=off,timezone=tz)
    j['current'].update(time='2026-12-28T10:15',temperature_2m=t,apparent_temperature=t+1.6,relative_humidity_2m=rh,wind_speed_10m=wind,weather_code=codes[0],is_day=1)
    H=j['hourly'];n=192; H['time']=[(datetime.datetime(2026,12,28)+datetime.timedelta(hours=i)).strftime('%Y-%m-%dT%H:%M') for i in range(n)]
    H['temperature_2m']=[round(t-2.5+4.2*float(np.sin((i%24-8.5)/24*2*np.pi))+.5*float(np.sin(i/19)),1) for i in range(n)]
    H['weather_code']=[codes[(i//5)%len(codes)] for i in range(n)]; H['precipitation_probability']=[55 if c>=51 else 5 for c in H['weather_code']]; H['is_day']=[int(6<=i%24<18) for i in range(n)]
    Y=j['daily']; Y['time']=[(D+datetime.timedelta(i)).isoformat() for i in range(8)]; T=H['temperature_2m']
    Y['temperature_2m_max']=[max(T[i*24:i*24+24])+(i*37%5)*.4 for i in range(8)]; Y['temperature_2m_min']=[min(T[i*24:i*24+24])-(i*23%5)*.4 for i in range(8)]
    Y['weather_code']=[codes[i%len(codes)] for i in range(8)]; Y['precipitation_probability_max']=[60 if c>=51 else 5+i for i,c in enumerate(Y['weather_code'])]
    Y['sunrise']=[d+'T06:38' for d in Y['time']]; Y['sunset']=[d+'T17:58' for d in Y['time']]; return json.dumps(j)
json.dump({'Bangkok|Thailand|13.754|100.5014':fc(13.754,100.5014,29.4,25200,'Asia/Bangkok',[1,2,1,0,2,61,2,1],58,9.7),'Chiang Mai|Thailand|18.7904|98.9847':fc(18.7904,98.9847,24.1,25200,'Asia/Bangkok',[0,1,0,0,2],49,5.2),'Lisbon|Portugal|38.7167|-9.1333':fc(38.7167,-9.1333,14.6,0,'Europe/Lisbon',[3,61,2,1,2],71,16.1),'Oslo|Norway|59.9127|10.7461':fc(59.9127,10.7461,-2.3,3600,'Europe/Oslo',[71,3,71,2],84,7.4)},open(G+'weather.json','w'))
