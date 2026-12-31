import assert from 'node:assert/strict';
import { test } from 'node:test';
import { cpSync,existsSync,mkdirSync,readFileSync,unlinkSync,writeFileSync } from 'node:fs';
import { createHash } from 'node:crypto';
import { spawn } from 'node:child_process';
import { createInterface } from 'node:readline';
import { createServer } from 'node:http';
import { once } from 'node:events';
import path from 'node:path';
import { AGENT,STUDIO,tmpWorkspace,tool } from './helpers.ts';
import { compileScreen } from '../src/content/compiler.ts';
import { expandWidgets } from '../src/content/evaluate.ts';

function kit() {
  const dir=tmpWorkspace('ui-kit-');
  cpSync(path.join(STUDIO,'examples/content/ui-kit'),dir,{recursive:true,filter:f=>!['dist','out'].includes(path.basename(f))});
  return dir;
}
const entry='src/screens/KitchenSink.tick';

test('UI kit checks, builds and bundles with virtual rows and generated SVG',()=>{
  const dir=kit();
  for (const op of ['check','build','bundle']) {
    const {data}=tool(dir,'content_'+op,{project:'.'});
    assert.equal(data.ok,true,JSON.stringify(data.diagnostics??data.errors));
    assert.deepEqual(data.diagnostics??[],[]);
  }
  const screen=JSON.parse(readFileSync(path.join(dir,'dist/bundle/content/kitchen.screen.json'),'utf8'));
  const filtered=expandWidgets(screen,{entries:['Inbox','Notes'],query:'inB',warm:true});
  assert.deepEqual(filtered.filter(w=>w.id.startsWith('entry')).map(w=>w.text),['Inbox']);
  assert.equal(filtered.find(w=>w.id==='heading')!.style!.fontWeight,600);
  assert.match(JSON.stringify(screen.reactive),/"rowHeight":17/);
  assert.deepEqual(new Set(screen.widgets.map(w=>w.style.fontWeight).filter(Boolean)),new Set([400,500,600,700]));
});

test('static and reactive weights preserve every step and legacy bold',()=>{
  const dir=kit(),file=path.join(dir,entry),source=readFileSync(file,'utf8');
  for (const value of ['normal','bold',100,200,300,400,500,600,700,800,900]) {
    const n=value==='normal'?400:value==='bold'?700:value;
    writeFileSync(file,source.replace('font-weight:700','font-weight:'+value)
      .replace('warm ? 600 : 700',typeof value==='string'?"'"+value+"'":String(value)));
    const result=compileScreen(dir,entry);
    assert.deepEqual(result.diagnostics,[]);
    const screen=result.screen!;
    for (const list of [screen.widgets,expandWidgets(screen,{entries:['One']})]) {
      const style=list.find(w=>w.id==='heading')!.style!;
      assert.deepEqual([style.fontWeight,style.bold],[n,n>=600]);
    }
  }
  writeFileSync(file,source.replace('warm ? 600 : 700','550'));
  assert.ok(compileScreen(dir,entry).diagnostics.length);
});

test('content_font_pack writes the exact TTF bytes and client allowlist',()=>{
  const dir=tmpWorkspace('font-pack-');
  const args={out:'pack',family:'kit:sans'},hashes=[];
  for (const [i,key] of ['regular','medium','semibold','bold'].entries()) {
    const bytes=Buffer.alloc(32,i);
    bytes.writeUInt32BE(0x10000);
    args[key]=key+'.ttf';
    writeFileSync(path.join(dir,args[key]),bytes);
    hashes.push(createHash('sha256').update(bytes).digest('hex'));
  }
  const {data}=tool(dir,'content_font_pack',args);
  assert.equal(data.jvmArg,'-Dtickstage.fontSha256='+hashes.join(','));
  const read=(file:string)=>JSON.parse(readFileSync(path.join(dir,'pack',file),'utf8'));
  assert.ok(read('pack.mcmeta').pack);
  assert.equal(read('assets/kit/font/sans.json').providers[0].file,'kit:sans-400.ttf');
  const faces=read('assets/kit/tickstage_fonts/sans.json').faces;
  assert.deepEqual(Object.keys(faces),['400','500','600','700']);
  for (const [n,id] of Object.entries(faces))
    assert.equal(createHash('sha256').update(readFileSync(path.join(dir,'pack/assets/kit/font',String(id).slice(4)))).digest('hex'),data.digests[n]);
});

test('content-dev --push sends authenticated POST after writes and prunes deleted entries',{timeout:20000},async()=>{
  const dir=kit(),paper=tmpWorkspace('paper-'),posts=[];
  mkdirSync(path.join(dir,'assets/blueprints'),{recursive:true});
  writeFileSync(path.join(dir,'assets/blueprints/sample.bbmodel'),'{}');
  const server=createServer((req,res)=>{
    posts.push([req.method,req.url,req.headers.authorization,existsSync(path.join(paper,'content/kitchen.screen.json'))]);
    res.writeHead(204).end();
  });
  server.listen(0,'127.0.0.1');
  await once(server,'listening');
  const child=spawn(process.execPath,[path.join(AGENT,'src/content-dev.ts'),'--project',dir,'--push',paper,
    '--reload-url','http://127.0.0.1:'+server.address().port+'/reload','--reload-token','unit']);
  const lines=createInterface({input:child.stdout})[Symbol.asyncIterator]();
  try {
    const first=JSON.parse((await lines.next()).value);
    assert.ok(first.ok && first.pushed && first.reloaded,JSON.stringify(first).slice(0,800));
    assert.ok(first.timingMs.total>=0);
    assert.ok(first.changeset.changed.includes('blueprints/sample.bbmodel'));
    assert.ok(first.changeset.changed.some(key=>key.startsWith('textures/art/')));
    assert.ok(existsSync(path.join(paper,'rules/library.json')));
    writeFileSync(path.join(paper,'content/unrelated.screen.json'),'{}');
    unlinkSync(path.join(dir,entry));
    unlinkSync(path.join(dir,'src/rules/library.ts'));
    const last=JSON.parse((await lines.next()).value);
    assert.ok(last.ok && last.reloaded,JSON.stringify(last).slice(0,800));
    assert.ok(!existsSync(path.join(paper,'rules/library.json')));
    assert.ok(!existsSync(path.join(paper,'content/kitchen.screen.json')));
    assert.ok(existsSync(path.join(paper,'content/unrelated.screen.json')));
    assert.deepEqual(posts,[['POST','/reload','Bearer unit',true],['POST','/reload','Bearer unit',false]]);
  } finally {
    child.kill();
    server.close();
  }
});
