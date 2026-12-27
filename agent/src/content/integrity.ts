import { lstatSync } from 'node:fs';
import path from 'node:path';
import { z } from 'zod';
import { digest, requireStage, tree } from '../revisions.ts';
import { readJson } from '../util.ts';

export const projectId=z.string().regex(/^[a-z0-9][a-z0-9_.-]{0,63}$/);
const hash=z.string().regex(/^[a-f0-9]{64}$/);
const file=z.strictObject({path:z.string(),sha256:hash});
export const state=z.strictObject({version:z.literal(1),id:projectId,bundleSha256:hash,files:z.array(file)});
const manifest=state.extend({namespace:z.string()});

export function local(root:string,key:string,dir=false) {
  const parts=key.split('/');
  let current=root;
  for (const [i,part] of parts.entries()) {
    requireStage(part && part!=='.' && part!=='..' && !part.includes('\\'),'deploy_path',key);
    current=path.join(current,part);
    const stat=lstatSync(current,{throwIfNoEntry:false});
    if (!stat) return false;
    requireStage((i<parts.length-1 || dir)?stat.isDirectory():stat.isFile(),'unsafe_entry','拒绝链接或特殊文件 '+current);
  }
  return true;
}

export function checkedBundle(root:string) {
  requireStage(local(root,'dist/bundle/bundle-manifest.json'),'missing_bundle','请先执行 content_bundle');
  const dir=path.join(root,'dist/bundle');
  const parsed=manifest.safeParse(readJson(path.join(dir,'bundle-manifest.json')));
  requireStage(parsed.success,'bundle_manifest','包清单格式错误');
  const {bundleSha256,...info}=parsed.data;
  const hashes=tree(dir);
  delete hashes['bundle-manifest.json'];
  const keys=Object.keys(hashes).sort();
  requireStage(bundleSha256===digest(info) && keys.length===info.files.length &&
    info.files.every((f,i)=>f.path===keys[i] && hashes[f.path]===f.sha256),'bundle_integrity','包文件、清单或哈希不匹配');
  return {dir,...parsed.data};
}
