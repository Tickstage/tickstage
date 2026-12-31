import {test} from 'node:test';
import assert from 'node:assert/strict';
import {existsSync,readFileSync} from 'node:fs';
import {dynamicFields,visualValue} from '../src/content/dynamic-style.ts';
import {visual} from '../src/content/style.ts';
import {evaluator} from '../src/content/evaluate.ts';

test('v1 shared style defaults, ranges and bindings',()=>{
  const bytes=readFileSync(new URL('./fixtures/ui-style-contract.json',import.meta.url));
  const other=new URL('../../../tickstage-link/protocol/src/test/resources/ui-style-contract.json',import.meta.url);
  if(existsSync(other)) assert.deepEqual(bytes,readFileSync(other));
  const spec=JSON.parse(bytes.toString());
  assert.equal(spec.version,1);
  assert.deepEqual(dynamicFields,spec.bindings);
  const style=visual(new Map());
  for(const [key,value] of Object.entries(spec.defaults)) assert.equal(style[key as keyof typeof style],value);
  for(const [key,[lo,hi,step]] of Object.entries(spec.ranges as Record<string,number[]>)) {
    for(const value of [lo,hi]) assert.equal(visualValue(key,value),value);
    for(const value of [lo-1,hi+1,...(step?[lo+step/2]:[])]) assert.equal(visualValue(key,value),undefined);
  }
  for(const active of [true,false]) {
    const run=evaluator(new Map([['active',active]]));
    assert.equal(run(spec.dynamic.fontWeight),active?600:400);
    assert.equal(run(spec.dynamic.opacity),active?1:.5);
  }
});
