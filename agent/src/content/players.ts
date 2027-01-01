import { definitions } from './gameplay.ts';
import { parseExpression } from '@babel/parser';
import { z } from 'zod';
import { existsSync } from 'node:fs';
import path from 'node:path';
import { fail, projectReader } from './source.ts';
import type { Source } from './source.ts';

const id=z.string().regex(/^[a-z0-9_][a-z0-9_.-]{0,63}$/);
const material=z.string().regex(/^[a-z0-9_]+$/);
const offset=z.number().min(-16).max(16), angle=z.number().min(-360).max(360),scale=z.number().min(.001).max(16);
const time=z.int().min(0).max(1200);
const key=z.strictObject({tick:time,ease:z.enum(['linear','smooth','step']).default('smooth'),
  pose:z.tuple([offset,offset,offset,angle,angle,angle,z.number().min(-100).max(100)])});
const track=z.strictObject({layers:z.array(z.array(key).min(2).max(128)).min(1).max(8),
  events:z.array(z.strictObject({tick:time,name:id})).max(64).default([])}).superRefine((v,ctx)=>{
  v.layers.forEach((layer,i)=>layer.forEach(({tick},j)=>{
    if (j?tick<=layer[j-1].tick:tick!==0) ctx.addIssue({code:'custom',path:['layers',i,j,'tick'],message:'首帧从 0 开始，时间必须递增'});
  }));
  const end=Math.max(...v.layers.map(l=>l.at(-1)!.tick));
  v.events.forEach((e,i)=>{if (e.tick>end) ctx.addIssue({code:'custom',path:['events',i,'tick'],message:'事件超出动作时长'});});
});
const actions=z.strictObject({idle:track,swing:track,charge:track,aim:track,recoil:track,inspect:track,equip:track,unequip:track});
const transform=z.strictObject({x:offset,y:offset,z:offset,pitch:angle,yaw:angle,roll:angle,scale});
const weapon=z.strictObject({material,modelId:id,idleClip:id.or(z.literal('')),scale,firstPerson:transform,thirdPerson:transform,
  gui:transform,ground:transform,animation:z.string().regex(/^anim\/[\w.-]+\.anim\.json$/)});
const part=z.strictObject({id,priority:z.int(),conflicts:z.array(id).max(32).default([]),
  armor:z.enum(['NONE','HEAD','CHEST','LEGS','FEET']).default('NONE'),
  spec:z.strictObject({slot:z.enum(['HEAD','TORSO','BACK','FULL_BODY','LEFT_ARM','RIGHT_ARM','LEFT_LEG','RIGHT_LEG']),
    modelId:id,idleClip:id.or(z.literal('')).default(''),offsetX:offset.default(0),offsetY:offset.default(0),offsetZ:offset.default(0),
    rotX:angle.default(0),rotY:angle.default(0),rotZ:angle.default(0),scale:scale.default(1)})});
const look=z.strictObject({avatar:id.or(z.literal('')).default(''),parts:z.array(part).max(32),
  equipment:z.strictObject({HAND:id.optional(),OFF_HAND:id.optional(),HEAD:material.optional(),CHEST:material.optional(),
    LEGS:material.optional(),FEET:material.optional()}),
  attack:z.strictObject({preset:z.enum(['SLASH_RIGHT','SLASH_LEFT','THRUST','CAST_CHANNEL','BLOCK_GUARD','SPIN_WHIRLWIND']),
    durationTicks:time.min(1),blendTicks:time,speed:z.number().min(.01).max(16),upperBodyOnly:z.boolean()})
    .refine(v=>v.blendTicks<=v.durationTicks).optional()});
const extra=z.strictObject({materials:z.array(material).default([]),models:z.array(id).default([]),
  tags:z.array(z.string().regex(/^[a-z0-9_.-]+:[a-z0-9_./-]+$/)).default([]),part:part.optional()})
  .refine(s=>s.materials.length+s.models.length+s.tags.length>0);
const entry=z.strictObject({category:id,equipTimeline:id.optional(),unequipTimeline:id.optional(),unlocked:z.boolean().default(false),preview:id,
  part:part.optional(),look:id.optional(),weapon:id.optional()}).refine(e=>e.part||e.look||e.weapon);
const wardrobe=z.strictObject({slots:z.record(id,extra),catalog:z.record(id,entry)});
export const defineWardrobe=(data:z.input<typeof wardrobe>)=>wardrobe.parse(data);
const players=z.strictObject({looks:z.record(id,look),weapons:z.record(id,z.string().regex(/^weapons\/[\w.-]+\.json$/)),
  mounts:z.record(id,z.strictObject({model:id,seat:id,clip:id.or(z.literal(''))}))});
export const playerSchemas={wardrobe:z.toJSONSchema(wardrobe),players:z.toJSONSchema(players),weapon:z.toJSONSchema(weapon),actions:z.toJSONSchema(actions)};

export function where(src:Source,keys:PropertyKey[]) {
  let node:import('@babel/types').Node=parseExpression(src.text);
  for (const k of keys) {
    const next:import('@babel/types').Node|undefined=node.type==='ObjectExpression'?node.properties.find(p=>p.type==='ObjectProperty' && p.key.type==='StringLiteral' && p.key.value===k):undefined;
    if (next?.type==='ObjectProperty') node=next.value;
    else if (node.type==='ArrayExpression' && typeof k==='number') {
      const element:import('@babel/types').Node|null=node.elements[k];
      if (!element || element.type==='SpreadElement') break;
      node=element;
    } else break;
  }
  return {file:src.file,line:node.loc!.start.line,column:node.loc!.start.column+1};
}

export function compilePlayers(root:string,assets='assets') {
  const file='players/loadouts.json';
  const script=existsSync(path.join(root,'wardrobe.ts'));
  const catalogFile=script?'wardrobe.ts':'wardrobe.json';
  if (script && existsSync(path.join(root,'wardrobe.json')))
    fail({file:catalogFile,line:1,column:1},'WARDROBE_DUPLICATE','衣柜配置只能选择一个入口');
  const hasPlayers=existsSync(path.join(root,file));
  if (!hasPlayers && !existsSync(path.join(root,catalogFile))) return;
  const read=projectReader(root);
  const source=(file:string)=>read(file,{file:'tickstage.content.json',line:1,column:1});
  function parse<T>(src:Source,schema:z.ZodType<T>):T {
    let data:unknown;
    try { data=JSON.parse(src.text); }
    catch (e) {
      const line=Number(String(e).match(/line (\d+)/)?.[1]??1);
      fail({...src,line},'PLAYER_JSON',String(e));
    }
    const result=schema.safeParse(data);
    if (result.success) return result.data;
    const issue=result.error.issues[0];
    fail(where(src,issue.path),'PLAYER_SCHEMA',issue.path.join('.')+' '+issue.message);
  }
  const input=hasPlayers?source(file):{file,line:1,column:1,text:'{"looks":{},"weapons":{},"mounts":{}}'};
  const config=parse(input,players);
  function model(src:Source,keys:PropertyKey[],name:string,clip='',seat='') {
    const base=assets+'/blueprints/'+name;
    const ext=['.geo.json','.bbmodel','.glb','.gltf','.tmdl'].find(e=>existsSync(path.join(root,base+e)));
    if (!ext) fail(where(src,seat?[...keys.slice(0,-1),'model']:keys),'PLAYER_MODEL','找不到模型 '+name,undefined,name);
    if (ext==='.bbmodel' && (clip || seat)) {
      const data=parse(source(base+ext),z.object({animations:z.array(z.object({name:z.string()})).optional(),
        elements:z.array(z.object({type:z.string().optional(),name:z.string().optional()}))}));
      if (clip && !data.animations?.some(a=>a.name===clip)) fail(where(src,[...keys.slice(0,-1),seat?'clip':'idleClip']),'PLAYER_CLIP','找不到动作 '+clip,undefined,clip);
      if (seat && !data.elements.some(e=>e.type==='locator' && e.name===seat)) fail(where(src,keys),'PLAYER_SEAT','找不到座位 '+seat,undefined,seat);
    }
  }
  const weapons=Object.fromEntries(Object.entries(config.weapons).map(([itemId,file])=>{
    const src=source(file);
    const {animation,material,...spec}=parse(src,weapon);
    model(src,['modelId'],spec.modelId,spec.idleClip);
    const motion={itemId,actions:parse(source(animation),actions)};
    if (Buffer.byteLength(JSON.stringify(motion))>48000) fail(where(src,['animation']),'PLAYER_LIMIT','动作数据超过 48 KB');
    return [itemId,{material,spec:{itemId,...spec},motion}];
  }));
  for (const [name,v] of Object.entries(config.looks)) {
    const at=['looks',name];
    if (v.avatar) {
      model(input,[...at,'avatar'],v.avatar);
      const graph=assets+'/blueprints/'+v.avatar+'.motion.json';
      if (!existsSync(path.join(root,graph)) && !existsSync(path.join(root,assets+'/blueprints/'+v.avatar+'.tmdl')))
        fail(where(input,[...at,'avatar']),'PLAYER_GRAPH','化身需要状态机 '+graph);
    }
    for (const hand of ['HAND','OFF_HAND'] as const) {
      const weapon=v.equipment[hand];
      if (weapon && !Object.hasOwn(weapons,weapon)) fail(where(input,[...at,'equipment',hand]),'PLAYER_HAND','未知武器 '+weapon,undefined,weapon);
    }
    const ids=new Set(v.parts.map(p=>p.id));
    v.parts.forEach((p,i)=>{
      const keys=[...at,'parts',i];
      if (v.parts.findIndex(q=>q.id===p.id)!==i || p.conflicts.some(c=>!ids.has(c)||c===p.id))
        fail(where(input,keys),'PLAYER_PART','部件重复或冲突引用无效');
      model(input,[...keys,'spec','modelId'],p.spec.modelId,p.spec.idleClip);
    });
  }
  for (const [name,m] of Object.entries(config.mounts)) model(input,['mounts',name,'seat'],m.model,m.clip,m.seat);
  if (!existsSync(path.join(root,catalogFile))) return {...config,weapons,catalog:undefined};
  const src=source(catalogFile);
  if (script) src.text=JSON.stringify(definitions(root,catalogFile,new Map(),'defineWardrobe').get('default')??null);
  const catalog=parse(src,wardrobe);
  for (const [group,items] of Object.entries(catalog)) for (const [name,item] of Object.entries(items)) {
    if (item.part) model(src,[group,name,'part','spec','modelId'],item.part.spec.modelId,item.part.spec.idleClip);
    if ('preview' in item) {
      model(src,[group,name,'preview'],item.preview);
      if (item.look && !Object.hasOwn(config.looks,item.look) || item.weapon && !Object.hasOwn(weapons,item.weapon))
        fail(where(src,[group,name]),'WARDROBE_REFERENCE','未知外观或武器');
    }
  }
  return {...config,weapons,catalog};
}
