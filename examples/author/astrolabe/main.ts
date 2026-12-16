import { model, project, type Vec3 } from '#stage'
import { bevel, blades, gold, ink, ivory, railFace, sun, well } from './paint.ts'

const D=160
const Y=42
const O:Vec3=[0,Y,0]
const ease=(x:number)=>(1-Math.cos(Math.PI*Math.max(0,Math.min(1,x))))/2
const tide=(t:number)=>ease((t-16)/49)-ease((t-114)/41)
const pulse=(t:number)=>Math.sin(Math.PI*(t-72)/20)**2*(ease((t-72)/5)-ease((t-107)/5))
const uniform=(s:number):Vec3=>[s,s,s]
const asset=model('astrolabe',m=>{
  const clip=m.clip('syzygy',D,{loop:true})
  m.bone('root',{origin:O})

  // 两座斜轴各挂八根直径。每根的两端共用一个变换，避免逐块拆成独立实体。
  for(let k=0;k<2;k++){
    const r=k?35:23, id='rail_'+k, z=k?-10:-9
    const hub:Vec3=[0,Y,z]
    m.bone('axis_'+k,{origin:hub,parent:'root',rotation:[k?11:-24,k?-13:12,0]})
    m.bone(id,{origin:hub,parent:'axis_'+k})
    for(let j=0;j<8;j++){
      const rail=m.bone(id+'_'+j,{origin:hub,parent:id,rotation:[0,0,j*22.5]})
      for(const sign of [-1,1]){
        const y=Y+sign*r, p=sign>0?'a':'b'
        rail.box(p+'arc',{center:[0,y,z],size:[r*.393,k?2.25:1.45,1.4],paint:gold,faces:{south:railFace,north:railFace}})
        if(j%4===0){
          // 四颗带珐琅嵌心的十字引航星。
          const s=k?1:.67
          rail.box(p+'base',{center:[0,y,z+1],size:[5*s,5*s,2],paint:ink})
          rail.box(p+'needle',{center:[0,y,z+1.4],size:[1.35*s,10*s,1.6],paint:gold})
          rail.box(p+'beam',{center:[0,y,z+1.5],size:[8*s,1.3*s,1.6],paint:ivory})
          rail.box(p+'iris',{center:[0,y,z+2.4],size:[4.7*s,4.7*s,1],paint:well})
          for(const a of [-1,1])rail.box(p+(a<0?'inner':'outer'),{center:[0,y+a*3.2*s,z+2.3],size:[.65*s,2.6*s,.6],paint:ivory})
        }else{
          rail.box(p+'index',{center:[0,y,z+.95],size:[1.15,j%2?2.9:4.5,1],paint:gold})
          rail.box(p+'jewel',{center:[0,y,z+1.6],size:[1.1,1.1,.55],paint:j%2?'#ffbd5b':'#79fff3'})
        }
      }
    }
    clip.sample(id,'rotation',[0,D],2,(t,u)=>[0,0,(k?1:-1)*(360*u-33*Math.sin(u*2*Math.PI))])
    clip.sample(id,'scale',[0,D],2,t=>uniform(.60+.4*tide(t)+.045*pulse(t)))
  }

  for(let i=0;i<12;i++){
    const id='leaf_'+i, short=i%2, parent='spoke_'+i
    const seat=m.bone(parent,{origin:O,parent:'root',rotation:[0,0,i*30]})
    seat.box('link',{center:[0,Y+10,0],size:[5.25,3.5,3.8],paint:ink})
    seat.box('pin',{center:[0,Y+10,2.3],size:[3.6,2.8,1.25],paint:gold})
    seat.box('glint',{center:[0,Y+10,3.1],size:[1.75,1.4,.6],paint:short?'#ffbfff':'#8affee'})
    const b=m.bone(id,{origin:[0,Y+11,0],parent})
    const sections=[[0,2.5,3.5],[2.5,5,6.5],[5,10,8.5],[10,13,6.5],[13,15.5,4.5],[15.5,18.5,2.5],[18.5,21,1.5]]
    const f=short ? .79 : 1
    for(const [a,e,w] of sections){
      const face={tile:blades[short],uv:[8.5-w,42-2*e,8.5+w,42-2*a] as [number,number,number,number]}
      b.box('pane_'+a,{center:[0,Y+11+(a+e)*f/2,0],size:[w*f,(e-a)*f,1+w*.25],paint:short?'#702dba':'#12639b',faces:{south:face,north:face,up:bevel[short],down:bevel[short]}})
    }
    for(const a of [-1,1]){
      b.box(a<0?'left':'right',{center:[a*2.6*f,Y+14*f,0],size:[1.1,4*f,3.15],paint:gold})
    }
    // 白色棱线略高于晶面，翻到侧面时依然能读出叶尖。
    b.box('ridge',{center:[0,Y+17.5*f,1.66],size:[.56,2.6*f,.28],paint:ivory})
    b.box('tip',{center:[0,Y+30.8*f,.78],size:[.78,3.4*f,.36],paint:short?'#fff1fb':'#d6fffb'})

    // 每片叶子对应一颗游星。先向铰链聚合，展开后两次穿过外环，再归位。
    const mote='mote_'+i
    const star=m.bone(mote,{origin:[0,Y,5],parent})
    star.box('ray',{center:[0,Y,5],size:[.68,4.6,.65],paint:short?'#ffbbf9':'#83fff9'})
    star.box('cross',{center:[0,Y,5],size:[3,.62,.7],paint:ivory})
    star.box('point',{center:[0,Y,5],size:[1.32,1.32,1.32],paint:'#fffdea'})
    clip.sample(mote,'position',[0,D],2,t=>{
      const rise=ease((t-21-3*i)/17)-ease((t-115-2*(11-i))/18)
      const gather=1-ease((t-1)/18)+ease((t-141)/19)
      const crest=pulse(t)
      return [0,11+gather*15+rise*(short?17:21)+crest*(short?10:7),-1+crest*2]
    })
    clip.sample(mote,'scale',[0,D],2,t=>uniform(.12+.58*(1-ease(t/16)+ease((t-144)/16))+.14*tide(t)+.78*pulse(t)))
    clip.sample(mote,'rotation',[0,D],2,(t,u)=>[0,0,180*u+90*pulse(t)])
    clip.sample(id,'rotation',[0,D],1,t=>{
      const open=ease((t-20-i*3)/17)-ease((t-115-(11-i)*2)/18)
      const ripple=5*Math.sin((t-70)*Math.PI/10-i*Math.PI/3)*tide(t)
      return [(short?-1:1)*(94-87*open+10*pulse(t)+ripple),0,0]
    })
  }

  // 旋转的琥珀双锥。顶底错开的高光沿同一经线连接。
  const heart=m.bone('heart',{origin:O,parent:'root'})
  for(let i=-4;i<=4;i++){
    const w=14-Math.abs(i)*3
    const cut={tile:sun,uv:[14-w,16-4*i,14+w,20-4*i] as [number,number,number,number]}
    heart.box('facet_'+(i+4),{center:[0,Y+i*2,0],size:[w,2,w],paint:i>=0?'#ffca57':'#cb2859',faces:{up:{tile:sun,uv:[14-w,18-w,14+w,18+w]},down:{tile:sun,uv:[14-w,18-w,14+w,18+w]},east:cut,west:cut,north:cut,south:cut}})
  }
  clip.sample('heart','rotation',[0,D],2,(t,u)=>[0,360*u+90*Math.sin(2*Math.PI*u),0])
  clip.sample('heart','scale',[0,D],2,t=>uniform(.67+.24*tide(t)+.11*pulse(t)))
  clip.sample('heart','position',[0,D],2,t=>[0,0,3+4*tide(t)+4*pulse(t)])
},{actions:{idle:'syzygy'}})

export default project({
  id:'sidereal',title:'星汐 · 十二曜',models:[asset],
  preview:{shots:{
    hero:{camera:{eye:[0,3.15,6.95],target:[0,2.625,0],fov:50}},
    oblique:{camera:{eye:[4.1,4.55,5.1],target:[0,2.625,-.15],fov:49}},
    voyage:{camera:{eye:[-3,3.7,4.7],target:[0,2.625,0],fov:50,keyframes:[
      {tick:0,eye:[-3,3.7,4.7],target:[0,2.625,0],fov:50},
      {tick:20,eye:[-1.75,3.35,4.95],target:[0,2.625,0],fov:50},
      {tick:55,eye:[.45,3,6.35],target:[0,2.625,0],fov:50},
      {tick:82,eye:[0,2.88,7.05],target:[0,2.625,0],fov:50},
      {tick:107,eye:[-1.2,3.7,7.05],target:[0,2.625,0],fov:50},
      {tick:132,eye:[-3.5,4.1,5.35],target:[0,2.625,0],fov:50},
      {tick:159,eye:[-3,3.7,4.7],target:[0,2.625,0],fov:50}
    ]}}
  }},
  fx:{tide:{kind:'model',bbmodel:'models/astrolabe.bbmodel',durationTicks:D,play:[{animation:'syzygy',mode:'loop'}]}}
})
