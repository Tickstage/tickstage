import path from 'node:path';
import { execFileSync } from 'node:child_process';
import { z } from 'zod';
import { STUDIO_ROOT } from './backend.ts';
import { checkedBundle } from './content/integrity.ts';
import { projectReader } from './content/source.ts';
import { judgmentReport,paperJudgments,type Judgment } from './combat-replay.ts';
import { combatBudget } from './stage-budget.ts';
import { EXIT,readJson,realish,ToolError } from './util.ts';
import type { ToolDef } from './tools.ts';

const id=z.string().regex(/^[a-z][a-z0-9_.:-]{0,95}$/);
const tapeSchema=z.strictObject({
  seed:z.int(),ticks:z.int().min(1).max(72000),boss:id,weapons:z.record(id,z.string().max(64)),
  inputs:z.array(z.strictObject({tick:z.int().min(0),actor:id,op:z.enum(['press','release','hold','target','swap','dodge','interrupt','melee']),
    value:z.string().max(128).optional()})).max(4096),
});

export function replayTape(root:string,file:string,profile=false) {
  if (!/^tests\/[\w.-]+\.tape\.json$/.test(file)) throw new ToolError('tape_path',file,EXIT.INVALID);
  const tape=tapeSchema.parse(JSON.parse(projectReader(root)(file,{file:'.',line:1,column:1}).text));
  if (Object.keys(tape.weapons).length>16 || tape.inputs.some((v,i)=>v.tick>tape.ticks || i>0 && v.tick<tape.inputs[i-1].tick))
    throw new ToolError('tape_order','输入须按 tick 顺序排列且在时间范围内',EXIT.INVALID);
  const bundle=checkedBundle(root);
  const files=bundle.files.map(f=>f.path);
  const read=(f:string)=>readJson<Record<string,any>>(path.join(bundle.dir,f));
  const skills=files.filter(f=>f.startsWith('gameplay/skills/')).map(read);
  const {mobs}=read('gameplay/mobs/'+bundle.id+'.yml');
  const model='assets/blueprints/'+mobs[tape.boss].model.id+'.bbmodel';
  if (!files.includes(model)) throw new ToolError('tape_model',model,EXIT.INVALID);
  const markers:Record<string,Record<string,number>>=Object.create(null);
  for (const a of read(model).animations) {
    const map:Record<string,number>=Object.create(null);
    for (const k of a.animators?.effects?.keyframes??[]) for (const d of k.data_points??[])
      if (d.effect?.startsWith('tickstage:')) map[d.effect.slice(10)]=Math.round(k.time*20);
    markers[a.name]=map;
  }
  const jar=process.env.TICKSTAGE_SKILL_PREVIEW??path.resolve(STUDIO_ROOT,'../tickstage-skill/preview/target/skill-preview.jar');
  const result=JSON.parse(execFileSync(process.env.STUDIO_JAVA??'java',['-Xmx256m','-cp',jar,'dev.tickstage.skill.preview.CombatTape',...(profile?['--profile']:[])],
    {input:JSON.stringify({tape,mobs,skills,markers}),encoding:'utf8',timeout:30000,maxBuffer:16*1024*1024}));
  const events:Judgment[]=profile?result.events:result;
  const measured=profile?{p95Micros:result.p95Micros,maxMicros:result.maxMicros,samples:result.samples,
    limitP95Micros:50000,ok:result.p95Micros<=50000}:undefined;
  const players=Object.keys(tape.weapons);
  const allies=events.filter(e=>e.type==='summon_spawn' && mobs[e.value].faction==='player_ally').map(e=>e.actor);
  const report=judgmentReport(events,[...players,...allies]);
  const budget=combatBudget(bundle.dir,files,events,players.length+1);
  return {...report,budget,measured,seed:tape.seed,bundleSha256:bundle.bundleSha256,
    ok:budget.ok && measured?.ok!==false && report.stats.friendlyDamage===0};
}

export const COMBAT_TAPE:ToolDef={
  name:'combat_tape',title:'固定输入战斗回放',writes:'none',
  description:'校验已构建内容包，用 SkillSimulation 重放 tests/*.tape.json 并统计伤害、命中、预测撤回和时间轴预算。',
  inputSchema:{type:'object',additionalProperties:false,required:['project','tape'],properties:{project:{type:'string'},tape:{type:'string'},profile:{type:'boolean'},paperLog:{type:'string',maxLength:512000}}},
  handler(args,env) {
    const root=realish(path.resolve(env.cwd,args.project));
    const data=replayTape(root,args.tape,args.profile);
    if (args.paperLog) {
      const live=paperJudgments(args.paperLog);
      const bundle=checkedBundle(root);
      const players=new Set(live.events.filter(e=>e.type==='bar_switch').map(e=>e.actor));
      const budget=combatBudget(bundle.dir,bundle.files.map(f=>f.path),live.events,players.size+1);
      const ok=data.ok && live.stats.friendlyDamage===0 && budget.ok;
      return {exitCode:ok?EXIT.OK:EXIT.INVALID,data:{...data,ok,live:{...live,budget}}};
    }
    return {exitCode:data.ok?EXIT.OK:EXIT.INVALID,data};
  }
};
