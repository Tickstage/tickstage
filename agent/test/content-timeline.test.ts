import assert from 'node:assert/strict';
import { test } from 'node:test';
import { mkdirSync,writeFileSync } from 'node:fs';
import path from 'node:path';
import { tmpWorkspace } from './helpers.ts';
import { defineTimeline,compileTimelines,lanes } from '../src/content/timeline.ts';
import { CompileError } from '../src/content/source.ts';

test('timeline validates marker offsets and renders PNG lanes',()=>{
  const result=defineTimeline({id:'attack',duration:24,markers:{hit:12},tracks:[
    {kind:'sfx',marker:'hit',tick:-0.25,value:'strike'},{kind:'music',value:'combat',layer:'boss'}
  ]});
  assert.equal(result.tracks[1].priority,90);
  assert.equal(lanes(result,12).toString('ascii',1,4),'PNG');
  assert.throws(()=>defineTimeline({id:'bad',duration:5,tracks:[{kind:'event',marker:'release',value:'x'}]}));
});

test('static timeline reports the original invalid field',()=>{
  const root=tmpWorkspace('timeline-');
  mkdirSync(path.join(root,'src/timelines'),{recursive:true});
  writeFileSync(path.join(root,'src/timelines/oops.ts'),"export default defineTimeline({id:'bad',duration:10,tracks:[{kind:'decal',\n tick:11}]})");
  assert.throws(()=>compileTimelines(root),e=>e instanceof CompileError && e.diagnostic.line===2 &&
    e.diagnostic.file==='src/timelines/oops.ts' && e.diagnostic.code==='TIMELINE_SCHEMA');
});
