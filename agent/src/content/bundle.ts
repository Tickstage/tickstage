import { compileTimelines,timelineSchema,assetPosition } from './timeline.ts';
import { references } from './references.ts';
import { ruleGuide } from './rules.ts';
import type { compileRules } from './rules.ts';
import { compilePlayers, playerSchemas } from './players.ts';
import { compileModels, modelIcons } from './models.ts';
import { copyFileSync, existsSync, mkdtempSync, renameSync, rmSync } from 'node:fs';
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
import type { Compilation, Screen } from './compiler.ts';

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
type Compile=(root:string,patterns:string[])=>{compiled:Compiled[];diagnostics:Diagnostic[];art:Art[];rules:ReturnType<typeof compileRules>;timelines:ReturnType<typeof compileTimelines>};
const suffix={textures:'.png',blueprints:'.bbmodel',particles:'.particle.json',sounds:'.ogg'};
export const assetPath=/^(?:blueprints\/(?:[\w.-]+\.(?:bbmodel|glb|gltf|tmdl|motion\.json)|(?:[\w.-]+\/){0,7}[\w.-]+\.(?:png|jpe?g|bin))|(?:sounds|music)\/[\w.-]+\.ogg|particles\/(?:[\w-][\w.-]*\/){0,7}[\w.-]+\.particle\.json|textures\/(?:[\w-][\w.-]*\/){0,7}[\w.-]+\.png)$/;

function capabilities(compiled:Compiled[],assets:string[],skills:boolean,tests:boolean,players:boolean,timelines:ReturnType<typeof compileTimelines>) {
  const capabilities:{name:string;bit:number;mask:number;mod:string;vanilla:string}[]=[];
  function add(needed:boolean,bit:number,name:string,mod:string,vanilla:string) {
    if (needed) capabilities.push({name,bit,mask:2**bit,mod,vanilla});
  }
  const keys=new Set([...timelines.values()].flatMap(t=>t.tracks.map(k=>k.kind)));
  const has=(kind:string)=>assets.some(a=>a.startsWith(kind+'/'));
  const steps=compiled.flatMap(c=>Object.values(c.screen.reactive?.actionChains??{}).flatMap(chain=>Object.values(chain).flat()));
  add(has('blueprints'),0,'MODELS','原生骨骼和界面模型','世界模型需 TickstageModel 资源包，否则显示原版宿主。无界面预览');
  add(keys.has('modelFx')||steps.some(s=>s.kind==='particles'),1,'PARTICLES','粒子爆发和贴图反馈','不显示界面粒子');
  add(skills||keys.has('decal')||keys.has('ribbon'),2,'SPATIAL_FX','地面范围预警','技能插件使用原版粒子预警');
  add(keys.has('camera')||keys.has('shake')||keys.has('fov')||keys.has('flash')||keys.has('vignette')||steps.some(s=>s.kind==='shake'),3,'CAMERA_SCREEN','镜头震动','不震动');
  add(keys.has('post'),4,'POST_PROCESS','后处理','跳过后处理');
  add(compiled.some(c=>c.screen.modal),5,'HUD_UI','HUD、商城和物品提示','无常驻 HUD 和商城，保留原版物品提示');
  add(has('sounds')||has('music'),7,'CUSTOM_AUDIO','同步并播放 Ogg 音效','无自定义音效，原版音效仍可用');
  add(skills||keys.has('number'),8,'WORLD_OVERLAYS','战斗飘字','无三维飘字，伤害仍由服务端结算');
  add(has('particles'),9,'BEDROCK_PARTICLES','Bedrock 粒子发射器','无发射器，支持基础粒子的旧客户端使用爆发效果');
  add(players,11,'PLAYER_HOST','玩家分层挂件和战斗动作','保留原版玩家');
  add(compiled.some(c=>c.screen.inventory!==null),12,'CONTAINER_UI','服务端权威容器和强化','不开放自定义容器和强化按钮');
  add(players,15,'ITEM_BLOCK_MODELS','按物品数据选择武器皮肤','保留真实物品');
  add(compiled.some(c=>c.screen.version===2),16,'RICH_UI_V2','响应式控件和覆盖层','不开放富界面及其动作');
  add(tests,17,'UI_INSPECTOR','仅开发服测试时按 id 查询','不能执行自动化交互测试');
  add(compiled.some(c=>c.screen.widgets.some(w=>w.kind==='RING'||w.style?.nineSlice||w.style?.repeat||
    w.style?.textOverflow && w.style.textOverflow!=='CLIP')),18,'UI_NINE_SLICE','九宫格、平铺、冷却环和文本换行','不开放使用扩展样式的界面');
  add(compiled.some(c=>!!c.screen.host),19,'UI_WORLD_HOSTS','世界面板、轮盘、通知、字幕与节奏条','由服务端提供聊天、标题和原版 BossBar');
  add(assets.some(f=>/\.(glb|gltf|tmdl|motion\.json)$/.test(f)),20,'MODEL_EXTENDED','蒙皮、材质、弹簧和动画状态','使用资源包刚体部件或原版宿主');
  add(players,21,'PLAYER_WEAPONS','化身、盔甲、武器动作和坐骑','保留皮肤、原版盔甲、手持物和真实载具');
  add(timelines.size>0,22,'TIMELINE_AUDIO','时间轴与分轨混音','原版粒子、标题与音效');
  return {version:1,capabilities,requiredMask:capabilities.filter(c=>c.name!=='UI_INSPECTOR').reduce((v,c)=>v|c.mask,0),
    testMask:tests?2**17:0,server:'技能、库存、货币与掉落由服务端插件控制。离线工程和测试不会部署到服务器。'};
}

export function bundle(root:string,compile:Compile,validateOnly=false) {
  const file='tickstage.content.json';
  const start={file,line:1,column:1};
  const invalid=(diagnostics:Diagnostic[])=>({exitCode:EXIT.INVALID,data:{ok:false,status:'invalid',diagnostics}});
  try {
    const read=projectReader(root);
    const config=manifest.parse(JSON.parse(read(file,start).text));
    const {compiled,diagnostics,art,rules,timelines}=compile(root,config.content);
    if (diagnostics.some(d=>d.severity==='error')) return invalid(diagnostics);
    const source=path.join(root,config.assets);
    const raw=existsSync(source)?Object.keys(tree(source)).filter(k=>!(config.assets==='assets' && /^art\/(?:art\.json|model-icons\.json|[\w.-]+\.svg)$/.test(k))):[];
    const icons=modelIcons(root,config.assets);
    const outputs=[...art,...icons].map(a=>'textures/'+a.id+'.png');
    for (const key of raw) requireStage(!outputs.includes(key.toLowerCase()),'asset_collision','重复纹理 '+key);
    const assets=[...raw,...outputs].sort();
    const available=new Set(assets);
    for (const key of assets) requireStage(assetPath.test(key),'asset_path','不支持的资源路径 '+key);
    const missing=(at:Where,key:string)=>{
      if (key.endsWith('.bbmodel') && ['.glb','.gltf','.tmdl'].some(ext=>available.has(key.slice(0,-8)+ext))) return;
      if (!available.has(key)) diagnostics.push({...at,code:'MISSING_ASSET',symbol:key,severity:'error',message:'缺少资源 '+config.assets+'/'+key});
    };
    for (const t of timelines.values()) for (const key of t.tracks) {
      const at=assetPosition(key,'value');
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
    const players=compilePlayers(root,config.assets);
    references(root,config,available,players,timelines,rules,new Set(compiled.map(c=>c.screen.id)),diagnostics);
    if (diagnostics.length && diagnostics.some(d=>d.severity==='error')) return invalid(diagnostics);
    art.push(...compileModels(root,!validateOnly,config.assets,icons));
    if (validateOnly) return {exitCode:EXIT.OK,data:{ok:true,status:'validated'}};

    const generated=new Map(art.map(a=>['textures/'+a.id+'.png',a]));
    const dist=directory(root,'dist');
    const scratch=mkdtempSync(path.join(dist,'.compile-'));
    try {
      const dir=directory(scratch,'bundle');
      for (const t of timelines.values()) writeJson(path.join(dir,'timelines',config.id+'.'+t.id+'.timeline.json'),t);
      for (const {pack} of rules.values()) writeJson(path.join(dir,'rules',config.id+'.'+pack.id+'.json'),pack);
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
        const png=generated.get(key);
        copyFileSync(png?path.join(root,png.file):path.join(source,key),dest);
        if (png) requireStage(fileSha256(dest)===png.sha256,'art_changed','美术文件已变动，请重新构建');
      }
      const fallbacks=new Map<string,string>();
      for (const t of timelines.values()) for (const key of t.tracks) {
        const event=key.fallback;
        if (!event || event.startsWith('minecraft:') || !event.includes(':') || !['music','sfx'].includes(key.kind)) continue;
        requireStage(/^[a-z0-9_][a-z0-9_.-]*:[a-z0-9_][a-z0-9_.-]*$/.test(event) && !event.includes('..'),'timeline_sound',event);
        const src=(key.kind==='music'?'music/':'sounds/')+key.value+'.ogg';
        requireStage(!fallbacks.has(event) || fallbacks.get(event)===src,'timeline_conflict',event);
        fallbacks.set(event,src);
      }
      for (const [event,src] of fallbacks) {
        const dest=path.join(dir,'vanilla',event.replace(':','/')+'.ogg');
        ensureDir(path.dirname(dest));
        copyFileSync(path.join(dir,'assets',src),dest);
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
      writeJson(path.join(dir,'capabilities.json'),capabilities(compiled,assets,!!game?.skills,!!config.tests.length,!!players,timelines));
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
