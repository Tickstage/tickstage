import assert from 'node:assert/strict';
import { test } from 'node:test';
import { cpSync, existsSync, mkdirSync, readFileSync, writeFileSync, symlinkSync } from 'node:fs';
import path from 'node:path';
import { unzipSync } from 'fflate';
import { STUDIO, tmpWorkspace, tool } from './helpers.ts';
import { encodePng } from '../src/png.ts';

function fixture(name='design'){
  const workspace=tmpWorkspace('design-');
  cpSync(path.join(STUDIO,'examples/content',name),workspace,{recursive:true,filter:f=>!['out','dist'].includes(path.basename(f))});
  return workspace;
}
const text=(f:string)=>readFileSync(f,'utf8');
const json=(f:string)=>JSON.parse(text(f));
function extract(root:string,file:string,key:string) {
  const files=unzipSync(readFileSync(path.join(root,file)));
  const skin=JSON.parse(Buffer.from(files['assets/tickstage/design/'+key+'.json']).toString());
  for(const [id,size] of Object.entries(skin.sprites)){
    const png=Buffer.from(files['assets/tickstage/textures/design/'+id+'.png']);
    assert.deepEqual([png.readUInt32BE(16),png.readUInt32BE(20)],size);
    assert.match(id,/^d_[a-f0-9]{24}$/);
  }
  return skin;
}
function run(root:string,mode='content_build'){
  const result=tool(root,mode,{project:'.'});
  assert.equal(result.exitCode,0,JSON.stringify(result.data));
  return result.data;
}
function rewrite(root:string,body:string){
  writeFileSync(path.join(root,'src/screens/Garden.tick'),body);
}

test('design compiler publishes the same pack in build and bundle, preserving server-only deployment',()=>{
  const root=fixture();
  const build=run(root),bundle=run(root,'content_bundle');
  assert.equal(build.clientPackSha256,bundle.clientPackSha256);
  assert.ok(bundle.files.some((e:any)=>e.path==='TickDesign.zip' && e.sha256===build.clientPackSha256));
  const panel=json(path.join(root,build.files[0]));
  assert.equal(panel.widgets[0].id,'design_garden_counter');
  assert.equal(panel.widgets[0].style.backdropBlur,1);
  assert.equal(panel.widgets.find((w:any)=>w.id==='first').action,'wheat');
  assert.equal(panel.widgets.find((w:any)=>w.id==='second').action,'beet');
  assert.equal(panel.reactive.refs.q,'');
  const skin=extract(root,build.clientPack,'garden_counter');
  assert.deepEqual(skin.hits.map((h:any)=>[h.id,h.x,h.y]),[['query',0,-91.5],['first',-216,108],['second',216,108]]);
  const bg=(id:string)=>skin.layers.find((l:any)=>l.when==='visible:'+id&&l.sprite).sprite;
  assert.notEqual(bg('first'),bg('second'));
  assert.equal(skin.layers.find((l:any)=>l.bind==='count').number,'coins');
  assert.equal(skin.layers.find((l:any)=>l.bind==='wheat').dim,.21);
  assert.equal(skin.layers.find((l:any)=>l.flight).flight.toY,913);
  const first=skin.layers.filter((l:any)=>l.source==='hover:first');
  const sweep=first.find((l:any)=>l.sweepSprite);
  assert.deepEqual(skin.sprites[sweep.sweepSprite],[76,84]);
  assert.deepEqual([sweep.startAt,sweep.endAt,sweep.sweepWidth,sweep.duration],[.08,.92,348,540]);
  const glow=first.find((l:any)=>l.glowSprite);
  assert.deepEqual(skin.sprites[glow.glowSprite],[380,116]);
  assert.equal(glow.glow,.32);
  const receipt=skin.layers.find((l:any)=>l.bind==='receipt');
  assert.deepEqual([receipt.when,receipt.source,receipt.wipe,receipt.feather,receipt.scale,receipt.shiftY,receipt.reveal],
    ['visible:receipt','success',true,24,.9,-6,true]);
  const server=path.join(root,'server');
  mkdirSync(server);
  const deploy=tool(root,'content_deploy',{project:'.',server,dryRun:true});
  assert.equal(deploy.exitCode,0,JSON.stringify(deploy.data));
  assert.ok(!JSON.stringify(deploy.data).includes('TickDesign.zip'));
});

test('ticket honors skew, independent coordinates and acknowledgement, old layout remains available',()=>{
  const root=fixture('design-ticket');
  const build=run(root);
  const skin=extract(root,build.clientPack,'harbor_ticket');
  assert.deepEqual([skin.x,skin.y,skin.skewY,skin.toX,skin.toY,skin.confirmHost],[1514,506,-.048,1668,111,'pin']);
  assert.deepEqual(build.diagnostics,[]);
  const src=path.join(root,'src/screens/Ticket.tick');
  writeFileSync(src,text(src).replace('title=""','title="Test"'));
  const result=run(root,'content_inspect');
  assert.ok(result.diagnostics.some((d:any)=>d.code==='UI_HEADER'));
  assert.equal(result.screen.widgets[0].style.backdropBlur,undefined);
  assert.equal(result.design.key,'harbor_ticket');
});

test('legacy projects preserve controls and get no extra pack',()=>{
  const root=fixture('forge');
  const build=run(root);
  assert.equal(build.clientPack,undefined);
  assert.ok(!json(path.join(root,build.files[0])).widgets.some((w:any)=>w.id.startsWith('design_')));
});

test('design errors are diagnosed in check, build and bundle without writing outputs',()=>{
  const root=fixture();
  const src=text(path.join(root,'src/screens/Garden.tick'));
  for(const [from,to,code] of [
    ['design="garden_counter"','design="../wrong"','DESIGN_ROOT'],
    ['design-enter="320 0.8"','design-enter="5001 0"','DESIGN_VALUE'],
    ['design-success="claimed"','design-success="coins"','DESIGN_BINDING'],
    ['design-number="coins"','design-number="claimed"','DESIGN_BINDING'],
    ['design-font="serif"','design-font="script"','DESIGN_FONT'],
    ['design-flight="960 913 180 750 0.55"','design-flight="0 2 3 0 4"','DESIGN_VALUE'],
    ['hover:first 540','hover:noSuchButton 540','DESIGN_MOTION'],
    ['hover:first 540','focus:first 540','DESIGN_MOTION'],
    ['hover:first 540','state:claimed 540','DESIGN_MOTION'],
    ['hover:first 540','hover:first 10001','DESIGN_MOTION'],
    ['0.08 0.92','1 0','DESIGN_MOTION'],
    ['#f4c56a 0.32','#f4c56a 1.5','DESIGN_MOTION'],
    ['#fff5b9 76','#fff5b9 0','DESIGN_MOTION'],
    ['design-wipe="24"','design-wipe="513"','DESIGN_VALUE'],
    ['design-fade="420"','design-fade="0"','DESIGN_MOTION'],
    ['design-range="0.08 0.92"','design-shift="1 2"','DESIGN_MOTION'],
    ['design-font="serif"','design-stroke="3"','DESIGN_VALUE'],
    ['design-font="serif"','design-midpoint="#12ff00"','DESIGN_GRADIENT'],
    ['#F8F6DE','#FFFFFF00','CSS_VALUE'],
    ["const q = ref('')","const q = eval('alert(1)')",'TS_UNSUPPORTED'],
  ]) {
    rewrite(root,src.replace(from,to));
    for(const mode of ['content_check','content_build','content_bundle']){
      const r=tool(root,mode,{project:'.'});
      assert.ok(r.data.diagnostics.some((d:any)=>d.code===code),JSON.stringify(r.data));
    }
  }
  assert.ok(!existsSync(path.join(root,'out/content')));
  assert.ok(!existsSync(path.join(root,'dist')));
});

test('radial sectors use real button order, accept local PNG and reject corrupt or symlinked images',()=>{
  const root=fixture();
  rewrite(root,`<template>
    <Radial id="garden" provider="garden" key="V" design="seed_wheel" design-radii="110 260" style="width:200px;height:200px">
      <Image id="icon" src="badge" style="width:10px;height:10px"/>
      <Button id="w" style="left:5px;top:40px;width:80px;height:20px" @click="w">W</Button>
      <Button id="b" style="left:5px;top:70px;width:80px;height:20px" @click="b">B</Button>
    </Radial>
  </template>
  <script setup lang="ts">const w = useAction('wheat');const b = useAction('beet')</script>`);
  const image=path.join(root,'assets/textures/badge.png');
  mkdirSync(path.dirname(image),{recursive:true});
  const valid=encodePng({width:1,height:1,rgba:new Uint8Array([0,255,255,255])});
  for(const b of [undefined,valid.subarray(0,35)]){
    if(b)writeFileSync(image,b);
    for(const mode of ['content_build','content_bundle']){
      const r=tool(root,mode,{project:'.'});
      assert.equal(r.data.diagnostics[0].code,'DESIGN_IMAGE',JSON.stringify(r.data));
    }
  }
  writeFileSync(image,valid);
  const skin=extract(root,run(root).clientPack,'seed_wheel');
  assert.deepEqual(skin.layers.filter((l:any)=>l.bind).map((l:any)=>l.x),[185,-185]);
  assert.deepEqual(skin.layers.filter((l:any)=>l.when.startsWith('selected:')).map((l:any)=>l.angle),[0,Math.PI]);
  symlinkSync(image,path.join(root,'assets/textures/other.png'));
  rewrite(root,text(path.join(root,'src/screens/Garden.tick')).replace('src="badge"','src="other"'));
  assert.equal(tool(root,'content_build',{project:'.'}).data.diagnostics[0].code,'DESIGN_IMAGE');
});
