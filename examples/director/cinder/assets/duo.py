from pathlib import Path
import base64
import json
import math
import struct
import uuid
import zlib

ZERO = (0, 0, 0)
DIR = Path(__file__).resolve().parent
PALETTE = dict(
    coal='162035', navy='283b64', blue='456497', gold='ffb51c', honey='e56b12',
    pearl='e6f1fa', ice='9dbddc', lemon='ffec69', steel='5c7190',
    rosin='aa4c13', amber='ff8626', cream='fff4b7', dark='251639', jam='462067',
    plum='75299c', iris='9d4aff', pink='ff4199', blush='ff9cca', hazel='a77452',
    violet='deb4ff', night='352454', teal='3fede7', white='fffcef', neon='f4ffaf',
    sun='fff16b', aqua='b5fffc', shadow='130e29', flame='ff7020')


def png(dim, buf):
    def u32(n):
        return struct.pack('>I', n)

    def chunk(name, body):
        return u32(len(body)) + name + body + u32(zlib.crc32(name + body))
    pixels = b''.join(b'\0' + buf[i:i+4*dim] for i in range(0, len(buf), 4*dim))
    data = b'\x89PNG\r\n\x1a\n' + chunk(b'IHDR', u32(dim)*2 + bytes([8,6,0,0,0]))
    data += chunk(b'IDAT', zlib.compress(pixels, 9)) + chunk(b'IEND', b'')
    return 'data:image/png;base64,' + base64.b64encode(data).decode()


class Atlas:
    def __init__(self, dim):
        self.dim = dim
        self.u = self.v = self.row = 0
        self.buf = bytearray(4 * dim * dim)
        self.rects = {}

    def tile(self, paint, w, h, face):

        color, _, detail = paint.partition('/')
        key = paint, w, h, face
        if key in self.rects:
            return self.rects[key]
        if self.u + w > self.dim:
            self.u, self.v, self.row = 0, self.v+self.row, 0
        assert self.v+h <= self.dim
        rect = [self.u, self.v, self.u+w, self.v+h]
        self.rects[key] = rect
        for y in range(h):
            for x in range(w):
                line = min(x, w-x-1, y, h-y-1)
                noise = (127*x + 313*y + x*y*97 + w*239 + h*447) % 71
                k = .97 + (noise-35)/660 + (.08 if face == 'up' else -.09 if face == 'down' else 0)
                if line == 0 and min(w,h) >= 4:
                    k *= 1.16 if y == 0 else .73 if y == h-1 else .88
                if line == 1 and w >= 8 and h >= 8:
                    k *= 1.085
                hue = color
                if detail == 'petal':
                    hue = 'honey' if y>h*.72 else 'gold' if y>h*.25 else 'lemon'
                    if x == w//2:
                        k *= 1.14
                if detail == 'cloth':
                    k *= 1 + ((x%5)-2)*.034
                    if y >= h-2:
                        hue = 'gold' if y == h-2 else 'dark'
                    elif abs(x-w//2) + abs(y-h//2) == 2:
                        hue = 'iris'
                if detail == 'vents' and 1 < y < h-1 and y%3 < 2 and line>0:
                    hue = 'coal' if y%3 else 'steel'
                if detail == 'glass':
                    k *= 1.6 - y/h*.84 + (.15 if (x+y)%8<=1 else 0)
                if detail == 'rivets' and x in (1,w-2) and y in (1,h-2):
                    hue = 'lemon'
                rgb = bytes.fromhex(PALETTE[hue])
                i = ((self.v+y)*self.dim + self.u+x)*4
                self.buf[i:i+4] = bytes([min(255, int(c*k)) for c in rgb] + [96 if detail == 'halo' else 255])
        self.u += w
        self.row = max(self.row, h)
        return rect


class Rig:
    def __init__(self, name):
        self.name = name
        self.count = 0
        self.atlas = [Atlas(512), Atlas(512), Atlas(512)]
        self.bones, self.elements, self.clips = {}, [], []

    def uid(self):
        self.count += 1
        return str(uuid.uuid5(uuid.NAMESPACE_URL, f'tickstage:cinder:{self.name}:{self.count}'))

    def bone(self, name, parent, pivot):
        self.bones[name] = dict(uuid=self.uid(), name=name, origin=pivot, rotation=ZERO,
                                visibility=True, export=True, children=[])
        if parent:
            self.bones[parent]['children'].append(self.bones[name])

    def add(self, group, name, **fields):
        token = self.uid()
        self.bones[group]['children'].append(token)
        self.elements.append(dict(name=name, uuid=token, visibility=True, export=True, **fields))

    def box(self, group, paint, c, size, rot=ZERO, pivot=None):
        index = 1 if paint.startswith('+') else 2 if paint.startswith('*') else 0
        paint = paint.lstrip('+*')
        lo, hi = [[round(a+s*b/2, 3) for a,b in zip(c,size)] for s in (-1,1)]
        x,y,z = [max(1, round(n*2)) for n in size]
        faces = {}
        for side, w, h in [('up',x,z),('down',x,z),('north',x,y),('south',x,y),
                           ('west',z,y),('east',z,y)]:
            u,v,U,V = self.atlas[index].tile(paint,w,h,side)
            faces[side] = dict(texture=index,uv=[u,V,U,v] if side=='down' else [u,v,U,V])
        self.add(group, paint.split('/')[0], type='cube', origin=pivot or c, rotation=rot,
                 box_uv=False, faces=faces, **{'from':lo,'to':hi})

    def locate(self, group, name, p):
        self.add(group, name, type='locator', position=p, rotation=ZERO)

    def clip(self, name, ticks, **tracks):
        anim = {}
        for track, keys in tracks.items():
            group, channel = track.split('_')
            channel = dict(r='rotation',p='position',s='scale')[channel]
            a = anim.setdefault(self.bones[group]['uuid'], dict(name=group,type='bone',keyframes=[]))
            for key in keys:
                value = key[1:4] if len(key)==4 else (key[1],)*3

                if channel == 'rotation':
                    value = (-value[0],-value[1],value[2])
                a['keyframes'].append(dict(channel=channel, time=key[0]/20,
                    interpolation='linear', uuid=self.uid(),data_points=[dict(zip('xyz', value))]))
        loop = 'loop' if name in ('idle','run') else 'hold'
        self.clips.append(dict(name=name, length=ticks/20, animators=anim, loop=loop, snapping=20, uuid=self.uid()))

    def save(self):
        textures = []
        for i, (mode,a) in enumerate(zip(('default','emissive','additive'),self.atlas)):
            textures.append(dict(uuid=self.uid(),id=str(i),name=f'{self.name}_{mode}.png',
                render_mode=mode,width=a.dim,height=a.dim,uv_width=a.dim,uv_height=a.dim,
                source=png(a.dim,a.buf),internal=True))
        model = dict(meta=dict(format_version='4.10',model_format='free',box_uv=False),
            name=self.name,resolution=dict(width=512,height=512),textures=textures,
            elements=self.elements,outliner=[self.bones['root']], animations=self.clips)
        path = DIR / (self.name+'.bbmodel')
        path.write_text(json.dumps(model,separators=(',',':'))+'\n')
        print(self.name,len(self.elements),len(self.bones),len(self.clips),path.stat().st_size)


def sculpt(sol):
    m = Rig('sol' if sol else 'iris')
    b, g = m.box, m.bone
    g('root',None,(0,13,0))
    g('spine','root',(0,11,0))
    g('mask','spine',(0,21,0))
    g('cape','spine',(0,19,-2))
    g('focus','spine',(-5,18,0))
    g('palm','spine',(5,18,0))
    arm = 'pearl' if sol else 'plum'
    suit = 'navy' if sol else 'night'
    shell = 'gold' if sol else 'iris'
    light = '+sun' if sol else '+pink'
    gem = '+aqua' if sol else '+blush'
    dark = 'coal' if sol else 'dark'
    trim = 'ice' if sol else 'pink'

    for d, hip, knee, ear in [(-1,'rleg','rknee','rcrest'),(1,'lleg','lknee','lcrest')]:
        x = 2.18*d
        g(hip,'root',(x,11,0))
        g(knee,hip,(x,6,0))
        b(hip,suit,(x,8.4,0),(3.6,5.5,3.7))
        b(knee,dark,(x,3.4,0),(3.4,6,3.7))
        b(knee,arm,(x,4,.2),(3.8,3.6,4))
        b(knee,shell,(x,5.45,2.21),(2.8,1.7,.65))
        b(knee,'gold',(x,3.4,.25),(3.95,.65,4.15))
        b(knee,dark,(x,1.2,.55),(3.95,2.4,5.35))
        b(knee,shell,(x,1.6,2.29),(4,1.4,2.15))
        b(knee,light,(x,1.65,-2.11),(2,.5,.2))
        g(ear,'mask',(d*2.68,26,-1))
    b('spine',suit,(0,15.6,0),(7.7,10.5,4.5))
    b('spine',dark,(0,12,0),(8.1,1.4,4.9))
    b('spine','gold',(0,12,2.53),(2.8,1.9,.48))
    b('spine',light,(0,12,2.86),(1.6,.81,.3))
    b('spine',arm,(0,17.9,0),(8.25,5.05,4.82))
    for d in (-1,1):
        b('spine','gold',(d*2.32,18.45,2.46),(4.98,.76,.64),(0,0,19*d))
        b('spine',trim,(d*3,14.5,2.34),(1,3,.4))
    b('spine',dark,(0,17.67,2.71),(2.84,2.84,.85),(0,0,45))
    b('spine',gem,(0,17.67,3.22),(1.81,1.81,.5),(0,0,45))
    b('spine',shell,(0,20.4,0),(8.4,1.6,5.3))
    for d, limb in [(-1,'focus'),(1,'palm')]:
        b(limb,suit,(5.82*d,16.3,0),(3.5,5.9,3.6))
        b(limb,arm,(5.93*d,19,0),(4.47,3.63,5.2),(0,0,-d*7))
        b(limb,'gold',(6.08*d,18,0),(4.55,.9,5.33),(0,0,-d*7))
        b(limb,light,(8.05*d,19.3,0),(.64,1.7,1.7),(45,0,0))
    b('mask',arm,(0,24.75,0),(8.25,8.1,7.75))
    b('mask',dark+'/glass',(0,24.51,3.38),(7.62,5.92,1.69))
    b('mask','shadow',(0,24.48,4.2),(6.7,3.48,.31))
    for d in (-1,1):
        b('mask',gem,(1.91*d,24.46,4.44),(1.09,1.92,.35))
        b('mask','+white',(1.91*d,24.93,4.67),(1.07,.66,.12))
        b('mask',shell,(3.6*d,23.24,4.18),(.88,2.18,.74))
    b('mask','gold',(0,27.03,4.16),(2.1,2.1,.72),(0,0,45))
    b('mask',light,(0,27.1,4.55),(1.18,1.18,.42),(0,0,45))
    b('mask',trim,(0,22,4.12),(2.8,.5,.49))
    if sol:
        sunflower(m)
    else:
        starlight(m)
    for group,name,p in [('root','feet',ZERO),('spine','chest',(0,17.5,0)),('mask','head',(0,25,0)),
                         ('mask','eye',(0,24.5,4.68)),('mask','overhead',(0,34 if sol else 38,0))]:
        m.locate(group,name,p)
    choreography(m,sol)
    m.save()


def sunflower(m):
    b = m.box

    for i in range(-5,6):
        group = 'rcrest' if i>0 else 'lcrest'
        for y, w, h, z, color in [(30,3.1,4.92,-.25,'gold/petal'),(32.6,1.73,1.48,-.2,'lemon'),
                                  (29.63,1.3,3.55,1.04,'+sun')]:
            b(group,color,(0,y,z),(w,h,.5 if color[0]=='+' else 2.33),
              (0,0,i*25),(0,24.77,0))
    b('mask','navy/vents',(0,24.52,-3.95),(6.8,4.82,.56))
    b('mask','gold',(0,24.6,-4.31),(3.43,3.43,.36),(0,0,45))
    b('mask','+aqua',(0,24.6,-4.56),(2.16,2.16,.33),(0,0,45))
    for d in (-1,1):
        b('mask','honey',(4.38*d,24.8,0),(1.03,4.87,5.74))
        b('mask','gold',(4.73*d,25,0),(1,3.8,3.8),(45,0,0))
        b('mask','+white',(5.3*d,25,0),(.4,1.95,1.95),(45,0,0))
        b('cape','navy/vents',(d*2.88,16.7,-4.42),(3.62,7.47,4.82))
        b('cape','pearl',(d*2.88,19.05,-4.5),(3.98,3,4.8))
        b('cape','gold',(d*2.88,14.1,-4.47),(3.83,1.56,4.98))
        b('cape','+amber',(d*2.88,12.89,-4.47),(2.8,1.25,3.2))
        b('cape','+sun',(d*2.88,16.7,-6.98),(1.4,3.61,.41))
        b('cape','gold/petal',(d*6.2,15,-4.6),(2,7.3,1.3),(0,0,28*d))
    b('cape','coal',(0,17.4,-5.3),(3.7,4.24,3.6))
    b('cape','gold',(0,17.3,-7.26),(2.46,2.46,.59),(0,0,45))
    b('cape','+white',(0,17.3,-7.65),(1.58,1.58,.48),(0,0,45))

    b('palm','pearl',(4,14,3.27),(3.42,3.65,7.82),(0,-38,0))
    b('palm','gold',(2.31,14,5.44),(3.75,3.71,1.67),(0,-38,0))
    b('palm','navy',(1.08,14,6.81),(3.25,3.4,3.33))
    b('focus','pearl',(-5.3,14,2.55),(3.42,3.46,5.85))
    b('focus','gold',(-5.22,14,4.69),(3.55,3.73,1.63))
    b('focus','navy',(-4.4,14.4,6.12),(3.6,3.29,3.55))
    b('focus','navy/vents',(-2.97,16.72,6.35),(5.54,4.57,6.1))
    b('focus','gold/rivets',(-2.97,16.72,8.94),(6.12,5.34,1.63))
    b('focus','pearl',(-2.97,18.82,6.11),(5.38,1.17,4.4))
    b('focus','+sun',(-2.97,16.76,11.61),(3.5,3.5,5.25),(0,0,45))
    m.bone('orbit','focus',(-2.97,16.72,12))
    for i in range(4):
        for y,z,c,w,h,l in [(19.11,12,'pearl',2.5,1,5.9),(19.11,14.74,'gold',2.6,1.5,1.38),
                            (19.63,12,'+amber',1.3,.52,3.92)]:
            b('orbit',c,(-2.97,y,z),(w,h,l),(0,0,90*i),(-2.97,16.72,12))
    b('focus','+amber',(-2.97,16.72,14.4),(3.45,3.45,1))
    b('focus','+cream',(-2.97,16.72,15.05),(2.38,2.38,.67),(0,0,45))
    m.locate('palm','hand_l',(1.08,14,7.1))
    spark(m,(-2.97,16.72,15.6),'+sun','*amber/halo')


def starlight(m):
    b = m.box
    for d, group in [(-1,'rcrest'),(1,'lcrest')]:
        anchor = (2.55*d,27.6,-.77)
        for color,x,y,z,w,h,l in [('dark',2.55,31.46,-1.19,3.42,8,2.46),
            ('iris',2.55,35.2,-1.15,2.45,2.1,2.42),('pink',2.55,31.61,.11,1.69,6.36,.58),
            ('+blush',2.55,31.5,.48,.62,4.6,.29),('gold',2.55,29,-1,3.63,.85,3.13),
            ('gold',2.55,33.51,-.97,3.5,.68,3.17)]:
            b(group,color,(d*x,y,z),(w,h,l),(-9,0,-d*12),anchor)
        b('mask','night',(d*4.09,23.5,-.26),(1.33,7.57,6.69))
        b('mask','gold',(d*4.31,25.42,1),(1.66,2.27,2.27),(45,0,0))
        b('mask','+pink',(d*4.3,22.52,2.66),(.98,1.94,.79))
        b('mask','iris',(d*3.25,27.42,3.32),(3.21,1.45,2.03),(0,0,d*28))
        b('cape','plum/cloth',(d*2.82,11.74,-5.86),(5.8,15.79,1.68),(23,0,d*8))
        b('cape','gold',(d*5.65,11.66,-5.76),(.76,15.57,1.9),(23,0,d*8))
        b('cape','pink/cloth',(d*4.89,8.4,-3.4),(2.71,7.44,2.59),(14,0,d*17))
        b('cape','iris',(d*4.27,19.5,-2.61),(4.16,4.09,1.44),(-22,0,-d*20))
        b('spine','plum/cloth',(d*3.41,10.4,.1),(2.7,4.11,5.08),(0,0,d*12))
    b('cape','gold',(0,14.7,-5.93),(4.72,4.72,.5),(23,0,45))
    b('cape','night',(0,14.7,-6.31),(3.89,3.89,.46),(23,0,45))
    b('cape','+pink',(0,14.7,-6.64),(1.2,4.1,.4),(23,0,0))
    b('cape','+violet',(0,14.7,-6.7),(3.51,1.1,.4),(23,0,0))
    b('mask','iris',(0,24.21,-3.82),(8.86,8.84,2.2))
    b('mask','gold',(0,24.2,-5),(3.17,3.17,.55),(0,0,45))
    b('mask','+blush',(0,24.2,-5.4),(1.93,1.93,.65),(0,0,45))
    b('palm','iris',(6.69,13,1.81),(3.66,5.37,3.47),(-36,0,18))
    b('palm','gold',(7.3,11.67,2.79),(3.89,.98,3.69),(-36,0,18))
    b('palm','dark',(7.6,10.66,3.89),(2.96,2.94,2.87))
    for i in range(3):
        pivot=(7.69,10.9,5.57)
        b('palm','gold',(7.69,12.97,5.57+.31*i),(2.87,4.55,.31),(0,0,(i-1)*36),pivot)
        b('palm','jam',(7.69,12.97,5.76+.31*i),(2.27,3.91,.2),(0,0,(i-1)*36),pivot)
        b('palm','+pink',(7.69,13.39,5.91+.31*i),(1.37,1.37,.16),(0,0,45+(i-1)*36),pivot)
    b('focus','iris',(-5.85,15.64,3.9),(3.74,3.48,6),( -12,0,0))
    b('focus','gold',(-5.86,16.13,6.46),(3.92,3.92,1.38),(-12,0,0))
    b('focus','dark',(-5.84,16.61,7.78),(3,3,2.98))

    pivot=(-5.85,16.92,11)
    m.bone('orbit','focus',pivot)
    for i in range(8):
        b('orbit','gold',(-5.85,19.4,11),(2.12,.62,.79),(0,0,45*i),pivot)
        b('orbit','+pink',(-5.85,20.07,11),(1,1,1),(0,0,45*i),pivot)
    b('orbit','+pink',pivot,(2.8,2.8,2.8),(0,0,45))
    b('orbit','+white',(-5.85,16.92,12.24),(1.74,1.74,1.13),(0,0,45))
    m.locate('palm','hand_l',(7.6,11.34,5.78))
    spark(m,(-5.85,16.92,13.12),'+blush','*pink/halo')


def spark(m, pivot, inner, outer):
    x,y,z=pivot
    m.locate('focus','hand_r',pivot)
    m.bone('flare','focus',pivot)
    for width,height in [(1.4,4.97),(5.33,1.31)]:
        m.box('flare',inner,(x,y,z+1),(width,height,1.7))
    m.box('flare','+white',(x,y,z+1.31),(2.2,2.2,2.21),(0,0,45))
    m.box('flare',outer,(x,y,z+.95),(4.21,4.21,4.21),(0,0,45))


def choreography(m,sol):
    c = m.clip
    low = -4 if sol else 11
    off = .001
    c('idle',40, spine_p=[(0,0,0,0),(20,0,.6,0),(40,0,0,0)],
      mask_r=[(0,0,0,0),(10,-3,-4,-4),(20,0,0,0),(30,1,4,3),(40,0,0,0)],
      rcrest_r=[(0,0,0,0),(20,low,0,4),(40,0,0,0)],
      lcrest_r=[(0,0,0,0),(20,low,0,-4),(40,0,0,0)],
      focus_r=[(0,10,0,0),(20,6,0,0),(40,10,0,0)],
      orbit_r=[(0,0,0,0),(40,0,0,360)],flare_s=[(0,off)])
    c('run',12,root_p=[(0,0,0,0),(3,0,.81,0),(6,0,0,0),(9,0,.81,0),(12,0,0,0)],
      spine_r=[(0,15,-8,0),(6,15,8,0),(12,15,-8,0)],mask_r=[(0,-12,0,0)],
      cape_r=[(0,21,0,0),(3,34,0,0),(6,21,0,0),(9,34,0,0),(12,21,0,0)],
      focus_r=[(0,-5,0,0),(6,10,0,0),(12,-5,0,0)],
      palm_r=[(0,8,0,0),(6,-6,0,0),(12,8,0,0)],
      rleg_r=[(0,-38,0,0),(6,35,0,0),(12,-38,0,0)],
      lleg_r=[(0,35,0,0),(6,-38,0,0),(12,35,0,0)],
      rknee_r=[(0,4,0,0),(3,6,0,0),(6,24,0,0),(9,60,0,0),(12,4,0,0)],
      lknee_r=[(0,24,0,0),(3,60,0,0),(6,4,0,0),(9,6,0,0),(12,24,0,0)],
      flare_s=[(0,off)])
    for name,n,fire,charge,power in [('shoot',6,2,-8,1),('cast',14,8,-44,1.35),('ultimate',24,18,-24,1.8)]:
        ready = max(fire-3,0)
        aim = [(0,0,0,0),(max(1,ready),charge,0,0),(fire,0,0,0),(fire+1,-12*power,0,0),(n,0,0,0)]
        c(name,n,focus_r=aim,palm_r=aim if sol else [(0,0,0,0),(fire-1,-72,0,28),(fire+1,-38,0,54),(n,0,0,0)],
          spine_r=[(0,0,0,0),(fire-1,-2*power,-7*power,-3),(fire,0,0,0),(fire+1,-7*power,7*power,0),(n,0,0,0)],
          mask_r=[(0,0,0,0),(fire-1,3,6*power,0),(fire,0,0,0),(fire+1,6,-5,0),(n,0,0,0)],
          orbit_r=[(0,0,0,0),(fire,0,0,90*power),(n,0,0,180*power)],
          orbit_s=[(0,1),(fire,1+(power-1)*.69),(n,1)],
          cape_r=[(0,0,0,0),(fire,23*power,0,0),(n,0,0,0)],
          flare_s=[(0,off),(fire-1,.33*power),(fire,power),(fire+1,power*.84),(fire+3,off),(n,off)])
    lift = 9 if sol else 12
    c('roll',12, root_r=[(0,0,0,0),(3,85,0,0),(6,180,0,0),(9,273,0,0),(12,360,0,0)],
       root_p=[(0,0,0,0),(2,0,4,0),(4,0,lift,0),(5,0,lift,0),(7,0,lift*.67,0),(9,0,3,0),(12,0,0,0)],
       rknee_r=[(0,0,0,0),(4,104,0,0),(9,104,0,0),(12,0,0,0)],
       lknee_r=[(0,0,0,0),(4,90,0,0),(9,90,0,0),(12,0,0,0)],
       spine_r=[(0,0,0,0),(3,32,0,0),(9,32,0,0),(12,0,0,0)],
       rleg_r=[(0,0,0,0),(4,-71,0,0),(9,-71,0,0),(12,0,0,0)],
       lleg_r=[(0,0,0,0),(4,-55,0,0),(9,-55,0,0),(12,0,0,0)],
       flare_s=[(0,off)])
    c('hurt',6,spine_r=[(0,0,0,0),(2,-25,0,13),(6,0,0,0)],
      mask_r=[(0,0,0,0),(2,-10,12,0),(6,0,0,0)],flare_s=[(0,off)])
    c('death',24,root_r=[(0,0,0,0),(8,-22,0,4),(16,-88,0,0),(19,-80,0,0),(24,-88,0,0)],
      root_p=[(0,0,0,0),(8,0,0,-2),(16,0,-7,-11),(19,0,-5,-11),(24,0,-7,-11)],
      focus_r=[(0,0,0,0),(9,-40,0,-21),(24,32,0,-30)],
      palm_r=[(0,0,0,0),(9,-27,0,14),(24,35,0,38)],flare_s=[(0,off)])


if __name__ == '__main__':
    sculpt(True)
    sculpt(False)
