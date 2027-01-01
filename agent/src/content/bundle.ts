import { textures } from './textures.ts';
import { clips } from "./clips.ts";
import { checkShaders } from './shader.ts';
import { propsSchema,type Props } from './props.ts';
import { compileTimelines,timelineSchema,assetPosition } from './timeline.ts';
import { portal,type compilePortals } from './portals.ts';
import { stagingReferences,references } from './references.ts';
import { ruleGuide } from './rules.ts';
import type { compileRules } from './rules.ts';
import { compilePlayers, playerSchemas } from './players.ts';
import { compileModels, modelIcons } from './models.ts';
import { sprites } from "./sprites.ts";
import { writeFileSync,copyFileSync, existsSync, mkdtempSync, renameSync, rmSync } from 'node:fs';
import path from 'node:path';
import { themes } from './themes/index.ts';
import { z } from 'zod';
import { directory, digest, requireStage, tree } from '../revisions.ts';
import { EXIT, ensureDir, fileSha256, readJson, writeJson } from '../util.ts';
import { spec } from './test-schema.ts';
import { gameplay } from './gameplay.ts';
import { CompileError, projectReader } from './source.ts';
import type { Diagnostic, Where } from './source.ts';
import type { Art } from './art.ts';
import type { Compilation } from './compiler.ts';
import type { Screen } from './screen-contract.ts';

import { projectId } from './integrity.ts';
export { projectId };
const manifest=z.strictObject({
  theme:z.enum(themes).optional(),
  version:z.literal(1), id:projectId, namespace:z.string().regex(/^[a-z0-9_]{2,32}$/),
  content:z.array(z.string().min(1)).max(128),assets:z.string().regex(/^[\w-]+$/).default('assets'),
  gameplay:z.string().regex(/^src\/.+\.ts$/).optional(),
  dynamicAssets:z.record(z.string(),z.array(z.string().min(1)).min(1)).default({}),
  tests:z.array(z.string().regex(/^tests\/.+\.test\.json$/)).default([]),
});
export const bundleGuide={
  props:{entry:'src/props.ts (defineProps) 或 props.json',schema:z.toJSONSchema(propsSchema,{io:'input'})},
  portals:{entry:'portals/*.json',schema:z.toJSONSchema(portal)},
  timelines:{entry:'src/timelines/*.ts',schema:z.toJSONSchema(timelineSchema,{io:'input'})},
  rules:ruleGuide,
  players:{entry:'players/loadouts.json',...playerSchemas},manifest:'tickstage.content.json', schema:z.toJSONSchema(manifest),
  example:'examples/content/expedition',
  assets:'blueprints/*.{bbmodel,glb,gltf,tmdl}、*.motion.json、art/model-icons.json、textures/**/*.png、particles/**/*.particle.json、sounds/*.ogg。引用省略扩展名。动态绑定须在 dynamicAssets 中按 屏幕id.节点id 列出全部候选。effects.play 使用 bedrock:粒子名、burst 或贴图名。',
  gameplay:'可选 src/main.ts。仅解析相对 TS 导入、常量、静态对象、数组、字段访问及默认 project 声明。使用现有 studio-combat 后端。可另导出 packs = {skills:{名称:技能定义},mobs:{名称:怪物定义}}，生成 JSON 兼容 YAML。',
  deployment:'只部署已校验的内容、资源和独立技能、怪物文件。已有同名文件及手工改动会中止部署。MCP 的 server 与 mctProject 须在宿主授权根目录内。',
  commands:['content_bundle --project examples/content/expedition','content_deploy --project examples/content/expedition --server <Paper目录> --dry-run',
    'content_deploy --project examples/content/expedition --server <Paper目录> --mct-project <隔离测试目录>'],
};

type Compiled=Compilation & {screen:Screen;entry:string};
type Compile=(root:string,patterns:string[],assets:string)=>{portals:ReturnType<typeof compilePortals>;props:Props;compiled:Compiled[];diagnostics:Diagnostic[];art:Art[];rules:ReturnType<typeof compileRules>;timelines:ReturnType<typeof compileTimelines>};
const suffix={shaders:'.fsh',textures:'.png',blueprints:'.bbmodel',particles:'.particle.json',sounds:'.ogg'};
export const assetPath=/^(?:shaders\/[A-Za-z_][\w.-]{0,47}\.fsh|blueprints\/(?:[\w.-]+\.(?:bbmodel|glb|gltf|tmdl|geo\.json|animation\.json|motion\.json)|(?:[\w.-]+\/){0,7}[\w.-]+\.(?:png|jpe?g|bin))|(?:sounds|music)\/[\w.-]+\.ogg|particles\/(?:[\w-][\w.-]*\/){0,7}[\w.-]+\.particle\.json|textures\/(?:[\w-][\w.-]*\/){0,7}[\w.-]+\.png)$/;

function capabilities(tests:boolean,shaders:boolean,timelines:ReturnType<typeof compileTimelines>) {
  const post=shaders || [...timelines.values()].some(t=>t.tracks.some(k=>k.kind==='post'));
  return {protocolVersion:2,optionalMask:post?1:0,testMask:tests?2:0,
    flags:{POST_PROCESS:1,UI_INSPECTOR:2}};
}

export function bundle(root:string,compile:Compile,validateOnly=false) {
  const file='tickstage.content.json';
  const start={file,line:1,column:1};
  const invalid=(diagnostics:Diagnostic[])=>({exitCode:EXIT.INVALID,data:{ok:false,status:'invalid',diagnostics}});
  try {
    const read=projectReader(root);
    const config=manifest.parse(JSON.parse(read(file,start).text));
    const {compiled,diagnostics,art,rules,timelines,props,portals}=compile(root,config.content,config.assets);
    if (diagnostics.some(d=>d.severity==='error')) return invalid(diagnostics);
    const source=path.join(root,config.assets);
    const raw=existsSync(source)?Object.keys(tree(source)).filter(k=>!(config.assets==='assets' && /^art\/(?:art\.json|model-icons\.json|[\w.-]+\.svg)$/.test(k))):[];
    const icons=modelIcons(root,config.assets);
    const outputs=[...art,...icons].map(a=>'textures/'+a.id+'.png');
    for (const key of raw) requireStage(!outputs.includes(key.toLowerCase()),'asset_collision','重复纹理 '+key);
    const sheets=sprites(source,raw);
    clips(root,config.assets,raw,sheets,!validateOnly);
    const assets=[...raw.filter(k=>!sheets.inputs.has(k)),...sheets.generated.keys(),...outputs].sort();
    const available=new Set(assets);
    for (const key of assets) requireStage(assetPath.test(key),'asset_path','不支持的资源路径 '+key);
    checkShaders(root,config.assets);
    const missing=(at:Where,key:string)=>{
      if (key.endsWith('.bbmodel') && ['.geo.json','.glb','.gltf','.tmdl'].some(ext=>available.has(key.slice(0,-8)+ext))) return;
      if (!available.has(key)) diagnostics.push({...at,code:'MISSING_ASSET',symbol:key,severity:'error',message:'缺少资源 '+config.assets+'/'+key});
    };
    for (const t of timelines.values()) for (const key of t.tracks) {
      const at=assetPosition(key,'value');
      if (key.kind==='model_shader') missing(at,'shaders/'+key.value+'.fsh');
      if (key.kind==='sfx') missing(at,'sounds/'+key.value+'.ogg');
      if (key.kind==='music') for (const field of ['value','intro','outro'] as const) if (key[field]) missing(assetPosition(key,field),'music/'+key[field]+'.ogg');
      if (key.kind==='bedrock') missing(at,'particles/'+key.value+'.particle.json');
    }
    for (const c of compiled) for (const ref of c.assets??[]) {
      const {kind,id,...at}=ref;
      const key=c.screen.id+'.'+at.node;
      const ids=id!==undefined?[id]:config.dynamicAssets[key];
      if (!ids) diagnostics.push({...at,code:'DYNAMIC_ASSET',severity:'error',message:'请在 dynamicAssets 中列出 '+key+' 的候选资源'});
      for (const name of ids??[]) {
        if (kind==='sounds' && name.startsWith('minecraft:') || kind==='particles' && name==='burst') continue;
        if (kind==='particles' && !name.includes(':') && available.has('particles/'+name+suffix.particles)) {
          if (available.has('textures/'+name+suffix.textures))
            diagnostics.push({...at,code:'AMBIGUOUS_ASSET',severity:'error',message:'同名贴图与粒子，请使用 bedrock:'+name});
          for (const chain of Object.values(c.screen.reactive?.actionChains??{}))
            for (const step of Object.values(chain).flat())
              if (step.kind==='particles' && step.value===name) step.value='bedrock:'+name;
          continue;
        }
        const type=kind==='particles' && !name.startsWith('bedrock:')?'textures':kind;
        missing(at,type+'/'+(kind==='particles'?name.replace(/^bedrock:/,''):name)+suffix[type]);
      }
    }
    if (diagnostics.some(d=>d.severity==='error')) return invalid(diagnostics);
    const byId=new Map(compiled.map(c=>[c.screen.id,c.screen] as const));
    for (const c of compiled) for (const n of c.screen.reactive?.nodes??[]) {
      if (n.confirmHost && !byId.get(n.confirmHost)?.anchor || n.handoff && byId.get(n.handoff)?.host?.kind!=='OVERLAY')
        diagnostics.push({...(c.sourceMap?.[n.id]??start),code:'UI_MOTION',severity:'error',message:'目标 HUD 或 Overlay 不存在'});
    }
    const players=compilePlayers(root,config.assets);
    for (const c of compiled) for (const slot of c.screen.slots) if (slot.wardrobe && !Object.hasOwn(players?.catalog?.slots??{},slot.wardrobe))
      diagnostics.push({...(c.sourceMap?.[slot.id]??start),code:'WARDROBE_SLOT',severity:'error',message:'未知衣柜槽 '+slot.wardrobe});
    stagingReferences(root,config.assets,players,timelines,diagnostics);
    references(root,config,available,players,timelines,rules,new Set(compiled.map(c=>c.screen.id)),
      new Set(compiled.filter(c=>c.screen.matchRarity).map(c=>c.screen.id)),diagnostics);
    if (diagnostics.length && diagnostics.some(d=>d.severity==='error')) return invalid(diagnostics);
    art.push(...compileModels(root,!validateOnly,config.assets,icons,sheets.generated));
    if (validateOnly) return {exitCode:EXIT.OK,data:{ok:true,status:'validated'}};

    const resolver=textures(source,art);
    const dist=directory(root,'dist');
    const scratch=mkdtempSync(path.join(dist,'.compile-'));
    try {
      const dir=directory(scratch,'bundle');
      for (const p of portals.values()) writeJson(path.join(dir,'portals',config.id+'.'+p.id+'.json'),p);
      for (const t of timelines.values()) writeJson(path.join(dir,'timelines',config.id+'.'+t.id+'.timeline.json'),t);
      for (const {pack} of rules.values()) writeJson(path.join(dir,'rules',config.id+'.'+pack.id+'.json'),pack);
      if (props.length) writeJson(path.join(dir,'content',config.id+'.props.json'),props);
      if (players) writeJson(path.join(dir,'content',config.id+'.players.json'),players);
      for (const {screen,sourceMap} of compiled) {
        const name=screen.id+'.'+(screen.anchor?'hud':screen.matchRarity?'tooltip':'screen')+'.json';
        const dest=path.join(dir,'content',name);
        writeJson(dest,screen);
        writeJson(path.join(dir,'sourcemaps',name+'.map.json'),{sha256:fileSha256(dest),nodes:sourceMap});
      }
      for (const key of assets) {
        const dest=path.join(dir,'assets',key);
        ensureDir(path.dirname(dest));
        const sheet=sheets.generated.get(key);
        if (sheet) { writeFileSync(dest,sheet); continue; }
        if (key.startsWith('textures/') && key.endsWith('.png'))
          resolver.copy(key.slice(9,-4),dest,start);
        else copyFileSync(path.join(source,key),dest);
      }
      for (const test of config.tests) {
        const src=read(test,start);
        requireStage(src.file.startsWith('tests/'),'test_path','测试必须位于 tests/ 目录');
        try { writeJson(path.join(dir,src.file),spec.parse(JSON.parse(src.text))); }
        catch (e) {
          if (!(e instanceof SyntaxError || e instanceof z.ZodError)) throw e;
          return invalid([{...start,file:src.file,code:'TEST_SCHEMA',severity:'error',message:e.message}]);
        }
      }
      const game=config.gameplay?gameplay(root,dir,config,config.gameplay):undefined;
      for (const model of game?.models??[]) missing({...start,file:config.gameplay!},'blueprints/'+model+'.bbmodel');
      if (diagnostics.some(d=>d.severity==='error')) return invalid(diagnostics);
      writeJson(path.join(dir,'capabilities.json'),capabilities(!!config.tests.length,assets.some(k=>k.startsWith('shaders/')),timelines));
      const hashes=tree(dir);
      const files=Object.keys(hashes).sort().map(path=>({path,sha256:hashes[path]}));
      const info={version:1,id:config.id,namespace:config.namespace,files};
      const bundleSha256=digest(info);
      writeJson(path.join(dir,'bundle-manifest.json'),{...info,bundleSha256});
      const dest=path.join(dist,'bundle'),previous=path.join(scratch,'previous');
      if (existsSync(dest)) {
        const old=tree(dest);
        requireStage(!!old['bundle-manifest.json'] && readJson<typeof info>(path.join(dest,'bundle-manifest.json')).id===config.id,
          'bundle_conflict','拒绝替换未知 dist/bundle');
        renameSync(dest,previous);
      }
      try { renameSync(dir,dest); }
      catch (e) { if (existsSync(previous)) renameSync(previous,dest); throw e; }
      return {exitCode:EXIT.OK,data:{ok:true,status:'bundled',...(art.length?{art}:{}),bundle:'dist/bundle',bundleSha256,files,warnings:game?.warnings??[],inGameVerified:false}};
    } finally { rmSync(scratch,{recursive:true,force:true}); }
  } catch (e) {
    if (e instanceof CompileError) return invalid([e.diagnostic]);
    if (e instanceof SyntaxError || e instanceof z.ZodError) return invalid([{...start,code:'BUNDLE_SCHEMA',severity:'error',message:e.message}]);
    throw e;
  }
}
