import json,datetime,numpy as np
G='gen/'; W3='../w-three/'
# A forecast with invented numbers, from today of the film on.
D=datetime.date(2026,12,28); 
def fc(la,lo,t,off,tz,codes,rh,wind):
    j=json.load(open(W3+'userland/apps/weather/tests/forecast.json',encoding='utf8')); j.update(latitude=la,longitude=lo,utc_offset_seconds=off,timezone=tz)
    h=3+off//3600
    H=j['hourly'];n=192; rise,fall={'Asia/Bangkok':('06:38','17:58'),'Europe/Lisbon':('07:54','17:21'),'Europe/Oslo':('09:18','15:15')}[tz]; H['time']=[(datetime.datetime(2026,12,28)+datetime.timedelta(hours=i)).strftime('%Y-%m-%dT%H:%M') for i in range(n)]
    H['temperature_2m']=[round(t-2.5+4.2*float(np.sin((i%24-8.5)/24*2*np.pi))+.5*float(np.sin(i/19)),1) for i in range(n)]
    H['weather_code']=[codes[(i//5)%len(codes)] for i in range(n)]; H['precipitation_probability']=[55 if c>=51 else 5 for c in H['weather_code']]; H['is_day']=[int(int(rise[:2])<=i%24<=int(fall[:2])) for i in range(n)]
    c=j['current']; c.update(time=f'2026-12-28T{h:02}:15',temperature_2m=H['temperature_2m'][h],apparent_temperature=round(H['temperature_2m'][h]+(1.8 if t>20 else -2.1),1),relative_humidity_2m=rh,wind_speed_10m=wind,weather_code=H['weather_code'][h],is_day=H['is_day'][h])
    Y=j['daily']; Y['time']=[(D+datetime.timedelta(i)).isoformat() for i in range(8)]; T=H['temperature_2m']
    Y['temperature_2m_max']=[max(T[i*24:i*24+24])+(i*37%5)*.4 for i in range(8)]; Y['temperature_2m_min']=[min(T[i*24:i*24+24])-(i*23%5)*.4 for i in range(8)]
    Y['weather_code']=[codes[i%len(codes)] for i in range(8)]; Y['precipitation_probability_max']=[60 if c>=51 else 5+i for i,c in enumerate(Y['weather_code'])]
    Y['sunrise']=[d+'T'+rise for d in Y['time']]; Y['sunset']=[d+'T'+fall for d in Y['time']]; return json.dumps(j)
json.dump({'Bangkok|Thailand|13.754|100.5014':fc(13.754,100.5014,29.4,25200,'Asia/Bangkok',[1,2,1,0,2,61,2,1],58,9.7),'Chiang Mai|Thailand|18.7904|98.9847':fc(18.7904,98.9847,24.1,25200,'Asia/Bangkok',[0,1,0,0,2],49,5.2),'Lisbon|Portugal|38.7167|-9.1333':fc(38.7167,-9.1333,14.6,0,'Europe/Lisbon',[3,61,2,1,2],71,16.1),'Oslo|Norway|59.9127|10.7461':fc(59.9127,10.7461,-2.3,3600,'Europe/Oslo',[71,3,71,2],84,7.4)},open(G+'weather.json','w'))
