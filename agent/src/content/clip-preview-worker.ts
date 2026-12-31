import sharp from 'sharp';

// Isolate native decoding from the synchronous preview compiler.
const [file,cols,rows]=process.argv.slice(2);
const image=sharp(file,{pages:1,limitInputPixels:8<<20});
if (cols && rows) {
  const {width,height}=await image.metadata();
  image.extract({left:0,top:0,width:width/Number(cols),height:height/Number(rows)});
}
process.stdout.write(await image.png().toBuffer());
