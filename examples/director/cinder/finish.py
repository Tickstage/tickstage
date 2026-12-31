from PIL import Image,ImageDraw,ImageFont
from pathlib import Path
import subprocess,math,json,functools,sys,os
P=Path(__file__).resolve().parent
D=P.parents[2]/'out/cinder-film'
SRC=Path(sys.argv[1])
live=sys.argv[2]=='live'
dest=Path(sys.argv[3])
base=Path('/System/Library/Fonts')
@functools.lru_cache(None)
def font(pt,cn=False):
    return ImageFont.truetype(str(base/('Hiragino Sans GB.ttc' if cn else 'Supplemental/DIN Condensed Bold.ttf')),pt,index=1 if cn else 0)
def clamp(x):return min(1,max(0,x))
def smooth(x):
    x=clamp(x);return x*x*(3-2*x)
def win(t,a,b,k=4):return smooth((t-a)/k)*smooth((b-t)/k)
W,H=1920,1080
ow,oh=1536,864
factor=ow/W
def q(x):return round(factor*x)
def shade(rgb,alpha=1):return (*rgb,round(255*clamp(alpha)))
gold=(255,193,75);white=(254,250,237);ink=(11,12,27)
cols={'iris':(239,144,255),'kite':(91,253,240),'sol':(255,213,72),'regent':(255,116,64)}
labels={'regent':'末日铁拳','sol':'76','kite':'源氏','iris':'麦克雷'}
cues=json.loads((P/'captions.json').read_text())
frames=json.loads((P/'cinder.replay.json').read_text())['frames']
def text(x,y,word,size,c=white,a=1,cn=True,anchor='lm',stroke=1):
    f=font(q(size),cn)
    for dx,dy,cl,t in [(2,3,ink,.72),(0,0,c,1)]:
        dr.text((q(x+dx),q(y+dy)),word,font=f,anchor=anchor,fill=shade(cl,a*t),stroke_width=stroke,stroke_fill=shade(cl,a*t))
def poly(points,c,a=1):dr.polygon([(q(x),q(y)) for x,y in points],fill=shade(c,a))
def bar(x,y,w,h,c,a=1,k=0):
    poly([(x+k,y),(x+w+k,y),(x+w,y+h),(x,y+h)],c,a)
def gem(x,y,l,c,a):
    poly([(x-l,y),(x,y-l),(x+l,y),(x,y+l)],c,a)
def frame(t):
    global dr
    im=Image.new('RGBA',(ow,oh));dr=ImageDraw.Draw(im)
    a=win(t,0,820,4)
    bar(48,44,231 if live else 186,39,ink,.82*a,8)
    bar(48,44,6,39,(132,251,138) if live else gold,a,8)
    text(69,65,'MC  1.21.11' if live else 'TICKSTAGE',25,white,a,False,stroke=0)
    text(188 if live else 170,64,'实机' if live else '模拟',21,(132,251,138) if live else gold,a,stroke=0)
    if t<42:
        u=win(t,1,41,5); x=87-50*(1-u)
        bar(x,728,390,4,gold,u)
        text(x,700,'C I N D E R    /    C R O W N',34,gold,u,False)
        text(x-3,798,'熔冠之战',91,white,u,stroke=2)
        text(x,892,'3  VS  1',44,gold,u,False)
        text(x+150,890,'技能参考  /  末日铁拳',27,white,u)
    elif t<86:
        u=win(t,42,86,5)
        for x,a0 in [(300,'iris'),(960,'sol'),(1620,'kite')]:
            y=901+(1-u)*20
            bar(x-119,y-37,236,75,ink,.8*u,14)
            bar(x-104,y-39,234,4,cols[a0],u)
            text(x,y,labels[a0],41,white,u,True,'mm')
        text(960,989,'小队技能参考',24,white,u,True,'mm',0)
    elif t<769:
        u=win(t,86,767,6)
        hp=frames[int(t)]['actors'][0]['hp']
        old=frames[max(0,int(t)-6)]['actors'][0]['hp']
        x=676;y=50
        bar(x-72,y-12,723,40,ink,.87*u,10)
        bar(x,y,560,14,(83,51,54),u,3)
        if old:bar(x,y,560*old/4200,14,white,u,3)
        if hp:bar(x,y,560*hp/4200,14,(249,87,43),u,3)
        for m in range(1,14):bar(x+40*m,y,2,14,ink,.63*u,3)
        text(641,y+9,'BOSS',25,gold,u,False,'mm',0)
        text(1284,y+9,str(hp),25,white,u,False,'mm',0)

        for m,key in enumerate(['iris','sol','kite']):
            s=frames[int(t)]['actors'][{'iris':3,'sol':2,'kite':1}[key]]
            v=s['hp']/s['maxHp']
            x0=1440+m*140
            bar(x0,997,123,12,ink,.85*u,3)
            bar(x0+2,999,119*v,8,cols[key],u,2)
            text(x0+64,974,labels[key],22,white,u,True,'mm',0)
        for l,r,who,skill in cues:
            if l<=t<r:
                v=win(t,l,r,3)
                x=85-38*(1-v)
                bar(x-15,902,314,114,ink,.74*v,16)
                bar(x-15,902,7,114,cols[who],v,16)
                text(x+24,932,labels[who],25,cols[who],v,stroke=0)
                text(x+20,979,skill,44,white,v)
        if not live and 709<=t<736:
            u=win(t,709,736,3)

            k=clamp((t-709)/24)
            x=875+48*k;y=479-37*k
            r=(1-smooth(k))*162+62
            for n in range(4):
                theta=n*90+t*1.8
                dr.arc([q(x-r),q(y-r),q(x+r),q(y+r)],theta,theta+55,fill=shade((255,175,251),.92*u),width=3)
            for j in [-1,1]:
                bar(x+j*(r+10)-13,y-1.5,26,3,white,u)
                bar(x-1.5,y+j*(r+10)-13,3,26,white,u)
    else:
        u=win(t,775,820,6)
        bar(655,157,610,3,gold,.95*u)
        gem(960,158,13,gold,u)
        text(960,99,'V I C T O R Y',88,white,u,False,'mm')
        text(960,960,'讨 伐 成 功',51,white,u,True,'mm')
        text(960,1020,'C I N D E R    /    C R O W N',23,gold,u,False,'mm',0)
    return im
if __name__=='__main__':
    if '--still' in sys.argv:
        for t in [13,63,157,389,728,801]:
            rgb=subprocess.check_output(['ffmpeg','-v','error','-ss',str(t/20),'-i',str(SRC),'-frames:v','1','-f','rawvideo','-pix_fmt','rgb24','-'])
            im=Image.frombytes('RGB',(W,H),rgb).convert('RGBA')
            im.alpha_composite(frame(t).resize(im.size))
            im.convert('RGB').resize((960,540)).save(D/f'view-{t}.jpg',quality=92)
        sys.exit(0)
    filt='[1:v]scale=1920:1080:flags=lanczos,format=rgba[caption];[0:v][caption]overlay=0:0:shortest=1,fade=t=out:st=40.66:d=.34,format=yuv420p[v];[2:a]volume=-3.5dB[m];[3:a][m]amix=inputs=2:duration=first:normalize=0,alimiter=limit=0.90:level=0:latency=1[a]'
    cmd=['ffmpeg','-v','error','-nostdin','-i',str(SRC),'-f','rawvideo','-pix_fmt','rgba','-s',f'{ow}x{oh}','-r','40','-i','pipe:0','-i',str(D/'music.wav'),'-i',str(D/'sfx.wav'),'-filter_complex',filt.replace('d=.34','d=0.34'),'-map','[v]','-map','[a]','-c:v','libx264','-threads','7','-preset','veryfast','-crf','16','-c:a','aac','-b:a','256k','-movflags','+faststart','-metadata','title=Cinder Crown • '+('Minecraft' if live else 'Tickstage'),str(dest)]
    with subprocess.Popen(cmd,stdin=subprocess.PIPE) as proc:
        for n in range(1640):proc.stdin.write(frame(n/2).tobytes())
        proc.stdin.close()
        assert proc.wait()==0
