import assert from 'node:assert/strict';
import { test } from 'node:test';
import { cpSync,mkdirSync,readFileSync,rmSync,writeFileSync } from 'node:fs';
import path from 'node:path';
import { STUDIO,tmpWorkspace,tool } from './helpers.ts';
import { defineTimeline } from '../src/content/timeline.ts';
import { propsSchema } from '../src/content/props.ts';
import { devCompiler } from '../src/content-tools.ts';
import { toolEnv } from '../src/tools.ts';
import { pushBuild } from '../src/content/dev-push.ts';

test('stage tracks normalize ARGB and preserve transition and shape options',()=>{
  const t=defineTimeline({id:'demo',duration:80,tracks:[
    {kind:'afterimage',count:16,length:120,strength:.5,tintArgb:'#123456'},
    {kind:'model_transition',value:'ASSEMBLE',spread:32,count:512,upward:3,tintArgb:'#80123456'},
    {kind:'decal',shape:'SIGIL',radius:2,tintArgb:4294967295},
    {kind:'ribbon',radius:3,count:2,spread:.3,tintArgb:-1},
    {kind:'hud',value:'panel'},{kind:'hud_hide',value:'panel',at:40}
  ]});
  assert.deepEqual(t.tracks.slice(0,4).map(k=>k.tintArgb),[0xff123456|0,0x80123456|0,-1,-1]);
  assert.equal(t.tracks[1].count,512);
  assert.equal(t.tracks[2].shape,'SIGIL');
  assert.equal(t.tracks[3].spread,.3);
  for (const bad of [{count:17},{count:0},{length:121},{duration:121},{strength:.49},{strength:2.1},
    {tintArgb:'#abc'},{tintArgb:4294967296},{kind:'hud'},{kind:'hud_hide',value:'bad/id'},
    {kind:'ribbon',shape:'SIGIL'},{kind:'model_transition',value:'FADE'},{kind:'model_transition',value:'DISSOLVE',count:513}])
    assert.throws(()=>defineTimeline({id:'demo',duration:20,tracks:[{kind:'afterimage',...bad} as any]}));
});

const prop={id:'lamp',world:'world',model:'lamp',x:1,y:2,z:3,clip:'idle',interactTag:'inspect'};
test('prop defaults, bounds and uniqueness',()=>{
  assert.deepEqual(propsSchema.parse([prop]),[{...prop,yaw:0,scale:1,maxDistance:6}]);
  assert.throws(()=>propsSchema.parse([prop,prop]));
  for (const fields of [{scale:.049},{scale:33},{maxDistance:-1},{maxDistance:33},{x:Infinity},{world:''},{extra:true},{model:'../x'}])
    assert.throws(()=>propsSchema.parse([{...prop,...fields}]));
});

test('JSON props and clips validated on all paths, dev push updates and retires files',()=>{
  const root=tmpWorkspace(),target=tmpWorkspace();
  const write=(name:string,data:unknown)=>writeFileSync(path.join(root,name),JSON.stringify(data));
  mkdirSync(path.join(root,'src/timelines'),{recursive:true});
  mkdirSync(path.join(root,'assets/blueprints'),{recursive:true});
  write('tickstage.content.json',{version:1,id:'stage',namespace:'stage',content:[]});
  write('props.json',[prop]);
  const compile=devCompiler(root,toolEnv(root),{preview:false});
  for (const [code,animations] of [['PROP_MODEL',null],['PROP_CLIP',[]]] as const) {
    if (animations) write('assets/blueprints/lamp.bbmodel',{animations});
    for (const op of ['content_check','content_build','content_bundle'])
      assert.equal(tool(root,op,{project:'.'}).data.diagnostics[0].code,code);
    assert.equal(compile(['*']).ok,false);
  }
  write('assets/blueprints/lamp.bbmodel',{animations:[{name:'idle'}]});
  const timeline='src/timelines/demo.ts';
  writeFileSync(path.join(root,timeline),"export default defineTimeline({id:'demo',duration:20,tracks:[{kind:'afterimage'}]})");
  const push=()=>pushBuild(root,target,compile(['*']));
  assert.deepEqual(push().changed.sort(),['blueprints/lamp.bbmodel','content/props.json','timelines/demo.timeline.json']);
  assert.deepEqual(push().changed,[]);
  const stale=compile(['*']);
  write('props.json',[{...prop,scale:2}]);
  assert.throws(()=>pushBuild(root,target,stale),/道具已变化/);
  assert.deepEqual(push().changed,['content/props.json']);
  rmSync(path.join(root,'props.json'));
  assert.deepEqual(push().removed,['content/props.json']);
});

test('showcase compiles model trigger and props and rejects missing or non-HUD references',()=>{
  const root=tmpWorkspace();
  cpSync(path.join(STUDIO,'examples/content/showcase'),root,{recursive:true,filter:f=>!['out','dist'].includes(path.basename(f))});
  const run=(op:string)=>tool(root,op,{project:'.'}).data;
  assert.equal(run('content_bundle').ok,true);
  const read=(file:string)=>JSON.parse(readFileSync(path.join(root,'dist/bundle',file),'utf8'));
  const [crystal]=read('content/showcase.props.json');
  assert.ok(read('rules/showcase.harbor.json').rules.some((r:any)=>r.on==='model' && r.id===crystal.interactTag));
  for (const kind of ['hud','hud_hide']) {
    writeFileSync(path.join(root,'src/timelines/crystal.ts'),"export default defineTimeline({id:'crystal',duration:10,tracks:[{kind:'"+kind+"',value:'"+(kind==='hud'?'shop':'missing')+"'}]})");
    for (const op of ['content_check','content_build','content_bundle'])
      assert.ok(run(op).diagnostics.some((d:any)=>d.code==='TIMELINE_HUD'));
  }
});
