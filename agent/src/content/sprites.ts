import { spawnSync } from 'node:child_process';
import { readFileSync,statSync } from 'node:fs';
import path from 'node:path';
import { crc32 } from 'node:zlib';
import { z } from 'zod';
import { fail } from './source.ts';

const settings=z.strictObject({
  frames:z.int().min(1).max(256).optional(),fps:z.number().min(0.1).max(120).optional(),
  durations:z.array(z.int().min(1).max(60000)).max(256).optional(),
  loop:z.boolean().default(true),pingpong:z.boolean().default(false)
});

export function annotate(png:Buffer,options:unknown,pages=1,delays:number[]=[]) {
  const config=settings.parse(options);
  const frames=config.frames??pages;
  const durations=config.durations??Array.from({length:frames},(_,i)=>config.fps?Math.round(1000/config.fps):delays[i]||100);
  if (frames<1 || frames>256 || pages>1 && pages!==frames || durations.length!==frames ||
      durations.some(ms=>ms<1||ms>60000) || png.toString('ascii',12,16)!=='IHDR' ||
      png.readUInt32BE(16)>4096 || png.readUInt32BE(20)>4096 || png.readUInt32BE(20)%frames)
    throw new Error('检查帧数、帧时长与纵向图集尺寸（最大 4096×4096）');
  const chunk=Buffer.alloc(14+frames*2);
  chunk.writeUInt32BE(chunk.length-12);
  chunk.write('tsFr',4);
  chunk[8]=1;
  chunk[9]=Number(config.loop)+2*Number(config.pingpong);
  durations.forEach((ms,i)=>chunk.writeUInt16BE(ms,10+2*i));
  chunk.writeUInt32BE(crc32(chunk.subarray(4,-4)),chunk.length-4);
  return Buffer.concat([png.subarray(0,33),chunk,png.subarray(33)]);
}

export function sprites(root:string,files:string[]) {
  const generated=new Map<string,Buffer>();
  const inputs=new Set<string>();
  let bytes=0;
  for (const file of files) {
    if (!/^(textures|blueprints)\/.+\.(gif|webp|png)$/.test(file)) continue;
    const target=file.replace(/\.\w+$/,'.png');
    const sidecar=target.slice(0,-4)+'.sprite.json';
    const meta=files.includes(sidecar);
    if (!meta && file===target) continue;
    try {
      const source=path.join(root,file);
      if (generated.has(target) || target!==file && files.includes(target) || statSync(source).size>16<<20)
        throw new Error('输出重复或源文件超出 16 MiB');
      const options=meta?JSON.parse(readFileSync(path.join(root,sidecar),'utf8')):{};
      let output:Buffer;
      if (file===target) output=annotate(readFileSync(source),options);
      else {
        const result=spawnSync(process.execPath,[path.join(import.meta.dirname,'sprite-worker.ts'),source,JSON.stringify(options)],
          {maxBuffer:16<<20,timeout:15000});
        if (result.status!==0) throw new Error(result.stderr?.toString().slice(0,512) || '解码超出限制');
        output=result.stdout;
      }
      if ((bytes+=output.length)>64<<20) throw new Error('序列帧贴图总量超出 64 MiB');
      inputs.add(file);
      if (meta) inputs.add(sidecar);
      generated.set(target,output);
    } catch (e) { fail({file:meta?sidecar:file,line:1,column:1},'SPRITE_FORMAT',String(e)); }
  }
  return {generated,inputs};
}
