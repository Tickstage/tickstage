import { existsSync,lstatSync,readFileSync,readdirSync,unlinkSync } from 'node:fs';
import path from 'node:path';
import { realish,sha256,writeAtomic,writeJson } from '../util.ts';
import { assetPath } from './bundle.ts';
import type { Art } from './art.ts';

type Build={files:string[];playerFiles?:string[];sourceMaps:string[];ruleFiles:string[];art?:Art[]};
export function pushBuild(root:string,directory:string,build:Build) {
  const target=realish(directory);
  const manifest=path.join(target,'.tickstage-dev-'+sha256(root).slice(0,16)+'.json');
  const previous:Record<string,string>=existsSync(manifest)?JSON.parse(readFileSync(manifest,'utf8')):{};
  const next:Record<string,string>=Object.create(null);
  const sources=new Map<string,string>();
  for (const file of [...build.files,...(build.playerFiles??[]),...build.sourceMaps,...build.ruleFiles])
    sources.set((build.ruleFiles.includes(file)?'rules/':'content/')+path.basename(file),file);
  for (const kind of ['blueprints','textures']) {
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
    if ((!assetPath.test(key) && !/^(content|rules)\/[\w.-]+\.json$/.test(key)) ||
        !/^(content|rules|textures|blueprints)\//.test(key) || key.split('/').includes('..') || realish(file)!==file)
      throw Error('非法推送路径 '+key);
    return file;
  }
  const changed=[],removed=[];
  for (const [key,src] of sources) {
    const bytes=readFileSync(path.join(root,src)),file=destination(key);
    next[key]=sha256(bytes);
    if (existsSync(file) && sha256(readFileSync(file))===next[key]) continue;
    writeAtomic(file,bytes);
    changed.push(key);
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
