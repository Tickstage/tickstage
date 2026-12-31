import argparse
from collections import Counter
import json
from pathlib import Path
import wave

import numpy as np


BASE = Path(__file__).resolve().parent
SR = 48_000
DURATION = 41
TAU = np.pi * 2
rng = np.random.default_rng(125711)
bus = np.zeros((SR * DURATION, 2), dtype=np.float64)
send = np.zeros(SR * DURATION, dtype=np.float64)


def clock(seconds):
    return np.arange(round(seconds * SR)) / SR


def noise(n, low, high):

    s = np.fft.rfft(rng.standard_normal(n))
    f = np.fft.rfftfreq(n, 1 / SR)
    s *= (1 - np.exp(-(f / low)**4)) * np.exp(-(f / high)**3)
    w = np.fft.irfft(s, n)
    return w / max(0.001, 2.8 * w.std())


def play(at, x, pan=0, wet=.25):
    i = round(at * SR)
    n = min(len(x), len(bus) - i)
    j = max(0, -i)
    if n <= j:
        return
    fade = min(480, len(x) // 3)
    x[-fade:] *= np.linspace(1, 0, fade)
    a = (np.clip(pan, -1, 1) + 1) * (np.pi / 4)
    if np.ndim(a):
        a = a[j:n]
    sl = slice(i + j, i + n)
    bus[sl, 0] += np.cos(a) * x[j:n]
    bus[sl, 1] += np.sin(a) * x[j:n]
    send[sl] += wet * x[j:n]


def hiss(at, gain, lo, hi, decay, pan=0, rise=.002, wet=.25):
    t = clock(5 * decay + rise * 2)
    env = -np.expm1(-t / rise) * np.exp(-t / decay)
    play(at, gain * noise(len(t), lo, hi) * env, pan, wet)


def thunk(at, gain, hz, drop, bend, decay, pan=0, grit=0, wet=.22):

    t = clock(decay * 5.4)
    phase = TAU * (hz * t - drop * bend * np.expm1(-t / bend))
    phase += grit * np.sin(phase * 2.45) * np.exp(-t / (.019 + bend / 2))
    env = -np.expm1(-t / .0009) * np.exp(-t / decay)
    y = np.sin(phase) + .22 * np.sin(1.99 * phase) * np.exp(-t / .07)
    play(at, gain * np.tanh(y * 1.2) * env, pan, wet)


def chime(at, g, hz, decay, pan, brightness=.5):

    t = clock(min(3.6, 5.5 * decay))
    x = np.zeros_like(t)
    for k, (r, gain) in enumerate(((1, 1), (1.005, .36), (1.48, .49),
                                   (2.63, .38), (3.81, .28), (5.42, .16))):
        if r * hz > 9200:
            break
        x += gain * (1 if k < 2 else brightness) * np.exp(-t * (1 + .26*k) / decay) * np.sin(TAU * hz*r*t)
    play(at, g * x * -np.expm1(-t / .0014), pan, .43)


def rush(at, g, dur, pan, width=.3, pitch=1, bright=1):

    t = clock(dur)
    u = t/dur - .58
    core = np.exp(-(u/.175)**2)
    air = noise(len(t), 80*pitch, 630*pitch)
    edge = noise(len(t), 670*pitch, 2700*pitch)
    jet = noise(len(t), 2300*pitch, 6900*pitch)
    p = TAU * np.cumsum((138 - 60*np.tanh(u*11))*pitch) / SR
    x = (air + np.sin(p)*.21) * np.exp(-(u/.29)**2)
    x += (edge * .68 + jet * .27 * core) * bright * core
    x *= np.minimum(1, t/.018)
    play(at - dur*.58, x*g, pan + width*np.tanh(7*u), .29)


def chips(at, g, count, span, pan):
    for _ in range(count):
        age = rng.random() ** 2
        delay = age * span
        base = rng.uniform(440, 1440)
        pos = pan + rng.uniform(-.56, .56)
        amp = rng.uniform(.32, 1.1) * g * (1 - .8*age)
        hiss(at+delay, amp, base*.43, base*3.8, rng.uniform(.011, .052), pos)
        thunk(at+delay, amp*.53, base, base*.2, .004, .019, pos, .8)


def impact(at, g, pan, final=False):

    rush(at-.026, .52*g, .37, pan, .16, .85)
    hiss(at, .83*g, 480, 6800, .043, pan, .0005)
    thunk(at, .86*g, 88, 680, .009, .084, pan, 1.48)
    thunk(at+.012, .97*g, 43, 104, .059, .39 if final else .25, pan*.21, .52)
    hiss(at+.012, 1.36*g, 58, 268, .35, pan*.45)
    hiss(at+.026, .63*g, 162, 1470, .22, pan)
    hiss(at+.095, .37*g, 38, 121, .6, -.23)
    hiss(at+.041, .22*g, 780, 4800, .31, -.48)
    chips(at+.04, .29*g, 18 if final else 9, .87, pan)
    if final:
        for delay, pos in [(.088, -.54), (.215, .55), (.38, -.35)]:
            hiss(at+delay, .55*g, 62, 760, .19, pos)
            thunk(at+delay, .36*g, 52, 89, .041, .27, pos, 1.1)
        hiss(at+.14, .45*g, 190, 1160, .65, .28, .098, .45)
        chime(at+.105, .19*g, 271, .74, .2)
        chime(at+.16, .073*g, 1055, .55, -.28)
        chips(at+.64, .17*g, 22, 1.56, -.1)


def cue(tick, kind, i, g):
    at = tick / 20
    s = 1 if i%2 else -1
    v = rng.uniform(.925, 1.09)
    p = rng.uniform(-.18, .18)
    if kind == 'rise':

        length = 2.23 if 462 <= tick <= 475 else .78
        if length > 2:

            rush(at+.49, .54, .68, 0, .46, .69)
            rush(at+2.38, .77, .79, 0, -.55, .72)
            hiss(at+2.15, .38, 45, 160, .32, .15, .095)
        t = clock(length)
        f = 44*v*7**(t/length)
        a = TAU*np.cumsum(f)/SR
        x = .34*np.sin(a + np.sin(2.9*a)) + .12*np.sin(1.018*a)
        x += noise(len(t), 110, 1160) + noise(len(t), 990, 4720)*(t/length)**3
        play(at, .55*g*x*np.sin(np.pi*t/length)**.73, .36*np.sin(4*t))
        hiss(at, .51*g, 44, 199, .4, p)
        thunk(at, .32*g, 64, 99, .072, .22, p, .6)
    elif kind in ('boom','final'):
        impact(at, g*(1.3 if kind=='final' else .87), p, kind=='final')
    elif kind == 'punch':
        rush(at-.043, .77*g, .48, 0, s*.5, .73)
        thunk(at, .8*g, 76*v, 326, .018, .131, p, 1.36)
        thunk(at+.012, .7*g, 47*v, 68, .022, .197, 0, .76)
        hiss(at, .79*g, 165, 2200, .093, p)
        hiss(at+.008, .77*g, 57, 372, .151, p)
        chips(at+.025, .22*g, 6, .25, p)
    elif kind == 'shot':

        pan = -.34+p
        thunk(at, .47*g, 123*v, 566, .012, .052, pan, 1.6)
        hiss(at, .46*g, 380, 4990, .038, pan, .00044)
        hiss(at, .37*g, 125, 600, .063, pan)
        thunk(at+.003, .116*g, 485*v, 1133, .021, .038, pan, .72)
        hiss(at+.058, .2*g, 1340, 5200, .013, pan)
    elif kind == 'ping':
        pan = .34+p
        thunk(at, .63*g, 97*v, 740, .012, .1, pan, 1.64)
        hiss(at, .66*g, 175, 2440, .082, pan)
        hiss(at+.005, .32*g, 1620, 7900, .036, pan)
        chime(at+.025, .13*g, 666*v, .165, pan)
        thunk(at+.014, .19*g, 287*v, 760, .045, .072, pan, .31)
        hiss(at+.1, .2*g, 700, 2800, .03, pan)
    elif kind == 'orb':
        rush(at+.09, .58*g, .47, p, .43*s, 1.9)
        thunk(at, .29*g, 84*v, 350, .17, .24, .31*s, 1.8)
        hiss(at+.043, .39*g, 117, 970, .27, .3*s)
    elif kind == 'hit':
        hiss(at, .38*g, 620, 4560, .024, p)
        thunk(at, .34*g, 79*v, 217, .008, .052, p, .85)
        hiss(at+.002, .31*g, 93, 620, .058, p)
        if i%3==1:
            chips(at+.017, .091*g, 3, .104, p)
    elif kind == 'slash':
        rush(at-.016, .67*g, .31*v, p, s*.71, 1.84*v, 1.28)
        thunk(at, .37*g, 171*v, 360, .014, .069, p, .68)
        hiss(at, .42*g, 530, 4300, .051, -.3*s)
        chime(at-.016, .11*g, 1075*v, .139, -.33*s, .7)
    elif kind == 'dash':
        rush(at+.035, .91*g, .61, p, -.82*s, .97)
        thunk(at, .35*g, 62, 150, .07, .104, -.18*s, .85)
        hiss(at+.056, .28*g, 1300, 5210, .16, .49*s)
    elif kind == 'block':
        hiss(at, .46*g, 570, 6410, .08, p)
        thunk(at, .41*g, 149*v, 430, .011, .086, p, 2.5)
        chime(at, .21*g, 441*v, .259, p, .95)
        chime(at+.027, .076*g, 1427*v, .136, -.33*s)
        rush(at+.103,.29*g,.29,p,s*.61,2.2)
    elif kind == 'heal':
        hiss(at, .46*g, 85, 741, .44, p, .053, .45)
        hiss(at, .18*g, 970, 3440, .57, .27, .21, .4)
        for n,hz in enumerate((342,515,684,1020,1375)):
            chime(at + .061*n, .112*g/(1+.27*n), hz, .42, np.sin(n)*.53, .39)
        for n in range(16):
            thunk(at + rng.uniform(.06,1.48), .041*g, rng.uniform(850,1450),
                  -215,.026,.06,rng.uniform(-.6,.6),.14)
    elif kind == 'lock':
        hz=751*2**(min(3,i%4)/6)
        thunk(at,.179*g,hz,-92,.005,.043,p)
        thunk(at+.058,.131*g,hz*1.44,21,.008,.049,-p)
        hiss(at,.097*g,1440,6650,.012,p)
    elif kind == 'roll':
        rush(at+.086,.49*g,.49,-.13,.41*s,1.01)
        for j in range(3):
            dt=.108*j
            hiss(at+dt,.34*g,144,1610,.045,p)
            thunk(at+dt,.28*g,72*v,56,.018,.043,p,.78)
    elif kind == 'win':
        for hz,delay,pan in [(370,0,-.13),(554,.077,.15),(739,.139,-.3),(1110,.231,.27)]:
            chime(at+delay,.15*g,hz,.59,pan,.43)
        hiss(at,.17*g,530,4400,.62,.12,.17,.5)
    else:
        raise ValueError(f'Unknown cue {kind!r}')


def atmosphere():

    for at,length,level in [(0,4.35,.11),(4.35,31.39,.034),(37,4,.068)]:
        t=clock(length)
        gate=np.minimum(np.minimum(t/.33,(length-t)/.46),1)
        play(at,level*gate*noise(len(t),42,140),0,.09)
        for s in (-1,1):
            play(at,level*.61*gate*noise(len(t),146,870),s*.62,.15)
        for _ in range(round(length*4)):
            dt=rng.uniform(.19,length-.12)
            hiss(at+dt, level*rng.uniform(.45,1.17),830,4110,.022,rng.uniform(-.6,.6))
    for pos,at in [(-.52,2.1),(.06,2.48),(.47,2.92)]:
        rush(at,.39,.49,pos,.19,1.19)
        thunk(at,.24,97,128,.023,.099,pos,.55)
    rush(4.28,.42,.71,0,.42,1.37)


def room():

    t=clock(1.32)
    n=1 << (len(bus)+len(t)-1).bit_length()
    signal=np.fft.rfft(send,n)
    for ch in range(2):
        impulse=noise(len(t),115,5800)*np.exp(-t/.21)+noise(len(t),88,880)*np.exp(-t/.29)
        impulse*=np.clip((t-.029)*29,0,1)
        impulse*=.21/np.linalg.norm(impulse)
        for ms,g in ((28,.32),(47,-.27),(68,.21),(113,.16),(169,-.1)):
            impulse[round((ms+rng.uniform(-4,4))*SR/1000)]+=g
        bus[:,ch]+=np.fft.irfft(signal*np.fft.rfft(impulse,n),n)[:len(bus)]


def heartbeat():
    start,end=round(35.75*SR),round(36.60*SR)
    bus[start:end]=0
    bus[start-4800:start]*=np.linspace(1,0,4800)[:,None]

    for at,g in ((35.794,.83),(36.235,1)):
        for delay,hz,amp in [(0,56,.81),(.132,71,.49)]:
            thunk(at+delay,1.15*g*amp,hz,35,.026,.053,0,.36,0)
            hiss(at+delay,.35*g,53,192,.059,0,.003,0)
            thunk(at+delay,.129*g,hz*2.51,40,.016,.04,0,.1,0)


def master():

    x=bus
    n=96
    power=np.mean(x.reshape(-1,n,2)**2,axis=(1,2))
    avg=np.sqrt(np.convolve(power,np.ones(28)/28,mode='same'))
    gain=(1+(avg/.26)**2)**(-.29)
    gain=np.convolve(np.pad(gain,(11,11),mode='edge'),np.ones(23)/23,mode='valid')
    x*=np.interp(np.arange(len(bus))/n,np.arange(len(gain)),gain)[:,None]
    x=.85*np.tanh(x*.94)
    x[:960]*=np.linspace(0,1,960)[:,None]
    x[-SR:]*=np.linspace(1,0,SR)[:,None]
    return x


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--cues', type=Path, default=BASE/'cues.json')
    parser.add_argument('--out', type=Path, default=BASE.parents[2]/'out/cinder-film/sfx.wav')
    args=parser.parse_args()
    cues=json.loads(args.cues.read_text())
    if not any(k=='final' for _,k in cues):
        cues.append([732,'final'])
    if not any(k=='win' for _,k in cues):
        cues.append([747,'win'])
    atmosphere()
    count=Counter()
    for tick,kind in sorted(cues):
        if not 0 <= tick < 820:
            raise ValueError(f'tick outside film: {tick}')
        nearby=sum(1 for t,k in cues if abs(t-tick)<2 and k in {'shot','ping','hit','slash'})
        gain=1/np.sqrt(max(1,.69*nearby)) if kind in {'shot','ping','hit','slash'} else 1
        cue(tick,kind,count[kind],gain)
        count[kind]+=1
    room()
    heartbeat()
    x=master()
    args.out.parent.mkdir(exist_ok=True,parents=True)
    with wave.open(str(args.out),'wb') as w:
        w.setparams((2,2,SR,0,'NONE','not compressed'))
        w.writeframes(np.rint(32767*x).astype('<i2').tobytes())
    print(count, 'peak dBFS',round(20*np.log10(np.max(abs(x))),2),'RMS dBFS',round(10*np.log10(np.mean(x*x)),2))

if __name__=='__main__':
    main()
