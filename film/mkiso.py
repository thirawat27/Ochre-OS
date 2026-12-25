# Copies of the ISO: slow clock (two bytes of the kernel, so the clock of the guest goes 16 times slower), 1360x768, one menu entry.
import re
K='../build/'
iso=open(K+'ochre-x86_64.iso','rb').read(); ker=open('esp/boot/kernel','rb').read(); conf=open('esp/boot/limine/limine.conf','rb').read()
def at(b):
    r=[]; i=iso.find(b)
    while i>=0: r.append(i); i=iso.find(b,i+1)
    return r
ko,co=at(ker),at(conf); print('kernel at',ko,'conf at',co)
assert len(ko)==1 and len(co)>=1
a=0xffffffff80001000; f=lambda v:ko[0]+v-a+0x2000
p=[(f(0xffffffff8019ca32),bytes.fromhex('48c1ea24'),bytes.fromhex('48c1ea20')),(f(0xffffffff8019ca42),bytes.fromhex('48c1e102'),bytes.fromhex('48c1e106'))]
for slow in(0,1):
    for name,cmd in(('desk',''),('text','mode=text'),('inst','install')):
        d=bytearray(iso)
        if slow:
            for o,x,y in p: assert d[o:o+4]==x; d[o:o+4]=y
        c=('timeout: 0\nquiet: yes\n\n/Ochre OS\n    protocol: limine\n    path: boot():/boot/kernel\n'+(f'    cmdline: {cmd}\n' if cmd else '')+'    module_path: boot():/boot/initrd.tar\n    module_cmdline: initrd\n    resolution: 1360x768x32\n').encode()
        for o in co: d[o:o+len(conf)]=c.ljust(len(conf),b'\n')
        open(f'{name}-{"slow" if slow else "real"}.iso','wb').write(d)
