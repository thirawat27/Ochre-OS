# sheet.py out.png cols width n clip... : n pictures spread over each clip
import sys,json
from PIL import Image,ImageDraw
o,cols,w,n=sys.argv[1],int(sys.argv[2]),int(sys.argv[3]),int(sys.argv[4]); fs=[]
for c in sys.argv[5:]:
    t=json.load(open(f'out/{c}/times.json')); m=len(t)-1; e=t[-1]
    for j in range(n):
        x=e*(j+.999)/n; i=max(k for k in range(m) if t[k]<=x); fs.append((f'out/{c}/{i:05}.png',f'{c} {x:.1f}s'))
h=w*768//1360; im=Image.new('RGB',(cols*(w+6),-(-len(fs)//cols)*(h+20)),(20,20,20)); d=ImageDraw.Draw(im)
for i,(f,l) in enumerate(fs):
    x,y=i%cols*(w+6),i//cols*(h+20); im.paste(Image.open(f).convert('RGB').resize((w,h),Image.LANCZOS),(x,y+16)); d.text((x+4,y+2),l,font_size=13,fill=(255,255,255))
im.save(o)
