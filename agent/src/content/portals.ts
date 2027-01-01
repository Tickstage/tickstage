import { lstatSync,readdirSync } from 'node:fs';
import path from 'node:path';
import { z } from 'zod';
import { fail,projectReader } from './source.ts';

const id=z.string().regex(/^[a-zA-Z_][\w.-]{0,47}$/);
const pos=z.number().min(-30000000).max(30000000), pitch=z.number().min(-90).max(90);
const size=z.number().min(.5).max(24), world=z.string().trim().min(1).max(128);
export const portal=z.strictObject({id,sourceWorld:world,sx:pos,sy:pos,sz:pos,sYaw:z.number(),sPitch:pitch,
  width:size,height:size,shape:z.enum(['ELLIPSE','RECT']),targetWorld:world,tx:pos,ty:pos,tz:pos,tYaw:z.number(),tPitch:pitch,
  rimColorArgb:z.int32(),swirlSpeed:z.number().min(0).max(10),seamlessTeleport:z.boolean(),
  maxViewDistance:z.number().min(4).max(128),enterTimeline:id.optional()});

export function compilePortals(root:string,timelines:ReadonlyMap<string,unknown>) {
  const dir=path.join(root,'portals'), info=lstatSync(dir,{throwIfNoEntry:false});
  const result=new Map<string,z.output<typeof portal>>();
  if (!info) return result;
  if (!info.isDirectory()) fail({file:'portals',line:1,column:1},'PORTAL_PATH','传送门目录不能是链接');
  const read=projectReader(root);
  for (const name of readdirSync(dir).filter(n=>n.endsWith('.json')).sort()) {
    const at={file:'portals/'+name,line:1,column:1};
    let data;
    const src=read(name,at);
    try { data=JSON.parse(src.text); } catch { fail(at,'PORTAL_JSON','传送门 JSON 无效'); }
    const parsed=portal.safeParse(data);
    if (!parsed.success) fail(at,'PORTAL_SCHEMA',parsed.error.message);
    const p=parsed.data;
    if (result.has(p.id)||result.size>=256) fail(at,'PORTAL_LIMIT','重复或超限的传送门 '+p.id);
    if (p.enterTimeline&&!timelines.has(p.enterTimeline)) fail(at,'PORTAL_TIMELINE','未知时间轴 '+p.enterTimeline);
    result.set(p.id,p);
  }
  return result;
}
