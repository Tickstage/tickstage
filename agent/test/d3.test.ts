import { test } from 'node:test';
import assert from 'node:assert/strict';
import { defineRules } from '../src/content/rules.ts';
import { defineTimeline } from '../src/content/timeline.ts';
import { validateShader } from '../src/content/shader.ts';

test('D3 timeline aliases, bounded physics and shader reference',()=>{
  const t=defineTimeline({id:'slam',duration:48,tracks:[
    {kind:'ground_shatter',at:8,count:80,duration:30},{kind:'hitstop',at:8,duration:4},
    {kind:'model_shader',shader:'lava',at:0}
  ]});
  assert.equal(t.tracks[0].tick,8);
  assert.equal(t.tracks[1].length,4);
  assert.equal(t.tracks[2].value,'lava');
  assert.throws(()=>defineTimeline({id:'slam',duration:48,tracks:[{kind:'ground_shatter',count:257}]}));
});

test('D3 shader diagnostics preserve file and line',()=>{
  const file='assets/shaders/lava.fsh';
  validateShader(file,'#version 150\nuniform float uTime; void main(){}');
  for (const bad of ['uniform float uWrong;','uniform vec4 uTime;','uniform float uTime,other;','while(true){}','#define evil discard']) {
    assert.throws(()=>validateShader(file,'void main(){}\n'+bad),(e:any)=>e.diagnostic.file===file && e.diagnostic.line===2);
  }
  assert.throws(()=>validateShader(file,' '.repeat(16385)));
});

test('D3 points, Mythic cast and kill objective',()=>{
  const pack=defineRules({id:'raid',rules:[{on:'command',id:'buy',actions:[
    {op:'debit',currency:'playerpoints',amount:2},{op:'mm.cast',skill:'Strike',target:'target'}
  ]}],quests:[{id:'hunt',steps:[{on:'kill',mob:'mm:Knight'}],rewards:[]}]});
  assert.equal(pack.quests[0].steps[0].mob,'mm:Knight');
  assert.throws(()=>defineRules({...pack,quests:[{id:'hunt',steps:[{on:'kill',mob:'Knight'}],rewards:[]}]}));
});

test('D3 content_check reports the invalid shader source',async()=>{
  const {mkdtempSync,mkdirSync,writeFileSync,rmSync}=await import('node:fs');
  const {tmpdir}=await import('node:os');
  const {join}=await import('node:path');
  const {checkShaders}=await import('../src/content/shader.ts');
  const root=mkdtempSync(join(tmpdir(),'glsl-'));
  try {
    mkdirSync(join(root,'assets/shaders'),{recursive:true});
    writeFileSync(join(root,'assets/shaders/foil.fsh'),'#version 150\nuniform float illegal;\nvoid main(){}');
    assert.throws(()=>checkShaders(root),(e:any)=>e.diagnostic.file==='assets/shaders/foil.fsh' && e.diagnostic.line===2);
  } finally { rmSync(root,{recursive:true,force:true}); }
});
