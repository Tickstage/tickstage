import {test} from 'node:test';
import assert from 'node:assert/strict';
import {cpSync,existsSync,mkdirSync,readFileSync,readdirSync,writeFileSync} from 'node:fs';
import {spawn,spawnSync} from 'node:child_process';
import {once} from 'node:events';
import {createInterface} from 'node:readline';
import path from 'node:path';
import {parse} from '@babel/parser';
import sharp from 'sharp';
import {AGENT,STUDIO,tmpWorkspace,tool} from './helpers.ts';
import {devCompiler} from '../src/content-tools.ts';
import {toolEnv} from '../src/tools.ts';
import {compileScreen} from '../src/content/compiler.ts';
import {pushBuild} from '../src/content/dev-push.ts';

const entry='src/screens/KitchenSink.tick';
function fixture() {
  const root=tmpWorkspace();
  cpSync(path.join(STUDIO,'examples/content/ui-kit'),root,{recursive:true,filter:f=>!['out','dist'].includes(path.basename(f))});
  return root;
}
for(const flags of [[],['--preview'],['--screen','kitchen'],['--state-file','fixture.json']]) test('push '+(flags.join(' ')||'fast path'),async()=>{
  const root=fixture(),dest=tmpWorkspace();
  writeFileSync(path.join(root,'fixture.json'),'{}');
  const child=spawn(process.execPath,[path.join(AGENT,'src/content-dev.ts'),'--project',root,'--push',dest,...flags],
    {stdio:['ignore','pipe','inherit'],timeout:30000});
  const exit=once(child,'exit');
  try {
    const lines=createInterface({input:child.stdout});
    const [line]=await Promise.race([once(lines,'line'),exit.then(()=>{throw Error('watcher exited');})]);
    const result=JSON.parse(line);
    assert.ok(result.ok && result.pushed,line);
    assert.equal(!!result.image,!!flags.length);
    assert.equal(existsSync(path.join(root,'out/content-preview')),!!flags.length);
    assert.equal(existsSync(path.join(root,'out/content-dev/delta.json')),!!flags.length);
    if (result.image) assert.ok(existsSync(path.join(root,result.image)));
  } finally { child.kill(); await exit; }
});
test('fast rebuild preserves normal output and retries dirty entries after a failed build',()=>{
  const root=fixture(),file=path.join(root,entry),body=readFileSync(file,'utf8');
  const normal=tool(root,'content_build',{project:'.'}).data;
  assert.ok(normal.ok && !normal.playerFiles && !normal.image);
  const read=(f:string)=>readFileSync(path.join(root,f),'utf8');
  const files=[...normal.files,...normal.sourceMaps,...normal.ruleFiles];
  const bytes=files.map(read);
  const build=devCompiler(root,toolEnv(root),{preview:false,delta:false});
  assert.equal(build([]).revision,normal.revision);
  assert.deepEqual(files.map(read),bytes);
  assert.deepEqual(build([]).rebuilt,[]);
  writeFileSync(file,'<broken>');
  assert.equal(build([entry]).ok,false);
  writeFileSync(file,body.replace('Workspace','Recovered'));
  const next=build([]);
  assert.deepEqual(next.rebuilt,[entry]);
  assert.notEqual(next.revision,normal.revision);
  assert.equal(next.revision,tool(root,'content_build',{project:'.'}).data.revision);
});
test('theme tokens reach inline SVG before local overrides',()=>{
  const root=fixture(),file=path.join(root,entry),manifest=path.join(root,'tickstage.content.json');
  writeFileSync(manifest,JSON.stringify({...JSON.parse(readFileSync(manifest,'utf8')),theme:'modern'}));
  const body=readFileSync(file,'utf8').replace('#AEF2DE','var(--accent)');
  for(const local of ['', '--accent:#123456;']) {
    writeFileSync(file,body.replace('left:16px',local+'left:16px'));
    const vectors=new Map();
    compileScreen(root,entry,undefined,vectors);
    assert.equal([...vectors.values()].find(v=>v.svg.includes('var(--accent)')).themeVars['--accent'],local?'#123456':'#73EEFF');
  }
});
test('Clip preview resolves the first frame despite playback and audio suffixes',async()=>{
  const root=fixture(),file=path.join(root,entry),dir=path.join(root,'assets/clips');
  mkdirSync(dir,{recursive:true});
  writeFileSync(file,readFileSync(file,'utf8').replace(/<Svg[^]*?<\/Svg>/,
    '<Clip id="logo" src="clip/demo" autoplay loop audio="sound/ding" style="left:16px;top:15px;width:18px;height:18px"/>'));
  for (const color of ['red','blue']) await sharp({create:{width:8,height:8,channels:3,background:color}}).png().toFile(path.join(dir,color+'.png'));
  const preview=(source:string[])=>{
    writeFileSync(path.join(dir,'demo.clip.json'),JSON.stringify({source,fps:2}));
    const data=tool(root,'content_preview',{project:'.'}).data;
    assert.ok(data.ok,JSON.stringify(data.diagnostics));
    return data.image;
  };
  const red=preview(['red.png','blue.png']);
  assert.equal(red,preview(['red.png']));
  assert.notEqual(red,preview(['blue.png','red.png']));
  const packed=spawnSync(process.execPath,[path.join(AGENT,'src/content/clip-worker.ts'),
    JSON.stringify({source:['red.png','blue.png'],fps:2,cols:2}),path.join(dir,'red.png'),path.join(dir,'blue.png')]);
  assert.equal(packed.status,0);
  mkdirSync(path.join(root,'assets/textures/clip'),{recursive:true});
  writeFileSync(path.join(root,'assets/textures/clip/demo.png'),packed.stdout);
  assert.equal(red,preview(['blue.png']));
});
test('push verifies changed destinations and retains edited orphan timelines',()=>{
  const root=tmpWorkspace(),dest=tmpWorkspace(),file='a.timeline.json',target=path.join(dest,'timelines',file);
  writeFileSync(path.join(root,file),'one');
  const push=(timelineFiles=[file])=>pushBuild(root,dest,{files:[],ruleFiles:[],sourceMaps:[],timelineFiles});
  push(); assert.deepEqual(push().changed,[]);
  writeFileSync(target,'two');
  assert.deepEqual(push().changed,['timelines/'+file]);
  writeFileSync(target,'own');
  assert.deepEqual(push([]).removed,[]);
  assert.equal(readFileSync(target,'utf8'),'own');
});
test('content static runtime imports have zero cyclic SCCs',()=>{
  const dir=path.join(AGENT,'src/content');
  const graph=new Map<string,string[]>(),all=new Map<string,string[]>();
  for(const file of readdirSync(dir,{recursive:true,encoding:'utf8'}).filter(f=>f.endsWith('.ts'))) {
    const edges:string[]=[],imports:string[]=[];
    for(const n of parse(readFileSync(path.join(dir,file),'utf8'),{sourceType:'module',plugins:['typescript']}).program.body) {
      if('source' in n && n.source?.type==='StringLiteral' && n.source.value.startsWith('.'))
        imports.push(path.join(path.dirname(file),n.source.value));
      if(n.type==='ImportDeclaration') {
        if(n.importKind==='type'||n.specifiers.length && n.specifiers.every(s=>s.type==='ImportSpecifier' && s.importKind==='type')) continue;
      } else if(n.type==='ExportNamedDeclaration'||n.type==='ExportAllDeclaration') {
        if(n.exportKind==='type'||n.type==='ExportNamedDeclaration' && n.specifiers.length && n.specifiers.every(s=>s.type==='ExportSpecifier' && s.exportKind==='type')) continue;
      } else continue;
      if(n.source?.value.startsWith('.')) edges.push(path.join(path.dirname(file),n.source.value));
    }
    graph.set(file,edges);
    all.set(file,imports);
  }
  const done=new Set<string>(),stack=new Set<string>();
  function visit(file:string) {
    if(done.has(file)||!graph.has(file)) return;
    assert.ok(!stack.has(file),[...stack,file].join(' -> '));
    stack.add(file);
    graph.get(file)!.forEach(visit);
    stack.delete(file);
    done.add(file);
  }
  for(const file of graph.keys()) visit(file);
  // With type imports included, pin each mutually reachable component separately.
  function reachable(file:string,seen=new Set<string>()) {
    if(!seen.has(file)) {
      seen.add(file);
      all.get(file)?.forEach(dep=>reachable(dep,seen));
    }
    return seen;
  }
  const components=new Set<string>();
  for(const file of all.keys()) {
    const group=[...reachable(file)].filter(dep=>reachable(dep).has(file));
    if(group.length>1) components.add(group.sort().join(','));
  }
  assert.deepEqual([...components].sort(),['art.ts,textures.ts','dynamic-style.ts,evaluate.ts,inline-svg.ts,template.ts']);
});
