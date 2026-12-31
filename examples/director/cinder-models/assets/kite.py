import json
import base64
import math
from math import ceil
from pathlib import Path
import struct
import zlib

SIZE = 256
parts, bones, animations = [], {}, []
serial = 0
O = (0, 0, 0)


def uid():
    global serial
    serial += 1
    return '724b4954-4501-4000-8000-%012x' % serial



palette = {
    'ink': '080f25 101b35 152442 1d3451 2d5165',
    'sea': '0b2241 0f3654 144a66 11678a 298ca3',
    'lagoon': '07465e 076c86 0499ad 08b8bf 38e2d8',
    'jade': '0b6670 049893 0ab6a6 35debd 76ffe5',
    'snow': '5587ad 82bcca b3dae1 def8f7 fcffff',
    'gold': 'b15112 de8121 f4a427 ffd252 fff799',
    'eye': '00a2bb 00e1df 42ffe8 a5fffb eeffff',
    'flight': '197da8 0cbac8 3ce5e9 79fff7 d0fffe',
    'star': 'b4ffea dcffff edffff ffffff ffffff',
    'orange': '823213 b95112 e57716 f5971d ffc744',
}
palette = {key: [bytes.fromhex(i) for i in v.split()] for key, v in palette.items()}


def chunk(kind, data):
    return struct.pack('>I', len(data)) + kind + data + struct.pack('>I', zlib.crc32(kind + data))


class Atlas:
    def __init__(self):
        self.x = self.y = self.h = 0
        self.data = bytearray(SIZE * SIZE * 4)

    def paint(self, w, h, tone, face, pattern):
        if self.x + w > SIZE:
            self.x, self.y, self.h = 0, self.y + self.h, 0
        assert self.y + h <= SIZE
        x0, y0 = self.x, self.y
        self.x += w
        self.h = max(h, self.h)
        for y in range(h):
            for x in range(w):
                hue = tone
                n = ((x * 24877 + y * 11483 + serial * 2351) ^ ((x + y) * 2129)) % 23
                lit = 2 + (1 if y == 0 else -1 if y == h - 1 else 0)
                if y == 0 and x == 0 or face == 'up':
                    lit += 1
                if face == 'down':
                    lit -= 1
                lit += 1 if n < 4 else -1 if n >= 20 else 0
                if pattern == 'plume':

                    edge = y == 0 or y == h-1
                    lit = (1 if edge else 3) + int(x > .73*w) - int((x+abs(2*y-h+1))%5 == 1)
                    if x == w - 1:
                        lit = 4
                if pattern == 'mail' and w > 2 and h > 2:
                    lit = (3 if (y + abs(2*x-w+1)//2) % 4 in (0, 1) else 1)
                    if y == h-1:
                        hue = 'gold'
                if pattern == 'jewel' and w > 1 and h > 1:
                    lit = 4 if x == 0 or y == 0 else 1 if x == w-1 or y == h-1 else 3
                col = palette[hue][max(0, min(4,lit))]
                i = 4*((y0+y)*SIZE+x0+x)
                self.data[i:i+4] = col + b'\xff'
        return [x0,y0,x0+w,y0+h] if face != 'down' else [x0,y0+h,x0+w,y0]

    def encode(self, index):
        stride = 4*SIZE
        raw = b''.join(b'\x00'+self.data[i:i+stride] for i in range(0,len(self.data),stride))
        data = b'\x89PNG\r\n\x1a\n'+chunk(b'IHDR',struct.pack('>IIBBBBB',SIZE,SIZE,8,6,0,0,0))
        data += chunk(b'IDAT',zlib.compress(raw,9))+chunk(b'IEND',b'')
        return dict(uuid=uid(),id=str(index),name=['feather.png','aurora.png'][index],
                    render_mode=['default','emissive'][index],width=SIZE,height=SIZE,
                    uv_width=SIZE,uv_height=SIZE,visible=True,internal=True,
                    source='data:image/png;base64,'+base64.b64encode(data).decode())


atlas = [Atlas(),Atlas()]


def group(name, pivot=O, parent=None):
    bones[name] = dict(name=name,origin=pivot,rotation=O,visibility=True,export=True,
                       uuid=uid(),children=[])
    if parent:
        bones[parent]['children'].append(bones[name])
    return name


def element(bone, **e):
    u = uid()
    parts.append(dict(uuid=u,export=True,visibility=True,**e))
    bones[bone]['children'].append(u)


def loc(bone, name, p):
    element(bone,name=name,type='locator',position=p,rotation=O,ignore_inherited_scale=False)


def box(bone, tone, pos, dims, rot=O, pivot=None, pattern=''):
    tex = int(tone in ('eye','flight','star'))
    x,y,z = [max(1,ceil(n*1.4)) for n in dims]
    faces = {}
    for face,w,h in [('north',x,y),('east',z,y),('south',x,y),('west',z,y),('up',x,z),('down',x,z)]:
        faces[face]=dict(texture=tex,uv=atlas[tex].paint(w,h,tone,face,pattern))
    def corner(sign):
        return [round(a+sign*b/2,3) for a,b in zip(pos,dims)]
    element(bone,name=f'{tone}_{len(parts):03}',type='cube',origin=pivot or pos,rotation=rot,
            box_uv=False,autouv=0,faces=faces,**{'from':corner(-1),'to':corner(1)})


root = group('root')
torso = group('mantle',(0,12,0),root)
head = group('crest',(0,22,0),torso)
tail = group('streamers',(0,13,-2),torso)
loc(root,'feet',O)
loc(head,'head',(0,26,3.8))
loc(head,'eye',(0,26.4,4.1))
loc(head,'overhead',(0,34,0))
loc(torso,'chest',(0,18,3))
box(torso,'ink',(0,16.6,0),(7.5,10.8,4.7),pattern='mail')
box(torso,'sea',(0,19.3,0),(8.2,5,5))
box(torso,'lagoon',(0,21.8,0),(9,2,5.6))
box(torso,'gold',(0,12.6,0),(7.8,1,5.1))
box(torso,'ink',(0,12.8,2.7),(2.7,2.7,.8),(0,0,45))
box(torso,'jade',(0,12.8,3.2),(1.8,1.8,.5),(0,0,45))
box(torso,'gold',(0,19,3.7),(2.7,2.7,.85),(0,0,45))
box(torso,'eye',(0,19,4.17),(1.8,1.8,.27),(0,0,45),pattern='jewel')
box(head,'ink',(0,26,0),(8.3,7.7,7.4))
box(head,'lagoon',(0,29.6,-.4),(8.6,1.9,7.9))
box(head,'snow',(0,23.7,2.5),(7.9,2.6,3.2))
box(head,'orange',(0,24.5,4.6),(3.7,1.5,2.6))
box(head,'gold',(0,25.6,5.3),(4,1.6,3.8),(10,0,0))
box(head,'gold',(0,24.8,7.1),(2.6,1.7,1.5),(15,0,0))
box(head,'orange',(0,23.9,7.45),(1.8,.9,.9))
box(head,'jade',(0,28.8,3.6),(2.85,2.85,.9),(0,0,45))
box(head,'gold',(0,28.9,4.15),(1.5,1.5,.6),(0,0,45))
box(head,'jade',(0,30.85,-1.3),(2,1.2,7.2),(14,0,0))
box(head,'sea',(0,31.8,-4.1),(1.6,.85,4.2),(16,0,0))


box(torso,'gold',(0,19.2,-2.94),(3.31,3.31,1.22),(0,0,45))
box(torso,'sea',(0,19.2,-3.61),(2.87,2.87,.47),(0,0,45))
box(torso,'eye',(0,19.2,-4.02),(1.62,1.62,.42),(0,0,45),pattern='jewel')
box(torso,'eye',(0,16.56,-2.68),(.68,2.18,.36))
box(head,'jade',(0,27.61,-3.88),(2,2,.72),(0,0,45))
box(head,'gold',(0,27.61,-4.37),(1.13,1.13,.46),(0,0,45))

for s,side in [(-1,'r'), (1,'l')]:
    def part(b,t,p,d,r=O,pattern=''):
        box(b,t,(s*p[0],p[1],p[2]),d,(r[0],s*r[1],s*r[2]),pattern=pattern)
    part(head,'lagoon',(2.25,26.38,-3.81),(4.46,1.51,.55),(0,0,-23))
    part(head,'snow',(2.2,24.65,-3.79),(4.03,.91,.61),(0,0,-23))
    part(torso,'gold',(1.93,14.58,-2.57),(3.16,.6,.53),(0,0,26))
    part(tail,'flight',(2.15,9.95,-5.78),(.55,8.91,.55),(40,0,s*7-12))
    part(head,'snow',(2.85,27.95,3.99),(3.9,1.22,.96),(0,0,21))
    part(head,'snow',(4.13,28.55,.8),(1,1.3,6),(0,0,0))
    part(head,'eye',(2.67,26.42,3.8),(2.24,1.12,.48),(0,0,14),'jewel')
    part(head,'star',(2.14,26.25,4.11),(.66,.86,.13),(0,0,14))
    part(head,'snow',(3.55,24.7,3.5),(2,1,1.5),(0,0,21))
    part(head,'snow',(4,24.1,.4),(.94,2.2,5.8),(8,0,0))
    part(head,'gold',(4.46,26.55,-.4),(1,2.7,2.7),(45,0,0))
    part(head,'lagoon',(5.06,28.78,-2.2),(1.4,6.8,2.5),(-25,0,-18))
    part(head,'eye',(5.9,31.48,-3.5),(1.28,3,1.62),(-25,0,-20))
    part(head,'snow',(5.35,28,-3.65),(1.06,1.6,6.2),(29,-12,0))
    part(head,'sea',(4.9,26.6,-4),(1.1,1.6,5.7),(14,-10,0))
    part(torso,'snow',(2.25,19.9,3.03),(4.5,1.75,1.2),(0,0,29))
    part(torso,'lagoon',(2.2,17.95,2.75),(4,1.45,.91),(0,0,29))
    part(torso,'jade',(2.12,16.54,2.5),(3.8,.92,.89),(0,0,29))
    part(torso,'sea',(3.62,12.2,0),(2.2,4.4,5.45),(0,0,16))
    part(torso,'gold',(4.23,10.33,0),(2.23,.71,5.55),(0,0,16))
    part(tail,'lagoon',(2,9.6,-5),(2.6,10,1.1),(40,0,s*7-12))
    part(tail,'jade',(2.9,5.3,-8.65),(2.4,3,1.2),(40,0,-12))
    part(tail,'gold',(3.05,4.2,-9.75),(2.38,.72,1.22),(40,0,-12))
    thigh=group('stride_'+side,(s*2,12,0),root)
    calf=group('boot_'+side,(s*2,6,0),thigh)
    part(thigh,'ink',(2,9,0),(3.54,6.4,3.6))
    part(thigh,'sea',(2,8.3,0),(3.9,2.1,4.1))
    part(calf,'lagoon',(2,5.25,0),(3.71,3.8,4))
    part(calf,'gold',(2,6.5,2.15),(2.2,2.2,.8),(0,0,45))
    part(calf,'ink',(2,2.1,0),(3.8,3.6,4.4))
    part(calf,'sea',(2,1,1),(3.9,2,5.5))
    part(calf,'gold',(2,1,3.46),(3.64,1.41,1.6))
    part(calf,'snow',(3.68,4.21,-1.82),(.92,2.1,4.5),(29,0,0))
    arm=group('sleeve_'+side,(s*5.32,20.72,0),torso)
    wrist=group('cuff_'+side,(s*5.95,16,0),arm)
    wing=group('wing_'+side,(s*3.3,20,-2.8),torso)
    ring=group('moon_'+side,(s*6,11.85,.48),wrist)
    part(arm,'ink',(5.94,18.2,0),(3.4,6.2,3.62))
    part(arm,'snow',(5.97,20.6,0),(4.28,2.8,4.9),(0,0,10))
    part(arm,'gold',(6.51,19.4,0),(3.8,.66,4.6),(0,0,10))
    part(wrist,'sea',(6,14.04,0),(3.67,4.6,4.3))
    part(wrist,'jade',(6,14.23,2.15),(3.24,2.23,.58))
    part(wrist,'gold',(6,12.5,.2),(3.76,1,4.55))
    part(wrist,'ink',(6,11.26,.48),(3.48,2.57,3.54))
    loc(wrist,'hand_'+side,(s*6,11.38,1.79))

    part(ring,'gold',(8,11.5,.63),(4.4,1.13,1.12))
    part(ring,'ink',(10,11.5,.66),(2.65,2.65,1.4),(0,0,45))
    part(ring,'eye',(10,11.5,1.4),(1.9,1.9,.4),(0,0,45))
    for sign in [-1,1]:
        for i,(x,y,w,h,angle) in enumerate([(11.22,1.4,2.4,3.4,8),(10.68,3.72,2.1,2.8,27),(9.23,5.45,1.75,2.53,49),(7.49,6.36,1,2.4,77)]):
            part(ring,'flight' if i else 'lagoon',(x,11.5+sign*y,.65),(w,h,1.09),(0,0,sign*angle))
            part(ring,'star',(x+w*.39,11.5+sign*(y+i*.135),.65),(.55,h+.09,1.19),(0,0,sign*angle))

    part(wing,'ink',(6.42,21.5,-3.32),(7.8,4,2.2),(0,0,30))
    for i,(x,y,l,w,a) in enumerate([(13.06,25.0,14.6,2.35,28),(13.06,22.55,13.8,2.47,17),(12.8,20.36,12.85,2.53,6),(12.17,18.06,11.96,2.55,-7),(11,15.96,10.38,2.35,-20)]):
        cs,sn=math.cos(math.radians(a)),math.sin(math.radians(a))
        for tone,span,offset,h in [('sea',.39,-.305,1),('lagoon',.36,.054,1),('flight',.28,.35,.85),('star',.14,.546,.50)]:
            part(wing,tone,(x+offset*l*cs,y+offset*l*sn,-3.7+.15*i),(span*l,h*w,1.23-.13*abs(offset)),(0,0,a),'plume')
        part(wing,'snow' if i%2==0 else 'jade',(x-.195*l*cs,y-.195*l*sn,-2.85+.15*i),(.32*l,.55*w,.48),(0,0,a),'plume')
        part(wing,'flight' if i % 2 == 0 else 'jade',(x-.24*l*cs,y-.24*l*sn,-4.36+.15*i),(.315*l,.36*w,.38),(0,0,a),'plume')
    part(wing,'gold',(7.04,20.55,-4.32),(2.8,2.8,.74),(0,0,45))
    part(wing,'eye',(7.04,20.55,-4.88),(1.7,1.7,.45),(0,0,45))
    part(wing,'gold',(7.14,20.55,-1.84),(2.8,2.8,.74),(0,0,45))
    part(wing,'eye',(7.14,20.55,-1.37),(1.7,1.7,.32),(0,0,45))


def pose(t, up=0, pitch=4, yaw=0, roll=0, wing=-44, sweep=34, leg=0,
         r=(4,9,-25,-18), l=(-8,12,-19,-20), tail=0, neck=0, bend=0):
    d={'root':(0,yaw,0),'mantle':(pitch,0,roll),'crest':(-pitch*.68+neck,0,-roll*.6),
       'streamers':(tail,0,roll)}
    for s,side,arm_pose in [(-1,'r',r),(1,'l',l)]:
        x,z,elbow,blade,*tilt = arm_pose
        d['wing_'+side]=(-15,s*sweep,s*wing)
        d['stride_'+side]=(leg*s-bend,0,s*5)
        d['boot_'+side]=(max(0,-leg*s*.73)+bend*1.5,0,0)
        d['sleeve_'+side]=(x,0,s*z)
        d['cuff_'+side]=(elbow,0,0)
        d['moon_'+side]=(tilt[0] if tilt else 0,blade*s,0)
    return t,up,d


def clip(name, rows, loop=False):
    tracks={}
    def add(b,kind,t,values):
        node = tracks.setdefault(bones[b]['uuid'],dict(name=b,type='bone',keyframes=[]))
        x,y,z=values
        xyz=((-x,-y,z) if kind=='rotation' else (-x,y,z))
        node['keyframes'].append(dict(uuid=uid(),time=t/20,channel=kind,interpolation='linear',
                                      data_points=[dict(zip('xyz',xyz))]))
    for t,up,angles in rows:
        add('root','position',t,(0,up,0))
        for b,angles_b in angles.items():
            add(b,'rotation',t,angles_b)
    animations.append(dict(name=name,uuid=uid(),length=rows[-1][0]/20,snapping=20,
                           loop='loop' if loop else 'hold',override=False,animators=tracks))


clip('idle',[pose(0),pose(8,.28,wing=-38,sweep=40,tail=6),pose(15,.62,wing=-31,sweep=40,
             r=(2,16,-32,-21),l=(-10,15,-18,-24),tail=13,neck=-4),
             pose(23,.3,wing=-36,sweep=38,tail=6),pose(30)],True)
clip('run',[pose(0,1,18,wing=-35,sweep=62,leg=39,r=(-34,18,-38,-12),l=(45,12,-17,4),tail=32),
            pose(3,.12,16,wing=-30,sweep=57,bend=12,tail=21),
            pose(6,1,18,wing=-35,sweep=62,leg=-39,l=(-34,18,-38,-12),r=(45,12,-17,4),tail=32),
            pose(9,.12,16,wing=-30,sweep=57,bend=12,tail=21),
            pose(12,1,18,wing=-35,sweep=62,leg=39,r=(-34,18,-38,-12),l=(45,12,-17,4),tail=32)],True)
clip('slash',[pose(0),pose(3,-.6,8,-55,17,-6,35,-23,(-20,112,-35,-30),(-54,19,-35,-52),10,bend=12),
              pose(6,.35,16,17,-10,5,15,25,(-78,20,-23,-72),(32,49,-5,10),40),
              pose(8,.18,24,52,-17,-22,30,26,(-59,-38,-19,-22),(28,74,-6,-15),45),
              pose(12)])
clip('dash',[pose(0),pose(2,-1,26,0,-8,20,30,26,(33,23,-42,-50),(30,22,-22,-50),17,bend=19),
             pose(4,1,50,0,-6,-23,70,54,(-125,16,-14,-64),(55,33,-8,10),40),
             pose(8,1.2,46,0,-3,-14,74,47,(-131,14,-10,-70),(47,25,-6,6),38),
             pose(10)])
shield = (-46,-46,-40,0,86)
clip('guard',[pose(0),pose(3,-.8,10,0,0,15,7,11,shield,shield,0,0,16),
              pose(8,-1,13,0,0,9,13,11,shield,shield,10,0,19),
              pose(15,-.8,10,0,0,15,7,11,shield,shield,0,0,16),pose(18)])
clip('volley',[pose(0),pose(2,.3,-8,-26,6,8,22,-12,(-40,82,-82,-16),(-32,20,-18,-19)),
               pose(5,.3,14,21,-10,-5,19,12,(-86,12,-9,-70),(16,25,-20,-18)),
               pose(7,.6,11,12,-9,6,4,15,(-33,27,-10,-47),(-50,76,-35,-30)),
               pose(9,.4,13,-24,5,-11,30,14,(10,24,-28,-29),(-85,18,-13,-63)),pose(12)])
flare = (-52,114,-17,-13)
wide = (-17,92,-7,-9)
clip('ultimate',[pose(0),pose(4,-1.8,24,-45,8,-41,61,7,shield,shield,4,0,29),
                 pose(7,2,-3,0,-5,16,1,16,flare,flare,34),
                 pose(10,3.1,14,100,-15,-4,17,26,wide,wide,42),
                 pose(13,3.7,0,205,-22,-19,33,30,wide,wide,37),
                 pose(16,4.2,-13,301,0,-7,10,-20,flare,wide,25),
                 pose(19,4,8,407,23,5,4,-25,wide,wide,19),
                 pose(22,3.4,20,520,14,-5,13,-40,wide,wide,40),
                 pose(25,1.9,11,630,-9,20,5,26,flare,flare,18),
                 pose(27,.2,30,721,0,-7,28,21,(-98,16,-21,-56),(-98,16,-21,-56),33,bend=25),
                 pose(32,yaw=720)])
clip('hurt',[pose(0),pose(2,.5,-20,7,-7,5,20,-14,(21,53,-6,2),(29,56,-18,-11),-18,8),pose(6)])

fallen=[]
for t,y,a,w in [(0,0,0,-44),(3,1,-8,-9),(9,1.5,-19,8),(14,3,-52,-4),(18,5,-95,-12),(20,4,-86,-9),(24,4,-90,-8)]:
    _,_,d=pose(t,0,0,wing=w,sweep=0,r=(0,38,0,0),l=(0,45,0,0),tail=-34)
    d['root']=(a,0,0)
    d['wing_r']=(0,0,-w)
    d['wing_l']=(0,0,w)
    fallen.append((t,y,d))
clip('death',fallen)
model=dict(meta=dict(format_version='4.10',model_format='free',box_uv=False),name='kite',
           model_identifier='kite',resolution=dict(width=SIZE,height=SIZE),
           visible_box=[4,4,1],outliner=[bones[root]],elements=parts,
           textures=[a.encode(i) for i,a in enumerate(atlas)],animations=animations)
Path(__file__).with_suffix('.bbmodel').write_text(json.dumps(model,separators=(',',':'))+'\n')
