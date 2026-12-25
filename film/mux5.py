# Animated WebP where a picture holds only the blocks of 16x16 that differ from the picture before.
import io,sys,struct,os,time
from multiprocessing import Pool
import numpy as np
from PIL import Image
import compose5 as C
Q,QB,FADE=int(sys.argv[1]),int(sys.argv[2]),int(sys.argv[3])
W,HH=C.W,C.H+C.B
def make(k):
    if k[0]=='f': return np.asarray(C.frame(f'out/{k[1]}/{k[2]:05}.png',k[3]))
    a,b=C.frame(f'out/{k[1]}/{k[2]:05}.png',k[3]),C.frame(f'out/{k[4]}/{k[5]:05}.png',k[6]); return np.asarray(Image.blend(a,b,k[7]))
def enc(job):
    cur,prev,ms=job; a=make(cur); x=y=0
    if prev is None: im=Image.fromarray(a)
    else:
        d=(a!=make(prev)).any(axis=2); h=(HH+15)//16; w=(W+15)//16
        p=np.zeros((h*16,w*16),bool); p[:HH,:W]=d; t=p.reshape(h,16,w,16).any(axis=(1,3))
        if not t.any(): return None,ms
        ys,xs=np.where(t); y0,y1,x0,x1=ys.min(),ys.max()+1,xs.min(),xs.max()+1
        al=(np.kron(t,np.ones((16,16),np.uint8))*255).astype(np.uint8)[:HH,:W]
        x,y=x0*16,y0*16; s=np.s_[y:min(y1*16,HH),x:min(x1*16,W)]
        im=Image.fromarray(a[s] if t[y0:y1,x0:x1].all() else np.dstack([a,al])[s])
    f=io.BytesIO(); im.save(f,'WEBP',quality=Q if cur[0]=='f' else QB,method=4); b=f.getvalue()
    # Everything after RIFF....WEBP, without the VP8X header.
    i,o=12,b''
    while i<len(b):
        n=struct.unpack('<I',b[i+4:i+8])[0]; e=i+8+n+(n&1)
        if b[i:i+4] in(b'ALPH',b'VP8 ',b'VP8L'): o+=b[i:e]
        i=e
    u=lambda v:struct.pack('<I',int(v))[:3]
    return u(x//2)+u(y//2)+u(im.width-1)+u(im.height-1),o,ms
def main():
    t0=time.time(); K,at,prev=[],0,None
    for d,i,n,cap in C.plan():
        if prev and d!=prev[1] and d not in C.SAME:
            for j in range(1,FADE+1): K.append((('b',*prev[1:],d,i,cap,j/(FADE+1)),1))
        k=('f',d,i,cap); K.append((k,n)); prev=k
    J=[];p=None
    for k,n in K:
        J.append((k,p,round((at+n)*1000/60)-round(at*1000/60))); at+=n; p=k
    with Pool(6) as pool: R=pool.map(enc,J,chunksize=8)
    F=[]
    for r in R:
        if r[0] is None: F[-1][2]+=r[1]
        else: F.append(list(r))
    ch=lambda n,b:n+struct.pack('<I',len(b))+b+(b'\0' if len(b)&1 else b'')
    body=b'WEBP'+ch(b'VP8X',bytes([0x12,0,0,0])+struct.pack('<I',W-1)[:3]+struct.pack('<I',HH-1)[:3])+ch(b'ANIM',struct.pack('<IH',0xff000000,0))
    for h,o,ms in F: body+=ch(b'ANMF',h+struct.pack('<I',ms)[:3]+b'\0'+o)
    open(sys.argv[4],'wb').write(b'RIFF'+struct.pack('<I',len(body))+body)
    import json; json.dump([j[0] for r,j in zip(R,J) if r[0]],open('map.json','w'))
    fade=sum(len(r[1]) for r,j in zip(R,J) if r[0] and j[0][0]=='b')
    print(sys.argv[4],len(F),'pictures',round(at/60,1),'s',round((len(body)+8)/1e6,2),'MB, fades',round(fade/1e6,2),'MB',round(time.time()-t0),'s')
if __name__=='__main__': main()
