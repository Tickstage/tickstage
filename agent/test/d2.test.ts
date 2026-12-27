import { test } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { mkdirSync,writeFileSync } from 'node:fs';
import sharp from 'sharp';
import { tmpWorkspace } from './helpers.ts';
import { sprites,annotate } from '../src/content/sprites.ts';
import { compileScreen } from '../src/content/compiler.ts';
import { defineWardrobe } from '../src/content/players.ts';
import { defineRules } from '../src/content/rules.ts';

test('D2 decodes animated GIF and WebP to deterministic PNG frames',async()=>{
  const root=tmpWorkspace('sprites-');
  mkdirSync(path.join(root,'textures'));
  for (const ext of ['gif','webp'] as const) {
    const name='textures/test.'+ext;
    const image=sharp(Buffer.from([255,0,0,255,0,0,255,255]),{raw:{width:1,height:2,channels:4,pageHeight:1}});
    await image[ext]({delay:[80,120],loop:0}).toFile(path.join(root,name));
    const build=()=>sprites(root,[name]).generated.get('textures/test.png')!;
    const png=build();
    assert.deepEqual(png,build());
    assert.equal(png.toString('ascii',37,41),'tsFr');
    assert.equal(png.readUInt16BE(43),80);
    assert.equal(png.readUInt16BE(45),120);
    assert.equal((await sharp(png).metadata()).height,2);
    assert.throws(()=>annotate(png,{frames:3}));
  }
});

test('D2 rejects malformed title matchers and invalid equipment declarations',()=>{
  const root=tmpWorkspace('match-');
  writeFileSync(path.join(root,'Vault.tick'),'<template><Container id="vault" version="2" match-title="[" title="Test" inventory-x="4" inventory-y="100" style="width: 300px; height: 200px" /></template>');
  assert.equal(compileScreen(root,'Vault.tick').diagnostics[0].code,'UI_MATCH');
  assert.throws(()=>defineWardrobe({slots:{head:{}},catalog:{}}));
  assert.throws(()=>defineRules({id:'hud',rules:[{on:'ui',id:'hide',actions:[{op:'hud.vanilla',hide:['unknown']}]}]}));
});

test('D2 validates paired Bedrock files with source paths',async()=>{
  const { tool,STUDIO }=await import('./helpers.ts');
  const { cpSync,existsSync,unlinkSync }=await import('node:fs');
  const jar=path.resolve(STUDIO,'../tickstage-link/link-paper/build/model-tools/TickstageLink.jar');
  if (!existsSync(jar)) return;
  const root=tmpWorkspace('bedrock-');
  const project=path.join(STUDIO,'examples/content/expedition');
  cpSync(project,root,{recursive:true,filter:file=>!['out','dist'].includes(path.basename(file))});
  const validate=()=>tool(root,'content_validate',{project:'.'}).data;
  assert.equal(validate().ok,true);
  const base=path.join(root,'assets/blueprints/sentinel');
  writeFileSync(base+'.animation.json','{"animations":{"bad":{"bones":{"missing":{}}}}}');
  const error=validate().diagnostics[0];
  assert.match(error.file,/sentinel\.animation\.json$/);
  assert.match(error.message,/\/animations\/bad\/bones\/missing/);
  unlinkSync(base+'.png');
  unlinkSync(base+'.sprite.json');
  assert.match(validate().diagnostics[0].message,/MODEL_TEXTURE.*sentinel\.png/);
});

test('D2 loads declarative wardrobe.ts without evaluating scripts',async()=>{
  const {compilePlayers}=await import('../src/content/players.ts');
  const root=tmpWorkspace('wardrobe-');
  writeFileSync(path.join(root,'wardrobe.ts'),"import {defineWardrobe} from '#stage'; export default defineWardrobe({slots:{ring:{materials:['gold_nugget']}},catalog:{}})");
  assert.deepEqual(compilePlayers(root)?.catalog?.slots.ring.materials,['gold_nugget']);
});
