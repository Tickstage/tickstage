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
  z.strictObject({kind:z.enum(['permission','placeholder']),key:text}),
  z.strictObject({kind:z.enum(['currency','formatted','free','mod','day','minutes','timer','playing','round','grades','score'])}),
  z.strictObject({kind:z.literal('quest'),key:id,field:z.enum(['active','step','count','ready','completed'])})
]);
const base={if:text.optional()};
const action=z.discriminatedUnion('op',[
  z.strictObject({...base,op:z.enum(['give','take']),item:id,amount:amount.default(1),slot:slot.optional(),name:text.optional()}),
  z.strictObject({...base,op:z.enum(['credit','debit']),amount}),
  z.strictObject({...base,op:z.enum(['set','add']),target:key,value:scalar}),
  z.strictObject({...base,op:z.enum(['open','hud','hide','start','advance','accept','equip','mount','custom','removeWaypoint','timeline.play','timeline.stop']),id}),
  z.strictObject({...base,op:z.enum(['close','patch','unequip','dismount'])}),
  z.strictObject({...base,op:z.enum(['toast','caption']),screen:id.optional(),text}),
  z.strictObject({...base,op:z.enum(['sound','particle','console']),value:text.min(1)}),
  z.strictObject({...base,op:z.literal('waypoint'),id,title:text,x:z.number(),y:z.number(),z:z.number()}),
]);
const actions=z.array(action).max(64);
const weighted=z.strictObject({...base,op:z.literal('weighted'),choices:z.array(z.strictObject({
  weight:z.int().positive().max(1000000),actions:actions.min(1)
})).min(1).max(64)});
const chain=z.array(z.union([action,weighted])).max(64);
const fallback=z.strictObject({kind:z.enum(['chat','actionbar','title','bossbar']),text,
  options:z.array(z.strictObject({label:text,action:id,params:fields.default({})})).max(64).default([])});
const point=z.tuple([z.number(),z.number(),z.number()]);
const quest=z.strictObject({
  id,repeatable:z.boolean().default(false),cooldown:z.int().nonnegative().default(0),hud:id.optional(),
  waypoint:z.strictObject({title:text,at:point}).optional(),fallback,
  steps:z.array(z.strictObject({on:z.enum(['deliver','kill','mob','region','block','entity','score','ui','custom']),
    id,count:z.int().positive().default(1),center:point.optional(),radius:z.number().positive().optional()})).min(1).max(64),
  rewards:chain
});
const grade=z.enum(['GOOD','PERFECT','MISS']);
const game=z.strictObject({
  id,screen:id,key:z.string().regex(/^[A-Z0-9]$/),rounds:z.int().min(1).max(64),period:z.int().min(10).max(1200),
  easing:z.enum(['SMOOTH','LINEAR']).default('LINEAR'),fallback,
  zones:z.array(z.tuple([z.number().min(0).max(1),z.number().min(0).max(1),grade])).min(1).max(16),
  points:z.record(grade,z.int().min(0).max(1000000)),rewards:chain
});
const rule=z.strictObject({
  on:z.enum(['ui','command','admin','open','kill','block','entity','custom','mob','score','round']),id,
  params:fields.default({}),when:text.optional(),checks:z.array(z.tuple([text,text])).max(32).default([]),
  actions:chain,message:text.default('')
});
const rules=z.strictObject({
  id,slots:z.record(z.string().regex(/^(?:[0-9]|[1-4][0-9]|5[0-3])$/),z.boolean()).default({}),
  items:z.record(id,item).default({}),sources:z.record(key,source).default({}),
  state:z.record(key,z.json()).default({}),fallbacks:z.record(id,fallback).default({}),
  rules:z.array(rule).max(256),quests:z.array(quest).max(32).default([]),games:z.array(game).max(32).default([])
});
export const defineRules=(data:z.input<typeof rules>)=>rules.parse(data);
export const defineQuest=(data:z.input<typeof quest>)=>quest.parse(data);
export const defineMinigame=(data:z.input<typeof game>)=>game.parse(data);
export const ruleGuide={entry:'src/rules/*.ts',syntax:'export default defineRules({...})。quests / games 支持 defineQuest / defineMinigame。以 = 起始的值和条件使用 .tick 表达式。',schema:z.toJSONSchema(rules)};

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
    const value='default' in s?s.default:['mod','playing','permission'].includes(s.kind) ||
      s.kind==='quest' && !['count','step'].includes(s.field)?false:['grades','day','timer','formatted','placeholder'].includes(s.kind)?'':0;
    defaults.set(k,value);
    env.set(k,typeof value as Shape);
  }
  function expr(value:any,p:PropertyKey[],expected?:Shape) {
    const dynamic=typeof value==='string' && value.startsWith('=');
    const loc=at(p);
    const typed=dynamic?compileExpr(parse(value.slice(1),loc),env,loc):{ir:value,type:typeof value as Shape};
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
      if ('target' in a) {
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
    if (r.when!==undefined) r.when=condition(r.when,[...p,'when']);
    r.checks.forEach((pair,j)=>pair[0]=condition(pair[0],[...p,'checks',j,0]));
    steps(r.actions,[...p,'actions']);
    r.message=expr(r.message,[...p,'message'],'string').value;
  });
  pack.games.forEach((g,i)=>{
    if (pack.games.findIndex(other=>other.id===g.id || other.screen===g.screen)!==i) error(['games',i,'id'],'重复的小游戏或界面');
    if (g.fallback.kind!=='bossbar') error(['games',i,'fallback','kind'],'小游戏使用 bossbar');
    g.zones.forEach(([a,b],j)=>{if (a>=b || j && g.zones[j-1][1]>a) error(['games',i,'zones',j],'判定区间重叠或为空');});
    steps(g.rewards,['games',i,'rewards']);
  });
  pack.quests.forEach((q,i)=>{
    if (pack.quests.findIndex(other=>other.id===q.id)!==i) error(['quests',i,'id'],'重复任务');
    q.steps.forEach((s,j)=>{if (s.on==='region' && (!s.radius||!s.center)) error(['quests',i,'steps',j],'区域需要中心和半径');});
    steps(q.rewards,['quests',i,'rewards']);
  });
  for (const [id,f] of Object.entries(pack.fallbacks))
    f.text=expr(f.text,['fallbacks',id,'text'],'string').value;
  const contract={states,slots:pack.slots,actions:[...new Set(pack.rules.filter(r=>r.on==='ui').map(r=>r.id))]};
  return {file,pack,contract,preview,at};
}

export function compileRules(root:string) {
  const dir=path.join(root,'src/rules');
  const out=new Map<string,ReturnType<typeof compile>>();
  if (!lstatSync(dir,{throwIfNoEntry:false})) return out;
  if (!lstatSync(dir).isDirectory()) fail({file:'src/rules',line:1,column:1},'RULE_PATH','规则目录不能是链接');
  for (const name of readdirSync(dir).sort().filter(n=>n.endsWith('.ts'))) {
    const r=compile(root,'src/rules/'+name);
    if ([...out.keys()].some(id=>id.toLowerCase()===r.pack.id.toLowerCase())||out.size>=64) fail({file:r.file,line:1,column:1},'RULE_ID','重复或过多规则集');
    out.set(r.pack.id,r);
  }
  return out;
}
