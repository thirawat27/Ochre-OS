import json,datetime
S='stick/files/'; w=json.load(open('gen/weather.json')); at=int(datetime.datetime(2026,12,28,3,20,tzinfo=datetime.timezone.utc).timestamp())
rows=['unit\tC']
f=lambda s: str(round(float(s)*100))
for i,(k,v) in enumerate(w.items()):
    n,r,la,lo=k.split('|'); rows.append(f'city\t{n}\t{r}\t{f(la)}\t{f(lo)}'); open(f'{S}weather/w{i}','w',newline='\n').write(f'{at}\n{v}')
open(S+'weather/cities','w',newline='\n').write('weather 1\n'+'\n'.join(rows)+f'\nend {len(rows)}\n')
names=[f'{f(k.split("|")[2])}_{f(k.split("|")[3])}' for k in w]
sh=['mkdir /home/.weather','cp /usb/weather/cities /home/.weather/cities']+[f'cp /usb/weather/w{i} /home/.weather/{n}' for i,n in enumerate(names)]
for d in ('Music','Videos','Pictures','Documents'): sh+=[f'mkdir /home/{d}',f'cp /usb/{d}/* /home/{d}/']
sh+=['mkdir /home/Projects /home/Desktop /home/.desktop','cp /home/Documents/Welcome.txt /home/Desktop/Welcome.txt','cp /home/Pictures/Dunes.jpg /home/Desktop/Dunes.jpg',
'echo Maya > /home/.desktop/name','calendar --add 2026-12-28 09:30 Team meeting','calendar --add 2026-12-28 16:00 Pick up the prints','calendar --add 2026-12-31 20:00 Dinner with friends','calendar --add 2027-01-08 Train to the coast',
'echo motion_speed=50 >> /home/settings.ini','grep -v setup= /home/settings.ini > /home/s2','cp /home/s2 /home/settings.ini','rm /home/s2','sync']
open(S+'setup.sh','w',newline='\n').write('\n'.join(sh)+'\n')
