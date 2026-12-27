import sharp from 'sharp';
import { annotate } from './sprites.ts';

const source=sharp(process.argv[2],{animated:true,limitInputPixels:4096*4096});
const {pages=1,delay,width,height}=await source.metadata();
if (pages>256 || width>4096 || height>4096) throw new Error('Sprite sheet exceeds frame or pixel limits');
const png=await source.ensureAlpha().png({compressionLevel:9}).toBuffer();
process.stdout.write(annotate(png,JSON.parse(process.argv[3]),pages,delay));
