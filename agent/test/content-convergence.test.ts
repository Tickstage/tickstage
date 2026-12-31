import assert from 'node:assert/strict';
import { test } from 'node:test';
import { cpSync, existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import { compileScreen } from '../src/content/compiler.ts';
import { expandWidgets, PreviewSession } from '../src/content/evaluate.ts';
import { STUDIO, tmpWorkspace, tool } from './helpers.ts';

function fixture(name='gallery') {
  const dir=tmpWorkspace('convergence-');
  cpSync(path.join(STUDIO,'examples/content',name),dir,{recursive:true,filter:f=>!['out','dist'].includes(path.basename(f))});
  return dir;
}
const entry='src/screens/Gallery.tick';
const card='src/components/Card.tick';
const read=(dir:string,file:string)=>readFileSync(path.join(dir,file),'utf8');
const put=(dir:string,file:string,body:string)=>writeFileSync(path.join(dir,file),body);

test('static instances isolate state, internal IDs, scoped selectors and caller slots',()=>{
  const dir=fixture();
  const result=compileScreen(dir,entry);
  assert.deepEqual(result.diagnostics,[]);
  const screen=result.screen!, template=screen.reactive!;
  assert.equal(Object.keys(template.computed).length,2);
  assert.deepEqual(Object.values(template.refs),[0,2]);
  const [a,b]=template.nodes.find(n=>n.id==='gallery')!.children!.slice(0,2).map(c=>c.children!.find(n=>n.setRef)!);
  assert.notEqual(a.setRef,b.setRef);
  assert.equal(result.sourceMap!['left.step'].file,card);
  assert.equal(result.sourceMap!['left.step'].line,5);
  assert.equal(result.sourceMap!.first.file,entry);
  assert.equal(screen.widgets.find(w=>w.id==='first')!.color,'#A2FFFF');
  template.refs[a.setRef!]=7;
  const widgets=expandWidgets(screen,{caption:'One',tags:['A','B']});
  assert.deepEqual(widgets.filter(w=>w.kind==='BUTTON').map(w=>[w.id,w.text]),[['left.step','One / 7'],['right.step','Collection / 2']]);
  assert.equal(widgets.filter(w=>w.id.startsWith('tag')).length,2);
  assert.equal(screen.slots.length,1);
  assert.ok(widgets.some(w=>w.kind==='MODEL_VIEW'));
});

test('props member, caller expression, named fallback, type errors and inert inputs',()=>{
  const dir=fixture();
  const original=read(dir,entry);
  put(dir,card,`<template><Panel style="width:132px;height:96px"><slot name="header"/><slot/>
    <Label id="name" :text="props.title" style="width:80px;height:12px"/></Panel></template>
    <script setup lang="ts">const props = defineProps<{ title:string, initial?:number }>()</script>`);
  const compiled=compileScreen(dir,entry);
  assert.deepEqual(compiled.diagnostics,[]);
  assert.equal(expandWidgets(compiled.screen!,{caption:'Hello',tags:[]}).find(w=>w.id==='left.name')!.text,'Hello');
  for (const [replacement,code] of [['','UI_PROPS'],[':title="1"','UI_PROPS'],[':title="eval(1)"','UI_EXPRESSION']]) {
    put(dir,entry,original.replace(':title="caption"',replacement));
    const result=compileScreen(dir,entry);
    assert.equal(result.screen,undefined);
    assert.equal(result.diagnostics[0].code,code);
  }
});

test('glass, typography, gradients and centered transforms use wire names and units',()=>{
  const dir=fixture();
  const {screen}=compileScreen(dir,entry);
  const style=(id:string)=>screen!.widgets.find(w=>w.id===id)!.style!;
  const expected={backdropBlur:8,gradientAngle:45,bgArgb:'#B0183854',bgMidArgb:'#A0204861',bgGradientEndArgb:'#B009192A',
    borderArgb:'#AAEAFFFF',borderMidArgb:'#5F68C5F8',borderGradientEndArgb:'#9398FFD7',hairlineWidth:.75,
    innerBorderArgb:'#20FFFFFF',glowArgb:'#406ADDFB',glowRadius:6,iridescence:.28};
  for (const [k,v] of Object.entries(expected)) assert.equal(Reflect.get(style('left'),k),v,k);
  const {fontSize,fontFamily,letterSpacing,bold}=style('first');
  assert.deepEqual([fontSize,fontFamily,letterSpacing,bold],[10,'minecraft:default',.5,true]);
  assert.equal(style('left.step').skewX,Math.tan(-5*Math.PI/180));
  assert.equal(style('left.step').skewY,0);
  assert.equal(screen!.widgets.find(w=>w.id==='left.step')!.width,103);
  const bad=['backdrop-filter:blur(33px)','gradient-angle:999','background:linear-gradient(361deg,#112233,#445566)',
    'border-gradient:linear-gradient(#112233,red)','hairline-width:-1px','inner-border-color:blue','glow-color:#xx',
    'glow-radius:65px','iridescence:2','font-size:257px','font-family:"../x"','letter-spacing:-9px',
    'font-weight:heavy','transform:skew(45deg)','transform:scale(0)'];
  put(dir,card,read(dir,card).replace('</style>','Panel{'+bad.join(';')+'}</style>'));
  const result=compileScreen(dir,entry);
  assert.equal(result.screen,undefined);
  assert.equal(result.diagnostics.filter(d=>d.code.startsWith('CSS_')).length,bad.length);
});

test('content_check collects independent diagnostics without publishing a partial screen',()=>{
  const dir=fixture();
  put(dir,entry,`<template><Screen id="errors" provider="gallery" modal title="" style="width:200px;height:180px">
    <Oops id="unknown"/><Label id="bad" :text="missing"/>
    <Panel id="a" style="width:220px;height:20px"/><Panel id="b" style="height:10px"/>
    </Screen></template><style scoped>Label{font-size:500px;unknown:1}</style>`);
  const {data}=tool(dir,'content_check',{project:'.'});
  assert.equal(data.ok,false);
  assert.deepEqual(data.diagnostics.map((d:any)=>d.code),['CSS_VALUE','CSS_PROPERTY','UI_COMPONENT','UI_EXPRESSION','UI_BOUNDS','UI_SIZE']);
  assert.deepEqual(data.screens.map((s:any)=>s.id),['palette']);
});

test('a generated SVG texture works on cold check and in build and bundle',()=>{
  const dir=fixture();
  const file=entry;
  put(dir,file,read(dir,file).replace('</Screen>','<Image id="badge" src="art/icon" style="width:8px;height:8px"/></Screen>'));
  mkdirSync(path.join(dir,'assets/art'),{recursive:true});
  put(dir,'assets/art/art.json','[{"id":"art/icon","source":"icon.svg","width":8,"height":8}]');
  put(dir,'assets/art/icon.svg','<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8"><rect width="8" height="8" fill="#112233"/></svg>');
  const run=(mode:string)=>{
    const result=tool(dir,mode,{project:'.'});
    assert.equal(result.exitCode,0,JSON.stringify(result.data));
    return result.data;
  };
  run('content_check');
  assert.equal(existsSync(path.join(dir,'out/art/icon.png')),false);
  run('content_build');
  run('content_bundle');
  assert.deepEqual(readFileSync(path.join(dir,'dist/bundle/assets/textures/art/icon.png')),readFileSync(path.join(dir,'out/art/icon.png')));
});

test('withDefaults, static attributes, caller-scoped slots and list props',()=>{
  const dir=fixture();
  put(dir,'providers/gallery.json',JSON.stringify({states:{tags:{type:'list',item:'string'}},actions:[]}));
  put(dir,entry,`<template><Screen id="gallery" provider="gallery" title="" modal style="width:200px;height:160px">
    <Card id="row" v-for="tag in tags" :key="tag" :title="tag"><template #header>{{ prefix }}</template></Card>
    </Screen></template><script setup lang="ts">import Card from '../components/Card.tick'
    const prefix=ref('caller')</script>`);
  put(dir,card,`<template><Panel style="top:30px;width:180px;height:80px">
    <Label id="header" style="width:100px;height:15px"><slot name="header">fallback</slot></Label>
    <Label id="body" style="top:20px;width:100px;height:15px">{{ props.title }}</Label>
    <Image id="icon" :src="props.icon" style="top:36px;width:20px;height:20px"/>
    </Panel></template><script setup lang="ts">
    const props=withDefaults(defineProps<{title:string;icon?:string}>(),{icon:'badge'})</script>`);
  const result=compileScreen(dir,entry);
  assert.deepEqual(result.diagnostics,[]);
  const widgets=expandWidgets(result.screen!,{tags:['A','B']});
  assert.deepEqual(widgets.filter(w=>w.kind==='LABEL').map(w=>w.text),['caller','A','caller','B']);
  assert.equal(widgets.find(w=>w.kind==='IMAGE')!.textureAssetId,'badge');
  put(dir,entry,read(dir,entry).replace('<template #header>{{ prefix }}</template>',''));
  assert.equal(expandWidgets(compileScreen(dir,entry).screen!,{tags:['x']}).find(w=>w.kind==='LABEL')!.text,'fallback');
  put(dir,card,read(dir,card).replace('</script>',';const count=ref(0)</script>'));
  assert.equal(compileScreen(dir,entry).screen!.reactive!.nodes[0].children![0].locals!.length,1);
});

test('instance budgets and transformed hit areas fail closed',()=>{
  const dir=fixture();
  const body=read(dir,card);
  put(dir,card,body.replace('const count',Array.from({length:32},(_,i)=>'const v'+i+'=ref(0)').join('\n')+'\nconst count'));
  assert.equal(compileScreen(dir,entry).diagnostics[0].code,'CONTENT_LIMIT');
  put(dir,card,body.replace('left:12px','left:0px').replace('skew(-5deg,0deg) scale(.95)','skew(25deg)'));
  assert.equal(compileScreen(dir,entry).diagnostics[0].code,'UI_BOUNDS');
  put(dir,card,body.replace('width:132px','transform:scale(2);width:132px'));
  assert.equal(compileScreen(dir,entry).diagnostics[0].code,'CSS_TRANSFORM');
});

test('P1-B gallery and palette compile into ordinary v2 styles, slots, local refs and typed themes',()=>{
  const dir=fixture();
  const screen=compileScreen(dir,entry).screen!;
  assert.equal(screen.widgets[0].style?.bgArgb,'#00000000');
  assert.deepEqual(screen.slots.map(s=>[s.index,s.x,s.y,s.locked]),[[0,141,133,false]]);
  const frame=screen.widgets.find(w=>w.id==='_slotFrame0')!;
  assert.deepEqual([frame.width,frame.height,frame.style?.hoverStyle?.borderArgb],[18,18,'#FFFFFF']);
  const file='src/screens/Palette.tick',src=read(dir,file);
  const palette=compileScreen(dir,file).screen!;
  assert.ok(palette.widgets.find(w=>w.id==='switch')!.style?.toggle);
  for (const [theme,accent] of ['#8DEDE4','#E7A5FB','#F1CA73'].entries()) {
    const widgets=expandWidgets(palette,{theme,tags:['a','b']});
    assert.equal(widgets[0].style?.borderArgb,accent);
    assert.equal(widgets[1].color,accent);
    assert.deepEqual(widgets.slice(-2).map(w=>[w.text,w.x,w.y]),[['a / 0',6,6],['b / 0',6,32]]);
  }
  assert.equal(expandWidgets(palette,{tags:['a'],show:false}).at(-1)!.style?.opacity,.35);
  for (const bad of ['unknown: !show','dimmed: theme','dimmed: evil()']) {
    put(dir,file,src.replace('dimmed: !show',bad));
    assert.ok(!compileScreen(dir,file).screen,bad);
  }
  for (const bad of ['width: 0','opacity: show','opacity: "oops"','background: true','...theme','background: evil()']) {
    put(dir,file,src.replace('color: accent',bad));
    assert.ok(!compileScreen(dir,file).screen,bad);
  }
});

test('P1-B shared viewport, inverse picking, keyed flow and budgets',async()=>{
  const {placement,contains}=await import('../src/content/preview-layout.ts');
  const file='test/fixtures/ui-layout.json',raw=read(path.join(STUDIO,'agent'),file);
  const peer=path.join(STUDIO,'../tickstage-link/mod-core/src/test/resources/ui-layout.json');
  if (existsSync(peer)) assert.equal(readFileSync(peer,'utf8'),raw);
  const vectors=JSON.parse(raw);
  for (const [width,height,guiScale,anchor,safeArea,x,y,scale] of vectors.viewports) {
    const p=placement({width:300,height:240,reactive:{nodes:[{anchor,safeArea}]}} as any,{width,height,guiScale});
    assert.deepEqual([p.x,p.y],[x,y]); assert.ok(Math.abs(scale-p.scale)<1e-6);
  }
  for (const [w,h,sx,sy,z,x,y,expected] of vectors.hits) assert.equal(contains(x,y,w,h,sx,sy,z),expected);
  const screen:any={reactive:vectors.template,widgets:[{id:'row',x:6,y:5,width:20,height:10,kind:'BUTTON',style:{}}]};
  const run=(rows:string[])=>expandWidgets(screen,{rows});
  for (const [rows,expected] of vectors.cases) assert.deepEqual(run(rows).map(w=>[w.id,w.x,w.y]),expected);
  const group=vectors.template.nodes[0];
  Object.assign(group,{gridCols:2,columns:[30,32]});
  for (const [direction,rows,expected] of vectors.flows) {
    group.direction=direction;
    assert.deepEqual(run(rows).map(w=>[w.x,w.y]),expected);
  }
  group.direction='column';
  const full=Array.from({length:vectors.full[0]},(_,i)=>String(i));
  assert.equal(run(full).at(-1)!.y,vectors.full[1]);
  assert.throws(()=>run([...full,'extra']));
  assert.throws(()=>run(['dup','dup']));
  const row=vectors.template.nodes[0].children[0];
  row.locals=['a','b','c','d','e'];
  assert.throws(()=>run(full),/局部状态/);
  row.locals=['count'];
  group.children.push({...row,id:'other',locals:['different']});
  assert.throws(()=>run(full),/局部状态/);
  group.children.pop();
  row.flowBox[5]=1;
  assert.throws(()=>run(['a','b']),/重叠/);
});

test('P1-B flex, grid, percentages, constraints, margin and scaled flow serialize deterministic boxes',()=>{
  const dir=fixture(),file='src/screens/Palette.tick';
  put(dir,file,`<template><Screen id="flow" provider="palette" modal title="" style="width:200px;height:120px;background:transparent;display:grid;grid-template-columns:1fr 1fr;padding:10px;gap:4px">
    <Panel id="cell" style="width:100%;max-width:80px;height:50%;min-height:60px" />
    <Panel id="abs" style="position:absolute;left:140px;top:66px;width:10px;height:10px" />
    <div id="line" style="width:88px;height:40px;display:flex;gap:2px;padding:2px">
      <Button id="row" v-for="tag in tags" :key="tag" @click="v = !v" style="margin:2px;width:30px;height:20px;transform:scale(.8) skew(5deg)"/>
    </div></Screen></template><script setup lang="ts">const v=ref(false)</script>`);
  const result=compileScreen(dir,file);
  assert.deepEqual(result.diagnostics,[]);
  const widgets=expandWidgets(result.screen!,{tags:['a','b']});
  assert.deepEqual(widgets.slice(1).map(w=>[w.x,w.y,w.width,w.height]),[[10,10,80,60],[150,76,10,10],[109,16,24,16],[145,16,24,16]]);
});

test('P1-B preview host retains keyed state while hidden and disposes removed rows',()=>{
  const dir=fixture(),file='src/screens/Palette.tick';
  const screen=compileScreen(dir,file).screen!, session=new PreviewSession();
  const rows=(tags:string[],show=true)=>expandWidgets(screen,{tags,show},session).filter(w=>w.id.startsWith('row:')).map(w=>w.text);
  assert.deepEqual(rows(['a','b']),['a / 0','b / 0']);
  assert.ok(session.click('row:1:a'));
  assert.deepEqual(rows(['b','a']),['b / 0','a / 1']);
  assert.deepEqual(rows(['a'],false),[]);
  assert.equal(session.click('row:1:a'),false);
  assert.deepEqual(rows(['a']),['a / 1']);
  rows([]);
  assert.deepEqual(rows(['a']),['a / 0']);
  assert.ok(session.click('row:1:a'));
  put(dir,file,read(dir,file).replace('v-show','v-if'));
  expandWidgets(compileScreen(dir,file).screen!,{tags:['a'],show:false},session);
  assert.equal(session.locals.size,0);
  assert.deepEqual(rows(['a']),['a / 0']);
  session.close();
  assert.equal(session.locals.size,0);
});

test('virtual fixed rows window at the start, middle and end of 256 items',()=>{
  const dir=fixture();
  put(dir,entry,read(dir,entry).replace('<div id="tags">','<ScrollList id="tags" virtual row-height="14" overscan="1">').replace('</div>','</ScrollList>'));
  const result=compileScreen(dir,entry);
  assert.deepEqual(result.diagnostics,[]);
  const tags=Array.from({length:256},(_,i)=>String(i));
  const draw=(offset:number)=>expandWidgets(result.screen!,{caption:'A',tags},undefined,{tags:offset});
  assert.equal(draw(0).find(w=>w.id==='tags')!.contentHeight,3584);
  assert.deepEqual(draw(0).filter(w=>w.id.startsWith('tag:')).map(w=>w.text),tags.slice(0,4));
  assert.deepEqual(draw(1400).filter(w=>w.id.startsWith('tag:')).map(w=>w.text),tags.slice(99,104));
  assert.equal(draw(9999).filter(w=>w.id.startsWith('tag:')).at(-1)!.y,3570);
  put(dir,entry,read(dir,entry).replace('overscan="1"','overscan="17"'));
  assert.ok(compileScreen(dir,entry).diagnostics.some(d=>d.code==='UI_LIST'));
});
