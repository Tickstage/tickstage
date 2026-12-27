import sharp from 'sharp';
import { crc32 } from 'node:zlib';

sharp.cache(false);
sharp.concurrency(1);
const config=JSON.parse(process.argv[2]);
const paths=process.argv.slice(3);
const open=(file:string)=>sharp(file,{animated:!Array.isArray(config.source),limitInputPixels:8<<20});
const {width,height,pageHeight=height,pages=1}=await open(paths[0]).metadata();
const frames=pages*paths.length;
const cols=config.cols??Math.min(frames,Math.ceil(Math.sqrt(frames*pageHeight/width)));
const rows=Math.ceil(frames/cols);
const w=cols*width,h=rows*pageHeight;
if (frames>256 || frames>config.fps*15 || cols>frames || w>4096 || h>4096 || w*h>8<<20)
  throw Error('短片超过 15 秒、256 帧、4096 边长或 32 MiB RGBA 预算');
const atlas=Buffer.alloc(w*h*4);
for (const [i,file] of paths.entries()) {
  const input=open(file);
  const info=await input.metadata();
  if (info.width!==width || info.height!==height || (info.pages??1)!==pages) throw Error('帧尺寸不一致');
  const data=await input.toColourspace('srgb').ensureAlpha().raw().toBuffer();
  for (let j=0;j<pages;j++) {
    const frame=i*pages+j;
    for (let y=0;y<pageHeight;y++) {
      const src=(j*pageHeight+y)*width*4;
      const offset=((Math.floor(frame/cols)*pageHeight+y)*w+frame%cols*width)*4;
      data.copy(atlas,offset,src,src+width*4);
    }
  }
}
const png=await sharp(atlas,{raw:{width:w,height:h,channels:4}}).png().toBuffer();
const audio=config.audio?.slice(6)??'';
const chunk=Buffer.alloc(19+audio.length);
chunk.writeUInt32BE(chunk.length-12);
chunk.write('tsCl',4);
chunk[8]=1;
chunk.writeUInt16BE(cols,9);
chunk.writeUInt16BE(frames,11);
chunk[13]=config.fps;
chunk[14]=Number(config.loop);
chunk.write(audio,15);
chunk.writeUInt32BE(crc32(chunk.subarray(4,-4)),chunk.length-4);
process.stdout.write(Buffer.concat([png.subarray(0,33),chunk,png.subarray(33)]));
