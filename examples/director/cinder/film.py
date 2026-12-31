from math import sin,cos,atan2,degrees,radians,pi,hypot
from pathlib import Path
import json,random
P=Path(__file__).resolve().parent
def write(p,data):
    (P/p).write_text(json.dumps(data,ensure_ascii=False,separators=(',',':'))+'\n')
B,K,S,I=ids=('regent','kite','sol','iris')
colors={B:[1,.115,.02],K:[.04,.86,1],S:[1,.61,.035],I:[.88,.1,1]}
life={B:4200,K:460,S:510,I:450}
paths={
 B:[(0,0,-5),(85,0,-5),(114,-.5,-3),(154,-.5,-3),(163,-1,-3.6),(174,0,4),(192,0,4),(218,-1,3),(239,-2,1),(268,-2,1),(287,-2.6,.6),(300,-2,0),(320,-2,0),(331,-1,0),(350,1,5),(369,1,5),(397,1,2),(425,0,1),(438,0,1),(452,-.5,-.5),(467,-.5,-.5),(477,-1,-1),(490,-1,-1),(510,1,4),(518,1,4),(539,1,4),(561,1,2),(585,1,0),(611,.6,-1),(632,0,-1.5),(671,0,-2.1),(700,0,-2.4),(720,0,0),(732,0,1.7),(745,0,-.6),(820,0,-.6)],
 K:[(0,-2.5,12),(39,-2.5,12),(86,-3,5),(109,-5,3),(141,-6,1),(175,-7,1),(212,-6,4),(233,-5,6),(282,-5,6),(292,-.7,-1),(307,-.6,-1.5),(319,1.3,.5),(337,3,2),(353,3,4),(365,5.4,7.7),(383,3,8.1),(410,3,8.1),(445,6,4),(472,5,1),(495,4,2),(506,5,4),(518,5,4),(531,8,4),(564,7,1),(594,6,-1),(611,5,-2),(620,2.5,-2),(631,1.3,-.5),(641,-2.3,-1.8),(650,-.6,-4),(660,2.2,-2.4),(670,-1.5,-.6),(681,-4,1),(704,-4.8,2),(732,-3.6,4),(766,-2.05,6.7),(820,-2.05,6.7)],
 S:[(0,0,12.6),(39,0,12.6),(90,0,6),(124,0,5),(174,0,5),(187,.4,11.5),(205,.4,11.5),(248,2,9),(291,3,8),(328,1.2,7.5),(352,1.2,7.5),(365,.6,10.5),(383,.7,8.7),(420,.7,8.7),(468,-1,7),(490,0,6),(518,-.7,6.1),(533,-2.2,10.6),(551,-2,9),(565,-3,7),(596,-4,5),(627,-6,3),(655,-5,4),(689,-4,6),(731,-1,7),(766,0,6.5),(820,0,6.5)],
 I:[(0,2.7,12),(39,2.7,12),(86,3.1,5),(138,5,1),(181,4,3),(196,4.1,3),(208,5,6.5),(234,5,6.5),(277,6,3),(310,6,2),(340,5,4),(353,4.7,5),(369,6,7),(390,1.3,10.8),(414,1.3,10.8),(425,4.7,5.4),(462,5,2),(479,4,3),(497,3,4.2),(509,7,6),(528,7.4,6.2),(581,5,6),(617,5,4.5),(668,4.4,4.4),(689,2.8,6.6),(732,2.8,6.6),(738,3.1,7),(766,2.05,6.7),(820,2.05,6.7)]}
jumps={B:[(330,353,3.85),(475,518,12.4)],K:[(282,294,1.1),(353,365,1.7),(518,532,1.5),(620,650,1.55),(650,670,2.7)],S:[(174,188,2.05),(353,365,1.05),(518,534,1.65)],I:[(353,369,.9)]}
def lerp(a,b,u):return [x+(y-x)*u for x,y in zip(a,b)]
def pos(a,t,h=0):
    p=paths[a]
    for (l,x,z),(r,v,w) in zip(p,p[1:]):
        if t<=r:
            u=max(0,(t-l)/(r-l));u=u*(.25+.75*u*(3-2*u))
            y=sum(b*4*(t-i)*(j-t)/(j-i)**2 for i,j,b in jumps[a] if i<=t<=j)
            return [x+(v-x)*u,h+y,z+(w-z)*u]
    return [p[-1][1],h,p[-1][2]]
def rnd(p):return [round(x,4) for x in p]
actions={a:[] for a in ids}
def act(a,t,name,length):actions[a].append((t,t+length,name))
fx={};events=[];cues=[];damage=[];sub=[]
def sound(t,k):cues.append([t,k])
def subcue(t,end,who,name):sub.append([t,end,who,name])
def prim(kind,c,d,**kw):return dict(kind=kind,duration=d,color=c,color2=[1,.94,.8] if c==colors[B] or c==colors[S] else [.86,1,1],**kw)
def emit(t,a,k,ps,tar=None,where=None,typ="status",**extra):
    if k not in fx:fx[k]=ps
    e=dict(tick=t,type=typ,actor=a,fx=k,pos=rnd(where if where is not None else pos(a,t)),**extra)
    if tar:e['target']=tar
    events.append(e)
def burst(t,a,r,at=None,heavy=False,c=None):
    c=c or colors[a]
    ps=[prim("burst",c,17,radius=r,flashMax=.86,shards=18 if heavy else 7),prim('sparks',c,14,anchor='pos',count=36)]
    if heavy:ps+=[prim("ring",[1,.72,.23],12,radius=r*1.6,delay=2),prim('shake',c,9,amplitude=.24)]
    emit(t,a,f'burst{a}{r}{heavy}{c}',ps,where=at)
def hit(t,a,b,n,ash=False):
    c=colors[a]
    damage.append((t,b,n))
    emit(t,a,'contact'+a,[prim('flash',c,2.3),prim('sparks',c,8,count=15),prim('shatter',c,7,radius=.42,anchor='targetChest',shards=4,flashMax=.4)],b,pos(b,t,1),'hit',amount=n)
    if ash:sound(t,'hit')
def bubble(t,a,c,d,r):
    emit(t,a,'dome'+a+str(t),[prim('bubble',c,d,anchor='actorChest',radius=r),prim('ring',c,d,radius=r)],a)
def slash(t,a,n,tilt=-1.8,rad=2.1):
    c=colors[a]
    emit(t,a,'slash'+str(t),[prim('slash',c,9,tilt=tilt,radius=rad,arc=216),prim('slash',[.38,1,.91],7,tilt=tilt*.72,radius=rad*.87,arc=190,delay=1)])
    hit(t+3,a,B,n,True);sound(t,'slash')
def ray(t,a,b,n,w=.14,d=6,cast=True):
    c=colors[a]
    if cast:act(a,t-2,'shoot',6)
    emit(t,a,f'ray{a}{w}{d}',[prim('beam',c,d,width=w),prim('sparks',c,5,anchor='actorHand',count=9)],b,typ='release')
    if n:hit(t+3,a,b,n)
    sound(t,'ping' if a==I else 'shot')
def orbs(t,a,b,count,travel,size=.23,style='orb',spread=.35):
    c=colors[a]
    for i in range(count):
        f=i-(count-1)*.5
        emit(t,a,f'orbs{a}{t}-{i}',[prim('projectile',c,travel,travel=travel,arc=.32+f*spread,size=size,style=style,trail=.5,fromOffset=[0,f*.21,0],toOffset=[spread*f,.24*f,0])],b,typ='release')
    sound(t,'orb')
def field(t,a,where,r,d):
    c=colors[a]
    emit(t,a,'target'+str(t),[prim('decal',c,d,beacon=False,outline=c+[1],fill=c+[.12],progress=c+[.3],outlineWidth=.15)],where=where,typ='telegraph',duration=d,radius=r)
def charge(t,a,d):
    c=colors[a]
    emit(t,a,'charge'+str(t),[prim('sparks',c,d,anchor='actorHand',count=38),prim('ring',c,d,radius=2),prim('sparks',c,d,anchor='actorHandL',count=25)])
    sound(t,'rise')
def scatter(t,a,b,n):
    orbs(t,a,b,3,6,.17,'shard',.6);hit(t+6,a,b,n)

act(B,9,'slam',22);charge(5,B,17);burst(23,B,3.7,[0,0,-3.1],True);sound(23,'boom')
for a in (K,S,I):act(a,41,'run',44)
for t in (89,94,99,104,109,114,119,124):ray(t,S,B,42)
for t in (110,123):ray(t,I,B,80,.24,8)
act(K,102,'volley',14);scatter(107,K,B,80)
subcue(86,124,S,'脉冲连射')

act(B,128,'guard',28);bubble(127,B,colors[B],31,2.5);sound(130,'block')
for t in (130,135,140,145,150):ray(t,S,B,0);sound(t+3,'block')
subcue(126,154,B,'格挡蓄能');charge(148,B,22)
act(B,164,'punch',21);field(154,B,pos(S,174),2.9,20)
for t in range(163,175,2):emit(t,B,'dashfire',[prim('ring',colors[B],9,radius=1.6),prim('sparks',colors[B],12,anchor='pos')])
sound(164,'dash');sound(174,'punch');burst(174,B,3.9,pos(S,174),True);hit(174,B,S,238);act(S,174,'hurt',14)
subcue(154,195,B,'蓄力冲拳')

act(B,190,'punch',16);act(I,196,'roll',13);sound(196,'roll')
orbs(192,B,I,4,7);burst(201,B,1.7,[4.1,0,3]);subcue(196,229,I,'翻滚反击')
for t in (209,216,223,230):ray(t,I,B,55,.19,7)

act(B,234,'punch',18);act(K,237,'guard',28);bubble(237,K,colors[K],28,1.35)
for t in (235,243,251):
    orbs(t,B,K,3,7,.18,'orb');sound(t+7,'block')
    orbs(t+7,K,B,3,6,.17,'shard');hit(t+13,K,B,48)
subcue(235,266,K,'反弹')
act(K,266,'volley',13);scatter(271,K,B,66)
act(K,281,'dash',12);sound(282,'dash')
emit(282,K,'cutline',[prim('beam',colors[K],12,width=.44,**{'from':'pos','to':'to'})],where=pos(K,282,1),to=pos(K,292,1))
slash(285,K,115,2.6);act(B,287,'hurt',7)
for t,m in [(296,-1.6),(309,1.85)]:act(K,t,'slash',12);slash(t+3,K,60,m,1.9)
subcue(273,313,K,'疾冲连斩')

act(B,325,'meteor',26);act(B,339,'slam',20)
field(323,B,[1,0,5],4.9,30);charge(326,B,20)
sound(352,'boom');burst(353,B,5.1,[1,0,5],True)
for a,n in [(K,175),(S,150),(I,108)]:hit(353,B,a,n);act(a,353,'hurt',10)
subcue(325,362,B,'腾空震地')
act(S,368,'cast',16);green=[.12,1,.53]
heal=[.7,0,8.6];emit(376,S,'recovery',[prim('summon',green,46,radius=3.55),prim('ring',green,30,radius=3.1)],where=heal)
for t in (378,389,400,411):
    sound(t,'heal')
    for a in (K,S,I):
        damage.append((t,a,-49))
        emit(t,S,'heal',[prim('sparks',green,16,anchor='targetFeet',count=17),prim('flash',green,6,tint='heal')],a,typ='heal',amount=49)
subcue(372,412,S,'生物治疗场')

act(I,412,'roll',12);sound(413,'roll');act(I,425,'cast',14);orbs(429,I,B,1,6,.46);burst(435,I,2.25,pos(B,435,1));act(B,435,'hurt',15);hit(435,I,B,76,True);sound(435,'block')
for t in range(439,459,4):ray(t,I,B,48,.2,6)
subcue(416,445,I,'闪光定身')
act(S,439,'cast',17);orbs(447,S,B,3,10,.31,'orb',.85);burst(457,S,3.25,pos(B,457),True);hit(457,S,B,195);sound(457,'boom')
subcue(446,469,S,'螺旋爆破')

charge(465,B,17);act(B,469,'guard',25);burst(475,B,3.1,pos(B,475));act(B,498,'meteor',28)
field(478,B,[1,0,4],6.3,40);field(493,B,[1,0,4],3,25)
act(I,497,'roll',13);sound(497,'roll');act(K,501,'dash',12)
burst(518,B,6.6,[1,0,4],True);sound(518,'boom')
for u in range(8):
    a=pi*u/4
    emit(518+u%3,B,'quake',[prim('pillar',colors[B],16,height=4.9,anchor='pos',radius=.58)],where=[1+cos(a)*3.4,0,4+sin(a)*3.4])
for t,center,r in [(174,[0,0,4.5],1.7),(353,[1,0,5],2.6),(518,[1,0,4],3.6),(734,[0,0,1.5],2.6)]:
    for u in range(11):
        a=pi*u*2/11+.12
        where=[center[0]+cos(a)*r,.12,center[2]+sin(a)*r]
        c=colors[I if t==734 else B]
        emit(t+2+u%3,B,'lava'+str(t),[prim('burst',c,14,shards=5,flashMax=.38,radius=1.8),prim('sparks',c,14,anchor='pos',count=14)],where=where)
for a,n in [(K,190),(S,220),(I,65)]:hit(518,B,a,n);act(a,518,'hurt',13)
subcue(475,536,B,'陨落重击')

act(S,545,'ultimate',25);charge(549,S,14)
for t in (554,558,562):sound(t,'lock')
for t in range(563,611,3):ray(t,S,B,36,.225,6,t>567)
subcue(548,608,S,'战术锁定')
act(B,576,'guard',18);act(K,608,'dash',12);sound(611,'dash');act(K,620,'ultimate',33)
charge(614,K,12);subcue(615,675,K,'双刃风暴')
for t,tilt in [(626,-3.3),(632,2.8),(638,-1.3),(645,1.5),(651,-2.4),(658,4.1),(666,-4.8)]:
    slash(t,K,93,tilt,2.4);act(B,t+3,'hurt',5)
    emit(t,K,'sweep'+str(t),[prim('beam',colors[K],8,width=.25,**{'from':'pos','to':'to'})],where=pos(K,t,1),to=pos(K,t+6,1))
act(K,651,'slash',13);act(K,664,'slash',12)
burst(670,K,3.6,pos(B,670));sound(670,'punch')
act(I,687,'ultimate',48);act(B,713,'punch',22);charge(688,I,38);subcue(685,731,I,'终极锁定')
for t in (695,702,709,714):sound(t,'lock')
emit(731,I,'last',[prim('beam',colors[I],12,width=.6),prim('beam',[1,.48,.22],10,width=.25,delay=1),prim('shake',colors[I],10,amplitude=.17)],B,typ='release')
sound(732,'final');hit(734,I,B,life[B]-sum(n for _,a,n in damage if a==B));burst(735,I,3.7,pos(B,734,1.2),True);sound(745,'boom')
act(B,734,'death',100);emit(734,B,'fall',[prim('shatter',colors[B],25,radius=3.3,shards=18),prim('sparks',colors[B],26,count=82,anchor='actorChest')],typ='death',by=I)
sound(775,'win')

for l,r,a,name in sub:
    for kind,tt in [('cast',l),('release',r)]:
        events.append(dict(tick=tt,type=kind,ability=name,actor=a,target=K if a==B else B,castId=str(l),pos=rnd(pos(a,tt))))
write('cues.json' ,sorted(cues))
write('captions.json',sub)

frames=[]
hp=life.copy()
yaw={}
for t in range(821):
    for l,a,n in damage:
        if l==t:hp[a]=max(0,min(life[a],hp[a]-n))
    states=[]
    for a in ids:
        x,y,z=pos(a,t)
        target=B if a!=B else (S if t<182 else I if t<228 else K if t<320 else S if t<427 else I if t<455 else S if t<616 else K if t<680 else I)
        q,_,w=pos(target,t)
        facing=degrees(atan2(q-x,w-z))
        if a==B and t>=734:facing=yaw[a]
        if t<87 and a!=B:facing=180
        if a==B and 495<=t<=518:facing=-8
        if t>747 and a!=B:facing=180
        if a==B and t in range(320,368):facing=12
        if a==B and 471<=t<=535:facing=-6
        if t:facing=yaw[a]+max(-22,min(22,((facing-yaw[a]+180)%360)-180))
        yaw[a]=facing
        active=[(i,k) for i,j,k in actions[a] if i<=t<j]
        running=hypot(x-pos(a,t-1)[0],z-pos(a,t-1)[2])>.048
        start,name=active[-1] if active else (0,'run' if running else 'idle')
        states.append(dict(id=a,pos=rnd([x,y,z]),yaw=round(facing,3),hp=hp[a],maxHp=life[a],alive=hp[a]>0,action=name,anim=name,actionTick=start))
    frames.append(dict(tick=t,actors=states))
print(hp,'finish',damage[-1])
assert hp[B]==0 and all(hp[x]>0 for x in (S,I,K))
write('cinder.replay.json',dict(format='studio.replay',id='cinder',version=1,name='Cinder Crown',tickRate=20,seed=71,durationTicks=820,yawConvention='studio',meta={'source':'director-fixture','note':'Authored ensemble choreography; original voxel cast.'},actors=[dict(id=a,name=a.title(),model=a,role='boss' if a==B else 'hero',team='forge' if a==B else 'dawn',radius=1.3 if a==B else .5,maxHp=life[a],spawnTick=0) for a in ids],frames=frames,events=sorted(events,key=lambda e:e['tick'])))
looks={a:dict(archetype='model',model='assets/'+a+'.bbmodel',scale=1,tagColor=colors[a],rig=dict(blendTicks=1.1,events={'death':'death'},fallback='idle')) for a in ids}
clips={s['action']:'idle' for f in frames for s in f['actors']}
write('visuals.cinder.json',dict(format='studio.director.visuals',version=1,actors={'byId':looks},anims=clips,actions=clips,fx=fx,defaults={'*':[]}))

features=[]
def add(k,**p):features.append(dict(kind=k,**p))
def line(a,b,h,mat):add('arch',**{'from':a,'to':b},y=h,material=mat)
def floor(x,z,v,w,h,m):add('fill',min=[x,z],max=[v,w],height=h,material=m)
floor(-38,-38,38,38,-4,'slate')
add('rim',center=[0,0],radius=25,height=21,material='basalt',topMaterial='slate',openings=[[0,28],[90,22],[180,20],[270,24]])
for r,m in [(20,'basalt'),(18.5,'stone_bricks'),(17,'gold'),(16.6,'dark_tile'),(13,'slate'),(11,'deepslate_bricks'),(10.5,'dark_tile'),(5.6,'slate'),(5,'dark_tile'),(2,'slate')]:
    add('floor',center=[0,0],radius=r,height=0,material=m,ringEvery=90)
for x in range(-16,16):
    for z in range(-16,16):
        a,b=sorted([abs(x+.5),abs(z+.5)]);r=hypot(a,b)
        m=None
        if 6<=r<=16.6 and (a<1 or b-a<.5):m='deepslate_bricks'
        if r>11.6 and r<13.3 and (a<1 or b-a<.5):m='gold'
        if a+b==5 and a>0:m='gold'
        if a+b==4:m='slate'
        if r<1:m='rune'
        if 14.7<r<15.7 and a+b in [16,20]:m='rune'
        if m:floor(x,z,x+1,z+1,0,m)
for j in range(16):
    az=2*pi*(j+.5)/16
    x,z=round(19*sin(az)),round(19*cos(az))
    H=8 if j%4 in [0,1] else 6
    for w,l,h,m in [(2,-2,1,'slate'),(2,-1,2,'gold'),(1,-1,H,'basalt')]:
        floor(x+l,z+l,x+w,z+w,h,m)
    for h,mat,r in [(2,'gold',1),(H-2,'slate',1),(H-1,'gold',1),(H,'dark_tile',2),(H+1,'gold',1)]:
        for u in range(-r,r):line([x-r,z+u],[x+r-1,z+u],h,mat)
    add('crystal',at=[x,H+2,z],height=1.85,color=[1,.32,.085],count=4,tilt=14)
    for y in range(0,H):
        for u in [-1,0]:line([x-1,z+u],[x,z+u],y,'gold' if y in (1,H-1) else 'basalt')
    if j%2==0:
        x1=round(19*sin(az+pi/8));z1=round(19*cos(az+pi/8))
        for n,ma in [(0,'slate'),(1,'gold'),(2,'basalt')]:line([x,z],[x1,z1],H+n,ma)
for j in range(28):
    t=j*pi/14
    x,z=round(23*cos(t)),round(23*sin(t))
    add('crystal',at=[x,-3,z],height=3+(j*7)%7,color=[.96,.31,.085] if j%3 else [.19,.52,.68],count=4,tilt=19)
write('stage.cinder.json',dict(format='studio.director.stage',id='cinder',version=1,bounds=[-38,-38,38,38],baseY=0,floorDepth=13,seed=578,sky=dict(zenith=[.12,.12,.33],horizon=[1,.52,.34],ground=[.24,.18,.34],fog=[.54,.33,.46,13,42],sunDir=[-.4,.86,.45]),features=features))

cams=[]
def shot(t,*keys):
    cams.append((t,dict(mode='keyframed',track=[dict(tick=k[0],eye=k[1],target=k[2],fov=k[3]) for k in keys])))
def follow(start,end,a,xyz,xyz2,h,angle,angle2=None,lead=(0,0,0)):
    ks=[]
    for i in range(start,end+1):
        u=(i-start)/(end-start)
        off=lerp(xyz,xyz2,u)
        x,y,z=pos(a,i,h)
        ks.append((i,rnd([x+off[0],y+off[1],z+off[2]]),rnd([x+lead[0],y+lead[1],z+lead[2]]),angle+(angle2-angle)*u if angle2 else angle))
    shot(start,*ks)
shot(0,(0,[-4.1,1.4,4.2],[0,2.1,-5],36),(22,[-.9,1.15,2.6],[0,2.25,-5],41),(42,[2.4,1.55,1.5],[0,2,-5],42))
shot(42,(42,[2.6,1,3.9],[0,1.1,12],38),(65,[.4,1.15,.8],[0,1.1,9],35),(86,[-1,1.3,-2],[0,1.12,5.4],40))
shot(86,(86,[1.1,2.6,8.9],[0,1.74,.8],53),(106,[2.08,2.05,8.35],[0,1.48,1],50))
shot(106,(106,[13,7.2,5],[0,1.5,.2],40),(129,[11,4.6,-1],[0,1.5,.6],48))
follow(129,160,B,[-3,1,6.8],[2,.05,5.8],2.08,43,46)
shot(160,(160,[-11,4.7,0],[0,1.58,.5],46),(172,[-10.1,4.1,5.2],[0,1.62,2.8],48),(190,[-10.7,3.1,7],[0,1.95,7.8],43))
shot(190,(190,[6.4,3.3,-1.3],[2.2,1.48,4],47),(204,[9.2,3.1,2.5],[2.5,1.45,4.4],45),(221,[9,2.25,5.35],[2.4,1.58,4.4],43))
shot(221,(221,[-9,6,-3],[0,1.55,3.3],46),(239,[-10,4,2],[-1.5,1.32,3.8],49))
shot(239,(239,[-7.7,1.9,2.5],[-5,1.1,6],40),(253,[-6.25,1.8,2.2],[-5,1.24,6],41))
shot(253,(253,[-10,3.4,4],[-3.4,1.65,3.3],43),(279,[-10,2.1,1],[-3.4,1.6,3.3],46))
shot(279,(279,[4.8,6.5,6],[-2.8,1.15,2],46),(292,[4.6,4.6,3.6],[-1.8,1.45,.35],47),(306,[3.8,2.3,-4.5],[-1.5,1.8,-.15],43),(321,[1,2.1,-6.9],[-.9,1.8,0],44))
shot(321,(321,[-9.5,4.4,6],[0,2.15,2.1],52),(340,[-11,4,5],[0,4.65,3.2],51),(350,[-11,5.5,8],[1,2.8,5],48),(365,[-9,7.6,12],[1,1.2,6.4],50))
shot(365,(365,[7.5,4.3,13.9],[1.1,1,8],46),(385,[6,5.4,14.6],[1.6,1,8.6],45),(411,[3.5,5.9,15.8],[1.7,1,8.6],47))
shot(411,(411,[8.5,3.3,8.1],[2.5,1.4,8.8],50),(425,[8.6,2.5,2.4],[3.6,1.4,4],47),(445,[8.3,3.25,0],[2,1.5,2.85],48))
shot(445,(445,[-2,2.3,10.4],[1,1.58,3.8],49),(467,[-6.2,4.1,7.4],[1,1.5,2.5],45))
shot(467,(467,[4,1,5.8],[-.5,2,0],45),(475,[4,1.1,6],[-1,2.2,-1],44),(481,[5,4,6],[-1,8.2,-1],43),(488,[6,7.6,6],[-1,13.05,-1],42),(491,[6.6,8.7,6],[-.9,13.7,-1],40))
shot(491,(491,[.5,25,7],[0,3,1],51),(505,[5,23,9],[.4,2,1.9],52),(518,[7,15,11],[1,0,4],50))
shot(518,(518,[10.5,4,8],[1,1.72,4.6],51),(540,[9.4,3.2,11],[1,1.6,5],47))
shot(540,(540,[-.5,1.5,4.5],[-2.3,1.12,9.3],38),(561,[-2.8,1.65,3.7],[-3,1.15,7],39))
shot(561,(561,[-5.7,2.6,9.7],[-.8,1.74,3.4],49),(586,[-7.6,3.7,5],[-.7,1.68,2.6],43),(610,[-5.9,4.5,-3.3],[-.5,1.51,1.3],47))
shot(610,(610,[9,3,2.3],[3,1.8,-1.6],44),(626,[6.4,3.1,1.2],[1,2.5,-1],48),(635,[3,4.7,4],[0,2.5,-1.2],51))
shot(635,(635,[-6,5.9,1.6],[0,2.4,-1.8],49),(652,[-3.5,4.6,-8],[0,2.6,-2],48),(660,[4,5.2,-6],[0,2.8,-1.9],49),(671,[7.2,4.1,.9],[-.3,1.8,-1.2],46),(683,[5,2.2,5.1],[0,1.85,-1.4],41))
shot(683,(683,[.2,1.4,2.2],[3,1.25,6.4],38),(709,[1.4,1.58,3.2],[2.85,1.23,6.5],37))
shot(709,(709,[1.5,2.26,9.6],[.65,1.85,1],44),(733,[1.65,2.03,9.1],[.68,1.75,1.95],45),(741,[.9,2.1,9.15],[.6,1.79,1.8],46))
shot(741,(741,[5,1.7,4.6],[.25,1.8,0],48),(762,[6.8,2.8,3],[.1,1.2,-.4],44),(776,[8,4.9,1.6],[0,1,.3],41))
shot(776,(776,[-.9,1.6,.1],[0,1.15,6.7],35),(819,[.5,.9,1.4],[0,1.12,6.7],39))
segments=[dict(fromTick=t,toTick=cams[j+1][0] if j+1<len(cams) else 820,camera=cam) for j,(t,cam) in enumerate(cams)]
doc=dict(format='studio.director.shot',version=1,id='cinder_crown',camera={'mode':'overview'},hud=False,particles=True,range={'fromTick':0,'toTick':819.5},tailTicks=0,autoSlowmo=False,output=dict(width=1920,height=1080,fps=40,bitrateKbps=26000),segments=segments)
write('shots/auto_full.json',doc)
