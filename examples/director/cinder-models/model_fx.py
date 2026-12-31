import sys, json, math, collections
from pathlib import Path
from math import sin,cos,pi,sqrt,hypot,atan2,degrees
P=Path(__file__).resolve().parent
sys.path.insert(0,str(P/'assets'))
import duo
from duo import Rig, ZERO
duo.DIR=P/'effects'
duo.PALETTE.update(magma='ff470c',coral='ff311c',copper='be4712',citron='ffff90',jade='00ee9e',
                   foam='c2ffdb',leaf='09a965',aether='00f9ed',azure='029edb',lilac='d856ff',orchid='9c38ff',
                   plum2='a5109a',starlight='fff0fa',bone='fff5c4',blaze='ff9823',topaz='ffd72e',glacier='b5fdff')
load=lambda file:json.loads((P/file).read_text())
def save(file,v):(P/file).write_text(json.dumps(v,separators=(',',':'),ensure_ascii=False)+'\n')
replay=load('source.json')
vis=load('source-visuals.json')
anchors=load('anchors.json')
models={};plan=[]; bindings={}; counts=collections.Counter(); trail=[]
C={'regent':('magma','blaze','bone'),'sol':('blaze','topaz','bone'),'kite':('azure','aether','glacier'),'iris':('orchid','pink','starlight')}
def rig(name,bones=()):
    m=Rig(name);m.bone('root',None,ZERO)
    for b in bones:m.bone(b,'root',ZERO)
    models[name]=m
    return m
def cube(m,g,c,pos,dim):
    m.box(g,'+'+c,tuple(round(x,4) for x in pos),dim)
def disc(m,g,c,r,w,h,y,n=64,vert=False,sweep=1,offset=0,skip=0):

    for i in range(n):
        if skip and i%skip==0:continue
        a=offset+sweep*(i+.5)*2*pi/n
        x,z=sin(a)*r,cos(a)*r
        dx=r*sweep*2*pi/n*abs(cos(a))+w
        dz=r*sweep*2*pi/n*abs(sin(a))+w
        col=c[i%len(c)] if type(c)==tuple else c
        cube(m,g,col,(x,z,y) if vert else (x,y,z),(dx,dz,h) if vert else (dx,h,dz))
def cross(m,g,col,x,y,z,w,plane=False):
    cube(m,g,col,(x,y,z),(2.9*w,w,w))
    cube(m,g,col,(x,y,z),(w,w,2.9*w) if plane else (w,2.9*w,w))
def ring_marks(m,g,c,r,y,n=8,vert=False):
    for i in range(n):
        a=i*2*pi/n
        for j in range(3):
            d=r-j*.7
            x,z=sin(a)*d,cos(a)*d
            cube(m,g,c[j%len(c)],(x,z,y) if vert else (x,y,z),(.85-j*.18,)*3)
def mix(x,y,f):return [i+(j-i)*f for i,j in zip(x,y)]
def norm(v):return sqrt(sum(x*x for x in v))
def sub(x,y):return [a-b for a,b in zip(x,y)]
def plus(x,y):return [a+b for a,b in zip(x,y)]
def scale(x,k):return [a*k for a in x]
def rel(t,pos):
    x,y,z=sub(pos,origin)
    return (t,-16*x,16*y,16*z)
def orient(t,d,last=None):
    x,y,z=d
    yaw=degrees(atan2(x,z))
    if last:yaw=last[2]+(yaw-last[2]+180)%360-180
    return (t,-degrees(atan2(y,hypot(x,z))),yaw,0)
def at(t,who,bone):return anchors[max(0,min(820,t))][who][bone]
def pose(t,id):
    return next(a for a in replay['frames'][max(0,min(820,t))]['actors'] if a['id']==id)
def spin(d,n,axis=1,offset=0):
    keys=[]
    for t in [*range(0,d,3),d]:
        v=[0,0,0];v[axis]=offset+n*t/d;keys.append((t,*v))
    return keys
def use(m,d,**tracks):
    idx=counts[m.name];counts[m.name]+=1
    clip='play%03d'%idx
    m.clip(clip,d,**tracks)
    item=dict(kind='model',duration=d,path='effects/'+m.name+'.bbmodel',animation=clip,anchor='pos')
    fx.append(item);plan.append(dict(id=m.name,tick=t,duration=d,clip=clip,base=origin))
def bolt(e,p,beam):
    last=e['fx']=='last';dash='to' in e
    name=('nova' if last else 'wake' if dash else ('ray_' if beam else 'orb_')+a)
    c=C[a]
    if name not in models:
        m=rig(name,['glint'])
        if beam:

            core=1.15 if not last else 1.8
            cube(m,'root',c[2],(0,0,8),(core,core,16))
            for sign in [-1,1]:
                cube(m,'glint',c[0],(sign*core*.94,0,8),(.54,.54,15.95))
                for j in range(7):
                    k=j*pi/3; r=core*(1.28+.24*sin(k))
                    cube(m,'glint',c[1],(sign*r*cos(k),sign*r*sin(k),1.4+2.15*j),(.6,.6,1.66))
            if last:
                for j in range(3):disc(m,'glint',c[1:],4+j*.68,.45,.36,1+j*3,24,True,skip=6)
        else:
            if a=='kite':
                for j in range(4):
                    for i in range(4):
                        x,z=2.5+1.8*i,1.1-.9*i
                        for _ in range(j):x,z=-z,x
                        cube(m,'glint',c[2 if i>1 else 1],(x,0,z),(2.85-i*.25,.9,2.85-i*.25))
                cube(m,'glint',c[0],ZERO,(4,1.8,4))
                cube(m,'glint',c[2],ZERO,(2,2.3,2))
            else:
                cube(m,'root',c[2],ZERO,(4.1,4.1,8.1))
                cube(m,'root',c[1],(0,0,5.1),(2.6,2.6,2.3))
                cube(m,'root',c[0],(0,0,-5),(2,2,3.7))
                for sign in [-1,1]:
                    cube(m,'glint',c[1],(3.2*sign,0,-1.8),(1.4,1.2,6))
                    cube(m,'glint',c[0],(0,3.2*sign,-1.8),(1.2,1.4,6))
                disc(m,'glint',c[1:],4.5,.55,.6,-1,24,True,skip=4)
        models[name]=m
    m=models[name]
    d=round(p.get('travel',p['duration']))
    offs=p.get('toOffset',ZERO)
    source=plus(at(t,a,'hand_r'),p.get('fromOffset',ZERO))
    dest=e['to'] if dash else plus(at(t+d,b,'chest'),offs)
    ps=[];rs=[];sz=[]
    for i in range(d+1):
        u=i/d
        if beam:
            s=e['pos'] if dash else at(t+i,a,'hand_r')
            q=e['to'] if dash else at(t+i,b,'chest')
            v=sub(q,s)
            width=(1.25 if dash else 2.36 if last else p.get('width',.12)*4.75)
            fade=max(.018,min(1,(d-i)/2.5))
            sz.append((i,width*fade,width*fade,max(.06,norm(v))*min(1,(i+.9)/2.8)))
        else:
            v=sub(dest,source)
            s=mix(source,dest,u)
            s[1]+=4*p.get('arc',0)*u*(1-u)
            v[1]+=4*p.get('arc',0)*(1-2*u)
            sz.append((i,p['size']*(1.95 if a=='kite' else 3.45)))
        ps.append(rel(i,s));rs.append(orient(i,v,rs[-1] if rs else None))
    use(m,d,root_p=ps,root_r=rs,root_s=sz,glint_r=spin(d,600 if a=='kite' and not beam else 215,1 if a=='kite' and not beam else 2))
def barrier(e,p):
    c=C[a];d=p['duration'];r=p['radius'];name='aegis_'+a
    m=rig(name,['spokes','sigil'])
    disc(m,'root',c[1],7.65,.31,.36,0,64,True)
    disc(m,'root',c[0],7.15,.35,.56,0,48,True,skip=6)
    disc(m,'spokes',c[2],6.43,.23,.28,.1,40,True,skip=5)
    ring_marks(m,'spokes',c[::-1],8.33,.32,8,True)
    for j in range(4):
        angle=j*pi/2
        for i in range(7):
            x,z=sin(angle+(i-3)*.147)*5.5,cos(angle+(i-3)*.147)*5.5
            cube(m,'sigil',c[1 if i!=3 else 2],(x,z,.01),(1 if i==3 else .45,1 if i==3 else .45,.38))
    root=[];rot=[]
    for i in range(d+1):
        h=at(t+i,a,'chest')
        va=math.radians(pose(t+i,a)['yaw'])
        root.append(rel(i,plus(h,scale([sin(va),0,cos(va)],r*.66))))
        rot.append((i,0,degrees(va),0))
    use(m,d,root_p=root,root_r=rot,root_s=[(0,.15),(3,1.94*r),(6,1.73*r),(d-3,1.73*r),(d,.04)],spokes_r=spin(d,165,2),sigil_r=spin(d,-95,2))
def slash(e,p):
    c=C[a];d=9
    if 'crescent' not in models:
        m=rig('crescent',['arc','echo'])
        for g,r,n in [('arc',8,46),('echo',6.8,35)]:
            for i in range(n):
                u=i/(n-1);angle=(u-.55)*2.38
                width=.06+(1-(u-.6)**2*3.2)*(.55 if g=='arc' else .2)
                width=max(.1,width)
                for j in range(2 if g=='arc' else 1):
                    R=r-j*width
                    cube(m,g,c[(2-j) if g=='arc' else 0],(sin(angle)*R,0,cos(angle)*R),(.51+width*.7,.1+width*.39,.51+width*.7))
        for i in range(6):cube(m,'echo',c[i%3],(-6.5+i*.37,.01,-1-i*.81),(.32-i*.032,)*3)
    sign=1 if p['tilt']>0 else -1
    ps=[rel(i,at(t+i,a,'chest'))for i in range(d+1)]
    angle=pose(t+3,a)['yaw']
    r=p['radius']*2
    use(models['crescent'],d,root_p=ps,root_r=[(0,0,angle,0)],arc_r=[(0,0,-110*sign,sign*26),(4,0,40*sign,sign*20),(9,0,143*sign,sign*15)],echo_r=[(0,0,-118*sign,sign*25),(5,0,40*sign,sign*22),(9,0,119*sign,sign*17)],root_s=[(0,.1),(2,.78*r),(5,r),(8,.84*r),(9,.025)])
def healing():
    m=rig('sanctuary',['inner','pylons','pulse','heart'])
    c=('leaf','jade','foam')
    disc(m,'root',c[1],8,.18,.14,0,84)
    disc(m,'inner',c[2],6.89,.21,.15,.05,56,skip=7)
    disc(m,'pulse',c[1],6,.12,.15,0,50)
    ring_marks(m,'inner',c,7.6,.13)
    for j in range(6):
        x,z=7*cos(j*pi/3),7*sin(j*pi/3)
        cube(m,'pylons','leaf',(x,.85,z),(.31,1.7,.31))
        cube(m,'pylons','foam',(x,.88,z),(.17,1.87,.18))
        cross(m,'pylons','jade',x,2.49,z,.39)
        cross(m,'pylons','foam',x,2.49,z,.21)
    for j in range(4):
        cube(m,'heart',['coal','jade','navy','foam'][j],(0,.12+j*.31,0),(2.45-j*.3,.33,2.45-j*.3))
    cross(m,'heart','jade',0,1.37,0,.55,True)
    use(m,46,root_s=[(0,.1),(5,7.24),(9,7),(42,7),(46,.06)],root_p=[(0,0,1.85,0)],inner_r=spin(46,90),pylons_r=spin(46,-36),heart_r=spin(46,120),pylons_s=[(0,1,.03,1),(7,1,1,1),(36,1,1.22,1),(46,1,.1,1)],pulse_s=[(j,.27 if j%10==0 else 1.28)for j in range(0,46,5)])
def impact(e,p):
    c=C[a];r=p['radius'];d=16;name='wave_'+a
    if name not in models:
        m=rig(name,['second','shards'])
        disc(m,'root',c[1],8,.2,.19,0,74)
        disc(m,'second',c[2],6.44,.2,.12,.11,50,skip=5)
        for j in range(16):
            v=j*pi/8
            for i in range(3):
                rad=6.1+i*.78
                cube(m,'shards',c[(j+i)%3],(rad*sin(v),.42+i*.3,rad*cos(v)),(.28+i*.06,.36+i*.25,.34))
    use(models[name],d,root_p=[(0,0,1.62,0)],root_s=[(0,.28,.9,.28),(5,1.57*r,1.07,1.57*r),(11,2.09*r,1.22,2.09*r),(15,2.32*r,.28,2.32*r),(16,2.36*r,.01,2.36*r)],second_r=spin(d,-84),shards_r=spin(d,19),shards_p=[(0,0,0,0),(7,0,13,0),(16,0,-12,0)])
def target(e,p):
    d=e['duration'];r=e['radius']
    if 'warning' not in models:
        m=rig('warning',['rotor','progress'])
        disc(m,'root','coral',8,.22,.15,0,85)
        disc(m,'progress','magma',7.55,.18,.18,.08,69)
        disc(m,'rotor','blaze',7.3,.13,.18,0,60,skip=6)
        ring_marks(m,'rotor',('bone','blaze','coral'),7,.12,10)
    use(models['warning'],d,root_p=[(0,0,2,0)],root_s=[(0,2*r,1.8,2*r)],rotor_r=spin(d,78),progress_s=[(0,.1,.8,.1),(d,1,.8,1)])
def plume():
    if 'spire' not in models:
        m=rig('spire',['core','cuffs'])
        for j in range(6):
            y=1.33+j*2.4; w=4.8-j*.67
            cube(m,'core',['copper','magma','magma','blaze','topaz','bone'][j],(0,y,0),(w,2.41,w))
            for k in [-1,1]:cube(m,'core','blaze',(k*w*.53,y,0),(.55,2,.7))
        for y in [2.6,6.4]:disc(m,'cuffs','topaz',3.7,.46,.47,y,24,skip=4)
    use(models['spire'],16,root_s=[(0,.12,.04,.12),(4,2.2,2.9,2.2),(8,1.47,2.1,1.47),(15,.12,.16,.12),(16,.04,.04,.04)],core_r=spin(16,88),cuffs_r=spin(16,-134))
def charge():
    c=C[a];name='focus_'+a;d=12
    if name not in models:
        m=rig(name,['halo','gem'])
        disc(m,'halo',c[1:],5.3,.41,.45,0,32,True,skip=4)
        ring_marks(m,'halo',c,6.6,0,4,True)
        for axis in range(3):
            dim=[1.95]*3;dim[axis]=5.3
            cube(m,'gem',c[axis],ZERO,dim)
    for bone in (['hand_l','hand_r'] if a=='regent' else ['hand_r']):
        r=1.75 if a=='regent' else 1.1
        use(models[name],d,root_p=[rel(i,at(t+i,a,bone)) for i in range(d+1)],root_r=[(0,0,pose(t,a)['yaw'],0)],root_s=[(0,.13),(8,r),(10,r*1.22),(12,.1)],halo_r=spin(12,175,2),gem_r=spin(12,204))
def debris():
    if 'rupture' not in models:
        m=rig('rupture')
        for i in range(12):
            k=i*2*pi/12
            x,y=6*sin(k),6*cos(k)
            cube(m,'root','copper',(x,0,y),(1.1,.9,1.3))
            cube(m,'root','magma',(x,.48,y),(1.06,.18,1.27))
            cube(m,'root','blaze',(x,.71,y),(.65,.36,.71))
            cube(m,'root','bone',(x*.83,.62,y*.83),(.26,.45,.25))
    r=p['radius'];u=r*1.54
    use(models['rupture'],14,root_p=[(0,0,-6,0),(2,0,5,0),(5,0,12,0),(8,0,14,0),(11,0,9,0),(14,0,-12,0)],root_s=[(0,.1,.2,.1),(4,u*.6,3,u*.6),(9,u*.84,3,u*.84),(14,u,1.6,u)],root_r=spin(14,21))
def exhaust():
    if 'afterburn' not in models:
        m=rig('afterburn')
        for j in range(12):
            a0=j*pi/6
            for i in range(3):
                cube(m,'root',['magma','blaze','bone'][i],(5.2*sin(a0),5.2*cos(a0),i*1.84),(.65,.59,2.04))
    use(models['afterburn'],8,root_p=[(0,0,21,0)],root_r=[(0,0,pose(t,a)['yaw'],0)],root_s=[(0,2.9,2.9,3.4),(4,4.6,4.6,1.25),(8,5.1,5.1,.05)])
def lock():
    m=rig('eclipse',['outer'])
    disc(m,'root','pink',6,.24,.1,0,48,True,skip=6)
    ring_marks(m,'outer',('starlight','lilac','orchid'),7.5,0,4,True)
    d=23

    pts=[]
    for i in range(d+1):
        c=at(t+i,'regent','chest')
        pts.append(rel(i,plus(c,[.15,0,1.02])))
    use(m,d,root_p=pts,root_r=[(0,0,10,0)],outer_r=spin(d,100,2),root_s=[(0,2.35),(9,1.57),(18,1.05),(22,.88),(23,.02)])
def descent():
    m=rig('comet',['runes','spin'])
    for i in range(16):
        k=i*pi/8; x,z=sin(k)*6,cos(k)*6
        for j in range(4):
            w=1.12-.245*j
            cube(m,'root',['bone','topaz','blaze','magma'][j],(x*(1+j*.11),j*3.15,z*(1+j*.11)),(w,3.66,w))
    disc(m,'runes','blaze',8,.27,.28,1.7,48,skip=4)
    ring_marks(m,'runes',('bone','topaz','magma'),8,1.7)
    disc(m,'spin','magma',8,.35,.35,6.5,48,skip=6)
    use(m,17,root_p=[rel(i,pos) for i in range(18) for pos in [plus(at(t+i,a,'feet'),[0,1.2,0])]],root_s=[(0,1,.05,1),(7,3.7,2.4,3.7),(15,4,5,4),(17,4,.05,4)],runes_r=spin(17,-120),spin_r=spin(17,115))
def shards():
    m=rig('collapse',['inner'])
    for num in range(24):
        a0=num*2.4
        for j in range(2):
            cube(m,'root' if num%2 else 'inner','blaze' if j else 'bone',(sin(a0)*6,num%8-3.5+j*.7,cos(a0)*6),(.48,.83,.46))
    use(m,20,root_p=[(0,0,34,0),(7,0,39,0),(20,0,-17,0)],root_s=[(0,.35),(7,3.7),(20,6)],root_r=spin(20,-55),inner_r=spin(20,135))

for tick,key in [(501,'comet'),(709,'eclipse')]:
    replay['events'].append(dict(tick=tick,actor='regent' if tick==501 else 'iris',type='status',fx=key,pos=[0,0,0]))
    vis['fx'][key]=[dict(kind=key,duration=24)]
replay['events'].sort(key=lambda e:e['tick'])
for j,e in enumerate(replay['events']):
    if 'fx' not in e:continue
    a=e['actor'];b=e.get('target');t=e['tick'];origin=e['pos'];old=e['fx']
    orig=vis['fx'][old];p=orig[0];kind=p['kind'];fx=[]
    if old=='comet':descent()
    elif old=='eclipse':lock()
    elif old=='dashfire':exhaust()
    elif old=='fall':shards()
    elif kind in ('beam','projectile'):bolt(e,p,kind=='beam')
    elif kind=='slash':slash(e,p)
    elif kind=='bubble':barrier(e,p)
    elif kind=='decal':target(e,p)
    elif kind=='summon':healing()
    elif kind=='burst' and not old.startswith('lava'):
        impact(e,p)
        if a=='regent' and p['radius']>3.2:debris()
    elif kind=='pillar':plume()
    elif old.startswith('charge'):charge()
    if fx:
        fx.extend(v for v in orig if v['kind'] in ('sparks','shake','flash'))
        if kind in ('burst','pillar'):
            fx.append(dict(kind='sparks',duration=12,count=24,anchor='pos',color=p['color']))
        e['fx']='model.%03d'%j
    if old.startswith('lava'):
        fx=[dict(kind='sparks',duration=11,count=20,anchor='pos',color=p['color'])]
    if old.startswith('contact'):
        fx=[v for v in orig if v['kind']!='shatter']
    bindings[e['fx']]=fx or orig
for m in models.values():m.save()
vis['fx']=bindings
save('visuals.cinder.json',vis);save('cinder.replay.json',replay);save('effect-plan.json',plan)
print(len(models),'models',len(plan),'instances',counts)
