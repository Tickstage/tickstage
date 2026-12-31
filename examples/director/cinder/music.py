import sys
import wave
from pathlib import Path

import numpy as np

SR = 48000
N = 41*SR
rng = np.random.default_rng(9203)
pi = np.pi
sine = np.sin
exp = np.exp
mix = np.zeros((2,N))
send = np.zeros_like(mix)
duck = np.ones(N)
kit = {}


def clock(seconds):
    return np.arange(int(seconds*SR))/SR


def hz(note):
    return 440*2**((note-69)/12)


def smooth(x):
    x = np.clip(x,0,1)
    return x*x*(3-2*x)


def filter_fft(x, lo, hi):
    f = np.fft.rfftfreq(len(x),1/SR)
    return np.fft.irfft(np.fft.rfft(x)*(1-exp(-(f/lo)**4))*exp(-(f/hi)**2),n=len(x))


def noise(t, lo, hi):
    x = filter_fft(rng.normal(size=len(t)),lo,hi)
    return x / np.std(x)


def lay(tick, sig, gain, pan=0, room=.22, offset=0):
    start = round(SR*(tick*.05+offset))
    n = min(N-start,len(sig))
    if n <= 0:
        return
    a = max(0,-start)
    for i,w in enumerate((1-pan,1+pan)):
        out = gain*np.sqrt(.5*w)*sig[a:n]
        mix[i,start+a:start+n] += out
        send[i,start+a:start+n] += out*room


def pulse(at, kind, vol=1., pan=0.):
    key = (kind,int(rng.integers(0,4)))
    if key not in kit:
        t = clock(dict(big=2.3,mid=1.2,tap=.48,snap=.46,tick=.16,metal=2.8)[kind])
        if kind in ('big','mid','tap'):
            f = dict(big=49,mid=83,tap=147)[kind]*rng.uniform(.965,1.035)
            depth = dict(big=1.,mid=1.45,tap=3.)[kind]
            phase = 2*pi*f*(t+.022*(1-exp(-t*75))+.014*(1-exp(-t*9)))
            sig = sine(phase)*exp(-4.5*t*depth)
            for h,v in [(1.59,.36),(2.24,.25),(2.86,.15),(3.75,.13),(5.21,.11)]:
                sig += v*sine(phase*h+rng.uniform(0,6))*exp(-(4.5+h*1.94)*t*depth)
            sig += .22*noise(t,150,1600)*exp(-28*t*depth)
            sig += .18*noise(t,900,5400)*exp(-104*t)
            sig = .8*np.tanh(sig*1.65)
        elif kind=='snap':
            sig = .5*noise(t,440,5000)*exp(-18*t)
            sig += .5*sine(2*pi*184*(t+.004*(1-exp(-t*100))))*exp(-22*t)
            sig += .23*noise(t,5800,11500)*exp(-27*t)
        elif kind=='tick':
            sig = .12*noise(t,4800,10200)*exp(-48*t)
        elif kind=='metal':
            sig = .133*noise(t,3700,12400)*(exp(-7*t)+.42*exp(-1.85*t))
            for f in (2215,2800,3112,4315,5379,5617):
                sig += .012*sine(2*pi*f*t)*exp(-rng.uniform(1.8,5)*t)
        kit[key] = sig*smooth(t/.0018)*smooth((t[-1]-t)/.03)
    wet = dict(big=.16,mid=.4,tap=.41,snap=.3,tick=.13,metal=.55)[kind]
    lay(at,kit[key],vol,pan,wet)
    if kind=='big':
        i = int(at*SR/20)
        t = clock(.38)[:N-i]
        duck[i:i+len(t)] *= 1-.36*exp(-t*12)*smooth(t/.007)


def sweep(end, length, vol=.22, reverse=False):
    t = clock(length/20)
    r = t/t[-1]
    a = noise(t,140,690)
    b = noise(t,1500,6500)
    sig = (a*(1-r)*2.7 + b*.42)*r**2*smooth((1-r)/.045)
    for side in [-1,1]:
        lay(end if reverse else end-length,sig[::-1] if reverse else sig,
            vol,side*.75,.6,offset=.013*(side+1))


def note(at, midi, dur, part, vol, pan=0.):
    f = hz(midi)
    length = dur / 20
    release = dict(pluck=.37,glass=1.65,bass=.09,horn=.24,strings=.41,bow=.105)[part]
    t = clock(length+release)
    a = smooth((length+release-t)/release)
    if part=='bass':
        p = 2*pi*f*(t+.004*(1-exp(-t*26)))
        y = sine(p)+.54*sine(2*p+.09)+.17*sine(p*3+.13)+.08*sine(p*4)
        y = .8*np.tanh(1.5*y)*(.77+.23*exp(-6*t))
        lay(at,a*smooth(t/.014)*y,vol,0,.06)
    elif part in ('pluck','glass'):

        g = part=='glass'
        y = np.zeros_like(t)
        for h,v in enumerate((1,.52,.33,.26,.165,.125,.06,.055,.03),1):
            freq = f*h*(1+.00054*h*h if g else 1+.000066*h*h)
            y += v*sine(2*pi*freq*t+.38*h)*exp(-t*(.65+h*.57 if g else 2.7+h*3))
        y += .12*noise(t,750,5000)*exp(-110*t)
        lay(at,y*a*smooth(t/.003),vol,pan,.65 if g else .36)
    else:
        count = dict(strings=5,horn=3,bow=2)[part]
        attack = dict(strings=.235,horn=.096,bow=.036)[part]
        attack = min(attack,length*.64)
        for _ in range(count):
            p = rng.uniform(0,2*pi)
            freq = f*2**(rng.uniform(-.135,.135)/12)
            vibr = .00007*sine(2*pi*t*rng.uniform(4.6,5.95)+p)*smooth(t/.23)
            ph = 2*pi*freq*(t+vibr+.00061*exp(-t*23))+p
            env = a*smooth(t/attack)
            if part=='horn':

                pressure = .5+.4*env+.22*exp(-((t-.16)/.14)**2)
                y = sine(ph)+pressure*(.84*sine(2*ph+.5)+.59*sine(3*ph+.2))
                y += pressure**3*(.39*sine(4*ph)+.17*sine(5*ph+.7)+.091*sine(6*ph))
                y += .02*noise(t,200,1550)
                y *= (.79+.21*exp(-((t-.2)/.19)**2))
            else:
                y = np.zeros_like(t)
                for j in range(1,min(18,1+int(6300/f))):
                    k = j*f
                    color = .76+.4*exp(-((k-530)/190)**2)+.28*exp(-((k-2180)/450)**2)
                    y += (color/j**1.14)*sine(j*ph+.24*j)
                y += .072*noise(t,200,4200)*exp(-12*t)
                if part=='bow':
                    y *= exp(-t*6.3)
            side = np.clip(pan+rng.uniform(-.35,.35),-.95,.95)
            lay(at,y*env,vol/count**.6,side,.55 if part!='bow' else .34,
                offset=rng.uniform(0,.014))



harmony = {
    'd': (26,[50,57,62,65]), 'ds': (26,[50,57,62,64]),
    'e-': (27,[51,58,63,67]), 'g':(31,[50,55,58,65]),
    'b': (34,[50,53,58,65]), 'b9': (34,[53,57,60,62]),
    'c': (36,[48,55,60,64]), 'f': (29,[48,53,57,65]),
    'a': (33,[49,55,57,64]), 'as':(33,[50,52,57,64]),
    'D': (26,[50,57,62,66]), 'G': (31,[50,55,59,62]),
}


def bar(start,end,key,beats,level=1.,style='drive'):
    bass,stack = harmony[key]
    beat = (end-start)/beats
    power = level
    note(start,bass,end-start-.46,'bass',.445*power)
    for i,m in enumerate(stack):
        note(start,m,end-start,'strings',(.095 if i<2 else .071)*power,(-.65,.34,-.22,.60)[i])
    if style=='rest':
        return
    frantic = style in ('charge','flight')
    for i in range(beats*4):
        at = start+beat*i/4
        if i:
            at += rng.uniform(-.085,.085)
        if i%2==0 or frantic and i%8 in (3,7):
            line = (0,1,2,1,0,3,2,1)[i//2%8]
            n = stack[line]
            if i%2:
                n = stack[3]
            note(at,n,beat*.29,'bow',power*(.235 if i%4==0 else .15),(-.48,.26)[i//2%2])
            if i%4 == 0:
                note(at,bass+12,beat*.50,'bow',power*.264,-.07)
            if frantic:
                note(at,stack[(i*3//2)%4]+12,beat*.45,'pluck',power*.052,.45 if i%4 else -.4)
        if style=='flight':
            continue
        if i%8 in (0,6) or i%16==11 and frantic:
            pulse(at,'big',power*(1.14 if i%8==0 else .65))
        if i%8==4:
            pulse(at,'snap',power*.62,.08)
            pulse(at+.12,'mid',power*.55,-.09)
        if i%16 in (3,10,14,15):
            pulse(at,'tap',power*(.49 if i%16==10 else .32),(-.46,.42)[i%2])
        if i%2==0 or frantic:
            pulse(at,'tick',power*(.54 if i%4==2 else .25),rng.uniform(-.69,.69))


def phrase(start,end,events,voice,gain,pan):
    unit = (end-start)/sum(duration for _,duration in events)
    t = start
    for n,d in events:
        if n:
            note(t,n,d*unit*.86,voice,gain*(1 if d>=2 else .86),pan)
        t += unit*d


def mark(tick,amount=1.):
    pulse(tick,'metal',amount,.16)
    pulse(tick+.13,'mid',amount*.65,-.36)
    sweep(tick,13,amount*.31,True)



bar(0,42,'ds',4,1.,'rest')
pulse(0,'big',1.34)
mark(0,.88)
note(0,38,35,'horn',.28,-.15)
note(3,45,33,'horn',.17,.1)
note(16,51,10,'bow',.17,.35)
for t in (27,33,36,39):
    pulse(t,'mid',.27+.032*(t-27),.35 if t%2 else -.25)
sweep(42,27)
bar(42,65,'b',3,.76,'rest')
bar(65,88,'c',3,.83,'rest')
phrase(42,88,[(62,3),(69,2),(72,1),(74,3),(76,1),(72,1),(69,1)],'glass',.134,-.21)
phrase(42,88,[(50,3),(57,3),(55,4),(52,2)],'horn',.18,.22)
for t in [42,57,65,76,80,84]:
    pulse(t,'mid',.63,.15)
sweep(88,20,.38)

for row in [(88,123,'d',4),(123,140,'c',2),(140,158,'b',2),(158,175,'a',2),
            (175,201,'ds',3),(201,218,'e-',2),(218,235,'c',2)]:
    bar(*row)
for t in [88,140,175]:
    mark(t)
phrase(88,158,[(50,3),(57,2),(60,1),(62,2),(64,2),(60,2),(58,2),(57,2)],'horn',.21,.08)
phrase(158,175,[(52,1),(49,1),(45,2)],'horn',.24,-.19)
sweep(175,15,.36)
note(175,38,22,'horn',.26,-.34)
note(175,45,20,'horn',.19,.33)
phrase(201,235,[(58,3),(55,1),(60,3),(64,1)],'horn',.20,.1)
sweep(235,9)
for row in [(235,269,'d',4),(269,302,'b',4),(302,319,'f',2),(319,336,'c',2),(336,353,'a',2)]:
    bar(*row,level=1.02,style='charge')
mark(235)
phrase(235,302,[(74,3),(69,1),(72,2),(74,2),(77,3),(74,1),(72,2),(70,2)],'pluck',.135,-.13)
phrase(235,302,[(62,3),(57,1),(60,2),(62,2),(65,3),(62,1),(60,2),(58,2)],'strings',.14,.3)
phrase(302,353,[(57,3),(53,1),(55,2),(60,1),(64,1),(61,2),(57,2)],'horn',.197,.12)
sweep(353,21,.40)
for i in range(6):
    pulse(339+i*2.2,'mid',.22+i*.08,.37*(-1)**i)

pulse(353,'big',1.5)
mark(353,1.33)
note(353,26,16,'bass',.48)
note(353,38,11,'horn',.23,-.09)
bar(375,400,'b9',3,.58,'rest')
bar(400,418,'c',2,.62,'rest')
phrase(375,418,[(65,2),(69,1),(72,1),(74,2),(79,3),(76,1)],'glass',.138,.18)
sweep(418,13)

bar(418,444,'d',3,1,'charge')
bar(444,470,'f',3,1,'charge')
mark(418)
phrase(418,470,[(50,3),(57,2),(62,1),(65,3),(60,1),(57,2)],'horn',.225,-.1)
bar(470,486,'g',2,.84,'flight')
bar(486,502,'b',2,.86,'flight')
bar(502,516,'a',2,.82,'flight')
phrase(470,516,[(55,4),(58,2),(62,2),(64,2),(69,2)],'strings',.184,.16)
for i in range(15):
    pulse(470+i*3,'tap',.11+i*.043,.46*(-1)**i)
sweep(516,46,.49)
pulse(518,'big',1.36)
mark(518,1.25)
bar(518,545,'d',3,.96,'rest')
note(518,38,23,'horn',.31,-.1)
note(518,50,21,'horn',.17,.24)
bar(545,562,'g',2,.88)
sweep(562,10,.28)

for row in [(562,595,'b',4),(595,620,'c',3),(620,650,'d',4),(650,665,'c',2),(665,680,'b',2)]:
    bar(*row,level=1.08,style='charge')
mark(562)
mark(620,1.35)
phrase(562,620,[(53,3),(58,2),(62,3),(60,2),(55,1),(60,1),(64,2)],'horn',.183,.12)
phrase(620,680,[(62,3),(69,2),(72,1),(74,2),(76,2),(72,2),(70,2),(69,2)],'strings',.169,.23)
phrase(620,680,[(50,3),(57,2),(60,1),(62,2),(64,2),(60,2),(58,2),(57,2)],'horn',.205,-.17)
bar(680,697,'as',2,.87,'flight')
bar(697,715,'a',2,.86,'flight')
note(680,45,32,'horn',.205,-.16)
note(696,61,17,'strings',.206,.23)
for i in range(13):
    pulse(680+i*2.56,'mid' if i%2 else 'tap',.22+i*.041,.45*(-1)**i)
sweep(715,35,.42)

pulse(732,'big',1.29)
mark(732,1.52)
bar(732,753,'D',2,1.03,'rest')
bar(753,772,'G',2,.85,'rest')
bar(772,810,'D',4,.80,'rest')
pulse(753,'mid',.76,-.1)
pulse(767,'mid',.47,.23)
pulse(772,'big',1)
mark(772,.62)
phrase(732,812,[(50,3),(57,1),(59,2),(55,2),(62,8)],'horn',.252,.02)
phrase(732,812,[(62,3),(69,1),(71,2),(67,2),(74,8)],'strings',.154,-.32)
phrase(772,807,[(66,2),(69,2),(74,3),(81,4)],'glass',.108,.31)


def room(x,side):
    t = clock(1.77)
    noise_tail = noise(t,210,5250)*exp(-4.6*t)*smooth((t-.041)/.09)
    ir = noise_tail*.7/np.linalg.norm(noise_tail)
    for delta,amount in ((24,.28),(39,.24),(53,.19),(76,.18),(102,.14)):
        ir[int(SR*.001*(delta+side*rng.uniform(-4,4)))] += amount
    size = 1 << (N+len(ir)-2).bit_length()
    return np.fft.irfft(np.fft.rfft(x,size)*np.fft.rfft(ir,size),size)[:N]


for i in range(2):
    mix[i] += room(send[i]+.31*send[1-i],i*2-1)
t = clock(41)
mix *= 1-smooth((t-35.58)/.15)*(1-smooth((t-36.53)/.065))
mix *= smooth(t/.01)*smooth((41-t)/1.28)
for i in range(2):
    mix[i] = filter_fft(mix[i],29,15200)
mid = .5*(mix[0]+mix[1])
side = filter_fft(.5*(mix[0]-mix[1]),140,18300)
x = np.stack((mid+side,mid-side))
x *= .74+.26*duck
x = np.tanh(.61*x)
x *= .498/np.max(np.abs(x))
x *= 1-smooth((t-35.710)/.040)*(1-smooth((t-36.6)/.006))
x[:,715*SR//20:732*SR//20] = 0
x *= smooth(t/.006)*smooth((41-t)/.014)
path=Path(sys.argv[1]) if len(sys.argv)>1 else Path(__file__).resolve().parents[3]/'out/cinder-film/music.wav'
path.parent.mkdir(exist_ok=True,parents=True)
with wave.open(str(path),'wb') as w:
    w.setparams((2,2,SR,N,'NONE',''))
    w.writeframes(np.round(32767*x.T).astype('<i2').tobytes())
print(path, 'peak dB',20*np.log10(abs(x).max()), 'RMS dB',20*np.log10(np.mean(x*x)**.5))
