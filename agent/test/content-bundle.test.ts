import assert from 'node:assert/strict';
import { cpSync, renameSync, existsSync, mkdirSync, readFileSync, readdirSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import { test } from 'node:test';
import { toolchain } from '../src/backend.ts';
import { combatToolchain } from '../src/combat-backend.ts';
import { digest, tree } from '../src/revisions.ts';
import { readJson, writeJson } from '../src/util.ts';
import { STUDIO, openMcp, tmpWorkspace, tool } from './helpers.ts';

function fixture(full=false) {
  const root=tmpWorkspace('bundle-');
  cpSync(path.join(STUDIO,'examples/content/expedition'),root,{
    recursive:true,filter:f=>!['dist','out'].includes(path.basename(f)),
  });
  const config=path.join(root,'tickstage.content.json');
  const project=readJson<any>(config);
  if (!full) delete project.gameplay;
  writeJson(config,project);
  const build=()=>tool(root,'content_bundle',{project:'.'}).data;
  const server=path.join(root,'paper');
  mkdirSync(server);
  const deploy=(dryRun=false)=>tool(root,'content_deploy',{project:'.',server,dryRun}).data;
  return {root,build,server,deploy,config,project,dir:path.join(root,'dist/bundle')};
}

const native=toolchain(),combat=combatToolchain();
test('expedition reproducibly emits verified offline gameplay, standalone packs and capability bits',
  {skip:!(native.project.available && native.compiler.available && combat.java.available && combat.core.available)},()=>{
  const {root,build,dir,deploy,server}=fixture(true);
  const first=build();
  assert.ok(first.ok,JSON.stringify(first));
  const second=tool(root,'content_build',{project:'.',bundle:true}).data;
  assert.equal(first.bundleSha256,second.bundleSha256);
  const {bundleSha256,...info}=readJson<any>(path.join(dir,'bundle-manifest.json'));
  assert.equal(digest(info),bundleSha256);
  const hashes=tree(dir);
  delete hashes['bundle-manifest.json'];
  assert.deepEqual(info.files,Object.keys(hashes).sort().map(path=>({path,sha256:hashes[path]})));
  assert.equal(readdirSync(path.join(dir,'content')).length,21);
  assert.equal(readdirSync(path.join(dir,'sourcemaps')).length,20);
  assert.equal(readdirSync(path.join(dir,'rules')).length,9);
  assert.ok(hashes['gameplay/offline/combat/mobs/smith.json']);
  assert.ok(hashes['gameplay/delivery/expedition/studio-combat/compile-report.json']);
  const report=readJson<any>(path.join(dir,'capabilities.json'));
  assert.deepEqual(report,{protocolVersion:2,optionalMask:1,testMask:2,flags:{POST_PROCESS:1,UI_INSPECTOR:2}});
  assert.equal(Object.keys(hashes).some(file=>file.startsWith('vanilla/')),false);
  assert.ok(deploy().ok);
  const installed=tree(server);
  assert.equal(installed['plugins/TickstageLink/rules/expedition.lagoon.json'],hashes['rules/expedition.lagoon.json']);
  assert.equal(installed['plugins/TickstageSkill/skills/expedition-hammer.yml'],hashes['gameplay/skills/expedition-hammer.yml']);
  assert.equal(installed['plugins/TickstageMobs/mobs/expedition.yml'],hashes['gameplay/mobs/expedition.yml']);
  assert.ok(!Object.keys(installed).some(f=>f.includes('offline')||f.includes('sourcemaps')||f.includes('TickstageModel')));
});

test('asset diagnostics point at exact attribute and feedback values, preserving last good output',()=>{
  const {root,build,dir}=fixture();
  assert.ok(build().ok);
  const before=tree(dir);
  for (const file of ['textures/orbit.png','sounds/coin_chime.ogg','particles/embers.particle.json','blueprints/aurora.bbmodel'])
    rmSync(path.join(root,'assets',file));
  const result=build();
  assert.equal(result.ok,false);
  assert.equal(result.diagnostics.length,8);
  assert.equal(result.diagnostics.filter((d:any)=>d.file==='src/screens/Market.tick').length,4);
  const values:Record<string,string>={blade:'aurora',orbit:'orbit',preview:'chosen.model',purchase:'coin_chime'};
  for (const d of result.diagnostics) {
    assert.equal(d.code,'MISSING_ASSET');
    if (['src/timelines/signature.ts','src/timelines/overheat.ts'].includes(d.file)) {
      const line=readFileSync(path.join(root,d.file),'utf8').split('\n')[d.line-1];
      assert.ok(line.slice(d.column-1).startsWith("'embers'"));
      continue;
    }
    assert.ok(['src/screens/Market.tick','src/screens/armory.tick'].includes(d.file));
    const line=readFileSync(path.join(root,d.file),'utf8').split('\n')[d.line-1];
    assert.ok(line.slice(d.column-1).startsWith(d.message.includes('embers')?'bedrock:embers':values[d.node]),JSON.stringify(d));
  }
  assert.deepEqual(tree(dir),before);
});

test('no author code execution, no symlinks, no deployment of a corrupt bundle',()=>{
  const {root,config,project,build,deploy,dir,server}=fixture(true);
  writeFileSync(path.join(root,'src/main.ts'),'throw Error("never execute");');
  assert.equal(build().diagnostics[0].code,'GAMEPLAY_STATIC');
  delete project.gameplay;
  writeJson(config,project);
  assert.ok(build().ok);
  symlinkSync(root,path.join(server,'plugins'));
  assert.equal(deploy().errors[0].code,'unsafe_entry');
  rmSync(path.join(server,'plugins'));
  writeFileSync(path.join(dir,'content/market.main.screen.json'),'{}');
  assert.equal(deploy().errors[0].code,'bundle_integrity');
  assert.deepEqual(readdirSync(server),[]);
});

test('runtime rejection restores both managed bytes and receipt',()=>{
  const {root,build,server,deploy}=fixture();
  assert.ok(build().ok);
  assert.ok(deploy().ok);
  const before=tree(server);
  const rule=path.join(root,'src/rules/expedition.ts');
  writeFileSync(rule,readFileSync(rule,'utf8').replaceAll('owned.tide','owned.coral'));
  assert.ok(build().ok);
  assert.ok(deploy(true).operations.some((op:any)=>op.action==='update'));
  writeJson(path.join(root,'mct.json'),{defaultProfile:'qa',profiles:{qa:{servers:['paper']}}});
  const run=path.join(root,'run');
  mkdirSync(run);
  const target=path.join(run,'paper');
  renameSync(server,target);
  symlinkSync('/usr/bin/false',path.join(root,'mct'));
  const old=process.env.PATH;
  try {
    process.env.PATH=root+path.delimiter+old;
    const result=tool(root,'content_deploy',{project:'.',server:target,mctProject:root}).data;
    assert.equal(result.status,'reload_failed');
    assert.equal(result.installed,false);
    assert.deepEqual(tree(target),before);
  } finally { process.env.PATH=old; }
});

test('dry run matches real deploy and only unmodified project files can be updated or pruned',()=>{
  const {root,config,project,server,build,deploy}=fixture();
  const other=path.join(server,'plugins/TickstageModel/config.yml');
  writeJson(other,{untouched:true});
  const before=tree(server);
  assert.ok(build().ok);
  const plan=deploy(true);
  assert.deepEqual(before,tree(server));
  assert.deepEqual(plan.operations,deploy().operations);
  assert.deepEqual(deploy().operations,[]);
  const link=path.join(server,'plugins/TickstageLink');
  const hud=path.join(link,'content/expedition.hud.hud.json');
  const model=path.join(server,'plugins/TickstageModel/blueprints/kiln.bbmodel');
  assert.ok(existsSync(hud)&&existsSync(model));
  writeJson(path.join(link,'content/unrelated.screen.json'),{other:true});
  project.content=project.content.filter((x:string)=>!x.includes('/hud/'));
  writeJson(config,project);
  rmSync(path.join(root,'assets/blueprints/kiln.bbmodel'));
  rmSync(path.join(root,'assets/blueprints/kiln.motion.json'));
  rmSync(path.join(root,'src/screens/Bestiary.tick'));
  const market=path.join(root,'src/rules/market.ts');
  writeFileSync(market,readFileSync(market,'utf8').replaceAll('expedition.bestiary','market.main').replaceAll('icons/kiln','icons/ember'));
  const iconFile=path.join(root,'assets/art/model-icons.json');
  writeJson(iconFile,readJson<any[]>(iconFile).filter(icon=>icon.source!=='kiln.bbmodel'));
  assert.ok(build().ok);
  const stale=deploy(true);
  assert.equal(stale.operations.filter((o:any)=>o.action==='delete').length,7);
  assert.ok(existsSync(hud)&&existsSync(model));
  assert.deepEqual(deploy().operations,stale.operations);
  assert.ok(!existsSync(hud)&&!existsSync(model));
  assert.deepEqual(readJson(other),{untouched:true});
  assert.deepEqual(readJson(path.join(link,'content/unrelated.screen.json')),{other:true});
  writeFileSync(path.join(link,'textures/coin.png'),'manual');
  const modified=tree(server);
  assert.equal(deploy().errors[0].code,'deploy_conflict');
  assert.deepEqual(tree(server),modified);
  project.id='another';
  writeJson(config,project);
  rmSync(path.join(root,'dist'),{recursive:true});
  assert.ok(build().ok);
  assert.equal(deploy().errors[0].code,'deploy_conflict');
  assert.deepEqual(tree(server),modified);
});

test('MCP exposes both bundle tools and limits deployments to authorized roots',async t=>{
  const {root,server}=fixture();
  const {client}=await openMcp(t,{root,cwd:root,name:'bundle'});
  const call=async(name:string,args:Record<string,unknown>)=>(await client.callTool({name,arguments:args})).structuredContent as any;
  assert.ok((await call('content_schema',{topic:'bundle'})).bundle.schema);
  assert.ok((await call('content_bundle',{project:'.'})).ok);
  assert.equal((await call('content_deploy',{project:'.',server:'..'})).errors[0].code,'outside_workspace');
  assert.equal((await call('content_deploy',{project:'.',server,dryRun:true})).status,'planned');
  assert.deepEqual(readdirSync(server),[]);
});

test('a busy server, malformed receipt or forged path cannot authorize unrelated writes',()=>{
  const {server,build,deploy}=fixture();
  assert.ok(build().ok);
  const lock=path.join(server,'.tickstage-deploy.lock');
  mkdirSync(lock);
  assert.equal(deploy().errors[0].code,'deploy_busy');
  assert.deepEqual(readdirSync(server),['.tickstage-deploy.lock']);
  rmSync(lock,{recursive:true});
  assert.ok(deploy().ok);
  const file=path.join(server,'.tickstage-deployed-expedition.json');
  const receipt=readJson<any>(file);
  const f=receipt.files[0];
  const other=path.join(server,'plugins/Other/config.yml');
  cpSync(path.join(server,f.path),other);
  f.path='plugins/Other/config.yml';
  writeJson(file,receipt);
  const before=tree(server);
  assert.equal(deploy().ok,false);
  assert.deepEqual(tree(server),before);
  writeFileSync(file,'{');
  assert.equal(deploy().errors[0].code,'deploy_state');
  assert.ok(existsSync(other));
});

test('bare particle references and constant model bindings resolve against the correct asset kind',()=>{
  const {root,build,dir}=fixture();
  const file=path.join(root,'src/screens/Market.tick');
  const src=readFileSync(file,'utf8').replace('bedrock:embers','embers').replace('chosen.model.toLowerCase()',"'aurora'");
  writeFileSync(file,src);
  assert.ok(build().ok);
  const screen=readJson<any>(path.join(dir,'content/market.main.screen.json'));
  assert.equal(screen.reactive.actionChains['market.buy'].onSuccess[1].value,'bedrock:embers');
  rmSync(path.join(root,'assets/blueprints/aurora.bbmodel'));
  const d=build().diagnostics[0];
  assert.equal(d.code,'MISSING_ASSET');
  assert.equal(src.split('\n')[d.line-1].slice(d.column-1,d.column+5),'aurora');
});

test('model diagnostics reject bad skin primitives before bundle or live actions',()=>{
  const {root,build}=fixture();
  const glb=path.join(root,'assets/blueprints/solstice.glb');
  const source=readFileSync(glb);
  const s=source.toString('utf8',20,20+source.readUInt32LE(12));
  const changed=s.replace('"material":0','"mode":1    ');
  assert.notEqual(changed,s);
  assert.equal(changed.length,s.length);
  source.write(changed,20,'utf8');
  writeFileSync(glb,source);
  const icons=path.join(root,'assets/art/model-icons.json');
  const list=readJson<any[]>(icons);
  writeJson(icons,[list[1],list[0],...list.slice(2)]);
  writeJson(path.join(root,'mct.json'),{});
  for (const result of [build(),tool(root,'content_test',{project:'.',test:'tests/expedition.test.json'}).data]) {
    assert.equal(result.ok,false);
    const d=result.diagnostics[0];
    assert.equal(d.file,'assets/blueprints/solstice.glb');
    assert.equal(d.line,1);
    assert.equal(d.code,'GLTF_NON_TRIANGLES');
    assert.match(d.message,/\/nodes\/\d+\/primitives\/0/);
  }
});

test('weapon action validation reports exact key and preserves the installed wardrobe',()=>{
  const {root,build,dir,deploy,server}=fixture();
  assert.ok(build().ok);
  assert.ok(deploy().ok);
  const installed=readJson<any>(path.join(server,'plugins/TickstageLink/content/expedition.players.json'));
  assert.equal(installed.looks.ember_knight.avatar,'cinder');
  assert.equal(installed.weapons.current.motion.actions.aim.layers[0].at(-1).pose[6],-24);
  const old=tree(dir);
  const file='anim/bow.anim.json',source=path.join(root,file);
  const invalid=readFileSync(source,'utf8').replace('"tick": 18','"tick": -3');
  writeFileSync(source,invalid);
  const d=build().diagnostics[0];
  assert.equal(d.code,'PLAYER_SCHEMA');
  assert.equal(d.file,file);
  assert.equal(d.line,invalid.slice(0,invalid.indexOf('-3')).split('\n').length);
  assert.deepEqual(tree(dir),old);
});

test('unknown weapon and missing socket fail before deployment',()=>{
  const {root,build}=fixture();
  const file=path.join(root,'players/loadouts.json');
  const config=readJson<any>(file);
  config.looks.ember_knight.equipment.HAND='missing';
  writeJson(file,config);
  assert.equal(build().diagnostics[0].code,'PLAYER_HAND');
  config.looks.ember_knight.equipment.HAND='solstice';
  config.mounts.fire_drake.seat='missing';
  writeJson(file,config);
  assert.equal(build().diagnostics[0].code,'PLAYER_SEAT');
});

test('combat links report the originating symbol before either bundle or client actions',()=>{
  const {root,build}=fixture(true);
  writeJson(path.join(root,'mct.json'),{});
  const file=path.join(root,'src/mobs.ts');
  writeFileSync(file,readFileSync(file,'utf8').replace("mob: 'forge_ember'","mob: 'missing_wave'")
    .replace("timeline: 'overheat'","timeline: 'missing_music'").replace('id: liveHammer.id',"id: 'bad:strike'")
    .replace("enemies: ['player_ally']","enemies: ['boss_enemy']"));
  const lines=readFileSync(file,'utf8').split('\n');
  for (const result of [build(),tool(root,'content_test',{project:'.',test:'tests/expedition.test.json'}).data]) {
    assert.equal(result.ok,false);
    for (const symbol of ['missing_wave','missing_music','bad:strike','boss_enemy']) {
      const d=result.diagnostics.find((x:any)=>x.symbol===symbol);
      assert.ok(d,JSON.stringify(result.diagnostics));
      assert.equal(d.file,'src/mobs.ts');
      assert.ok(lines[d.line-1].slice(d.column-1).startsWith("'"+symbol+"'"));
    }
  }
});

test('fixed input replays use the compiled skills and preserve every judgment', {
  skip:!existsSync(path.resolve(STUDIO,'../tickstage-skill/preview/target/skill-preview.jar')) || !combat.core.available
},()=>{
  const {root,build}=fixture(true);
  assert.equal(build().ok,true);
  const run=()=>tool(root,'combat_tape',{project:'.',tape:'tests/foundry.tape.json'}).data;
  const report=run();
  assert.equal(report.ok,true,JSON.stringify(report));
  assert.deepEqual(run(),report);
  assert.match(report.traceHash,/^[0-9a-f]{64}$/);
  assert.equal(report.stats.friendlyDamage,0);
  assert.equal(report.stats.bySkill['expedition:cleave'],56);
  assert.equal(report.stats.interrupts,1);
  assert.equal(report.stats.rejects,2);
  assert.equal(report.budget.peak.summons,3);
  assert.equal(report.events.at(-1).value,'defeated');
});

test('motion sockets and cast marker times identify the exact source token',()=>{
  const {root,build}=fixture(true);
  const motion=path.join(root,'assets/blueprints/kiln.motion.json');
  const timeline=path.join(root,'src/timelines/signature.ts');
  writeFileSync(motion,readFileSync(motion,'utf8').replace('"socket": "hand_r"','"socket": "broken_hand"'));
  writeFileSync(timeline,readFileSync(timeline,'utf8').replace('hit:38','hit:39'));
  const result=build();
  assert.equal(result.ok,false);
  for (const [code,token] of [['MODEL_SOCKET','"broken_hand"'],['COMBAT_MARKER',"'hit'"]]) {
    const d=result.diagnostics.find((v:any)=>v.code===code);
    assert.ok(d,JSON.stringify(result.diagnostics));
    const line=readFileSync(path.join(root,d.file),'utf8').split('\n')[d.line-1];
    assert.ok(line.slice(d.column-1).startsWith(token));
  }
});

test('content sources cannot reintroduce optional admission or legacy rule and timeline outputs',()=>{
  const dir=path.join(STUDIO,'agent/src/content');
  for (const file of readdirSync(dir,{recursive:true})) {
    if (!file.endsWith('.ts')) continue;
    const source=readFileSync(path.join(dir,file),'utf8');
    assert.doesNotMatch(source.replaceAll("'hud.vanilla'",""),/MOD_OPTIONAL|\bvanilla\b|\bfallbacks\b/);
    if (['rules.ts','references.ts','timeline.ts','bundle.ts','deploy.ts'].includes(file))
      assert.doesNotMatch(source,/\bfallback\b/);
  }
});
