import { spawnSync } from 'node:child_process';
import { lstatSync,readFileSync } from 'node:fs';
import path from 'node:path';
import { z } from 'zod';
import { directory,digest } from '../revisions.ts';
import { fileSha256,sha256,writeAtomic } from '../util.ts';
import { fail } from './source.ts';

export const spec=z.strictObject({
  source:z.union([z.string().regex(/^[\w-]+\.(gif|webp)$/),z.array(z.string().regex(/^[\w-]+\.png$/)).min(1).max(256)]),
  fps:z.int().min(1).max(60),cols:z.int().min(1).max(256).optional(),
  loop:z.boolean().default(false),audio:z.string().regex(/^sound\/[\w-]{1,64}$/).optional()
});

export function clips(root:string,assets:string,files:string[],sheets:{inputs:Set<string>;generated:Map<string,Buffer>},write:boolean) {
  let pixels=0;
  for (const file of files.filter(f=>/^clips\/[\w-]+\.clip\.json$/.test(f))) {
    let text='',field='source';
    try {
      const full=(f:string)=>path.join(root,assets,f);
      if (lstatSync(full(file)).size>16384) throw Error('配置超过 16 KiB');
      text=readFileSync(full(file),'utf8');
      const parsed=spec.safeParse(JSON.parse(text));
      if (!parsed.success) {
        field=String(parsed.error.issues[0].path[0]);
        throw Error(parsed.error.message);
      }
      const config=parsed.data;
      const target='textures/clip/'+path.basename(file,'.clip.json')+'.png';
      if (files.includes(target)||sheets.generated.has(target)) throw Error('重复图集 '+target);
      const sources=[config.source].flat().map(f=>'clips/'+f);
      let size=0;
      for (const f of sources) {
        if (!files.includes(f) || (size+=lstatSync(full(f)).size)>16<<20) throw Error('缺少源或超过 16 MiB '+f);
        sheets.inputs.add(f);
      }
      sheets.inputs.add(file);
      if (config.audio && !files.includes('sounds/'+config.audio.slice(6)+'.ogg')) {
        field='audio';
        throw Error('缺少音轨 '+config.audio);
      }
      const worker=path.join(import.meta.dirname,'clip-worker.ts');
      const hash=digest([fileSha256(worker),config,sources.map(f=>fileSha256(full(f)))]);
      const cache=write?directory(directory(root,'out'),'clips'):null;
      const index=cache && path.join(cache,hash);
      const regular=(p:string,max:number)=>{
        const info=lstatSync(p,{throwIfNoEntry:false});
        return info?.isFile() && info.size<=max;
      };
      const expected=index && regular(index,64)?readFileSync(index,'utf8'):'';
      const dest=cache && /^[a-f0-9]{64}$/.test(expected)?path.join(cache,expected+'.png'):null;
      let png=dest && regular(dest,16<<20)?readFileSync(dest):null;
      if (!png || sha256(png)!==expected) {
        const r=spawnSync(process.execPath,[worker,JSON.stringify(config),...sources.map(full)],{maxBuffer:16<<20,timeout:30000});
        if (r.status!==0) throw Error(r.stderr?.toString().slice(0,512)||'超出图集编码预算');
        png=r.stdout;
        if (cache && index) {
          const id=sha256(png);
          writeAtomic(path.join(cache,id+'.png'),png);
          writeAtomic(index,id);
        }
      }
      if ((pixels+=png.readUInt32BE(16)*png.readUInt32BE(20))>16<<20) throw Error('图集总量超过 64 MiB RGBA');
      sheets.generated.set(target,png);
    } catch (e) {
      const line=text.slice(0,Math.max(0,text.indexOf('"'+field+'"'))).split('\n').length;
      fail({file:assets+'/'+file,line,column:1},'CLIP_FORMAT',String(e));
    }
  }
}
