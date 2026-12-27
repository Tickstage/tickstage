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
  requireStage(parsed.success,'bundle_manifest','bundle-manifest.json 清单格式错误');
  const {bundleSha256,...info}=parsed.data;
  const hashes=tree(dir);
  delete hashes['bundle-manifest.json'];
  const keys=Object.keys(hashes).sort();
  requireStage(bundleSha256===digest(info),'bundle_integrity','bundle-manifest.json 摘要不匹配');
  for (const [i,f] of info.files.entries()) {
    requireStage(Object.hasOwn(hashes,f.path),'bundle_integrity','包文件缺失 '+f.path);
    requireStage(hashes[f.path]===f.sha256,'bundle_integrity','包文件哈希不匹配 '+f.path);
    requireStage(keys[i]===f.path,'bundle_integrity','清单顺序或额外文件异常 '+(keys[i]??f.path));
  }
  requireStage(keys.length===info.files.length,'bundle_integrity','包中存在额外文件 '+keys[info.files.length]);
  return {dir,...parsed.data};
}
