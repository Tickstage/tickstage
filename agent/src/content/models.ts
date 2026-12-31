import { spawnSync } from 'node:child_process';
import { tmpdir } from 'node:os';
import { mkdirSync,copyFileSync,writeFileSync,existsSync, lstatSync, mkdtempSync, readFileSync, rmSync } from 'node:fs';
import path from 'node:path';
import { z } from 'zod';
import { directory, digest, tree } from '../revisions.ts';
import { fileSha256, readJson, writeAtomic, writeJson } from '../util.ts';
import { fail } from './source.ts';
import type { Art } from './art.ts';

const repo=path.resolve(import.meta.dirname,'../../..');
const tools=process.env.TICKSTAGE_MODEL_TOOLS??path.resolve(repo,'../tickstage-link/link-paper/build/model-tools');
const renderer=process.env.TICKSTAGE_MODEL_ICON??path.join(repo,'target/debug/model-icon');
const icon=z.strictObject({
  id:z.string().regex(/^icons\/[a-z0-9_-]+$/),source:z.string().regex(/^[\w-][\w.-]*\.(bbmodel|glb|gltf|geo\.json|tmdl)$/),
  clip:z.string().max(256).default(''),tick:z.int().min(0).max(6000).default(0),
  size:z.int().min(16).max(2048).default(128),camera:z.enum(['front','portrait','isometric']).default('portrait'),
  ambient:z.number().min(0).max(1).default(.65),outline:z.boolean().default(false),
});
const cameras={front:[0,0],portrait:[-24,9],isometric:[45,30]};
const loc=(file:string)=>({file,line:1,column:1});

function invoke(file:string,cmd:string,args:string[]) {
  const result=spawnSync(cmd,args,{encoding:'utf8',timeout:30000,maxBuffer:65536});
  if (result.status!==0) {
    const text=result.error?.message??result.stderr.trim().split('\n').find(s=>s.includes('Exception in thread'))??result.stderr.slice(0,500);
    const code=text.match(/\b(?:GLTF|MODEL|MOTION)_[A-Z_]+/)?.[0]??'MODEL_IMPORT';
    const marker=text.match(/MODEL_BEDROCK ([\w.-]+\.animation\.json):/);
    if (marker) file=path.join(path.dirname(file),marker[1]);
    fail(loc(file),code,text,'请构建 Link :link-paper:modelTools 和 studio-render 的 model-icon');
  }
}

export function modelIcons(root:string,assets='assets') {
  const manifest=assets+'/art/model-icons.json';
  for (const part of [assets,assets+'/art',manifest]) {
    const info=lstatSync(path.join(root,part),{throwIfNoEntry:false});
    if (!info) return [];
    if (part===manifest?!info.isFile():!info.isDirectory()) fail(loc(part),'MODEL_PATH','不允许链接和特殊文件');
  }
  const parsed=z.array(icon).max(64).safeParse(readJson(path.join(root,manifest)));
  if (!parsed.success) fail(loc(manifest),'MODEL_ICONS',parsed.error.message);
  return parsed.data;
}

export function compileModels(root:string,write:boolean,assets='assets',items=modelIcons(root,assets),sheets=new Map<string,Buffer>()):Art[] {
  const generated=[...sheets].filter(([key])=>key.startsWith('blueprints/'));
  if (!generated.length) return bakeModels(root,write,assets,items,path.join(root,assets,'blueprints'));
  const source=path.join(root,assets,'blueprints');
  const dir=mkdtempSync(path.join(tmpdir(),'tickstage-sprites-'));
  try {
    for (const key of Object.keys(tree(source))) {
      if (sheets.has('blueprints/'+key) || /\.(gif|webp|sprite\.json)$/.test(key)) continue;
      const dest=path.join(dir,key);
      mkdirSync(path.dirname(dest),{recursive:true});
      copyFileSync(path.join(source,key),dest);
    }
    for (const [key,data] of generated) {
      const dest=path.join(dir,key.slice('blueprints/'.length));
      mkdirSync(path.dirname(dest),{recursive:true});
      writeFileSync(dest,data);
    }
    return bakeModels(root,write,assets,items,dir);
  } finally { rmSync(dir,{recursive:true,force:true}); }
}

function bakeModels(root:string,write:boolean,assets:string,items:ReturnType<typeof modelIcons>,dir:string):Art[] {
  const manifest=assets+'/art/model-icons.json';
  if (existsSync(dir) && !lstatSync(dir).isDirectory()) fail(loc(assets+'/blueprints'),'MODEL_PATH','模型必须位于工程内的普通目录');
  const files=existsSync(dir)?tree(dir):{};
  const models=Object.keys(files).filter(f=>/\.(glb|gltf|geo\.json|tmdl)$/.test(f) || f.endsWith('.bbmodel') && files[f.slice(0,-8)+'.motion.json']);
  const ids=new Set<string>();
  for (const file of Object.keys(files).filter(f=>/\.(bbmodel|glb|gltf|geo\.json|tmdl)$/.test(f))) {
    const id=file.replace(/\.(geo\.json|\w+)$/,'');
    if (ids.has(id)) fail(loc(assets+'/blueprints/'+file),'MODEL_DUPLICATE',id);
    ids.add(id);
  }
  if (!models.length && !items.length) return [];
  const jar=path.join(tools,'TickstageLink.jar');
  if (!existsSync(jar)) fail(loc(manifest),'MODEL_TOOLS','请在 tickstage-link 运行 ./gradlew :link-paper:modelTools');
  const model=(name:string,...args:string[])=>invoke(assets+'/blueprints/'+name,'java',['-Xmx384m','-cp',path.join(tools,'*'),
    'dev.tickstage.link.paper.ModelTools',path.join(dir,name),...args]);
  const seen=new Set<string>();
  const result:Art[]=[];
  const version=fileSha256(jar);
  const out=write?directory(root,'out'):undefined;
  const cache=out?path.join(out,'.model-cache.json'):'';
  if (cache && existsSync(cache) && !lstatSync(cache).isFile()) fail(loc(manifest),'MODEL_PATH','模型缓存不允许链接');
  const previous:Record<string,Art>=cache&&existsSync(cache)?readJson(cache):{};
  const next:Record<string,Art>={};
  let pixels=0;
  for (const item of items) {
    if (seen.has(item.id)) fail(loc(manifest),'MODEL_DUPLICATE',item.id);
    seen.add(item.id);
    if ((pixels+=item.size**2)>16777216) fail(loc(manifest),'MODEL_ICON_LIMIT',item.id);
    if (!files[item.source]) fail(loc(manifest),'MISSING_ASSET',item.source);
    if (!out) continue;
    if (!existsSync(renderer)) fail(loc(manifest),'MODEL_RENDERER','请运行 cargo build -p studio-render --bin model-icon');
    directory(out,'icons');
    const file='out/'+item.id+'.png', dest=path.join(root,file);
    const dependencies=/\.(gltf|glb|geo\.json|tmdl)$/.test(item.source)?files:[files[item.source],files[item.source.slice(0,-8)+'.motion.json']??''];
    const key=digest({item,dependencies,version,renderer:fileSha256(renderer)});
    const hit=previous[item.id]?.key===key && lstatSync(dest,{throwIfNoEntry:false})?.isFile()===true && fileSha256(dest)===previous[item.id].sha256;
    if (!hit) {
      const tmp=mkdtempSync(path.join(out,'.icon-'));
      try {
        const mesh=path.join(tmp,'mesh'),png=path.join(tmp,'icon.png');
        model(item.source,mesh,item.clip,String(item.tick));
        invoke(manifest,renderer,[mesh,png,item.size,...cameras[item.camera],item.ambient,item.outline].map(String));
        writeAtomic(dest,readFileSync(png));
      } finally { rmSync(tmp,{recursive:true,force:true}); }
    }
    const entry={id:item.id,file,hit,key,sha256:fileSha256(dest),tokens:{}};
    result.push(entry);
    next[item.id]={...entry,hit:true};
  }
  for (const name of models) if (!out || !items.some(i=>i.source===name)) model(name);
  if (cache && digest(previous)!==digest(next)) writeJson(cache,next);
  return result;
}

// Use the same importer and clip names as Paper for binary and multi-file formats.
export function checkModelClip(file:string,clip:string) {
  const dir=mkdtempSync(path.join(tmpdir(),'tickstage-clip-'));
  try {
    invoke(file,'java',['-Xmx384m','-cp',path.join(tools,'*'),'dev.tickstage.link.paper.ModelTools',
      file,path.join(dir,'mesh'),clip,'0']);
  } finally { rmSync(dir,{recursive:true,force:true}); }
}
