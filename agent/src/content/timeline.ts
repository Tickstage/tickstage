import { lstatSync,readdirSync } from 'node:fs';
import path from 'node:path';
import { Resvg } from '@resvg/resvg-js';
import { z } from 'zod';
import { definitions } from './gameplay.ts';
import { fail,type Where } from './source.ts';

const id=z.string().regex(/^[a-zA-Z_][\w.-]{0,47}$/);
const point=z.tuple([z.number(),z.number(),z.number()]);
const priority=z.int().min(0).max(255);
const marker=z.enum(['release','hit','end']);
const frame=z.strictObject({tick:z.int().min(0).max(72000),x:z.number(),y:z.number(),z:z.number(),
  yaw:z.number(),pitch:z.number().min(-90).max(90),fov:z.number().min(1).max(170)});
const color=z.union([z.int().min(-2147483648).max(4294967295),z.string().regex(/^#(?:[0-9a-f]{6}|[0-9a-f]{8})$/i)])
    .transform(v=>(typeof v==='number'?v:parseInt((v.length===7?'ff':'')+v.slice(1),16))|0).optional();
const scale=z.number().min(.05).max(32);
const ease=z.enum(['linear','smooth']);
const clip=z.string().min(1).max(96).refine(s=>!!s.trim());
const actor=z.strictObject({id,model:id,clip:clip.default('idle'),scale:scale.default(1),offset:point.default([0,0,0]),
  yaw:z.number().min(-360000).max(360000).default(0),attachTo:id.optional(),attachOffset:point.default([0,0,0]),anchored:z.boolean().default(false)});
const move=frame.omit({pitch:true,fov:true}).extend({yaw:z.number().min(-360000).max(360000),scale:scale.optional(),ease:ease.optional()});
const angle=z.number().min(-3600).max(3600).optional();
const width=z.number().min(0).max(32).optional();
const track=z.strictObject({
  kind:z.enum(['anim','state','event','hit','modelFx','bedrock','decal','ribbon','number','camera','shake','fov','flash','vignette','post','sfx','music','cue','ground_shatter','hitstop','model_shader','model_transition','afterimage','hud','hud_hide','actor_move','actor_anim','hud_value']),
  actor:id.optional(),clip:clip.optional(),from:z.number().optional(),to:z.number().optional(),ease:ease.optional(),
  mode:z.enum(['PATH_POINTS','ARC_SLASH','ANCHOR_LINK']).optional(),
  points:z.array(z.tuple([z.number().min(-1024).max(1024),z.number().min(-1024).max(1024),z.number().min(-1024).max(1024)])).min(2).max(128).optional(),
  startAngle:angle,endAngle:angle,widthStart:width,widthEnd:width,endTintArgb:color,additive:z.boolean().optional(),
  pulseSpeed:z.number().min(0).max(10).optional(),arcLift:z.number().min(-8).max(8).optional(),
  fromActor:id.optional(),toActor:id.optional(),fromSocket:clip.optional(),toSocket:clip.optional(),
  at:z.number().min(0).max(72000).optional(),duration:z.int().min(1).max(1200).optional(),
  radius:z.number().min(.1).max(32).optional(),shape:z.enum(['CIRCLE','SIGIL']).optional(),
  tintArgb:color,
  count:z.int().min(1).max(512).optional(),
  upward:z.number().min(0).max(3).optional(),spread:z.number().min(0).max(32).optional(),
  gravity:z.number().min(.01).max(1).optional(),waveSpeed:z.number().min(.1).max(16).optional(),
  tilt:z.number().min(0).max(90).optional(),shake:z.number().min(0).max(.5).optional(),shader:id.optional(),
  tick:z.number().min(-72000).max(72000).default(0),marker:marker.optional(),anchor:z.enum(['caster','target','socket','world','actor']).default('caster'),
  socket:id.optional(),offset:point.default([0,0,0]),value:z.string().max(96).default(''),length:z.int().min(1).max(1200).default(10),
  strength:z.number().min(0).max(30).default(1),channel:z.enum(['master','music','sfx','ambient','voice']).optional(),
  loop:z.boolean().optional(),priority:priority.optional(),layer:z.enum(['ambient','region','combat','boss']).optional(),
  fade:z.int().min(0).max(1200).optional(),duckDb:z.number().min(0).max(60).default(0),duckTicks:z.int().min(0).max(1200).default(0),
  intro:id.optional(),outro:id.optional(),frames:z.array(z.union([frame,move])).min(2).max(64).optional()
});
export const timelineSchema=z.strictObject({
  actors:z.array(actor).max(16).optional(),id, group:id.default('action'),priority:priority.default(0),duration:z.int().min(0).max(72000),
  resume:z.boolean().default(true),stopOnDeath:z.boolean().default(true),
  region:z.strictObject({world:id,min:point,max:point}).optional(),
  markers:z.partialRecord(marker,z.int().min(0).max(72000)).default({}),
  tracks:z.array(track).min(1).max(256)
}).superRefine((s,ctx)=>{
  const issue=(path:(string|number)[],message:string)=>ctx.addIssue({code:'custom',path,message});
  if (s.region && s.region.min.some((n,i)=>n>s.region!.max[i])) issue(['region'],'区域边界颠倒');
  const actors=new Map(s.actors?.map(a=>[a.id,a]));
  const builtin=(name:string)=>name==='target'||name==='caster';
  s.actors?.forEach((a,i)=>{
    if (builtin(a.id)||actors.get(a.id)!==a) issue(['actors',i,'id'],'角色名重复或保留');
    const seen=new Set([a.id]);
    for(let parent=a.attachTo;parent;parent=actors.get(parent)?.attachTo) {
      if (!actors.has(parent)||seen.has(parent)) { issue(['actors',i,'attachTo'],'未知或循环挂接'); break; }
      seen.add(parent);
    }
  });
  s.tracks.forEach((k,i)=>{
    const bad=(field:string,msg:string)=>issue(['tracks',i,field],msg);
    if (k.anchor==='actor' && !k.actor || k.actor && (!actors.has(k.actor)||!['afterimage','model_transition'].includes(k.kind))) bad('actor','需要有效角色');
    if (k.kind==='actor_move'||k.kind==='actor_anim') {
      if (!actors.has(k.value)) bad('value','未知角色');
      if (k.kind==='actor_anim'&&!k.clip) bad('clip','需要角色动作');
    }
    if (k.kind==='hud_value'&&(!id.safeParse(k.value).success||k.from===undefined||k.to===undefined)) bad('value','需要变量名和起止值');
    if (k.kind==='ribbon' && k.value && (!/^([a-z0-9_.-]+:)?[a-z0-9_./-]+$/.test(k.value)||k.value.includes('..'))) bad('value','无效飘带贴图');
    if (k.mode && k.kind!=='ribbon') bad('mode','仅 ribbon 支持模式');
    if ((k.fromActor||k.toActor||k.fromSocket||k.toSocket||k.pulseSpeed!==undefined||k.arcLift!==undefined)&&k.mode!=='ANCHOR_LINK') bad('mode','需要 ANCHOR_LINK');
    if (k.mode==='ANCHOR_LINK') for (const field of ['fromActor','toActor'] as const) {
      const name=k[field];
      if (!name||!builtin(name)&&!actors.has(name)) bad(field,'需要有效连线端点');
    }
    if ((k.mode==='PATH_POINTS')!==!!k.points) bad('points','PATH_POINTS 需要路径点');
    if (k.frames && !['camera','actor_move'].includes(k.kind)) bad('frames','仅镜头或移动轨道支持关键帧');
    if (k.at!==undefined && (k.tick || k.marker)) bad('at','绝对时间与相对时间冲突');
    if (k.shape && k.kind!=='decal') bad('shape','仅 decal 支持形状');
    if (k.shader && k.kind!=='model_shader') bad('shader','仅 model_shader 支持 shader');
    if (k.kind==='afterimage') {
      if ((k.duration??k.length)>120) bad('length','残影时长超限');
      if (k.strength<.5 || k.strength>2) bad('strength','残影强度超限');
    }
    if (k.kind!=='model_transition') {
      if ((k.count??1)>(['afterimage','ribbon'].includes(k.kind)?16:256)) bad('count','数量超限');
      if ((k.spread??0)>2) bad('spread','扩散范围超限');
    } else if (!['DISSOLVE','ASSEMBLE'].includes(k.value)) bad('value','未知模型过渡');
    if ((k.kind==='hud'||k.kind==='hud_hide') && !id.safeParse(k.value).success) bad('value','需要 HUD 名称');
    if (k.kind==='hitstop' && (k.duration??4)>12) bad('duration','顿帧时长超限');
    if (k.kind==='model_shader' && !id.safeParse(k.shader??k.value).success) bad('shader','需要着色器名称');
    const at=(k.at??k.tick)+(k.marker?s.markers[k.marker]??NaN:0);
    if (!Number.isFinite(at)) bad('marker','缺少离线标记时刻');
    if (at<0 || at>72000 || s.duration && at>=s.duration) bad('tick','超出时间轴');
    if (k.anchor==='socket' && !k.socket) bad('anchor','请指定挂点');
    if ((k.kind==='camera'||k.kind==='actor_move') && (!k.frames || k.frames.some((f,j)=>('pitch' in f)!==(k.kind==='camera') || j>0 && f.tick<=k.frames![j-1].tick))) bad('frames','需要递增的对应关键帧');
    if (k.kind==='post' && !['BLOOM','CHROMATIC','COLOR_GRADE','RADIAL_BLUR'].includes(k.value)) bad('value','未知后处理');
    if (['sfx','music','bedrock','anim','event','state','hit','cue'].includes(k.kind) && !/^[\w.:/-]+$/.test(k.value)) bad('value','需要有效资源或事件名');
    if (['flash','post','vignette'].includes(k.kind) && k.strength>1 || ['sfx','music'].includes(k.kind) && k.strength>4) bad('strength','强度超限');
    if (k.kind==='bedrock' && !/^[a-zA-Z0-9_./:-]+$/.test(k.value)) bad('value','无效粒子');
    if ((k.kind==='music'||k.kind==='sfx') && !/^[a-zA-Z0-9_][a-zA-Z0-9_.-]*$/.test(k.value)) bad('value','无效音频资源');
    if (k.kind==='music' && !k.loop && k.loop!==undefined && !s.duration) bad('loop','一次性曲目需要结束时间');
  });
}).transform(s=>({...s,
  ...(s.actors?{actors:s.actors.map(a=>({...a,anchored:a.anchored||s.tracks.some(k=>
    k.kind==='afterimage'&&k.actor===a.id || k.mode==='ANCHOR_LINK'&&(k.fromActor===a.id||k.toActor===a.id))}))}:{}),
  tracks:s.tracks.map(({at,duration,shader,...k})=>({
  ...k,fade:k.fade??(k.kind==='actor_anim'?2:k.kind==='ribbon'?duration??k.length:20),tick:at??k.tick,length:duration??(k.kind==='hitstop'?4:k.length),value:shader??k.value,
  ...(k.kind==='afterimage'?{count:k.count??4,tintArgb:k.tintArgb??-1}:{}),
  ...(k.kind==='model_transition'?{count:k.count??32,tintArgb:k.tintArgb??-1,upward:k.upward??.1,spread:k.spread??1}:{}),
  ...(k.kind==='ground_shatter'?{radius:k.radius??4,count:k.count??48,upward:k.upward??.55,spread:k.spread??.17,
    gravity:k.gravity??.07,waveSpeed:k.waveSpeed??1,tilt:k.tilt??28}:{}),
  ...(k.kind==='hitstop'?{shake:k.shake??.035,radius:k.radius??16}:{}),
  channel:k.channel??(k.kind==='music'?'music':'sfx'),
  loop:k.loop??k.kind==='music',priority:k.priority??(k.layer?{ambient:10,region:30,combat:60,boss:90}[k.layer]:s.priority)}))}));
export const defineTimeline=(data:z.input<typeof timelineSchema>)=>timelineSchema.parse(data);
type Timeline=ReturnType<typeof defineTimeline>;

export function explicitClip(key:object) { return positionsByKey.get(key)?.has('clip')??true; }
const positionsByKey=new WeakMap<object,Map<string,Where>>();
export function assetPosition(key:object,field:string) {
  const positions=positionsByKey.get(key)!;
  return positions.get(field)??positions.get(field==='value'?'shader':'kind')??positions.get('model')!;
}

export function compileTimelines(root:string) {
  const dir=path.join(root,'src/timelines');
  const files=new Map<string,Timeline>();
  const info=lstatSync(dir,{throwIfNoEntry:false});
  if (!info) return files;
  if (!info.isDirectory()) fail({file:'src/timelines',line:1,column:1},'TIMELINE_PATH','时间轴目录不能是链接');
  for (const name of readdirSync(dir).filter(n=>n.endsWith('.ts')).sort()) {
    const file='src/timelines/'+name;
    const positions=new Map<object,Map<string,Where>>();
    const data=definitions(root,file,positions,'defineTimeline').get('default');
    let loc:Where={file,line:1,column:1};
    const result=timelineSchema.safeParse(data);
    if (!result.success) {
      const issue=result.error.issues[0];
      let obj:any=data;
      for (const part of issue.path) {
        loc=positions.get(obj)?.get(String(part))??loc;
        obj=obj?.[part];
      }
      fail(loc,'TIMELINE_SCHEMA',issue.path.join('.')+' '+issue.message);
    }
    const t=result.data;
    if (files.has(t.id) || files.size>=256 || Buffer.byteLength(JSON.stringify(t,null,2))>=262144)
      fail(loc,'TIMELINE_LIMIT','重复或超限的时间轴 '+t.id);
    const raw=data as {tracks:object[];actors:object[]};
    t.actors?.forEach((a,i)=>positionsByKey.set(a,positions.get(raw.actors[i])!));
    t.tracks.forEach((k,i)=>positionsByKey.set(k,positions.get(raw.tracks[i])!));
    files.set(t.id,t);
  }
  return files;
}

export function lanes(t:Timeline,tick:number) {
  const end=t.duration||Math.max(80,...t.tracks.map(k=>k.tick+k.length));
  const x=(n:number)=>176+748*n/end;
  const height=110+t.tracks.length*44;
  const rows=t.tracks.map((k,i)=>{
    const at=k.tick+(k.marker?t.markers[k.marker]!:0),y=92+i*44;
    const color=at<=tick?'#ffb25c':'#68d5d1';
    return '<text x="28" y="'+(y+18)+'">'+k.kind+'</text><rect x="176" y="'+y+'" width="748" height="23" fill="#233344"/><rect x="'+x(at)+'" y="'+y+'" width="'+Math.max(5,x(Math.min(k.length,end-at))-176)+'" height="23" fill="'+color+'"/><text x="'+(x(at)-9)+'" y="'+(y+18)+'" text-anchor="end">'+at+'</text>';
  });
  return new Resvg('<svg xmlns="http://www.w3.org/2000/svg" width="960" height="'+height+'" font-family="Menlo" font-size="16" fill="#edf3f1"><rect width="100%" height="100%" fill="#101924"/><text x="28" y="46" font-size="24">'+t.id+'   /   '+tick+' T</text>'+rows.join('')+'<path d="M'+x(tick)+' 68V'+(height-16)+'" stroke="#fff" stroke-width="2"/></svg>').render().asPng();
}
