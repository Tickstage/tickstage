import sharp from 'sharp';
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {cpSync,readFileSync,writeFileSync,readdirSync} from 'node:fs';
import path from 'node:path';
import {STUDIO,tmpWorkspace,tool} from './helpers.ts';
import {compileScreen} from '../src/content/compiler.ts';
import {expandWidgets} from '../src/content/evaluate.ts';
import {compileRules} from '../src/content/rules.ts';

function fixture() {
  const dir=tmpWorkspace('motion-');
  cpSync(path.join(STUDIO,'examples/content/showcase'),dir,{recursive:true,filter:f=>!['out','dist'].includes(path.basename(f))});
  return dir;
}
test('showcase compiles all hosts and evaluates search, purchase, toggle and three theme states',async()=>{
  const dir=fixture(),rules=compileRules(dir);
  const files=readdirSync(path.join(dir,'src/screens'));
  assert.equal(files.length,12);
  const pages=new Map();
  for(const f of files){
    const result=compileScreen(dir,'src/screens/'+f,rules);
    assert.deepEqual(result.diagnostics,[]);
    const s=result.screen!;
    const state=rules.get(s.provider)!.preview;
    assert.ok(expandWidgets(s,state).length>0);
    pages.set(s.id,s);
  }
  const state=rules.get('harbor')!.preview;
  const widget=(page:string,id:string,data:Record<string,unknown>)=>expandWidgets(pages.get(page),{...state,...data}).find(w=>w.id===id)!;
  assert.equal(widget('shop','buy',{paid:true}).enabled,false);
  assert.equal(widget('shop','buy',{paid:false,query:'水晶'}).enabled,true);
  assert.equal(widget('shop','gem',{query:'x'}).style?.opacity,.18);
  assert.equal(widget('closet','wear',{wearing:true}).on,true);
  assert.equal(new Set(['glass','pixel','porcelain'].map(theme=>widget('loom','surface',{theme}).style?.bgArgb)).size,3);
  const lanes=pages.get('loom').reactive.nodes.find((n:any)=>n.id==='loom').children.find((n:any)=>n.id==='surface').motion;
  assert.deepEqual(lanes.map((t:any)=>[t.signal,t.track]),[['change:theme','wipe'],['change:theme','sweep']]);
  assert.equal(widget('loom','status',{fill:1}).text,'100%');
  assert.equal(widget('loom','infuse',{fill:1}).text,'共鸣完成');
  assert.equal(widget('loom','infuseMark',{fill:1}).kind,'IMAGE');
  assert.equal(widget('loom','infuseMark',{fill:.5}),undefined);
  assert.equal(widget('loom','light2',{fill:1}).style.opacity,1);
  assert.equal(widget('loom','light2',{fill:0.5}).style.opacity,0.1);
  assert.equal(widget('loom','surface',{theme:'pixel'}).style.borderRadius,0);
  assert.equal(widget('loom','surface',{theme:'glass'}).style.backdropBlur,18);
  assert.equal(widget('shop','buyQuartz',{selection:1}).action,'quartz');
  assert.equal(widget('shop','buyPrism',{selection:2}).action,'prism');
  const heading=widget('contract','name',{}).style;
  assert.equal(heading.fontFamily,'minecraft:aether_serif');
  assert.equal(heading.fontSize,16.5);
  assert.equal(heading.shadowArgb,'#BE041119');
  assert.equal(heading.shadowSpread,2);
  assert.equal(widget('shop','matches',{query:'碎片'}).text,'2 件藏品');
  assert.equal(widget('shop','matches',{query:'石英'}).text,'1 件藏品');
  assert.equal(widget('shop','quartz',{query:'石英',paid:false}).enabled,true);
  assert.equal(widget('shop','prism',{query:'石英',paid:false}).enabled,false);
  assert.equal(pages.get('cadence').host.timingId,'meter');
  assert.equal(rules.get('foundry')!.pack.rules[0].on,'slot');
  const result=tool(dir,'content_bundle',{project:'.'}).data;
  assert.equal(result.ok,true);
  assert.ok(result.art.length>=30 && result.art.length<=96);
  let pixels=0;
  for (const art of result.art) {
    const png=readFileSync(path.join(dir,art.file));
    const w=png.readUInt32BE(16),h=png.readUInt32BE(20);
    assert.ok(w<=2048 && h<=2048);
    pixels+=w*h;
  }
  assert.ok(pixels<=16777216);
  for (const id of ['line','divider']) {
    const file=widget('shop',id,{}).textureAssetId+'.png';
    const {data,info}=await sharp(path.join(dir,'out',file)).extractChannel('alpha').raw().toBuffer({resolveWithObject:true});
    const x=id==='line'?info.width/4:info.width/2,y=id==='line'?info.height/2:Math.floor(info.height/4);
    assert.ok(data[y*info.width+x]>0,id+' should extend beyond its center ornament');
  }
  assert.equal(tool(dir,'content_build',{project:'.'}).data.art.every((a:any)=>a.hit),true);
});
test('rejects unsafe SVG, excessive expansion, invalid signals and undeclared slots',()=>{
  const dir=fixture();
  const file=path.join(dir,'src/screens/Compass.tick'),source=readFileSync(file,'utf8');
  for(const [a,b,code] of [
    ['<line ','<line onclick="bad" ','ART_UNSAFE'],
    ['<line ','<image ','ART_UNSAFE'],
    ['var(--gold)','url(https://invalid)','ART_UNSAFE'],
    ['i in 60','i in 513','ART_LOOP'],
    ['enter spin','state:missing spin','UI_MOTION'],
    ['0 46000','0 61000','UI_MOTION'],
    ['enter spin','enter script','UI_MOTION']
  ]){
    writeFileSync(file,source.replace(a,b));
    const {diagnostics}=tool(dir,'content_check',{project:'.'}).data;
    assert.ok(diagnostics.some((d:any)=>d.code===code),JSON.stringify(diagnostics));
  }
  const rules=path.join(dir,'src/rules/forge.ts');
  writeFileSync(rules,readFileSync(rules,'utf8').replace('slot0','slot1'));
  assert.throws(()=>compileRules(dir));
});

test('scoped custom properties reach component SVG and missing handoff targets fail bundle validation',()=>{
  const dir=fixture();
  const hud=path.join(dir,'src/screens/HarborHud.tick');
  writeFileSync(hud,readFileSync(hud,'utf8').replace('Hud {','Hud { --gold:#FA3900;'));
  const check=tool(dir,'content_check',{project:'.'}).data;
  assert.ok(check.ok,JSON.stringify(check.diagnostics));
  assert.ok(check.art.some((a:any)=>a.tokens['--gold']==='#FA3900'));
  const forge=path.join(dir,'src/screens/Forge.tick');
  writeFileSync(forge,readFileSync(forge,'utf8').replace('handoff="cadence"','handoff="guard"'));
  assert.ok(tool(dir,'content_bundle',{project:'.'}).data.diagnostics.some((d:any)=>d.code==='UI_MOTION'));
});

test('dev graph invalidates dependent components, rule users, external styles and inline SVG only',async()=>{
  const {devCompiler}=await import('../src/content-tools.ts');
  const {toolEnv}=await import('../src/tools.ts');
  const root=fixture(),build=devCompiler(root,toolEnv(root));
  const file='src/screens/Contract.tick',css='src/screens/contract.css';
  const read=(file:string)=>readFileSync(path.join(root,file),'utf8');
  const put=(file:string,text:string)=>writeFileSync(path.join(root,file),text);
  const [body,style]=read(file).split('<style scoped>');
  put(css,style.split('</style>')[0]);
  put(file,body+'<style scoped src="./contract.css"></style>');
  assert.equal(build([]).rebuilt.length,12);
  put(css,read(css).replace('#E1FAFF','#E2FAFF'));
  const a=build([css]);
  assert.deepEqual(a.rebuilt,[file]);
  assert.ok(a.timingMs.entries>=0 && a.changed.some((f:any)=>f.name==='contract.screen.json'));
  assert.deepEqual(build(['src/rules/forge.ts']).rebuilt,['src/screens/Cadence.tick','src/screens/Forge.tick']);
  assert.equal(build(['src/components/Star.tick']).rebuilt.length,7);
  assert.equal(build(['src/themes/colors.css']).rebuilt.length,0);
  put(file,read(file).replace('M0 8','M1 8'));
  const b=build([file]);
  assert.deepEqual(b.rebuilt,[file]);
  assert.ok(b.removed.some((f:string)=>f.endsWith('.png')));
  const delta=read(b.delta);
  put(file,'<broken>');
  assert.equal(build([file]).ok,false);
  assert.equal(read(b.delta),delta);
});

test('inline SVG uses effective sampling scale for logical size, raster budgets and cache identity',()=>{
  const dir=fixture(),file=path.join(dir,'src/screens/Contract.tick');
  const base=readFileSync(file,'utf8');
  const ids=new Set<string>();
  for (const [width,scale,expected] of [[180,0,3],[180,1,1],[180,2,2],[180,3,3],[180,4,4],[683,0,2],[1025,0,1],[1024,4,2]]) {
    writeFileSync(file,base.replace('width="180"',`width="${width}" ${scale?'scale="'+scale+'"':''}`).replace('left:22px;top:16px','left:22px;top:16px;width:180px'));
    const result=tool(dir,'content_build',{project:'.'}).data;
    assert.ok(result.ok,JSON.stringify(result.diagnostics));
    const screen=compileScreen(dir,'src/screens/Contract.tick',compileRules(dir)).screen!;
    const image=screen.widgets.find(w=>w.id==='trim')!;
    assert.equal(image.width,180);
    const png=readFileSync(path.join(dir,'out',image.textureAssetId+'.png'));
    assert.equal(png.readUInt32BE(16),width*expected);
    assert.equal(png.readUInt32BE(20),16*expected);
    if (width===180) {
      if (scale===3) assert.ok(ids.has(image.textureAssetId!));
      ids.add(image.textureAssetId!);
    }
  }
  assert.equal(ids.size,4);
  for (const [from,to,code] of [['<Svg ','<Svg scale="5" ','ART_SIZE'],['text-shadow:0 1px 2px','text-shadow:0 1px 20px','CSS_VALUE']]) {
    writeFileSync(file,base.replace(from,to));
    const result=tool(dir,'content_check',{project:'.'}).data;
    assert.ok(result.diagnostics.some((d:any)=>d.code===code),JSON.stringify(result.diagnostics));
  }
});
