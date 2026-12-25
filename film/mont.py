import sys
from PIL import Image,ImageDraw
o,cols,w=sys.argv[1],int(sys.argv[2]),int(sys.argv[3]); fs=sys.argv[4:]; h=w*768//1360
im=Image.new('RGB',(cols*(w+6),-(-len(fs)//cols)*(h+20)),(20,20,20)); d=ImageDraw.Draw(im)
for i,f in enumerate(fs):
    x,y=i%cols*(w+6),i//cols*(h+20); im.paste(Image.open(f).convert('RGB').resize((w,h),Image.LANCZOS),(x,y+16)); d.text((x+4,y+2),f[-40:],fill=(255,255,255))
im.save(o)
