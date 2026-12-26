import assert from 'node:assert/strict';
import { test } from 'node:test';
import { cpSync,readFileSync,writeFileSync } from 'node:fs';
import path from 'node:path';
import { runContentTest } from '../src/content-test.ts';
import type { Driver } from '../src/content-test.ts';
import { STUDIO,tmpWorkspace,tool } from './helpers.ts';
import { readPng } from '../src/png.ts';

function mock() {
  const calls:string[]=[];
  let count=0;
  const driver:Driver={
    inspect() {
      count++;
      return {guiScale:3,guiWidth:640,guiHeight:360,activeScreen:'market.main',nodes:[
        {id:'search',kind:'INPUT',visible:true,clipped:false,enabled:true,layer:'screen',text:'ab',value:'ab',bounds:[count*10,10,21,13]},
        {id:'buy',kind:'BUTTON',visible:true,clipped:false,enabled:false,layer:'screen',text:'Owned',value:'Owned',bounds:[8,9,18,10]},
        {id:'wallet',kind:'LABEL',visible:true,clipped:false,enabled:true,layer:'hud',text:'14 gold',value:14,bounds:[5,8,55,11]},
      ]};
    },
    console(cmd) { calls.push(cmd);return 'Opened market.main HUD show quest 14 gold'; },
    input(...args) { calls.push(args.join(' ')); },
    wait(n) { calls.push('wait '+n); },
    screenshot(file) { calls.push(file); return file; },
  };
  return {calls,driver};
}

test('content_test resolves current GUI bounds for every step and verifies state',()=>{
  const {calls,driver}=mock();
  const result=runContentTest({steps:[
    {action:'showHud',hud:'quest'},{action:'open',screen:'market.main'},
    {action:'click',id:'#search'},{action:'hover',id:'#search'},{action:'scroll',id:'#search',delta:-1},
    {action:'type',id:'#search',text:'x'},{action:'clearInput',id:'#search'},
    {action:'expectVisible',id:'#search'},{action:'expectHidden',id:'#empty'},
    {action:'expectNotClipped',id:'#search'},{action:'expectEnabled',id:'#search'},
    {action:'expectDisabled',id:'#buy'},{action:'expectText',id:'#buy',equals:'Owned'},
    {action:'expectText',id:'#search',contains:'b'},{action:'expectValue',id:'#wallet',equals:14},
    {action:'expectHudNode',id:'#wallet',contains:'gold'},{action:'waitTicks',n:4},
    {action:'serverCmd',cmd:'list'},{action:'expectServerOutput',cmd:'data get entity {player}',contains:'14 gold'},
    {action:'screenshot',path:'proof.png'},
  ]},driver,'Tester');
  assert.equal(result.ok,true);
  assert.deepEqual(calls.slice(0,6),['tlink hud show quest Tester','tlink open market.main Tester','mouse-move 20 16','click 20 16','mouse-move 30 16','scroll 40 16 --delta -1']);
  assert.ok(calls.includes('type x'));
  assert.equal(calls.filter(s=>s==='key press backspace').length,2);
  assert.deepEqual(calls.slice(-4),['wait 4','list','data get entity Tester','proof.png']);
});

test('content_test fails closed on ambiguous, disabled or absent targets and records failure',()=>{
  for (const id of ['#buy','#gone','#search']) {
    const {calls,driver}=mock();
    const frame=driver.inspect();
    frame.nodes.push(frame.nodes[0]);
    driver.inspect=()=>frame;
    const result=runContentTest({steps:[{action:'click',id}]},driver,'Tester');
    assert.equal(result.ok,false);
    assert.match(calls.at(-1)!,/^failure-\d+\.png$/);
    assert.ok(!calls.some(c=>c.startsWith('click')));
  }
});

test('content_test rejects invalid specs before executing any command',()=>{
  const {calls,driver}=mock();
  for (const step of [{action:'click',id:'bad'},{action:'click',id:'#x',x:12},{action:'screenshot',path:'../bad.png'},
    {action:'serverCmd',cmd:'list\nstop'},{action:'expectText',id:'#x'}])
    assert.throws(()=>runContentTest({steps:[{action:'serverCmd',cmd:'list'},step]},driver,'Tester'));
  assert.deepEqual(calls,[]);
});

test('market builds all overlay kinds with separate maps, typed metadata and exact viewport sizes',()=>{
  const root=tmpWorkspace('overlay-');
  cpSync(path.join(STUDIO,'examples/content/market'),root,{recursive:true,filter:f=>path.basename(f)!=='out'});
  const build=tool(root,'content_build',{project:'.'}).data;
  assert.deepEqual(build.files.map((f:string)=>f.split('.').at(-2)),['screen','hud','tooltip']);
  assert.equal(build.sourceMaps.length,3);
  for (const [screen,fixture,id] of [['expedition.hud','hud','wallet'],['mythic.tooltip','tooltip','bonus:9:Power +12']]) {
    const {state}=JSON.parse(readFileSync(path.join(root,'tests',fixture+'.json'),'utf8'));
    const result=tool(root,'content_preview',{project:'.',screen,state,sizes:'1280x720,1920x1080'}).data;
    assert.ok(result.screen.widgets.some((w:any)=>w.id===id));
    for (const p of result.previews) {
      const png=readPng(path.join(root,p.image));
      assert.deepEqual([png.width,png.height],[p.width,p.height]);
    }
  }
  const hud=path.join(root,'src/hud/ExpeditionHud.tick');
  const src=readFileSync(hud,'utf8');
  for (const anchor of ['bottom-center','top-center','bottom-left','top-right','bottom-right','bad']) {
    writeFileSync(hud,src.replace('top-left',anchor));
    assert.equal(tool(root,'content_check',{project:'.'}).data.ok,anchor!=='bad');
  }
});
