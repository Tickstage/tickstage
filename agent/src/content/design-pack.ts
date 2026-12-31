import { lstatSync, readFileSync } from 'node:fs';
import path from 'node:path';
import { createRequire } from 'node:module';
import { crc32 } from 'node:zlib';
import { zipSync } from 'fflate';
import { sha256 } from '../util.ts';
import { CompileError, fail } from './source.ts';
import type { Design, DesignItem } from './design.ts';

const require=createRequire(import.meta.url);
const xml=(word:string)=>word.replaceAll('&','&amp;').replaceAll('<','&lt;').replaceAll('>','&gt;');
const rgba=(hex?:string)=>!hex?'none':hex.length===9?'#'+hex.slice(3)+hex.slice(1,3):hex;
const even=(n:number)=>Math.ceil(n/2)*2;
const pointer='<path d="M17 19 L23 51 30 43 37 56 43 53 36 40 48 39Z" fill="#fff6ce" stroke="#1c3341" stroke-width="1.7"/>';
const pulse='<circle cx="70" cy="70" r="66" stroke="#ffdc91" stroke-width="3" fill="none"/>';
function panel(item:DesignItem,scale:number,hot=false) {
  const {widget,w,h,attrs}=item,s=widget.style!;
  const hover=hot?s.hoverStyle:undefined;
  const stroke=s.borderWidth*scale, radius=s.borderRadius*scale;
  const blur=(s.shadowSpread??0)*scale, dx=(s.shadowOffsetX??0)*scale, dy=(s.shadowOffsetY??0)*scale;
  const margin=Math.ceil(blur*2+Math.max(Math.abs(dx),Math.abs(dy))+stroke);
  let defs='';
  function gradient(id:string,start?:string,end?:string) {
    if(!start || !end)return rgba(start);
    const mid=id==='bg'?attrs['design-midpoint']:undefined;
    if(mid){
      defs+='<linearGradient id="bg" x1="0%" y1="0%" x2="100%" y2="0%"><stop stop-color="'+rgba(start)+'"/><stop offset="0.5" stop-color="'+mid+'"/><stop offset="1" stop-color="'+rgba(end)+'"/></linearGradient>';
      return 'url(#bg)';
    }
    defs+='<linearGradient id="'+id+'" x1="0" y1="0" x2="1" y2="1"><stop stop-color="'+rgba(start)+'"/><stop offset="1" stop-color="'+rgba(end)+'"/></linearGradient>';
    return 'url(#'+id+')';
  }
  const fill=gradient('bg',hover?.bgArgb??s.bgArgb,hover?.bgArgb?undefined:s.bgGradientEndArgb);
  const edge=gradient('edge',hover?.borderArgb??s.borderArgb,s.borderGradientEndArgb);
  const rect='x="'+margin+'" y="'+margin+'" width="'+w+'" height="'+h+'" rx="'+radius+'"';
  let art='';
  if (s.shadowArgb) {
    defs+='<filter id="fog" x="-100%" y="-100%" width="300%" height="300%"><feGaussianBlur stdDeviation="'+blur/2+'"/></filter>';
    art+='<rect '+rect+' transform="translate('+dx+' '+dy+')" fill="'+rgba(s.shadowArgb)+'" filter="url(#fog)"/>';
  }
  const shape=attrs['design-shape'];
  if(shape) {
    const sym=shape==='star'?'M50 0 L60 40 100 50 60 60 50 100 40 60 0 50 40 40Z':shape==='diamond'?'M50 0 100 50 50 100 0 50Z':'M0 50H100';
    art+='<path d="'+sym+'" transform="translate('+margin+' '+margin+') scale('+w/100+' '+h/100+')" fill="'+(shape==='star'?widget.color:'none')+'" stroke="'+widget.color+'" stroke-width="'+(shape==='rule'?85:8)+'"/>';
  } else {
    art+='<rect '+rect+' fill="'+fill+'" stroke="'+edge+'" stroke-width="'+stroke+'"/>';
  }
  return {width:even(w+2*margin),height:even(h+2*margin),svg:'<defs>'+defs+'</defs><g opacity="'+s.opacity+'">'+art+'</g>'};
}

function atlas(chars:string,face:string,stroke:number) {
  const cell=72,size=48,cols=24;
  const glyphs:Record<string,number[]>={};
  const symbols=[...new Set(chars.replace(/[\x00-\x1f\x7f-\x9f]/g,''))];
  let svg='';
  symbols.forEach((ch,i)=>{
    const x=i%cols*cell,y=Math.floor(i/cols)*cell;
    const ratio=/[ .,il!|]/.test(ch)?.31:/[\x21-\x7E]/.test(ch)?.61:1;
    glyphs[ch]=[x,y,ratio*size];
    svg+='<text x="'+(x+36)+'" y="'+(y+53)+'">'+xml(ch)+'</text>';
  });
  const family=face==='serif'?'Songti SC, Noto Serif CJK SC, serif':'PingFang SC, Noto Sans CJK SC, sans-serif';
  return {width:cell*cols,height:cell*Math.ceil(symbols.length/cols),font:{cell,size,glyphs},
    svg:'<g font-family="'+family+'" font-size="48" font-weight="'+(face==='serif'?700:600)+'" fill="#fff" text-anchor="middle"'+(stroke?' stroke="#fff" stroke-width="'+stroke+'" stroke-linejoin="round"':'')+'>'+svg+'</g>'};
}

function png(root:string,item:DesignItem) {
  const id=item.widget.textureAssetId!;
  if(!/^(?:[\w-]+\/){0,7}[\w-]+$/.test(id))fail(item.loc,'DESIGN_IMAGE','只接受本地 PNG 纹理名称');
  if(!lstatSync(root,{throwIfNoEntry:false})?.isDirectory())fail(item.loc,'DESIGN_IMAGE','资源根目录不存在或是链接');
  let file=root;
  for(const part of ['textures',...((id+'.png').split('/'))]) {
    file=path.join(file,part);
    const stat=lstatSync(file,{throwIfNoEntry:false});
    if(!stat||stat.isSymbolicLink()||(part.endsWith('.png')?(!stat.isFile()||stat.size>4*1024*1024):!stat.isDirectory()))
      fail(item.loc,'DESIGN_IMAGE','无法读取普通 PNG 纹理 '+id);
  }
  const raw=readFileSync(file);
  if(raw.length<32||raw.toString('hex',0,8)!=='89504e470d0a1a0a'||raw.readUInt32BE(16)>4096||raw.readUInt32BE(20)>4096)
    fail(item.loc,'DESIGN_IMAGE','PNG 无效或过大 '+id);
  let offset=8,end=false,data=false;
  for(let n=0;offset+12<=raw.length&&n<4096;n++){
    const len=raw.readUInt32BE(offset),next=offset+len+12;
    if(next>raw.length||crc32(raw.subarray(offset+4,next-4))!==raw.readUInt32BE(next-4))break;
    const kind=raw.toString('ascii',offset+4,offset+8);
    if(n===0 && (kind!=='IHDR'||len!==13))break;
    if(kind==='IDAT' && len>0)data=true;
    offset=next;
    if(kind==='IEND'){end=len===0;break;}
  }
  if(!end||!data||offset!==raw.length)fail(item.loc,'DESIGN_IMAGE','PNG 不完整或校验失败 '+id);
  return '<image width="'+item.w+'" height="'+item.h+'" preserveAspectRatio="'+(item.widget.fit==='STRETCH'?'none':item.widget.fit==='COVER'?'xMidYMid slice':'xMidYMid meet')+'" xlink:href="data:image/png;base64,'+raw.toString('base64')+'"/>';
}

export function designPack(assets:string, designs:Design[]) {
  if(!designs.length)return;
  const {Resvg}:typeof import('@resvg/resvg-js')=require('@resvg/resvg-js');
  const files: Record<string,Uint8Array>={};
  const add=(key:string,obj:unknown)=>{files[key]=Buffer.from(JSON.stringify(obj));};
  add('pack.mcmeta',{pack:{description:'TickStage Design',min_format:[75,0],max_format:[75,0]}});
  let pixels=0;
  for(const d of designs) {
    const sprites:Record<string,number[]>={}, fonts:Record<string,unknown>={};
    const layers:Record<string,unknown>[]=[],hits:Record<string,unknown>[]=[];
    const key='assets/tickstage/design/'+d.key+'.json';
    if(files[key])fail(d.loc,'DESIGN_DUPLICATE','重复设计名 '+d.key);
    function raster(w:number,h:number,body:string,atlasData?:ReturnType<typeof atlas>['font']) {
      const svg='<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="'+w+'" height="'+h+'">'+body+'</svg>';
      const id='d_'+sha256(svg).slice(0,24);
      const dest='assets/tickstage/textures/design/'+id+'.png';
      sprites[id]=[w,h];
      if(!files[dest]){
        pixels+=w*h;
        if(w>4096||h>4096||pixels>48*1024*1024)fail(d.loc,'DESIGN_LIMIT','纹理大于 4096 或包总计超过 48M 像素');
        try {
          const rasterizer=new Resvg(svg,{font:{loadSystemFonts:!!atlasData}});
          if(body.startsWith('<image ')&&!rasterizer.innerBBox())fail(d.loc,'DESIGN_IMAGE','无法解码 PNG');
          const image=rasterizer.render();
          if(atlasData){
            const pixels=image.pixels;
            for (const [ch,[x,y]] of Object.entries(atlasData.glyphs)){
              if(!ch.trim()) continue;
              let found=false;
              for(let row=y;row<y+atlasData.cell&&!found;row++)
                for(let col=x;col<x+atlasData.cell;col++)
                  if(pixels[(row*w+col)*4+3]) {found=true;break;}
              if(!found)fail(d.loc,'DESIGN_GLYPH','系统字体缺字 '+ch+'，请安装覆盖该字符的字体');
            }
          }
          files[dest]=image.asPng();
        } catch(e) {
          if(e instanceof CompileError)throw e;
          fail(d.loc,'DESIGN_RENDER','设计图层渲染失败');
        }
        add(dest+'.mcmeta',{texture:{blur:true,clamp:true}});
      }
      return id;
    }
    const pointerSprite=raster(64,72,pointer),pulseSprite=raster(140,140,pulse);
    const faces=new Map<string,string>();
    const fontKey=(item:DesignItem)=>item.font+'_'+item.stroke;
    const textItems=d.items.filter(i=>['BUTTON','INPUT','LABEL'].includes(i.widget.kind));
    const variants=new Map(textItems.map(item=>[fontKey(item),item]));
    if(variants.size>8) fail(d.loc,'DESIGN_LIMIT','每页最多 8 种字体和字重组合');
    for(const [key,{font:face,stroke}] of variants){
      const chars=d.charset+'0123456789., ×ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz'+textItems.filter(i=>fontKey(i)===key).map(i=>
        [i.widget.text,i.widget.value,i.widget.placeholder,i.attrs['design-confirmed'],i.attrs['design-prefix']].join('')).join('');
      if(new Set(chars).size>1344)fail(d.loc,'DESIGN_LIMIT','单字体图集超过 1344 个字符');
      const a=atlas(chars,face,stroke);
      const id=raster(a.width,a.height,a.svg,a.font);
      fonts[id]=a.font;faces.set(key,id);
    }
    const choices=d.items.filter(i=>i.sector!==undefined).length;
    for(const i of d.items){
      const {widget:w,x,y,attrs:a,fade,dim}=i;
      const {glowColor,sweepColor,stripe,glow,...motion}=i.motion;
      const state={when:'visible:'+w.id,fade,dim,...motion};
      const extras:Record<string,unknown>={};
      if(glowColor){
        const gw=even(i.w+32), gh=even(i.h+32);
        extras.glowSprite=raster(gw,gh,'<defs><filter id="blur" x="-50%" y="-100%" width="200%" height="300%"><feGaussianBlur stdDeviation="6"/></filter></defs>'+
          '<rect x="16" y="16" width="'+i.w+'" height="'+i.h+'" rx="'+((w.style?.borderRadius??0)*d.scale)+'" fill="'+glowColor+'" filter="url(#blur)"/>');
        extras.glow=glow;
      }
      if(sweepColor&&stripe){
        const sw=even(stripe), sh=even(i.h);
        extras.sweepSprite=raster(sw,sh,'<defs><linearGradient id="stripe" x1="0%" y1="0%" x2="100%" y2="0%">'+
          '<stop stop-color="'+sweepColor+'" stop-opacity="0"/><stop offset="0.5" stop-color="'+sweepColor+'" stop-opacity=".65"/>'+
          '<stop offset="1" stop-color="'+sweepColor+'" stop-opacity="0"/></linearGradient></defs>'+
          '<rect width="'+sw+'" height="'+sh+'" fill="url(#stripe)"/>');
        extras.sweepWidth=Math.max(1,i.w);
      }
      const wipe=motion.wipe?{wipeLeft:x-i.w/2,wipeWidth:Math.max(1,i.w)}:{};
      const hasBody=w.kind==='IMAGE'||w.style?.bgArgb||w.style?.borderArgb||a['design-shape']||i.flight;
      if(i.sector!==undefined){
        const r=Number(d.skin.outerRadius),inner=Number(d.skin.innerRadius);
        const angle=Math.PI/choices, c=Math.cos(angle),s=Math.sin(angle);
        const svg='<path transform="translate('+r+' '+r+')" d="M'+r*c+' '+(-r*s)+' A'+r+' '+r+' 0 0 1 '+r*c+' '+r*s+' L'+inner*c+' '+inner*s+' A'+inner+' '+inner+' 0 0 0 '+inner*c+' '+(-inner*s)+'Z" fill="'+rgba(w.style?.hoverStyle?.bgArgb??'#7854D7C9')+'"/>';
        layers.push({sprite:raster(even(r*2),even(r*2),svg),x:0,y:0,angle:i.sector*angle*2,when:'selected:'+i.sector,fade:fade||160});
      }
      if(hasBody) {
        const b=panel(i,d.scale);
        const sprite=w.kind==='IMAGE'?raster(even(i.w),even(i.h),png(assets,i)):raster(b.width,b.height,b.svg);
        const layer:Record<string,unknown>={sprite,x,y,...state,...wipe,...extras,spin:i.spin};
        if(i.flight){
          const [toX,toY,bend,duration,factor]=i.flight;
          Object.assign(layer,{fixed:true,x:Number(d.skin.x)+x,y:Number(d.skin.y)+y,r:i.w/2,
            flight:{toX,toY,bend,duration,endRadius:i.w*factor/2,ring:0}});
        }
        layers.push(layer);
        if(w.style?.hoverStyle&&i.sector===undefined) {
          const hot=panel(i,d.scale,true);
          layers.push({sprite:raster(hot.width,hot.height,hot.svg),x,y,when:'hover:'+w.id,fade:fade||140});
          if(extras.sweepSprite){
            delete layer.sweepSprite;
            delete layer.sweepWidth;
            layers.push({x,y,...state,...wipe,sweepSprite:extras.sweepSprite,sweepWidth:extras.sweepWidth});
          }
        }
      }
      if(['BUTTON','INPUT','LABEL'].includes(w.kind)){
        const align=w.style?.textAlign?.toLowerCase()??(w.kind==='INPUT'?'left':'center');
        const offset=align==='left'?-i.w/2:align==='right'?i.w/2:0;
        layers.push({bind:w.id,x:x+offset,y,size:i.size,font:faces.get(fontKey(i)),spacing:i.spacing,align,color:w.color,limit:i.w,
          confirmed:a['design-confirmed'],number:a['design-number'],duration:i.duration,prefix:a['design-prefix'],placeholder:w.placeholder,...state,...wipe,...(hasBody?{}:extras)});
      }
      if(i.sector===undefined && (w.kind==='BUTTON'||w.kind==='INPUT'))hits.push({id:w.id,x,y,w:i.w,h:i.h});
    }
    add(key,{...d.skin,pointerSprite,pulseSprite,layers,hits,sprites,fonts});
    if(!layers.length)fail(d.loc,'DESIGN_EMPTY','设计页需要至少一个可见图层');
    if(files[key].length>262144||layers.length>256||Object.keys(sprites).length>256)fail(d.loc,'DESIGN_LIMIT','设计超出客户端上限');
  }
  if(Object.keys(files).length>8192)fail(designs[0].loc,'DESIGN_LIMIT','设计包文件数超出上限');
  return Buffer.from(zipSync(files,{mtime:new Date(2000,0,1),level:6}));
}
