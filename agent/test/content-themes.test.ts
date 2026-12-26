import assert from 'node:assert/strict';
import { cpSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import { test } from 'node:test';
import { compileScreen } from '../src/content/compiler.ts';
import { compileArt } from '../src/content/art.ts';
import { patches, placement, textLines } from '../src/content/preview-layout.ts';
import { themes } from '../src/content/themes/index.ts';
import { STUDIO, tmpWorkspace, tool } from './helpers.ts';

test('theme alone swaps seven compact PNGs without altering any action or template',()=>{
  const root=tmpWorkspace('skins-');
  cpSync(path.join(STUDIO,'examples/content/expedition'),root,{recursive:true,filter:f=>!['out','dist'].includes(path.basename(f))});
  const config=path.join(root,'tickstage.content.json');
  const manifest=JSON.parse(readFileSync(config,'utf8'));
  const hashes=new Map<string,Set<string>>();
  const bindings=new Set<string>();
  for (const theme of themes) {
    writeFileSync(config,JSON.stringify({...manifest,theme}));
    const compiled=tool(root,'content_build',{project:'.'}).data;
    assert.ok(compiled.ok,JSON.stringify(compiled.diagnostics));
    for (const {id,sha256} of compiled.art) if (id.startsWith('theme/')) {
      if (!hashes.has(id)) hashes.set(id,new Set());
      hashes.get(id)!.add(sha256);
    }
    bindings.add(JSON.stringify(compiled.files.map((file:string)=>{
      const screen=JSON.parse(readFileSync(path.join(root,file),'utf8'));
      return [screen.provider,screen.reactive,screen.widgets.map((w:any)=>[w.id,w.action,w.kind])];
    })));
  }
  assert.equal(bindings.size,1);
  assert.equal(hashes.size,7);
  for (const set of hashes.values()) assert.equal(set.size,3);
  writeFileSync(config,JSON.stringify({...manifest,theme:'unknown'}));
  assert.throws(()=>compileArt(root,false),/未知主题/);
});

test('ring properties, image slices and text modes work with and without project SVGs',()=>{
  const root=tmpWorkspace('ring-');
  mkdirSync(path.join(root,'providers'));
  writeFileSync(path.join(root,'providers/q.json'),'{"actions":[],"states":{"value":"number"}}');
  writeFileSync(path.join(root,'tickstage.content.json'),'{"theme":"modern"}');
  assert.equal(compileArt(root,false).length,7);
  const compile=(slice:string)=>{
    writeFileSync(path.join(root,'q.tick'),`<template>
      <Screen id="q" modal title="Quest" provider="q" style="width: 230px; height: 100px">
        <CooldownRing id="ring" :progress="value / 100" :text="value + '%'" textureId="coin" thickness="4"
          ringColorArgb="#33AEBA" style="width: 54px; height: 54px; top: 30px"/>
        <Image id="panel" src="theme/slot" style="left: 60px; top: 30px; width: 65px; height: 40px; border-image-slice: ${slice}; background-repeat: repeat"/>
        <Label id="text" style="width: 72px; height: 24px; top: 30px; left: 130px; white-space: normal">远征任务</Label>
      </Screen></template>`);
    return compileScreen(root,'q.tick');
  };
  const screen=compile('2 3 4 5').screen!;
  const [ring,image,label]=screen.widgets;
  assert.equal(ring.kind,'RING');
  assert.equal(ring.textureId,'coin');
  assert.equal(ring.ringColorArgb,'#33AEBA');
  assert.deepEqual(image.style?.nineSlice,[2,3,4,5]);
  assert.equal(image.style?.repeat,true);
  assert.equal(label.style?.textOverflow,'WRAP');
  assert.deepEqual(compile('4').screen!.widgets[1].style?.nineSlice,[4,4,4,4]);
  for (const bad of ['4px','1 2','1 2 3','-1','1.25','4097']) assert.equal(compile(bad).diagnostics[0].code,'CSS_VALUE');
});

test('nine-slice preserves corners, crops repeats, bounds tile work and never reverses tiny targets',()=>{
  const cells=patches(27,15,12,10,[1,2,3,4],true);
  assert.deepEqual(cells[4],{x:4,y:1,w:21,h:11,u:4,v:1,sw:6,sh:6,tw:6,th:6});
  assert.equal(cells.reduce((n,c)=>n+c.w*c.h,0),405);
  for (const p of patches(2,2,4,4,[4,4,4,4],true)) assert.ok(p.tw>0 && p.th>0 && p.w>0 && p.h>0);
  assert.equal(patches(4096,4096,1,1,undefined,true)[0].tw,4096);
});

test('CJK wrapping, word boundaries, ellipsis and safe area at 720p',()=>{
  assert.deepEqual(textLines('星辉陨落远征',27,18,'WRAP'),['星辉陨','落远征']);
  assert.deepEqual(textLines('星辉陨落',27,9,'ELLIPSIS'),['星辉…']);
  assert.deepEqual(textLines('星辉陨落',27,9),['星辉陨']);
  assert.deepEqual(textLines('some words',35,18,'WRAP'),['some','words']);
  for (const name of ['Foundry','Market','Quests']) {
    const screen=compileScreen(path.join(STUDIO,'examples/content/expedition'),'src/screens/'+name+'.tick').screen!;
    for (const guiScale of [2,3,4]) {
      const {scale,x,y}=placement(screen,{width:1280,height:720,guiScale});
      assert.ok(x>=7 && y>=7);
      assert.ok(x+scale*screen.width<=Math.ceil(1280/guiScale)-7 && y+scale*screen.height<=720/guiScale-7);
    }
  }
});
