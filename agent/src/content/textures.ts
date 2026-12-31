import { copyFileSync, lstatSync, readFileSync } from 'node:fs';
import path from 'node:path';
import { fileSha256, sha256 } from '../util.ts';
import { CompileError, fail } from './source.ts';
import type { Where } from './source.ts';
import type { Art } from './art.ts';

// A check-only raster must not depend on a previous build or leak into tool JSON.
const pending=new WeakMap<Art,Buffer>();
export function registerRaster(art:Art,png:Buffer) { pending.set(art,png); }

function local(root:string,relative:string) {
  if (!lstatSync(root,{throwIfNoEntry:false})?.isDirectory()) return;
  const parts=relative.split('/');
  let file=root;
  for (const [i,part] of parts.entries()) {
    if (!/^[\w-][\w.-]*$/.test(part) || part.includes('..')) return;
    file=path.join(file,part);
    const info=lstatSync(file,{throwIfNoEntry:false});
    if (i===parts.length-1) return info?.isFile()?{file,size:info.size}:undefined;
    if (!info?.isDirectory()) return;
  }
}

export function textures(assets:string,art:Art[]=[]) {
  const generated=new Map(art.map(a=>[a.id,a]));
  function has(id:string) {
    return generated.has(id) || ['png','gif','webp'].some(ext=>!!local(assets,'textures/'+id+'.'+ext));
  }
  function locate(id:string,entry?:Art) {
    return entry?local(path.dirname(assets),entry.file):local(assets,'textures/'+id+'.png');
  }
  function copy(id:string,dest:string,loc:Where) {
    const entry=generated.get(id);
    const source=locate(id,entry);
    if (!source) fail(loc,'MISSING_ASSET','无法读取普通 PNG 纹理 '+id);
    copyFileSync(source.file,dest);
    if (entry && fileSha256(dest)!==entry.sha256) fail(loc,'ART_CHANGED','生成纹理已变动 '+id);
  }
  function read(id:string,loc:Where) {
    const entry=generated.get(id);
    const buffer=entry && pending.get(entry);
    const source=buffer?undefined:locate(id,entry);
    const limit=entry?16777216:4194304;
    if (!buffer && !source || (buffer?.length??source!.size)>limit)
      fail(loc,'MISSING_ASSET','无法读取普通 PNG 纹理 '+id);
    const raw=buffer??readFileSync(source!.file);
    if (entry && sha256(raw)!==entry.sha256) fail(loc,'ART_CHANGED','生成纹理已变动 '+id);
    return raw;
  }
  function preview(id:string) {
    try {
      const bytes=read(id,{file:id,line:1,column:1});
      if (bytes.length<24 || bytes.readUInt32BE(0)!==0x89504e47 || bytes.readUInt32BE(16)*bytes.readUInt32BE(20)>4194304) return;
      return bytes.toString('base64');
    } catch (e) {
      if (!(e instanceof CompileError)) throw e;
    }
  }
  return {has,copy,preview};
}
