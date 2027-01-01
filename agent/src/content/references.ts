import { lstatSync,existsSync,readFileSync } from 'node:fs';
import path from 'node:path';
import { definitions } from './gameplay.ts';
import { explicitClip,assetPosition, type compileTimelines } from './timeline.ts';
import type { compilePlayers } from './players.ts';
import type { compileRules } from './rules.ts';
import type { Diagnostic, Where } from './source.ts';
import { checkModelClip } from './models.ts';
import { where } from './players.ts';

export function stagingReferences(root:string,assets:string,players:ReturnType<typeof compilePlayers>,
  timelines:ReturnType<typeof compileTimelines>,diagnostics:Diagnostic[]) {
  const file=existsSync(path.join(root,'wardrobe.ts'))?'wardrobe.ts':'wardrobe.json';
  for (const entry of Object.values(players?.catalog?.catalog??{})) for (const name of [entry.equipTimeline,entry.unequipTimeline])
    if (name&&!timelines.has(name)) diagnostics.push({file,line:1,column:1,severity:'error',code:'WARDROBE_TIMELINE',message:'未知时间轴 '+name,symbol:name});
  const checked=new Set<string>();
  for (const t of timelines.values()) for (const a of t.actors??[]) {
    const base=path.join(root,assets,'blueprints',a.model);
    const ext=['.bbmodel','.geo.json','.glb','.gltf','.tmdl'].find(e=>lstatSync(base+e,{throwIfNoEntry:false})?.isFile());
    if ([path.join(root,assets),path.dirname(base)].some(d=>lstatSync(d,{throwIfNoEntry:false})?.isSymbolicLink())) {
      diagnostics.push({...assetPosition(a,'model'),severity:'error',code:'ACTOR_MODEL',message:'资源目录不能是链接'});
      continue;
    }
    if (!ext) diagnostics.push({...assetPosition(a,'model'),severity:'error',code:'ACTOR_MODEL',symbol:a.model,message:'未知角色模型 '+a.model});
    if (!ext) continue;
    const items=[a,...t.tracks.filter(k=>k.kind==='actor_anim'&&k.value===a.id)].filter(explicitClip);
    if (ext!=='.bbmodel') {
      for (const item of items) if (item.clip&&!checked.has(base+'/'+item.clip)) {
        try { checkModelClip(base+ext,item.clip); checked.add(base+'/'+item.clip); }
        catch { diagnostics.push({...assetPosition(item,'clip'),severity:'error',code:'ACTOR_CLIP',message:'无法验证角色动作 '+item.clip}); }
      }
      continue;
    }
    let model;
    try { model=JSON.parse(readFileSync(base+ext,'utf8')); }
    catch { diagnostics.push({...assetPosition(a,'model'),severity:'error',code:'ACTOR_MODEL',message:'无法读取模型 '+a.model}); continue; }
    for (const item of items) {
      if (item.clip&&(!Array.isArray(model?.animations)||!model.animations.some((c:Row)=>c?.name===item.clip)))
        diagnostics.push({...assetPosition(item,'clip'),severity:'error',code:'ACTOR_CLIP',symbol:item.clip,message:'未知角色动作 '+item.clip});
    }
  }
}

type Row=Record<string,any>;

export function references(root:string, config:{assets:string;gameplay?:string}, assets:Set<string>,
  players:ReturnType<typeof compilePlayers>, timelines:ReturnType<typeof compileTimelines>,
  rules:ReturnType<typeof compileRules>, screens:Set<string>, tooltips:Set<string>, diagnostics:Diagnostic[]) {
  function check(at:Where,code:string,symbol:string,ok:boolean) {
    if (!ok) diagnostics.push({...at,severity:'error',code,symbol,message:'引用无效 '+symbol});
  }
  for (const {at,pack} of rules.values()) {
    function visit(value:unknown,p:(string|number)[]) {
      if (!value || typeof value!=='object') return;
      const row=value as Row;
      if (row.op==='chat.card') {
        check(at([...p,'template']),'RULE_TOOLTIP',row.template,tooltips.has(row.template));
        if (row.clickAction) check(at([...p,'clickAction']),'RULE_COMMAND',row.clickAction,
          [...rules.values()].some(({pack})=>pack.rules.some(r=>r.on==='command' && r.id===row.clickAction)));
      }
      if (row.op==='danmaku' && row.icon) check(at([...p,'icon']),'RULE_ICON',row.icon,assets.has('textures/'+row.icon+'.png'));
      if (row.op==='timeline.play'||row.op==='timeline.stop')
        check(at([...p,'id']),'RULE_TIMELINE',row.id,timelines.has(row.id));
      if (['open','hud','hide'].includes(row.op)) check(at([...p,'id']),'RULE_SCREEN',row.id,screens.has(row.id));
      for (const key of ['hud','screen']) if (typeof row[key]==='string')
        check(at([...p,key]),'RULE_SCREEN',row[key],screens.has(row[key]));
      if (row.op==='start') check(at([...p,'id']),'RULE_GAME',row.id,pack.games.some(g=>g.id===row.id));
      if (row.op==='accept'||row.op==='advance')
        check(at([...p,'id']),'RULE_QUEST',row.id,pack.quests.some(q=>q.id===row.id));
      if (row.op==='wardrobe.unlock'||row.op==='wardrobe.equip'||row.kind==='wardrobe.unlocked') {
        const key=row.kind==='wardrobe.unlocked'?'key':'id';
        check(at([...p,key]),'WARDROBE_REFERENCE',row[key],Object.hasOwn(players?.catalog?.catalog??{},row[key]));
      }
      if (row.op==='wardrobe.unequip'||row.kind==='wardrobe.slot') {
        const key=row.kind==='wardrobe.slot'?'key':'id';
        check(at([...p,key]),'WARDROBE_CATEGORY',row[key],Object.hasOwn(players?.catalog?.slots??{},row[key]) ||
          Object.values(players?.catalog?.catalog??{}).some(item=>item.category===row[key]));
      }
      if (row.op==='equip'||row.op==='mount')
        check(at([...p,'id']),'RULE_PLAYER',row.id,Object.hasOwn((row.op==='equip'?players?.looks:players?.mounts)??{},row.id));
      for (const [k,child] of Object.entries(row)) visit(child,[...p,k]);
    }
    visit(pack,[]);
  }
  const models=new Map<string,Row>();
  function model(name:string) {
    const key='blueprints/'+name+'.bbmodel';
    if (!assets.has(key)) return;
    if (!models.has(name)) models.set(name,JSON.parse(readFileSync(path.join(root,config.assets,key),'utf8')));
    return models.get(name);
  }
  const socket=(m:Row,id:string)=>m.elements?.some((e:Row)=>e.type==='locator' && e.name===id);
  const clip=(m:Row,id:string)=>m.animations?.find((a:Row)=>a.name===id);
  for (const key of assets) if (key.endsWith('.motion.json')) {
    const name=key.slice('blueprints/'.length,-'.motion.json'.length);
    const m=model(name);
    if (!m) continue;
    const file=config.assets+'/'+key;
    const text=readFileSync(path.join(root,file),'utf8');
    const value=JSON.parse(text);
    const position=(...keys:(string|number)[])=>where({text,file,line:1,column:1},keys);
    const bones=new Map<string,string>();
    function walk(nodes:any[],parent='') {
      for (const n of nodes) if (typeof n==='object' && n) {
        bones.set(n.name,parent);
        walk(n.children??[],n.name);
      }
    }
    walk(m.outliner??[]);
    const motion=value as Row;
    for (const [state,layers] of Object.entries<Row[]>(motion.states??{})) {
      for (const [i,layer] of layers.entries()) {
        check(position('states',state,i,'clip'),'MODEL_CLIP',layer.clip,!!clip(m,layer.clip));
        if (layer.mask) check(position('states',state,i,'mask'),'MODEL_MASK',layer.mask,bones.has(layer.mask));
      }
    }
    for (const [i,spring] of (motion.springs??[]).entries())
      check(position('springs',i,'bone'),'MODEL_BONE',spring.bone,bones.has(spring.bone));
    for (const [i,e] of (motion.events??[]).entries()) {
      if (e.socket) check(position('events',i,'socket'),'MODEL_SOCKET',e.socket,socket(m,e.socket));
      if (e.clip) check(position('events',i,'clip'),'MODEL_CLIP',e.clip,!!clip(m,e.clip));
    }
    for (const [i,c] of (motion.ik??[]).entries()) {
      for (const [field,parent] of [['root',''],['mid','root'],['tip','mid']])
        check(position('ik',i,field),'IK_CHAIN',c[field],bones.has(c[field]) && (!parent || bones.get(c[field])===c[parent]));
    }
  }
  if (!config.gameplay) return;
  const locations=new Map<object,Map<string,Where>>();
  const packs=definitions(root,config.gameplay,locations,'project').get('packs') as Row|undefined;
  const at=(row:Row,k:string)=>locations.get(row)?.get(k)??{file:config.gameplay!,line:1,column:1};
  const skills=new Map<string,Row>(), mobs:Record<string,Row>=packs?.mobs??{};
  const factions=new Set(['neutral','player_ally','boss_enemy',...Object.values(mobs).map(m=>m.faction)]);
  function timeline(row:Row,key:string,m?:Row,animation?:Row) {
    if (!row?.[key]) return;
    const t=timelines.get(row[key]);
    check(at(row,key),'COMBAT_TIMELINE',row[key],!!t);
    if (!t || !m) return;
    for (const k of t.tracks) {
      if (k.socket) check(assetPosition(k,'socket'),'TIMELINE_SOCKET',k.socket,socket(m,k.socket));
      if (k.kind==='anim') check(assetPosition(k,'value'),'TIMELINE_CLIP',k.value,!!clip(m,k.value));
      if (animation && k.marker) {
        const events=animation.animators?.effects?.keyframes??[];
        const markers=events.filter((e:Row)=>e.data_points?.some((d:Row)=>d.effect==='tickstage:'+k.marker));
        check(assetPosition(k,'marker'),'COMBAT_MARKER',animation.name+'.'+k.marker,
          markers.length===1 && Math.round(markers[0].time*20)===t.markers[k.marker]);
      }
    }
  }
  for (const s of Object.values<Row>(packs?.skills??{})) {
    check(at(s,'id'),'DUPLICATE_SKILL',s.id,!skills.has(s.id));
    skills.set(s.id,s);
    timeline(s.cast,'timeline');
    for (const tier of s.charge?.tiers??[]) timeline(tier,'timeline');
    const ctx=s.context;
    if (!ctx) continue;
    if (ctx.weapon) check(at(ctx,'weapon'),'SKILL_WEAPON',ctx.weapon,Object.hasOwn(players?.weapons??{},ctx.weapon));
    if (ctx.boss) check(at(ctx,'boss'),'SKILL_BOSS',ctx.boss,!!mobs[ctx.boss]?.bossBar);
    if (ctx.phase) check(at(ctx,'phase'),'SKILL_PHASE',ctx.phase,mobs[ctx.boss]?.phases?.some((p:Row)=>p.id===ctx.phase));
    if (ctx.summon) check(at(ctx,'summon'),'ALLY_SUMMON',ctx.summon,mobs[ctx.summon]?.faction==='player_ally');
  }
  for (const mob of Object.values(mobs)) {
    const name=mob.model?.id;
    if (name) check(at(mob.model,'id'),'MOB_MODEL',name,['geo.json','bbmodel','glb','gltf','tmdl'].some(ext=>assets.has('blueprints/'+name+'.'+ext)));
    const m=name?model(name):undefined;
    if (m) for (const [key,id] of Object.entries<string>(mob.model.animations??{}))
      check(at(mob.model.animations,key),'MOB_CLIP',id,!!clip(m,id));
    const enemies=mob.awareness?.enemies??[];
    for (const [i,id] of enemies.entries()) check(at(enemies,String(i)),'MOB_FACTION',id,
      factions.has(id) && id!==mob.faction && (!['player_ally','boss_enemy'].includes(mob.faction) || id!=='neutral'));
    if (mob.faction==='player_ally' && mob.awareness?.players!==false)
      check(at(mob,'faction'),'MOB_FACTION',mob.faction,false);
    for (const phase of mob.phases??[]) {
      timeline(phase,'timeline',m);
      timeline(phase,'victoryTimeline',m);
      if (phase.summon) {
        const id=phase.summon.mob;
        check(at(phase.summon,'mob'),'MOB_SUMMON',id,!!mobs[id] && mobs[id].faction===mob.faction);
      }
      for (const ref of phase.skills??[]) {
        const s=skills.get(ref.id);
        check(at(ref,'id'),'PHASE_SKILL',ref.id,!!s);
        if (!s || !m) continue;
        const anim=s.cast?.animation;
        const action=anim?clip(m,anim):undefined;
        if (anim) check(at(s.cast,'animation'),'SKILL_CLIP',anim,!!action);
        if (action) {
          const keys=action.animators?.effects?.keyframes??[];
          const marks=s.release?.some((step:Row)=>step.projectile)?['release','end']:['release','hit','end'];
          let previous=0;
          for (const mark of marks) {
            const keysForMark=keys.filter((e:Row)=>e.data_points?.some((d:Row)=>d.effect==='tickstage:'+mark));
            const tick=Math.round(keysForMark[0]?.time*20);
            check(at(s.cast,'animation'),'CLIP_MARKER',anim+'.'+mark,keysForMark.length===1 &&
              (mark==='hit'?tick>=previous:tick>previous));
            previous=tick;
          }
        }
        if (s.cast?.timeline && timelines.has(s.cast.timeline)) timeline(s.cast,'timeline',m,action);
        function sockets(v:Row) {
          for (const [key,item] of Object.entries(v)) {
            if (['locator','socket'].includes(key) && typeof item==='string') check(at(v,key),'SKILL_SOCKET',item,socket(m!,item));
            if (item && typeof item==='object') sockets(item);
          }
        }
        sockets(s);
      }
    }
  }
}

export function stageReferences(timelines:ReturnType<typeof compileTimelines>,huds:Set<string>,
  rules:ReturnType<typeof compileRules>,props:import('./props.ts').Props,diagnostics:Diagnostic[]) {
  for (const t of timelines.values()) for (const k of t.tracks)
    if ((k.kind==='hud'||k.kind==='hud_hide') && !huds.has(k.value))
      diagnostics.push({...assetPosition(k,'value'),severity:'error',code:'TIMELINE_HUD',symbol:k.value,message:'找不到 HUD '+k.value});
  // External plugins can also supply interactable ModelHandles.
  const tags=new Set(props.map(p=>p.interactTag).filter(Boolean));
  for (const {pack,at} of rules.values()) pack.rules.forEach((r,i)=>{
    if (r.on==='model' && tags.size && !tags.has(r.id))
      diagnostics.push({...at(['rules',i,'id']),severity:'warning',code:'MODEL_TAG',symbol:r.id,message:'需外部模型提供 interactTag '+r.id});
  });
}
