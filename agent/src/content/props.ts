import { lstatSync,readFileSync } from 'node:fs';
import path from 'node:path';
import { z } from 'zod';
import { definitions } from './gameplay.ts';
import { checkModelClip } from './models.ts';
import { fail,projectReader,type Where } from './source.ts';

const id=z.string().regex(/^[a-zA-Z_][\w.-]{0,47}$/);
const coordinate=z.number().min(-30000000).max(30000000);
export const propsSchema=z.array(z.strictObject({
  id,world:z.string().min(1).max(128).refine(s=>!!s.trim()),x:coordinate,y:coordinate,z:coordinate,
  yaw:z.number().min(-360000).max(360000).default(0),model:z.string().regex(/^[\w-][\w.-]{0,95}$/),
  clip:z.string().min(1).max(256).refine(s=>!!s.trim()).optional(),scale:z.number().min(.05).max(32).default(1),
  interactTag:id.optional(),maxDistance:z.number().min(0).max(32).default(6)
})).max(1024).superRefine((rows,ctx)=>{
  const ids=new Set<string>();
  rows.forEach(({id},i)=>{
    if (ids.has(id)) ctx.addIssue({code:'custom',path:[i,'id'],message:'重复道具 '+id});
    ids.add(id);
  });
});
export type Props=z.output<typeof propsSchema>;

export function compileProps(root:string,assets='assets'):Props {
  const files=['src/props.ts','props.json'].filter(f=>lstatSync(path.join(root,f),{throwIfNoEntry:false}));
  if (!files.length) return [];
  const file=files[0],start={file,line:1,column:1};
  if (files.length>1) fail(start,'PROP_SCHEMA','只能使用一个道具入口');
  const positions=new Map<object,Map<string,Where>>();
  let input:unknown;
  if (file.endsWith('.ts')) input=definitions(root,file,positions,'defineProps').get('default');
  else {
    const source=projectReader(root)(file,start);
    try { input=JSON.parse(source.text); } catch { fail(start,'PROP_SCHEMA','无效 JSON'); }
  }
  const at=(i:number,key:string)=>Array.isArray(input)?positions.get(input[i])?.get(key)??start:start;
  const result=propsSchema.safeParse(input);
  if (!result.success) {
    const issue=result.error.issues[0];
    fail(at(Number(issue.path[0]),String(issue.path[1])),'PROP_SCHEMA',issue.path.join('.')+' '+issue.message);
  }
  const dir=path.join(root,assets,'blueprints');
  for (const folder of [path.join(root,assets),dir])
    if (lstatSync(folder,{throwIfNoEntry:false})?.isSymbolicLink()) fail(start,'PROP_MODEL','资源目录不能是链接');
  const checked=new Set<string>();
  for (const [i,p] of result.data.entries()) {
    const base=path.join(dir,p.model);
    const ext=['.bbmodel','.geo.json','.glb','.gltf','.tmdl'].find(e=>lstatSync(base+e,{throwIfNoEntry:false})?.isFile());
    if (!ext) fail(at(i,'model'),'PROP_MODEL','找不到模型 '+p.model);
    if (!p.clip || checked.has(base+'/'+p.clip)) continue;
    if (ext==='.bbmodel') {
      let data;
      try { data=JSON.parse(readFileSync(base+ext,'utf8')); } catch { fail(at(i,'model'),'PROP_MODEL','无效模型 '+p.model); }
      if (!Array.isArray(data?.animations) || !data.animations.some((a:{name:string})=>a?.name===p.clip))
        fail(at(i,'clip'),'PROP_CLIP','找不到动作 '+p.clip);
    } else checkModelClip(base+ext,p.clip);
    checked.add(base+'/'+p.clip);
  }
  return result.data;
}
