import { lstatSync, readdirSync } from 'node:fs';
import path from 'node:path';
import { z } from 'zod';
import { compileExpr, parse } from './expr.ts';
import type { Env, Shape } from './expr.ts';
import { definitions } from './gameplay.ts';
import { fail } from './source.ts';
import type { Where } from './source.ts';
import { evaluator } from './evaluate.ts';

const id=z.string().regex(/^[a-zA-Z_][\w.-]{0,47}$/);
const key=z.string().regex(/^[a-zA-Z_]\w{0,47}$/);
const text=z.string().max(512);
const scalar=z.union([text,z.number(),z.boolean()]);
const amount=z.union([z.number().positive(),z.string().startsWith('=')]);
const slot=z.int().min(0).max(53);
const item=z.strictObject({stack:z.string().min(1).max(4096),model:id.optional()});
const fields=z.record(key,text);
const source=z.discriminatedUnion('kind',[
  z.strictObject({kind:z.literal('count'),item:id,slot:slot.optional()}),
  z.strictObject({kind:z.enum(['player','global','session','event','custom']),key:id,default:scalar}),
  z.strictObject({kind:z.literal('input'),key:id,default:text,format:z.literal('label').optional()}),
  z.strictObject({kind:z.enum(['permission','placeholder','wardrobe.unlocked','wardrobe.slot']),key:text}),
  z.strictObject({kind:z.enum(['currency','formatted','free','day','minutes','timer','playing','round','grades','score'])}),
  z.strictObject({kind:z.literal('quest'),key:id,field:z.enum(['active','step','count','ready','completed'])})
]);
export const hudElements='health food armor air xp hotbar crosshair bossbar effects scoreboard chat subtitle player_list'.split(' ');
const base={if:text.optional()};
const action=z.discriminatedUnion('op',[
  z.strictObject({...base,op:z.literal('hud.vanilla'),hide:z.array(z.enum(hudElements)).max(13)}),
  z.strictObject({...base,op:z.enum(['wardrobe.unlock','wardrobe.equip','wardrobe.unequip']),id}),
  z.strictObject({...base,op:z.enum(['give','take']),item:id,amount:amount.default(1),slot:slot.optional(),name:text.optional()}),
  z.strictObject({...base,op:z.enum(['credit','debit']),amount,currency:z.enum(['points','playerpoints','builtin','vault','auto']).optional()}),
  z.strictObject({...base,op:z.literal('danmaku'),text:text.min(1).max(160),color:z.string().regex(/^#[a-fA-F0-9]{6}$/).default('#ffffff'),
    speed:z.int().min(20).max(320).default(90),lane:z.int().min(0).max(11).optional(),icon:z.string().regex(/^[\w/-]{1,96}$/).optional()}),
  z.strictObject({...base,op:z.literal('chat.card'),text:text.min(1).max(160),template:id,state:z.record(key,z.json())
    .refine(v=>Buffer.byteLength(JSON.stringify(v))<=8192,'卡片状态超过 8 KiB'),clickAction:id.optional()}),
  z.strictObject({...base,op:z.literal('mm.cast'),skill:id,target:z.enum(['self','target'])}),
  z.strictObject({...base,op:z.enum(['set','add']),target:key,value:scalar}),
  z.strictObject({...base,op:z.enum(['open','hud','hide','start','advance','accept','equip','mount','custom','removeWaypoint','timeline.play','timeline.stop']),id}),
  z.strictObject({...base,op:z.enum(['close','patch','unequip','dismount'])}),
  z.strictObject({...base,op:z.enum(['toast','caption']),screen:id,text}),
  z.strictObject({...base,op:z.enum(['sound','particle','console']),value:text.min(1)}),
  z.strictObject({...base,op:z.literal('waypoint'),id,title:text,x:z.number(),y:z.number(),z:z.number()}),
]);
const actions=z.array(action).max(64);
const weighted=z.strictObject({...base,op:z.literal('weighted'),choices:z.array(z.strictObject({
  weight:z.int().positive().max(1000000),actions:actions.min(1)
})).min(1).max(64)});
const chain=z.array(z.union([action,weighted])).max(64);
const point=z.tuple([z.number(),z.number(),z.number()]);
const quest=z.strictObject({
  id,repeatable:z.boolean().default(false),cooldown:z.int().nonnegative().default(0),hud:id.optional(),
  waypoint:z.strictObject({title:text,at:point}).optional(),
  steps:z.array(z.strictObject({on:z.enum(['deliver','kill','mob','region','block','entity','score','ui','custom']),
    id:id.optional(),mob:z.string().regex(/^mm:[a-zA-Z_][\w.-]{0,63}$/).optional(),count:z.int().positive().default(1),center:point.optional(),radius:z.number().positive().optional()}).refine(s=>s.mob!==undefined?s.id===undefined && s.on==='kill':s.id!==undefined,'需要目标 id 或击杀目标 mob')).min(1).max(64),
  rewards:chain
});
const grade=z.enum(['GOOD','PERFECT','MISS']);
const game=z.strictObject({
  mode:z.enum(['LINEAR','RING']).optional(),id,screen:id,key:z.string().regex(/^[A-Z0-9]$/),rounds:z.int().min(1).max(64),period:z.int().min(10).max(1200),
  easing:z.enum(['SMOOTH','LINEAR']).default('LINEAR'),
  zones:z.array(z.tuple([z.number().min(0).max(1),z.number().min(0).max(1),grade])).min(1).max(16),
  points:z.record(grade,z.int().min(0).max(1000000)),rewards:chain
});
const rule=z.strictObject({
  on:z.enum(['slot','ui','command','admin','open','kill','block','entity','model','custom','mob','score','round']),id,
  params:fields.default({}),when:text.optional(),checks:z.array(z.tuple([text,text])).max(32).default([]),
  actions:chain,message:text.default('')
});
const rules=z.strictObject({
  id,slots:z.record(z.string().regex(/^(?:[0-9]|[1-4][0-9]|5[0-3])$/),z.boolean()).default({}),
  items:z.record(id,item).default({}),sources:z.record(key,source).default({}),
  state:z.record(key,z.json()).default({}),
  rules:z.array(rule).max(256),quests:z.array(quest).max(32).default([]),games:z.array(game).max(32).default([])
});
export const defineRules=(data:z.input<typeof rules>)=>rules.parse(data);
export const defineQuest=(data:z.input<typeof quest>)=>quest.parse(data);
export const defineMinigame=(data:z.input<typeof game>)=>game.parse(data);
export const ruleGuide={entry:'src/rules/*.ts',syntax:'export default defineRules({...})。quests / games 支持 defineQuest / defineMinigame。on: model 的 id 匹配 interactTag。以 = 起始的值和条件使用 .tick 表达式。',schema:z.toJSONSchema(rules)};

function compile(root:string,file:string) {
  const positions=new Map<object,Map<string,Where>>();
  const data=definitions(root,file,positions).get('default');
  function at(parts:PropertyKey[]) {
    let obj:any=data,loc:Where={file,line:1,column:1};
    for (const part of parts) {
      loc=positions.get(obj)?.get(String(part))??loc;
      obj=obj?.[part];
    }
    return loc;
  }
  const result=rules.safeParse(data);
  if (!result.success) {
    const issue=result.error.issues[0];
    fail(at(issue.path),'RULE_SCHEMA',issue.path.join('.')+' '+issue.message);
  }
  const pack=result.data;
  const env:Env=new Map(),defaults=new Map<string,unknown>();
  const error=(p:PropertyKey[],reason:string):never=>fail(at(p),'RULE_SCHEMA',reason);
  for (const [k,s] of Object.entries(pack.sources)) {
    if (s.kind==='quest' && !pack.quests.some(q=>q.id===s.key)) error(['sources',k,'key'],'未知任务');
    if (s.kind==='count' && s.slot!==undefined && !Object.hasOwn(pack.slots,s.slot)) error(['sources',k,'slot'],'未声明槽位');
    if (s.kind==='count' && !Object.hasOwn(pack.items,s.item)) error(['sources',k,'item'],'未知物品 '+s.item);
    const value='default' in s?s.default:['playing','permission','wardrobe.unlocked'].includes(s.kind) ||
      s.kind==='quest' && !['count','step'].includes(s.field)?false:['wardrobe.slot','grades','day','timer','formatted','placeholder'].includes(s.kind)?'':0;
    defaults.set(k,value);
    env.set(k,typeof value as Shape);
  }
  function bindWardrobe(node:import('@babel/types').Node) {
    if (node.type==='CallExpression' && node.callee.type==='MemberExpression' && !node.callee.computed &&
        node.callee.object.type==='Identifier' && node.callee.object.name==='wardrobe' &&
        node.callee.property.type==='Identifier' && node.arguments.length===1 && node.arguments[0].type==='StringLiteral') {
      const method=node.callee.property.name;
      if (method!=='slot' && method!=='unlocked') return;
      const name=node.arguments[0].value;
      if (!id.safeParse(name).success) error(['sources'],'无效的衣柜标识');
      const key='_wardrobe'+env.size;
      if (env.has(key)) error(['sources'],'衣柜内部变量名冲突');
      pack.sources[key]={kind:method==='slot'?'wardrobe.slot':'wardrobe.unlocked',key:name};
      env.set(key,method==='slot'?'string':'boolean');
      defaults.set(key,method==='slot'?'':false);
      Object.assign(node,{type:'Identifier',name:key});
      return;
    }
    for (const child of Object.values(node)) {
      if (Array.isArray(child)) child.forEach(c=>{if(c?.type) bindWardrobe(c);});
      else if (child && typeof child==='object' && 'type' in child) bindWardrobe(child as import('@babel/types').Node);
    }
  }
  function expr(value:any,p:PropertyKey[],expected?:Shape) {
    const dynamic=typeof value==='string' && value.startsWith('=');
    const loc=at(p);
    const expression=dynamic?parse(value.slice(1),loc):undefined;
    if (expression) bindWardrobe(expression);
    const typed=expression?compileExpr(expression,env,loc):{ir:value,type:typeof value as Shape};
    if (expected && typed.type!==expected) error(p,'需要 '+expected);
    return {value:dynamic?{expr:typed.ir}:value,type:typed.type};
  }
  function state(v:any,p:PropertyKey[]):{value:any;type:Shape;preview:unknown} {
    if (v===null || p.length>12) return error(p,'无效状态');
    if (Array.isArray(v)) {
      if (!v.length || v.length>256) return error(p,'列表长度应为 1..256');
      const rows=v.map((r,i)=>state(r,[...p,i]));
      if (rows.some(r=>JSON.stringify(r.type)!==JSON.stringify(rows[0].type))) error(p,'列表结构不一致');
      return {value:rows.map(r=>r.value),type:{type:'list',item:rows[0].type},preview:rows.map(r=>r.preview)};
    }
    if (typeof v==='object') {
      const entries=Object.entries(v);
      if (!entries.length || entries.some(([k])=>k==='expr'||!key.safeParse(k).success)) return error(p,'无效对象字段');
      const children=entries.map(([k,r])=>[k,state(r,[...p,k])] as const);
      const pick=(field:'type'|'value'|'preview')=>Object.fromEntries(children.map(([k,r])=>[k,r[field]]));
      return {value:pick('value'),type:{type:'object',fields:pick('type')},preview:pick('preview')};
    }
    const r=expr(v,p);
    return {...r,preview:r.value?.expr!==undefined?evaluator(defaults)(r.value.expr):v};
  }
  const states:Record<string,Shape>=Object.create(null),preview:Record<string,unknown>=Object.create(null);
  for (const [k,v] of Object.entries(pack.state)) {
    const r=state(v,['state',k]);
    states[k]=r.type;
    pack.state[k]=r.value;
    preview[k]=r.preview;
  }
  function condition(s:string,p:PropertyKey[]) { return expr(s.startsWith('=')?s:'='+s,p,'boolean').value; }
  function steps(list:z.output<typeof chain>,path:PropertyKey[]) {
    list.forEach((a,i)=>{
      const p=[...path,i];
      if (a.if!==undefined) a.if=condition(a.if,[...p,'if']);
      if (a.op==='weighted') a.choices.forEach((c,n)=>steps(c.actions,[...p,'choices',n,'actions']));
      if (a.op==='start' && !pack.games.some(g=>g.id===a.id)) error([...p,'id'],'未知小游戏');
      if ((a.op==='accept'||a.op==='advance') && !pack.quests.some(q=>q.id===a.id)) error([...p,'id'],'未知任务');
      if ('slot' in a && a.slot!==undefined && !Object.hasOwn(pack.slots,a.slot)) error([...p,'slot'],'未声明槽位');
      if ('item' in a && !Object.hasOwn(pack.items,a.item)) error([...p,'item'],'未知物品 '+a.item);
      if ('amount' in a) a.amount=expr(a.amount,[...p,'amount'],'number').value;
      if ('target' in a && a.op!=='mm.cast') {
        if (!['player','session','global'].includes(pack.sources[a.target]?.kind)) error([...p,'target'],'变量不可写');
        if (a.op==='add' && env.get(a.target)!=='number') error([...p,'target'],'只能累加数字');
        a.value=expr(a.value,[...p,'value'],a.op==='add'?'number':env.get(a.target)).value;
      }
      if ('text' in a) a.text=expr(a.text,[...p,'text'],'string').value;
      if ('name' in a && a.name!==undefined) a.name=expr(a.name,[...p,'name'],'string').value;
      if (a.op==='console' && (a.value.startsWith('=') || /[\r\n]/.test(a.value))) error(p,'控制台指令必须是静态单行');
    });
  }
  pack.rules.forEach((r,i)=>{
    const p=['rules',i];
    if (r.on==='slot' && (!/^slot(0|[1-9]\d?)$/.test(r.id)||!Object.hasOwn(pack.slots,r.id.slice(4)))) error([...p,'id'],'需要已声明的 slotN');
    if (r.when!==undefined) r.when=condition(r.when,[...p,'when']);
    r.checks.forEach((pair,j)=>pair[0]=condition(pair[0],[...p,'checks',j,0]));
    steps(r.actions,[...p,'actions']);
    r.message=expr(r.message,[...p,'message'],'string').value;
  });
  pack.games.forEach((g,i)=>{
    if (pack.games.findIndex(other=>other.id===g.id || other.screen===g.screen)!==i) error(['games',i,'id'],'重复的小游戏或界面');
    g.zones.forEach(([a,b],j)=>{if (a>=b || j && g.zones[j-1][1]>a) error(['games',i,'zones',j],'判定区间重叠或为空');});
    steps(g.rewards,['games',i,'rewards']);
  });
  pack.quests.forEach((q,i)=>{
    if (pack.quests.findIndex(other=>other.id===q.id)!==i) error(['quests',i,'id'],'重复任务');
    q.steps.forEach((s,j)=>{if (s.on==='region' && (!s.radius||!s.center)) error(['quests',i,'steps',j],'区域需要中心和半径');});
    steps(q.rewards,['quests',i,'rewards']);
  });
  const contract={states,slots:pack.slots,actions:[...new Set(pack.rules.filter(r=>r.on==='ui').map(r=>r.id))]};
  return {file,pack,contract,preview,at};
}

export function compileRules(root:string,prior?:Map<string,ReturnType<typeof compile>>,dirty?:Set<string>) {
  const dir=path.join(root,'src/rules');
  const out=new Map<string,ReturnType<typeof compile>>();
  if (!lstatSync(dir,{throwIfNoEntry:false})) return out;
  if (!lstatSync(dir).isDirectory()) fail({file:'src/rules',line:1,column:1},'RULE_PATH','规则目录不能是链接');
  for (const name of readdirSync(dir).sort().filter(n=>n.endsWith('.ts'))) {
    const file='src/rules/'+name;
    const cached=prior && !dirty?.has(file)?[...prior.values()].find(r=>r.file===file):undefined;
    const r=cached??compile(root,file);
    if ([...out.keys()].some(id=>id.toLowerCase()===r.pack.id.toLowerCase())||out.size>=64) fail({file:r.file,line:1,column:1},'RULE_ID','重复或过多规则集');
    out.set(r.pack.id,r);
  }
  return out;
}
