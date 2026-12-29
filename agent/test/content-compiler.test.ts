import { test } from 'node:test';
import type { TestContext } from 'node:test';
import assert from 'node:assert/strict';
import { mkdirSync, mkdtempSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { compileScreen } from '../src/content/compiler.ts';

const sfc = `<template>
<Screen id="forge.main" title="Astral Forge" inventory-x="51" inventory-y="142" provider="forge">
  <div id="items">
    <ItemSlot id="weapon" index="0" label="Weapon" />
    <ItemSlot id="core" index="1" label="Core" />
  </div>
  <Label id="status">{{ status }}</Label>
  <Button id="upgrade" :enabled="canUpgrade" @click="go">Forge</Button>
</Screen>
</template>
<style scoped>
:root { width:264px; height:228px; --gold:#ffcc66; color:var(--gold) }
#items { left:46px; top:42px; width:96px; height:18px; display:flex; gap:60px }
#status { left:12px; top:92px; width:128px; height:14px }
Button { left:176px; top:89px; width:72px; height:23px }
#core { color: #FF9955 }
</style>
<script setup lang="ts">
const go = useAction('forge.upgrade')
</script>`;

function fixture(t: TestContext) {
  const root = mkdtempSync(path.join(tmpdir(),'tickstage-content-'));
  t.after(()=>rmSync(root,{recursive:true,force:true}));
  mkdirSync(path.join(root,'providers'));
  writeFileSync(path.join(root,'providers/forge.json'),JSON.stringify({
    actions:['forge.upgrade'],states:{status:'string',canUpgrade:'boolean',progress:'number'},
  }));
  const compile = (source: string) => {
    writeFileSync(path.join(root,'Main.tick'),source);
    return compileScreen(root,'Main.tick');
  };
  return {root,compile};
}

test('v1 content screen matches the shared Paper exchange vector without source metadata',t=>{
  const {compile} = fixture(t);
  const result = compile(sfc);
  assert.deepEqual(result.diagnostics,[]);
  assert.deepEqual(result.screen,{
    version:1,id:'forge.main',provider:'forge',title:'Astral Forge',width:264,height:228,
    inventory:{x:51,y:142},
    slots:[
      {id:'weapon',index:0,x:46,y:42,label:'Weapon',color:'#FFCC66',locked:false},
      {id:'core',index:1,x:124,y:42,label:'Core',color:'#FF9955',locked:false},
    ],
    widgets:[
      {id:'status',kind:'LABEL',x:12,y:92,width:128,height:14,text:'{{status}}',color:'#FFCC66'},
      {id:'upgrade',kind:'BUTTON',x:176,y:89,width:72,height:23,text:'Forge',color:'#FFCC66',action:'forge.upgrade',enabled:'canUpgrade'},
    ],
  });
  assert.equal(result.sourceMap!.upgrade.line,8);
  assert.deepEqual(compile(sfc),result);
});

test('invalid CSS, unknown states/actions, invalid slots, unsupported directives and clipped UI never compile',t=>{
  const {compile} = fixture(t);
  for (const [from,to,code] of [
    ['#ffcc66','green','CSS_VALUE'], ['left:12px','leeft:12px','CSS_PROPERTY'],
    ['var(--gold)','var(--missing)','CSS_VARIABLE'], ['index="1"','index="0"','UI_DUPLICATE_SLOT'],
    ['width:72px','width:172px','UI_BOUNDS'], ['id="upgrade"','id="status"','UI_DUPLICATE_ID'],
    ['canUpgrade','status','UI_STATE'], ['{{ status }}','{{ status.toString() }}','UI_STATE'],
    ['forge.upgrade','forge.cheat','UI_ACTION'], ['@click','v-if','UI_ATTRIBUTE'],
    ['top:89px','top:143px','UI_OVERLAP'], ['width:264px','width:180px','UI_INVENTORY'],
  ]) {
    const result = compile(sfc.replace(from,to));
    assert.equal(result.screen,undefined,from);
    assert.equal(result.diagnostics[0].code,code,from);
    assert.equal(result.diagnostics[0].file,'Main.tick');
    assert.ok(result.diagnostics[0].line > 1 && result.diagnostics[0].column > 0);
  }
});

test('embedded TS is inert and import references cannot escape the project',t=>{
  const {root,compile} = fixture(t);
  const malicious = sfc.replace('const go','throw new Error("must never execute")\nconst go');
  assert.equal(compile(malicious).diagnostics[0].code,'TS_UNSUPPORTED');
  symlinkSync(tmpdir(),path.join(root,'outside'));
  for (const src of ['outside/test.css','../other.css','/tmp/test.css']) {
    const result = compile(sfc.replace(/<style[\s\S]*?<\/style>/,'<style scoped src="'+src+'"/>'));
    assert.equal(result.diagnostics[0].code,'CONTENT_PATH');
  }
  const cycle = compile(sfc.replace('const go',"import Loop from './Main.tick'\nconst go").replace('<Button','<Loop').replace('</Button','</Loop'));
  assert.equal(cycle.diagnostics[0].code,'COMPONENT_CYCLE');
});

test('external template, scoped reusable component and column flex preserve caller origin',t=>{
  const {root,compile} = fixture(t);
  writeFileSync(path.join(root,'Action.tick'),'<template><Button><slot /></Button></template><style scoped>Button{color:#123456;width:72px;height:23px}</style>');
  writeFileSync(path.join(root,'main.html'),sfc.split('<template>')[1].split('</template>')[0].replace('<Button','<Action').replace('</Button','</Action'));
  const result = compile(sfc.replace(/<template>[\s\S]*?<\/template>/,'<template src="./main.html" />')
    .replace('const go',"import Action from './Action.tick'\nconst go")
    .replace('Button {','Action {').replace('width:96px; height:18px; display:flex; gap:60px','width:18px; height:44px; display:flex; flex-direction:column; gap:8px'));
  assert.deepEqual(result.diagnostics,[]);
  assert.equal(result.screen!.slots[1].y,68);
  assert.equal(result.screen!.widgets[1].color,'#123456');
  assert.equal(result.sourceMap!.upgrade.file,'main.html');
});

test('unknown useAction is diagnosed at declaration even when no control uses it',t=>{
  const {root,compile} = fixture(t);
  const invalid = "const unused = useAction('forge.invalid')";
  const inline = compile(sfc.replace('const go',invalid + '\nconst go'));
  assert.equal(inline.screen,undefined);
  assert.equal(inline.diagnostics[0].code,'UI_ACTION');
  assert.equal(inline.diagnostics[0].line,19);
  writeFileSync(path.join(root,'bindings.ts'),"const go = useAction('forge.upgrade')\n\n  " + invalid);
  const external = compile(sfc.replace(/<script[\s\S]*$/,'<script setup lang="ts" src="./bindings.ts" />'));
  assert.equal(external.screen,undefined);
  const d = external.diagnostics[0];
  assert.deepEqual([d.code,d.file,d.line,d.column],['UI_ACTION','bindings.ts',3,3]);
});

test('v2 modal emits clipped children, CSS states, preset animation and exact grid positions',t=>{
  const {compile} = fixture(t);
  const source = `<template>
    <Screen modal id="shop" provider="forge" title="Shop">
      <ScrollList id="list" content-height="90">
        <Button id="pick" @click="go">Pick</Button>
        <TextInput id="name" placeholder="Name" max-length="6"/>
      </ScrollList>
      <Panel id="preview"><ModelView id="blade" model-id="Aurora" auto-rotate/><Image id="coin" src="gold" fit="cover"/></Panel>
    </Screen>
  </template>
  <style scoped>
    @keyframes fade-in { from { opacity: 0 } to { opacity: 1 } }
    Screen { width: 222px; height: 100px; padding: 30px 8px 0; display: grid; grid-template-columns: repeat(2, 1fr); gap: 6px }
    ScrollList { height: 60px; display: flex; flex-direction: column; gap: 4px }
    Button { width: 100%; height: 40px; background: linear-gradient(#112233,#445566); transition: all 180ms; animation: fade-in .5s }
    Button:hover { background: #556677; transform: scale(1.05) }
    Button:active { color: #123456 }
    Button:disabled { opacity: .35 }
    TextInput { width: 90%; height: 44px }
    Panel { height: 60px; display: flex; align-items: center; border: 1px solid #FFFFFF; border-radius: 3px }
    ModelView { width: 55px; height: 60px }
    Image { flex-grow: 1; margin: 5px; height: 20px }
  </style>
  <script setup lang="ts">const go = useAction('forge.upgrade')</script>`;
  const result = compile(source);
  assert.deepEqual(result.diagnostics,[]);
  const screen = result.screen!;
  assert.equal(screen.version,2);
  assert.equal(screen.inventory,null);
  assert.deepEqual(screen.widgets.map(w=>[w.id,w.x,w.y,w.width,w.height]),[
    ['list',8,30,100,60],['pick',0,0,100,40],['name',0,44,90,44],
    ['preview',114,30,100,60],['blade',114,30,55,60],['coin',174,50,35,20]
  ]);
  assert.equal(screen.widgets[2].scrollParentId,'list');
  const style = screen.widgets[1].style!;
  assert.equal(style.bgGradientEndArgb,'#445566');
  assert.equal(style.hoverStyle?.scale,1.05);
  assert.equal(style.activeStyle?.textColorArgb,'#123456');
  assert.equal(style.disabledOpacity,.35);
  assert.equal(style.animDurationMs,500);
  for (const [before,after,code] of [
    ['max-length="6"','max-length="257"','UI_ATTRIBUTE'],['height: 44px','height: 55px','UI_BOUNDS'],
    ['opacity: 1','opacity: .5','CSS_KEYFRAMES'],['border-radius','border-radios','CSS_PROPERTY'],
    ['scale(1.05)','scale(9)','CSS_VALUE'],['repeat(2, 1fr)','180px 180px','UI_BOUNDS'],
  ]) {
    const error = compile(source.replace(before,after)).diagnostics[0];
    assert.equal(error.code,code);
    assert.ok(error.file==='Main.tick' && error.line>1 && error.column>0 && error.hint);
  }
});

test('v2 armory has a static asset-backed preview and server-owned action bindings',()=>{
  const root = path.resolve(import.meta.dirname,'../../examples/content/armory');
  const result = compileScreen(root,'src/screens/armory.tick');
  assert.deepEqual(result.diagnostics,[]);
  const {widgets} = result.screen!;
  assert.equal(widgets.find(w=>w.id==='blade')?.animClip,'idle');
  assert.equal(widgets.find(w=>w.id==='engraving')?.maxLength,16);
  assert.equal(widgets.filter(w=>w.scrollParentId==='list').length,10);
  assert.equal(widgets.find(w=>w.id==='purchase')?.action,'buy');
});

test('decorated buttons validate pixel bounds, sounds and shader inputs',async t=>{
  const {compile}=fixture(t);
  const source=`<template><Screen modal id="shop" provider="forge" title="Shop">
    <Button id="buy" shader="satin" @click="go">Buy</Button>
  </Screen></template>
  <style scoped>
  Screen {width:200px;height:90px}
  Button {top:30px;width:90px;height:30px;border:1px solid #FFEEDD;border-gradient-end:#887733;
    corner-color:#FFEEDD;corner-size:3px;shadow-color:#BB000000;shadow-offset-x:-16px;shadow-offset-y:4px;
    shadow-spread:9px;hover-sound:ui/hover;click-sound:"ui:click"}
  </style><script setup lang="ts">const go=useAction('forge.upgrade')</script>`;
  const result=compile(source);
  assert.deepEqual(result.diagnostics,[]);
  const s=result.screen!.widgets[0].style!;
  assert.deepEqual([s.shader,s.borderGradientEndArgb,s.cornerColorArgb,s.cornerSize,s.shadowArgb,s.shadowOffsetX,
    s.shadowOffsetY,s.shadowSpread,s.hoverSound,s.clickSound],['satin','#887733','#FFEEDD',3,'#BB000000',-16,4,9,'ui/hover','ui:click']);
  const {renderLayout,bindScreen}=await import('../src/content-preview.ts');
  assert.ok(renderLayout(bindScreen(result.screen!,{},{})).length>100);
  for (const [from,to] of [['-16px','-17px'],['3px','17px'],['9px','17px'],['ui/hover','../bad'],['ui:click','x::y']])
    assert.equal(compile(source.replace(from,to)).diagnostics[0].code,'CSS_VALUE');
  const {validateShader}=await import('../src/content/shader.ts');
  const shader='uniform vec2 uMouse; uniform vec2 uResolution; uniform float uHover; uniform float uPress; uniform vec4 uColor; void main(){}';
  validateShader('satin.fsh',shader);
  for (const value of ['vec4 uMouse','float uUnknown','vec2 uPress'])
    assert.throws(()=>validateShader('satin.fsh',shader.replace('vec2 uMouse',value)));
});

test('tooltip providers accept one comparison and up to twelve detail rows',async t=>{
  const {compile}=fixture(t);
  const result=compile(`<template><Tooltip id="tip" match-rarity="*">
    <Label id="hint" :text="item.detailHint"/><Label id="other" :text="item.compare.title"/>
  </Tooltip></template><style scoped>Tooltip{width:184px;height:90px} Label{width:100px;height:12px} #other{top:16px}</style>`);
  assert.deepEqual(result.diagnostics,[]);
  const {bindScreen}=await import('../src/content-preview.ts');
  const bind=(item:unknown)=>bindScreen(result.screen!,result.provider!.states,{item});
  assert.equal(bind({title:'Test'}).widgets[1].text,'[Shift] 详情');
  assert.equal(bind({compare:{title:'Equipped',details:Array(12).fill('ok')}}).widgets[2].text,'Equipped');
  for (const item of [{details:Array(13).fill('bad')},{compare:{compare:{}}},{compare:{stats:Array(9).fill('bad')}}])
    assert.throws(()=>bind(item));
});
