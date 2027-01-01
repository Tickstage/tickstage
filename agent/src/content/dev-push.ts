import { existsSync,lstatSync,readFileSync,readdirSync,unlinkSync } from 'node:fs';
import path from 'node:path';
import { realish,sha256,writeAtomic,writeJson } from '../util.ts';
import { compileTimelines } from './timeline.ts';
import { compilePlayers } from './players.ts';
import { compilePortals } from './portals.ts';
import { stagingReferences } from './references.ts';
import type { Diagnostic } from './source.ts';
import { compileProps } from './props.ts';
import { assetPath } from './bundle.ts';
import type { Art } from './art.ts';

function identity(file:string) {
  const s=lstatSync(file,{bigint:true,throwIfNoEntry:false});
  if (!s?.isFile() || !s.ino || !s.ctimeNs || !s.mtimeNs) return;
  return JSON.stringify([file,...[s.dev,s.ino,s.size,s.mtimeNs,s.ctimeNs].map(String)]);
}
type Verified={source:string;destination:string;hash:string};
let verified=new Map<string,Verified>();

type Build={revision?:string;portalFiles?:string[];propFiles?:string[];timelineFiles?:string[];files:string[];playerFiles?:string[];sourceMaps:string[];ruleFiles:string[];art?:Art[]};
export function pushBuild(root:string,directory:string,build:Build) {
  if (build.revision && (build.timelineFiles?.length || build.portalFiles?.length || build.playerFiles?.length)) {
    const timelines=compileTimelines(root),diagnostics:Diagnostic[]=[];
    const players=compilePlayers(root),portals=compilePortals(root,timelines);
    stagingReferences(root,'assets',players,timelines,diagnostics);
    if (diagnostics.length) throw Error(diagnostics[0].message);
    const verify=(files:string[],values:unknown[])=>{
      const built=files.map(f=>JSON.parse(readFileSync(path.join(root,f),'utf8')));
      if (JSON.stringify(built)!==JSON.stringify(values)) throw Error('演出数据已变化，请重新构建');
    };
    verify(build.timelineFiles??[],[...timelines.values()]);
    verify(build.portalFiles??[],[...portals.values()]);
    if (build.playerFiles?.length) verify(build.playerFiles,[players]);
  }
  if (build.propFiles?.length) {
    const props=compileProps(root);
    const built=JSON.parse(readFileSync(path.join(root,build.propFiles[0]),'utf8'));
    if (JSON.stringify(props)!==JSON.stringify(built)) throw Error('道具已变化，请重新构建');
  }
  const target=realish(directory);
  const manifest=path.join(target,'.tickstage-dev-'+sha256(root).slice(0,16)+'.json');
  const previous:Record<string,string>=existsSync(manifest)?JSON.parse(readFileSync(manifest,'utf8')):{};
  const next:Record<string,string>=Object.create(null);
  const sources=new Map<string,string>();
  for (const file of [...build.files,...(build.propFiles??[]),...(build.playerFiles??[]),...build.sourceMaps,...build.ruleFiles])
    sources.set((build.ruleFiles.includes(file)?'rules/':'content/')+path.basename(file),file);
  for (const file of build.portalFiles??[]) sources.set('portals/'+path.basename(file),file);
  for (const file of build.timelineFiles??[]) sources.set('timelines/'+path.basename(file),file);
  for (const kind of ['blueprints','textures','sounds','music','particles','shaders']) {
    const dir=path.join(root,'assets',kind);
    if (!existsSync(dir)) continue;
    if (realish(dir)!==dir) throw Error('资源目录不允许链接');
    for (const name of readdirSync(dir,{recursive:true,encoding:'utf8'})) {
      const key=kind+'/'+name;
      if (assetPath.test(key) && lstatSync(path.join(dir,name)).isFile()) sources.set(key,'assets/'+key);
    }
  }
  for (const art of build.art??[]) sources.set('textures/'+art.id+'.png',art.file);
  function destination(key:string) {
    const file=path.join(target,key);
    if ((!assetPath.test(key) && !/^(content|rules|portals|timelines)\/[\w.-]+\.json$/.test(key)) ||
        !/^(content|rules|portals|timelines|textures|blueprints|sounds|music|particles|shaders)\//.test(key) || key.split('/').includes('..') || realish(file)!==file)
      throw Error('非法推送路径 '+key);
    return file;
  }
  const changed=[],removed=[];
  const checked=new Map<string,Verified>();
  for (const [key,src] of sources) {
    const input=path.join(root,src),file=destination(key);
    const source=identity(input),dest=identity(file),old=verified.get(file);
    if (source && dest && old?.source===source && old.destination===dest && previous[key]===old.hash) {
      next[key]=old.hash;
      checked.set(file,old);
      continue;
    }
    const bytes=readFileSync(input),hash=next[key]=sha256(bytes);
    if (!existsSync(file) || sha256(readFileSync(file))!==hash) {
      writeAtomic(file,bytes);
      changed.push(key);
      // Verify newly installed files before trusting their identity on subsequent pushes.
      const installed=identity(file);
      if (source && installed && identity(input)===source && sha256(readFileSync(file))===hash && identity(file)===installed)
        checked.set(file,{source,destination:installed,hash});
    } else if (source && dest && identity(input)===source && identity(file)===dest)
      checked.set(file,{source,destination:dest,hash});
  }
  for (const [key,hash] of Object.entries(previous)) {
    if (key in next) continue;
    const file=destination(key);
    if (existsSync(file) && sha256(readFileSync(file))===hash) {
      unlinkSync(file);
      removed.push(key);
    }
  }
  writeJson(manifest,next);
  verified=checked;
  return {changed,removed};
}

export async function reloadPaper(url:string,token?:string) {
  const endpoint=new URL(url);
  if (endpoint.protocol!=='http:' || endpoint.hostname!=='127.0.0.1' || endpoint.pathname!=='/reload')
    throw Error('重载仅支持 http://127.0.0.1:PORT/reload');
  const response=await fetch(endpoint,{method:'POST',headers:token?{Authorization:'Bearer '+token}:{},
    redirect:'error',signal:AbortSignal.timeout(30000)});
  await response.body?.cancel();
  if (!response.ok) throw Error('Paper reload HTTP '+response.status);
}
