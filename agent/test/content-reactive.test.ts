import assert from 'node:assert/strict';
import { cpSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { test } from 'node:test';
import { compileScreen } from '../src/content/compiler.ts';
import { bindScreen } from '../src/content-preview.ts';
import { evaluator } from '../src/content/evaluate.ts';
import { compileExpr, parse } from '../src/content/expr.ts';

const root=path.resolve(import.meta.dirname,'../../examples/content/market');
const entry='src/screens/market.tick';
const built=compileScreen(root,entry);
const fixture=(name:string)=>JSON.parse(readFileSync(path.join(root,'tests',name+'.json'),'utf8')).state;
const bind=(state:Record<string,unknown>)=>bindScreen(built.screen!,built.provider!.states,state).widgets;

test('market compiles pure ordered expressions, keyed nested rows and feedback',()=>{
  assert.deepEqual(built.diagnostics,[]);
  assert.deepEqual(Object.keys(built.screen!.reactive!.computed),['needle','visible','chosen','affordable','price']);
  assert.deepEqual(built.screen!.reactive!.actionChains['market.buy'].onSuccess.map(s=>s.kind),['sound','particles','shake','toast']);
  assert.deepEqual(compileScreen(root,entry).screen,built.screen);
  for (const [name,count] of [['catalog',8],['filtered',1],['empty',0],['purchased',8],['unaffordable',8]] as const) {
    const widgets=bind(fixture(name));
    const cards=widgets.filter(w=>w.id.startsWith('card:'));
    assert.equal(cards.length,count);
    assert.deepEqual(cards.map(w=>w.y),cards.map((_,i)=>29*i));
    assert.equal(widgets.some(w=>w.id==='empty'),name==='empty');
    assert.equal(widgets.some(w=>w.id==='owned'),name==='purchased');
    assert.equal(widgets.find(w=>w.id==='purchase')!.enabled,!['purchased','unaffordable'].includes(name));
    assert.equal(widgets.filter(w=>w.id.startsWith('meter:')).length,3);
    if (name==='purchased') assert.equal(widgets.find(w=>w.id==='preview')!.modelId,'pedestal_cyan');
  }
  const widgets=bind({...fixture('catalog'),tab:'relics',query:'  TIDE  '});
  assert.equal(widgets.filter(w=>w.id.startsWith('card:')).length,1);
  assert.equal(widgets.find(w=>w.id==='list')!.contentHeight,141);
});

test('expressions enforce finite arithmetic, lexical binding and short circuit',()=>{
  const loc={file:'a.ts',line:1,column:1};
  const run=evaluator(new Map());
  for (const [source,result] of [['Math.floor(7 / 2)',3],['Math.round(-1.5)',-1],['Math.max(3, Math.min(4, 6))',4],
      ['1 / 0 + 8 % 0',0],['true ? 4 : 0',4],["' Sun '.trim().toLowerCase().includes('su')",true]] as const)
    assert.equal(run(compileExpr(parse(source,loc),new Map(),loc).ir),result);
  assert.equal(run(['||',true,['invalid']]),true);
  assert.throws(()=>run(['invalid']));
  assert.throws(()=>bind({...fixture('catalog'),items:new Array(257).fill(fixture('catalog').items[0])}));
  assert.throws(()=>bind({...fixture('catalog'),items:[{id:'x'}]}));
  assert.throws(()=>bind({...fixture('catalog'),selected:1}));
});

test('unknown list fields, action code and dynamic calls produce located errors without execution',t=>{
  const dir=mkdtempSync(path.join(tmpdir(),'market-'));
  t.after(()=>rmSync(dir,{recursive:true,force:true}));
  for (const folder of ['src','providers']) cpSync(path.join(root,folder),path.join(dir,folder),{recursive:true});
  for (const [file,before,after] of [
    [entry,'stat.label','stat.typo'],[entry,'item.id','item.costly'],[entry,'v-model="query"','v-model="gold"'],
    [entry,'audio.play','process.exit'],[entry,':key="item.id"',''],[entry,'chosen.model','chosen.price'],
    ['src/screens/market.ts','item.category','item.unknown'],['src/screens/market.ts','query.trim()','process.exit()'],
    ['src/screens/market.ts',"ref('all')","ref(eval('unsafe'))"],['src/screens/market.ts','items.find','items.map']]) {
    const p=path.join(dir,file),source=readFileSync(p,'utf8');
    writeFileSync(p,source.replace(before,after));
    const d=compileScreen(dir,entry).diagnostics[0];
    assert.equal(d?.severity,'error',after);
    assert.equal(d.file,file);
    assert.ok(d.line>0 && d.column>0);
    writeFileSync(p,source);
  }
});

test('conditional grid flow keeps hidden cells and collapses absent cells',t=>{
  const dir=mkdtempSync(path.join(tmpdir(),'market-grid-'));
  t.after(()=>rmSync(dir,{recursive:true,force:true}));
  cpSync(path.join(root,'providers'),path.join(dir,'providers'),{recursive:true});
  writeFileSync(path.join(dir,'grid.tick'),`<template>
    <Screen modal id="grid" provider="market" title="Grid" style="width:180px;height:180px">
      <div id="rows" style="top:30px;width:150px;height:140px;display:grid;grid-template-columns:repeat(2, 1fr);gap:4px">
        <Label id="card" v-for="item in items" :key="item.id" v-if="item.cost > 6" v-show="item.cost !== 48" style="height:20px">{{item.name}}</Label>
      </div>
    </Screen>
  </template>`);
  const result=compileScreen(dir,'grid.tick');
  assert.deepEqual(result.diagnostics,[]);
  const cards=bindScreen(result.screen!,result.provider!.states,fixture('catalog')).widgets;
  assert.deepEqual(cards.slice(0,3).map(w=>[w.text,w.x,w.y]),[['Aurora',0,30],['Ember Fang',0,54],['Dusk Star',77,54]]);
});

test('script action options accept only declarative steps and typed local updates',t=>{
  const dir=mkdtempSync(path.join(tmpdir(),'market-chain-'));
  t.after(()=>rmSync(dir,{recursive:true,force:true}));
  cpSync(path.join(root,'providers'),path.join(dir,'providers'),{recursive:true});
  const source=`<template>
    <Screen modal id="shop" provider="market" title="Shop" style="width:180px;height:180px">
      <Button id="buyNow" @click="buy.execute({id:selected})" style="top:30px;width:80px;height:20px">Buy</Button>
    </Screen>
  </template>
  <script setup lang="ts">
    const selected=ref('tide')
    const buy=useAction('market.buy',{onSuccess:()=>{setRef(selected,'solar');toast();close()},onFailure:[toast('Denied')]})
  </script>`;
  writeFileSync(path.join(dir,'shop.tick'),source);
  const result=compileScreen(dir,'shop.tick');
  assert.deepEqual(result.diagnostics,[]);
  assert.deepEqual(result.screen!.reactive!.actionChains['market.buy'].onSuccess.map(s=>s.kind),['setRef','toast','close']);
  writeFileSync(path.join(dir,'shop.tick'),source.replace("'solar'",'3'));
  assert.equal(compileScreen(dir,'shop.tick').diagnostics[0].code,'UI_CHAIN');
});
