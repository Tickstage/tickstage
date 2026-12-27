import { test } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { mkdirSync,readdirSync,writeFileSync,statSync } from 'node:fs';
import sharp from 'sharp';
import { tmpWorkspace } from './helpers.ts';
import { clips } from '../src/content/clips.ts';
import { defineRules } from '../src/content/rules.ts';

test('clip grid keeps row-major RGBA pixels, bounds and a verified incremental cache',async()=>{
  const root=tmpWorkspace('clips-'),dir=path.join(root,'assets/clips');
  mkdirSync(dir,{recursive:true});
  const source=['a.png','b.png','c.png'];
  for (const [i,file] of source.entries()) await sharp({create:{width:3,height:2,channels:4,
    background:{r:i*100,g:0,b:0,alpha:1}}}).png().toFile(path.join(dir,file));
  const config=path.join(dir,'test.clip.json');
  const build=()=>{
    const sheets={inputs:new Set<string>(),generated:new Map<string,Buffer>()};
    clips(root,'assets',readdirSync(dir).map(f=>'clips/'+f),sheets,true);
    return sheets.generated.get('textures/clip/test.png')!;
  };
  writeFileSync(config,JSON.stringify({source,cols:2,fps:5,loop:true}));
  const first=build();
  assert.equal(first.toString('ascii',37,41),'tsCl');
  assert.equal(first.readUInt16BE(42),2);
  assert.equal(first.readUInt16BE(44),3);
  const {data,info}=await sharp(first).raw().toBuffer({resolveWithObject:true});
  assert.deepEqual([info.width,info.height,data[12],data[48],data[63]],[6,4,100,200,0]);
  const cache=path.join(root,'out/clips');
  const file=path.join(cache,readdirSync(cache).find(f=>f.endsWith('.png'))!);
  const before=statSync(file).mtimeMs;
  assert.deepEqual(build(),first);
  assert.equal(statSync(file).mtimeMs,before);
  writeFileSync(file,'bad');
  assert.deepEqual(build(),first);
  writeFileSync(config,JSON.stringify({source:Array(16).fill('a.png'),fps:1},null,2));
  assert.throws(build,(e:any)=>e.diagnostic?.file==='assets/clips/test.clip.json' && e.diagnostic.line===2 && /15 秒/.test(e.message));
  writeFileSync(config,JSON.stringify({source,fps:5,audio:'sound/missing'},null,2));
  assert.throws(build,/缺少音轨/);
});

test('overlay actions reject unbounded payloads, invalid lanes and command injection',()=>{
  const rules=(action:unknown)=>defineRules({id:'preview',rules:[{on:'command',id:'go',actions:[action as never]}]});
  const card={op:'chat.card',text:'Dawn',template:'mythic.tooltip',state:{item:{title:'Dawn'}}};
  const msg={op:'danmaku',text:'出发',speed:80,lane:3};
  for (const action of [card,msg]) assert.doesNotThrow(()=>rules(action));
  for (const action of [{...msg,speed:0},{...msg,lane:12},{...msg,color:'white'},{...card,clickAction:'/op bad'},
    {...card,state:{text:'好'.repeat(3000)}}]) assert.throws(()=>rules(action));
});
