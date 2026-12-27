import test from 'node:test';
import assert from 'node:assert/strict';
import { mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import { compileRules } from '../src/content/rules.ts';
import { compileExpr,parse } from '../src/content/expr.ts';
import { evaluator } from '../src/content/evaluate.ts';
import { STUDIO,tmpWorkspace,tool } from './helpers.ts';

test('server rule expressions use the .tick IR and parity corpus',()=>{
  const file=path.join(import.meta.dirname,'fixtures/rule-expressions.json');
  const loc={file,line:1,column:1};
  const run=evaluator(new Map<string,unknown>([['gold',8],['owned',false]]));
  for (const [text,ir,expected] of JSON.parse(readFileSync(file,'utf8'))) {
    const typed=compileExpr(parse(text,loc),new Map([['gold','number'],['owned','boolean']]),loc);
    assert.deepEqual(typed.ir,ir);
    assert.equal(run(ir),expected);
  }
});

test('rules derive state, previews and selectable actions',()=>{
  const root=path.join(STUDIO,'examples/content/expedition');
  const packs=compileRules(root);
  assert.deepEqual(packs.get('market')!.contract.actions,['market.buy']);
  assert.equal(packs.get('quest')!.contract.states.timer,'string');
  assert.equal(packs.get('lagoon')!.pack.games[0].period,38);
  assert.equal(tool(root,'content_preview',{project:'.',screen:'lagoon.cast'}).data.ok,true);
});

test('static rules report precise source locations and reject code',()=>{
  const root=tmpWorkspace('rules-');
  mkdirSync(path.join(root,'src/rules'),{recursive:true});
  const file='src/rules/sample.ts';
  for (const [expr,code] of [["{op:'mystery'}",'RULE_SCHEMA'],["{op:'credit',amount:-1}",'RULE_SCHEMA'],
    ["{op:'credit',amount:'=process.exit()'}",'UI_EXPRESSION'],["{op:'give',item:'absent'}",'RULE_SCHEMA']]) {
    writeFileSync(path.join(root,file),"export default defineRules({id:'a',\nrules:[{on:'command',id:'go',actions:[\n"+expr+"\n]}]})");
    assert.throws(()=>compileRules(root),(e:any)=>e.diagnostic?.code===code && e.diagnostic.file===file && e.diagnostic.line===3);
  }
});
