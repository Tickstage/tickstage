from base64 import b64encode
import itertools
import json
from pathlib import Path
import random
import struct
import zlib

seq = itertools.count(1)
def uid():
    return f"aced5eed-2026-4000-8000-{next(seq):012x}"


palettes = {
    "obs":  "100f1f 191729 25233a 302e46 454462 6b6e89",
    "rock": "201c2d 302b41 3e384b 53485a 685b69 887885",
    "ink":  "0b0912 0f0b19 16101f 1d1728 282537 403c4b",
    "iron": "22233b 393957 515272 68688b 9894ad c8bad2",
    "red":  "380f29 630f28 97162b bb202d de3c2c ff6750",
    "gold": "6e301e a84d20 d07923 eb9d30 ffc54c ffe79e",
    "brass":"411d20 6f3428 944937 af6735 da8747 fac172",
    "lava": "a21822 e23511 ff5312 ff8012 ffba24 fff1a8",
    "sun":  "e3480c ff7320 ffa320 ffd236 ffea87 fffadc",
    "eye":  "ff8f19 ffe292 fffbd0 fffffb ffffff ffffff",
    "ember":"821220 b71b16 ed3512 ff5112 ff7932 ffb12a",
}
glow = {"lava", "sun", "eye", "ember"}
rng = random.Random(1057)
W = 256
pixels = [bytearray(W*W*4) for _ in range(2)]
tile_cache = {}
cursor = [[0,0,0],[0,0,0]]
def tile(mat,w,h):
    w,h=max(1,round(w)),max(1,round(h))
    key=(mat,w,h)
    if key in tile_cache:
        return tile_cache[key]
    tex=int(mat in glow)
    x,y,step=cursor[tex]
    if x+w>W:
        x,y,step=0,y+step,0
    assert y+h<=W
    cursor[tex]=[x+w,y,max(step,h)]
    colors=[bytes.fromhex(c+'ff') for c in palettes[mat].split()]
    for j in range(h):
        for i in range(w):
            noise = rng.randrange(13)
            k=3 if noise<6 else 2 if noise<11 else 4
            if mat in glow:
                k=3+(i+j)%2 if mat=='eye' else 2+(noise>4)+(noise>9)
                if h>=4 and j==0: k=4
                if min(w,h)>4 and 1<i<w-2 and 1<j<h-2: k+=1
            else:
                if w>=4 and i==0:k=4
                if h>=3 and j==0:k=5 if noise>5 else 4
                if h>=3 and j==h-1:k=1
                if w>=3 and i==w-1:k=max(1,k-1)
                if w>=7 and h>=6:
                    if i in (1,w-2) and j in (1,h-2): k=5 if mat in ('iron','gold','brass') else 1
                    if mat in ('ink','obs','rock') and i in (w//2+(j//3)%3-1,) and j<h//2: k=1
                    if mat=='red' and i%4==1 and j>1:k=max(1,k-1)
            p=4*((y+j)*W+x+i)
            pixels[tex][p:p+4]=colors[k]
    tile_cache[key]=dict(texture=tex,uv=[x,y,x+w,y+h])
    return tile_cache[key]

def png(p):
    def chunk(name,b):
        return struct.pack('>I',len(b))+name+b+struct.pack('>I',zlib.crc32(name+b))
    rows=b''.join(b'\0'+p[i:i+W*4] for i in range(0,len(p),W*4))
    return b'\x89PNG\r\n\x1a\n'+chunk(b'IHDR',struct.pack('>IIBBBBB',W,W,8,6,0,0,0))+chunk(b'IDAT',zlib.compress(rows,9))+chunk(b'IEND',b'')

bones, elements, animations = {}, [], []
def bone(name,parent,origin):
    b=dict(name=name,uuid=uid(),origin=origin,rotation=[0]*3,visibility=True,export=True,children=[])
    bones[name]=b
    if parent: bones[parent]['children'].append(b)
    return name

def put(b,**kw):
    e=dict(uuid=uid(),export=True,visibility=True,**kw)
    elements.append(e)
    bones[b]['children'].append(e['uuid'])

def box(b,m,x,y,z,w,h,d,rz=0,rx=0,ry=0):
    p=[x,y,z]
    diff=[w/2,h/2,d/2]
    faces={f:tile(m,*pair) for f,pair in zip(('north','east','south','west','up','down'),[(w,h),(d,h),(w,h),(d,h),(w,d),(w,d)])}
    put(b,name=m+str(len(elements)),type="cube",origin=p,rotation=[rx,ry,rz],faces=faces,box_uv=False,
        **{'from':[round(a-k,3) for a,k in zip(p,diff)],'to':[round(a+k,3) for a,k in zip(p,diff)]})

def loc(b,name,pos):
    put(b,type='locator',name=name,position=pos,rotation=[0]*3)

root=bone("root",None,[0,0,0])
base=bone("hips",root,[0,20,0])
body=bone("mantle",base,[0,23,0])
head=bone("mask",body,[0,44,3])
heart=bone("heart",body,[0,36,10])
cape=bone("cape",body,[0,40,-8])
for b,n,p in [(root,'feet',[0,0,0]),(head,'head',[0,54,5]),(head,'eye',[0,51,13]),(head,'overhead',[0,70,3]),(body,'chest',[0,35,10])]:
    loc(b,n,p)

box(base,'ink',0,20,0,21,8,13)
box(body,'obs',0,28,0,18,12,13)
for y in (25,28,31):
    box(body,'brass',0,y,0,19,2,14)
    box(body,'lava',0,y+1.3,0,18.2,.7,13.5)
box(body,'rock',0,37,0,27,13,16)
box(body,'ink',0,40,0,26,10,18)
box(body,'red',0,44,-1,24,4,17)
box(base,'gold',0,22,0,23,3,14)
box(base,'obs',0,22,7,7,7,2,45)
box(base,'sun',0,22,8.2,4,4,1,45)
box(base,'red',0,15,8,7,11,1)
box(base,'gold',0,10,8,7,1.3,1.3)
box(base,'brass',0,15,8.6,2,7,1)
box(heart,'brass',0,36,9,12,12,4,45)
box(heart,'gold',0,36,10.7,10,10,2,45)
box(heart,'ink',0,36,12,9,9,1.5,45)
box(heart,'lava',0,36,13,7.4,7.4,1.1,45)
box(heart,'sun',0,36,13.65,4.9,4.9,1,45)
box(heart,'eye',0,36,14.25,2.8,2.8,1,45)

box(head,'obs',0,50,4.5,15,13,13)
box(head,'ink',0,50,10.5,14,8,2.4)
box(head,'brass',0,55,4,17,4,15)
box(head,'gold',0,56,4,18,2,16)
box(head,'gold',0,60.4,11,5,9,3)
box(head,'gold',0,64.2,11,4.3,4.3,3,45)
box(head,'lava',0,60,12.7,2,7,1)
box(head,'sun',0,63.6,13,1.5,1.5,1,45)
box(head,'obs',0,55.5,12.5,5,5,2,45)
box(head,'sun',0,55.5,13.8,2.7,2.7,.8,45)
box(head,'gold',0,50.8,12,1.9,6,2)
box(head,'rock',0,45.9,11,8,3,3)
for i in (-2,0,2): box(head,'ember',i,46,12.65,.9,2.5,.75)
for s,side in [(-1,'r'),(1,'l')]:
    box(head,'lava',s*3.8,50.5,11.9,5.3,2.4,1,s*12)
    box(head,'eye',s*3.6,50.5,12.6,4,1.35,1,s*12)
    box(head,'gold',s*4.5,53,12,7,1.7,2,s*11)
    box(head,'iron',s*6.3,47.5,11.7,2.5,5,2,-s*20)
    box(head,'gold',s*8,50,4,2.5,9,5)
    box(head,'gold',s*8.8,58.8,7,4,9,5,-s*21)
    box(head,'gold',s*10.7,63.3,7,2.5,4,4,-s*21)
    box(head,'sun',s*9.5,61.3,9.7,1.1,6,1,-s*21)
    box(head,'brass',s*6,58,-2,3.3,6,3,-s*10)

    box(cape,'red',s*5.7,27,-10,11,31,2,s*3,8)
    box(cape,'gold',s*10,26,-11,1.3,29,2.5,s*3,8)
    box(cape,'brass',s*5,12,-13,9,2,2.5,s*3)
    box(cape,'red',s*5,13,-13,5,9,2)
    box(cape,'gold',s*5,26,-12.25,2,13,1,0,8)

    box(body,'ink',s*12,42,-7,6,17,7,-s*11)
    box(body,'brass',s*13.1,47.3,-7,6.8,2,7.8,-s*11)
    box(body,'lava',s*13.7,50.8,-7,5,1,6,-s*11)
    for j in range(3):
        x=s*(8.6+j*1.2)
        box(body,'obs',x,31+j*4,7.7,10,4.5,5,s*22)
        box(body,'ember',x,31.9+j*4,10.25,6.6,1,1,s*22)
    box(body,'gold',s*10,41,9,12,2,3,s*21)
    box(base,'obs',s*11.5,19,1,5,10,14,s*15)
    box(base,'brass',s*12.7,16,1,5.4,2,14.4,s*15)
    leg=bone('leg_'+side,base,[s*6.8,20,0])
    x=s*7
    box(leg,'ink',x,14,0,9,13,10)
    box(leg,'lava',x,10,0,9.4,3,11)
    box(leg,'rock',x,7,0,11,6,13)
    box(leg,'gold',x,9,0,11.4,2,13.4)
    box(leg,'obs',x,11,6,7,7,4,45)
    box(leg,'ember',x,11,8.25,3,3,1,45)
    box(leg,'ink',x,2.5,2,12,5,17)
    box(leg,'brass',x,3,7,12.5,3,8)
    for j in (-1,0,1): box(leg,'rock',x+j*3.9,2.8,10,3.3,4,4)
    arm=bone('arm_'+side,body,[s*18,41,0])
    x=s*21
    box(arm,'ink',x,35,0,10,16,11,-s*9)
    box(arm,'ember',x,32,0,11,3,12)
    box(arm,'obs',x,41,0,16,11,17,-s*8)
    box(arm,'rock',x,45,-1,15,6,16,-s*8)
    box(arm,'brass',x,43,0,16.5,2,18,-s*8)
    box(arm,'gold',x,42,9,15,2,2,-s*8)
    box(arm,'lava',x,40,8.7,10,1.4,1,-s*8)
    for j in range(2):
        box(arm,'obs',x+s*(3+5*j),48-j*2,-2,4,10-j,6,-s*(18+17*j))
        box(arm,'gold',x+s*(4.5+5*j),52-j*2,-2,2,3,4,-s*(18+17*j))
    fist=bone('fist_'+side,arm,[s*22,28,1])
    x=s*22
    box(fist,'brass',x,26,0,14,12,10)
    box(fist,'obs',x,25,6,17,16,15)
    box(fist,'gold',x,25,2,18,17,3)
    box(fist,'ember',x,25,5,17.4,16.3,2)
    box(fist,'brass',x,25,11,17.6,16.6,2)
    box(fist,'ink',x,25,14,15.5,14,2)
    box(fist,'lava',x,25,15.15,10,10,1,45)
    box(fist,'sun',x,25,15.8,7,7,.9,45)
    box(fist,'ink',x,25,16.45,5,5,1.1,45)
    box(fist,'eye',x,25,17.1,3,3,1,45)
    box(fist,'rock',x-s*7.8,23,11,4,8,10,-s*8)
    for j in (-1,1):
        box(fist,'iron',x+s*8.7,25+j*3.4,7,1,3,8)
        box(fist,'gold',x,25+j*7.7,12.5,12,2,5)
        for k in (-1,1):
            box(fist,'rock',x+k*6,25+j*5.6,14,4.5,5,6)
            box(fist,'gold',x+k*6,25+j*5.6,17,3,3,1.5)
    loc(fist,'hand_'+side,[x,25,18])


def clip(name,duration,loop=False):
    global animation
    animation=dict(name=name,uuid=uid(),length=duration/20,loop='loop' if loop else 'hold',
                   snapping=20,override=False,animators={})
    animations.append(animation)

def keys(b,points,channel='rotation'):
    track=animation['animators'].setdefault(bones[b]['uuid'],dict(name=b,type='bone',keyframes=[]))
    for t,x,y,z in points:
        if channel=='rotation':x,y=-x,-y
        if channel=='position':x=-x
        track['keyframes'].append(dict(uuid=uid(),channel=channel,time=t/20,interpolation='linear',
                                       data_points=[dict(x=x,y=y,z=z)]))
def rot(b,*p):keys(b,p)
def pos(b,*p):keys(b,p,'position')
def size(b,*p):keys(b,[(t,s,s,s)for t,s in p],'scale')

clip("idle",40,True)
pos(body,(0,0,0,0),(10,0,.55,.2),(20,0,1.1,.5),(30,0,.55,.2),(40,0,0,0))
rot(head,(0,4,-3,0),(20,0,3,0),(40,4,-3,0))
rot(cape,(0,0,0,0),(20,5,0,0),(40,0,0,0))
size(heart,(0,.94),(10,1.03),(16,.98),(20,1.04),(30,.97),(40,.94))
for s,n in [(-1,'r'),(1,'l')]:
    rot('arm_'+n,(0,s*4,0,s*4),(20,-s*4,0,s*2),(40,s*4,0,s*4))
    rot('fist_'+n,(0,12,-s*7,s*7),(20,5,-s*11,s*4),(40,12,-s*7,s*7))
clip("run",16,True)
rot(body,(0,12,-10,0),(8,12,10,0),(16,12,-10,0))
pos(base,*[(i,0,(i//4%2)*2,0) for i in range(0,17,4)])
rot(head,(0,-5,10,0),(8,-5,-10,0),(16,-5,10,0))
rot(cape,(0,23,0,0),(8,33,0,0),(16,23,0,0))
for s,n in [(-1,'r'),(1,'l')]:
    rot('leg_'+n,(0,s*30,0,0),(8,-s*30,0,0),(16,s*30,0,0))
    rot('arm_'+n,(0,-s*22-15,0,s*6),(8,s*22-15,0,s*6),(16,-s*22-15,0,s*6))
    rot('fist_'+n,(0,s*12,0,0),(8,-s*12,0,0),(16,s*12,0,0))
clip("punch",14)
rot(body,(0,0,0,0),(5,-8,-29,-6),(7,-4,-20,-6),(9,17,31,3),(11,15,25,2),(14,2,3,0))
rot(head,(0,0,0,0),(6,12,25,0),(9,-7,-27,0),(14,0,0,0))
rot('arm_r',(0,0,0,0),(5,39,8,-18),(7,25,5,-16),(9,-79,-3,4),(11,-70,-3,3),(14,-5,0,0))
rot('fist_r',(0,0,0,0),(5,-48,15,-25),(7,-34,14,-19),(9,71,-23,13),(11,61,-22,8),(14,0,0,0))
pos('fist_r',(0,0,0,0),(7,0,0,0),(9,0,-6,0),(11,0,-3,0),(14,0,0,0))
size('fist_r',(0,1),(7,1.15),(9,1.26),(12,1.04),(14,1))
rot('arm_l',(0,0,0,0),(6,-26,-8,3),(9,28,5,14),(14,0,0,0))
rot(cape,(0,0,0,0),(7,18,-18,0),(10,44,9,0),(14,4,0,0))
for action,duration,wind,impact in [('slam',20,8,14),('meteor',26,12,20)]:
    clip(action,duration)
    rot(body,(0,0,0,0),(wind,-16,0,0),(impact-3,-6,0,0),(impact,39,0,0),(impact+2,35,0,0),(duration,0,0,0))
    rot(head,(0,0,0,0),(wind,17,0,0),(impact,-20,0,0),(duration,0,0,0))
    pos(base,(0,0,0,0),(wind,0,0,0),(impact-3,0,0,0),(impact,0,-8,0),(impact+2,0,-7,0),(duration,0,0,0))
    rot(cape,(0,0,0,0),(wind,10,0,0),(impact,32,0,0),(duration,0,0,0))
    for s,n in [(-1,'r'),(1,'l')]:
        rot('arm_'+n,(0,0,0,0),(wind,-139,4*s,s*15),(impact-3,-113,4*s,s*7),
            (impact,-55,0,-s*21),(impact+2,-50,0,-s*20),(duration,0,0,0))
        rot('fist_'+n,(0,0,0,0),(wind,64,0,0),(impact-3,56,0,s*10),
            (impact,94,0,0),(impact+2,92,0,0),(duration,0,0,0))
        size('fist_'+n,(0,1),(wind,1.13),(impact,1.14),(duration,1))
        pos('leg_'+n,(0,0,0,0),(impact-3,0,0,0),(impact,0,8,0),(impact+2,0,7,0),(duration,0,0,0))
        if action=='meteor':
            rot('leg_'+n,(0,0,0,0),(8,26*s,0,s*14),(16,16*s,0,s*12),(20,0,0,0))
clip("guard",20)
rot(body,(0,0,0,0),(4,7,0,0),(16,8,0,0),(20,0,0,0))
for s,n in [(-1,'r'),(1,'l')]:
    rot('arm_'+n,(0,0,0,0),(5,-62,-s*31,-s*8),(16,-65,-s*31,-s*8),(20,-59,-s*30,-s*8))
    rot('fist_'+n,(0,0,0,0),(5,46,s*22,s*23),(16,49,s*22,s*24),(20,44,s*22,s*23))
    size('fist_'+n,(0,1),(5,1.15),(16,1.2),(20,1.12))
clip("hurt",6)
rot(body,(0,0,0,0),(2,-15,5,6),(4,-4,1,1),(6,0,0,0))
rot(head,(0,0,0,0),(2,-12,15,0),(6,0,0,0))
clip("death",32)
rot(body,(0,0,0,0),(5,-14,0,-8),(10,18,0,1),(19,9,0,3),(24,0,0,0),(32,0,0,0))
rot(head,(0,0,0,0),(5,-16,15,0),(11,25,10,0),(24,17,19,7),(32,17,19,7))
rot(base,(0,0,0,0),(9,0,0,0),(15,-16,0,-4),(22,-89,0,-6),(25,-83,0,-5),(29,-90,0,-4),(32,-90,0,-4))
pos(base,(0,0,0,0),(9,0,-2,0),(14,0,-4,-3),(22,0,-7,-10),(25,0,-5,-10),(29,0,-7,-10),(32,0,-7,-10))
size(heart,(0,1),(6,1.25),(10,.93),(14,1.17),(19,.7),(23,.01),(32,.01))
for s,n in [(-1,'r'),(1,'l')]:
    rot('arm_'+n,(0,0,0,0),(6,-32,0,s*19),(12,2,0,s*5),(22,18,0,s*56),(27,19,0,s*50),(32,19,0,s*51))

textures=[]
for i,mode in enumerate(('default','emissive')):
    textures.append(dict(id=str(i),name='regent_'+mode+'.png',render_mode=mode,uuid=uid(),
        width=W,height=W,uv_width=W,uv_height=W,visible=True,internal=True,
        source='data:image/png;base64,'+b64encode(png(pixels[i])).decode()))
doc=dict(meta=dict(format_version="4.10",model_format="free",box_uv=False),
    name="Cinder Regent",model_identifier="regent",visible_box=[6,5,2],resolution=dict(width=W,height=W),
    elements=elements,outliner=[bones[root]],textures=textures,animations=animations)
Path(__file__).with_suffix('.bbmodel').write_text(json.dumps(doc,separators=(',',':'))+'\n')
