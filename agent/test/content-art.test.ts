import assert from 'node:assert/strict';
import { cpSync, existsSync, mkdirSync, readFileSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import { test } from 'node:test';
import { readPng } from '../src/png.ts';
import { tree } from '../src/revisions.ts';
import { fileSha256, writeJson } from '../src/util.ts';
import { STUDIO, tmpWorkspace, tool } from './helpers.ts';

function fixture() {
  const root=tmpWorkspace('art-');
  const file=(name:string)=>path.join(root,name);
  const guide=tool(root,'content_schema',{topic:'guide'}).data;
  for (const [name,contents] of Object.entries<string>(guide.files)) {
    mkdirSync(path.dirname(file(name)),{recursive:true});
    writeFileSync(file(name),contents);
  }
  const tick=file('src/screens/Forge.tick');
  writeFileSync(tick,readFileSync(tick,'utf8').replace('<Screen ','<Screen version="2" ')
    .replace('Screen {','Screen { background-image: url("art/base");')
    .replace('</style>','#upgrade:hover { background-image: url(art/hot) }\n#upgrade:disabled { background-image: url("hand") }\n</style>'));
  mkdirSync(file('assets/art'),{recursive:true});
  mkdirSync(file('assets/textures'));
  mkdirSync(file('src/themes'));
  cpSync(path.join(STUDIO,'examples/content/expedition/assets/textures/orbit.png'),file('assets/textures/hand.png'));
  const manifest=file('assets/art/art.json');
  const items=['base','hot'].map(name=>({id:'art/'+name,source:name+'.svg',width:16,height:12,scale:2}));
  writeJson(manifest,items);
  const svg=file('assets/art/base.svg');
  const source=(color:string)=>'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 12">\n  <circle cx="8" cy="6" r="4" fill="'+color+'"/>\n</svg>';
  writeFileSync(svg,source('var(--gold)'));
  writeFileSync(file('assets/art/hot.svg'),source('{{theme.hot}}'));
  const theme=(gold:string)=>writeFileSync(file('src/themes/main.css'),':root { --gold: '+gold+'; --hot: #FF0033 }');
  theme('#FFAABB');
  writeJson(file('tickstage.content.json'),{version:1,id:'forge',namespace:'forge',content:['src/screens/*.tick']});
  const run=(name='content_bundle',args={})=>tool(root,name,{project:'.',...args}).data;
  return {root,file,items,manifest,svg,theme,run,state:guide.state};
}

test('art compiles transparently, bundles deterministically and tracks only used theme variables',()=>{
  const {file,run,theme,state}=fixture();
  const check=run('content_check');
  assert.ok(check.ok,JSON.stringify(check));
  assert.equal(existsSync(file('out')),false);
  const before=tree(file('assets'));
  const first=run();
  assert.ok(first.ok,JSON.stringify(first));
  const image=readPng(file('out/art/base.png'));
  assert.deepEqual([image.width,image.height,image.rgba[3]],[32,24,0]);
  assert.ok(image.rgba.some((v,i)=>i%4===3 && v===255));
  assert.equal(fileSha256(file('dist/bundle/assets/textures/art/base.png')),first.art[0].sha256);
  assert.ok(!existsSync(file('dist/bundle/assets/art')));
  rmSync(file('out'),{recursive:true});
  rmSync(file('dist'),{recursive:true});
  assert.equal(run().bundleSha256,first.bundleSha256);
  assert.deepEqual(run().art.map((a:any)=>a.hit),[true,true]);
  const preview=run('content_preview',{state});
  assert.ok(preview.ok);
  theme('#2244EE');
  const changed=run('content_build',{preview:{state}});
  assert.notEqual(changed.image,preview.image);
  assert.deepEqual(changed.art.map((a:any)=>a.hit),[false,true]);
  assert.notEqual(changed.art[0].sha256,first.art[0].sha256);
  assert.equal(changed.art[1].sha256,first.art[1].sha256);
  assert.notEqual(run().bundleSha256,first.bundleSha256);
  assert.deepEqual(tree(file('assets')),before);
  writeFileSync(file('out/art/hot.png'),'corrupt');
  assert.deepEqual(run().art.map((a:any)=>a.hit),[true,false]);
  assert.equal(fileSha256(file('out/art/hot.png')),first.art[1].sha256);
});

test('unsafe SVG diagnostics retain exact position, previous output and exclude external references',()=>{
  const {svg,file,run}=fixture();
  assert.ok(run().ok);
  const before=tree(file('dist'));
  for (const value of ['<script/>','onload="f()"','href="../outside"','xlink:href="file:///etc/a"','@import "foo"',
    'https://example.org','http://test','//cdn','file:///tmp','url(../bad)','<!DOCTYPE svg>','<image/>','href="data:a"','onclick="x"']) {
    writeFileSync(svg,'<svg>\n   '+value+'\n</svg>');
    const d=run().diagnostics[0];
    assert.deepEqual([d.code,d.file,d.line,d.column],['ART_UNSAFE','assets/art/base.svg',2,4],value);
    assert.ok(d.hint && d.message);
  }
  writeFileSync(svg,'a'.repeat(524289));
  assert.equal(run().diagnostics[0].code,'CONTENT_LIMIT');
  assert.deepEqual(tree(file('dist')),before);
});

test('reject unsafe paths, links, dimensions, missing states and duplicate hand-authored textures',()=>{
  const {run,file,svg,manifest,items}=fixture();
  for (const change of [{source:'../escape.svg'},{source:'/tmp/a.svg'},{id:'art/../a'},{width:1025},{scale:3}]) {
    writeJson(manifest,[{...items[0],...change}]);
    assert.match(run().diagnostics[0].code,/^ART_(MANIFEST|SIZE)$/);
  }
  writeJson(manifest,[items[0]]);
  assert.equal(run('content_check').diagnostics[0].code,'MISSING_ASSET');
  writeJson(manifest,items);
  mkdirSync(file('assets/textures/art'));
  const duplicate=file('assets/textures/art/base.png');
  writeFileSync(duplicate,'original');
  assert.equal(run().diagnostics[0].code,'ART_DUPLICATE');
  assert.equal(readFileSync(duplicate,'utf8'),'original');
  rmSync(duplicate);
  symlinkSync(file('assets'),file('out'));
  assert.equal(run().errors[0].code,'unsafe_output');
  rmSync(file('out'));
  rmSync(svg);
  symlinkSync(manifest,svg);
  assert.equal(run().diagnostics[0].code,'ART_PATH');
});

test('density scales SVG without viewBox, resolves aliases and rejects malformed source at its own location',()=>{
  const {run,svg,manifest,items,file}=fixture();
  writeFileSync(svg,'<svg width="16" height="12"><rect width="16" height="12" fill="var(--alias)"/></svg>');
  writeJson(manifest,[{...items[0],themeVars:{alias:'var(--gold)'}},items[1]]);
  const built=run();
  assert.ok(built.ok,JSON.stringify(built));
  assert.deepEqual([...readPng(file('out/art/base.png')).rgba.slice(-4)],[255,170,187,255]);
  writeFileSync(svg,'<svg xmlns="http://www.w3.org/2000/svg">\n  <g>\n</svg>');
  const d=run().diagnostics[0];
  assert.deepEqual([d.code,d.line,d.column],['ART_SVG',3,1]);
  writeFileSync(manifest,'[\n {"source":"a.svg","source":"b.svg"}]');
  assert.equal(run().diagnostics[0].code,'ART_JSON');
});

test('expedition keeps C5 interactions and only spark-dependent artwork changes on re-theme',()=>{
  const root=tmpWorkspace('art-expedition-');
  cpSync(path.join(STUDIO,'examples/content/expedition'),root,{
    recursive:true,filter:f=>!['out','dist'].includes(path.basename(f)),
  });
  const build=()=>tool(root,'content_build',{project:'.'}).data;
  const first=build();
  assert.ok(first.ok);
  const css=path.join(root,'src/themes/foundry.css');
  writeFileSync(css,readFileSync(css,'utf8').replace('#58F7DF','#FF659D'));
  const next=build();
  assert.deepEqual(next.art.filter((a:any)=>!a.hit).map((a:any)=>a.id),
    ['art/forge_frame','art/forge_btn_hover','art/forge_circle']);
  next.art.forEach((a:any,i:number)=>assert.equal(a.hit,a.sha256===first.art[i].sha256));
  const steps=JSON.parse(readFileSync(path.join(root,'tests/expedition.test.json'),'utf8')).steps;
  assert.equal(steps.length,51);
  assert.equal(steps.filter((s:any)=>s.action.startsWith('expect')).length,26);
});
