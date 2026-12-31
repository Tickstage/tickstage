import { registerRaster } from './textures.ts';
import { isUtf8 } from 'node:buffer';
import { lstatSync, readdirSync, readFileSync } from 'node:fs';
import path from 'node:path';
import { createRequire } from 'node:module';
import { JsonSyntaxError, parseWithPositions } from '../jsonpos.ts';
import { z } from 'zod';
import { digest } from '../revisions.ts';
import { fileSha256, readJson, sha256, writeAtomic, writeJson } from '../util.ts';
import { at, fail, projectReader } from './source.ts';
import type { Source, Where } from './source.ts';
import { projectTheme, themeArt, tokens as tokensFor } from './themes/index.ts';
import { parseCss } from './style.ts';

const entry=z.strictObject({
  id:z.string().regex(/^art\/[a-z0-9_-]{1,80}$/),
  source:z.string().regex(/^[\w-][\w.-]*\.svg$/),
  width:z.int().positive().max(2048),height:z.int().positive().max(2048),
  scale:z.union([z.literal(1),z.literal(2)]).default(1),
  themeVars:z.record(z.string().regex(/^(?:--)?[\w-]+$/),z.string()).optional(),
});
const manifest=z.array(entry).min(1).max(96);
export const artGuide={
  manifest:'assets/art/art.json',schema:z.toJSONSchema(manifest),
  example:[{id:'art/forge_frame',source:'frame.svg',width:300,height:240,scale:2}],
  theme:'src/themes/*.css 按文件名排序，读取 :root 变量。使用 var(--gold) 或 {{theme.gold}}。themeVars 可覆盖同名值或指定 var(--别名)。',
  usage:'Screen、Panel、Button 使用 background-image: url("art/forge_frame")。支持 :hover 和 :disabled。Image 使用 src="art/forge_frame"。',
  limits:'仅本地静态 SVG，每份 ≤512 KiB，输出 ≤2048×2048。最多 96 项、总计 16M 像素。未指定 viewBox 时使用清单逻辑尺寸。仅允许 #片段引用。文字与交互交给游戏。',
  outputs:'content_build / content_preview 写入 out/art，content_bundle 将 PNG 与手绘 textures 合并，content_deploy 安装已验证的包。',
};
type Cached={key:string;sha256:string;tokens:Record<string,string>};
export type Art=Cached & {id:string;file:string;hit:boolean};
const origin={file:'assets/art/art.json',line:1,column:1};
const stat=(file:string)=>lstatSync(file,{throwIfNoEntry:false});
const require=createRequire(import.meta.url);

function location(src:Source,offset:number) {
  const lines=src.text.slice(0,offset).split('\n');
  return at(src,{line:lines.length,column:lines.at(-1)!.length+1});
}

function parseManifest(src:Source) {
  let json:ReturnType<typeof parseWithPositions>;
  try { json=parseWithPositions(src.text); }
  catch (e) {
    if (e instanceof JsonSyntaxError) fail(at(src,e),'ART_JSON',e.message,'检查 art.json 数组语法');
    throw e;
  }
  const pos=(i:number,key:string):Where=>at(src,json.positions.get('/'+i+'/'+key)??json.positions.get('/'+i)??origin);
  const parsed=manifest.safeParse(json.value);
  if (!parsed.success) {
    const issue=parsed.error.issues[0], [i,key]=issue.path;
    fail(pos(Number(i),String(key)),'ART_MANIFEST',issue.path.join('.')+' '+issue.message,'检查 content_schema --topic art');
  }
  return parsed.data.map((item,i)=>({...item,pos:(key:string)=>pos(i,key)}));
}

function safeSvg(src:Source) {
  const masked=src.text.replace(/\bxmlns(?::xlink)?\s*=\s*(["'])http:\/\/www\.w3\.org\/(?:2000\/svg|1999\/xlink)\1/g,m=>' '.repeat(m.length));
  const danger=/<\s*(?:[\w.-]+:)?(?:script|foreignObject|image|feImage|iframe|animate\w*|set)\b|\bon[\w.-]*\s*=|<!|<\?(?!xml\s)|&|\\|@import|(?:https?|file|data|javascript)\s*:|\/\/|(?:\b[\w.-]+:)?\bhref\s*=\s*(?!\s*["']#[\w.-]+["'])|\burl\s*\((?!\s*(['"]?)#[\w.-]+\1\s*\))/i.exec(masked);
  if (danger) fail(location(src,danger.index),'ART_UNSAFE','禁止脚本、事件和外部资源：'+danger[0],'仅允许静态形状与本地 #片段引用');
}

function raster(src:Source,svg:string,width:number,height:number,scale:number) {
  const {Resvg}:typeof import('@resvg/resvg-js')=require('@resvg/resvg-js');
  const root=/^\s*(?:<\?xml\s[^?]*\?>\s*)?<svg(?=[\s/>])([^>]*)>/.exec(svg);
  if (!root) fail(src,'ART_SVG','需要 svg 根节点','检查 SVG 根节点和命名空间');
  const attrs=root[1].replace(/\s(?:width|height)\s*=\s*(?:"[^"]*"|'[^']*')/g,'');
  const namespace=/\sxmlns\s*=/.test(attrs)?'':' xmlns="http://www.w3.org/2000/svg"';
  const box=/\sviewBox\s*=/.test(attrs)?'':' viewBox="0 0 '+width/scale+' '+height/scale+'"';
  const normalized='<svg width="'+width+'" height="'+height+'"'+namespace+box+attrs+'>'+svg.slice(root[0].length);
  try {
    const renderer=new Resvg(normalized,{font:{loadSystemFonts:false}});
    if (renderer.width!==width || renderer.height!==height) throw Error('SVG 尺寸不匹配');
    return renderer.render().asPng();
  } catch (e) {
    let error=String(e);
    try { new Resvg(src.text,{font:{loadSystemFonts:false}}); }
    catch (original) { if (/ at \d+:\d+/.test(String(original))) error=String(original); }
    const m=/ at (\d+):(\d+)/.exec(error);
    fail(m?at(src,{line:+m[1],column:+m[2]}):src,'ART_SVG',error,'检查 SVG 元素、属性与 viewBox');
  }
}

export function compileArt(root:string,write:boolean,vectors:import("./inline-svg.ts").Vectors=new Map()):Art[] {
  const local=(file:string,dir=false)=>{
    const info=stat(path.join(root,file));
    if (info && !(dir?info.isDirectory():info.isFile()))
      fail({...origin,file},'ART_PATH','不允许链接或特殊文件','使用项目内的普通文件和目录');
    return info;
  };
  const builtin=projectTheme(root);
  const hasArt=local('assets',true) && local('assets/art',true) && local(origin.file);
  if (!builtin && !hasArt && !vectors.size) return [];
  const read=projectReader(root);
  const items:Array<Omit<ReturnType<typeof parseManifest>[number],"scale">&{scale:number}>=hasArt?parseManifest(read('art.json',origin)):[];
  const generated=new Map<string,string>();
  for (const [id,{svg,width,height,scale,loc,themeVars}] of vectors) {
    generated.set(id,svg);
    items.push({id,source:loc.file,width,height,themeVars,scale,pos:()=>loc});
  }
  if (builtin) for (const {id,svg} of themeArt(builtin)) {
    generated.set(id,svg);
    items.push({id,source:id+'.svg',width:40,height:40,scale:1,pos:()=>({...origin,file:'tickstage.content.json'})});
  }
  const theme=new Map<string,string>(builtin?Object.entries(tokensFor(builtin)):[]);
  if (local('src',true) && local('src/themes',true)) {
    for (const name of readdirSync(path.join(root,'src/themes')).sort().filter(n=>n.endsWith('.css'))) {
      const src=read('src/themes/'+name,{...origin,file:'.'});
      for (const rule of parseCss(src)) if (rule.selector===':root' && !rule.state)
        for (const [key,d] of rule.declarations) if (key.startsWith('--')) theme.set(key.slice(2),d.value.trim());
    }
  }
  local('out',true);
  local('out/art',true);
  local('assets/textures',true);
  local('assets/textures/art',true);
  if (builtin) {
    local('out/theme',true);
    local('assets/textures/theme',true);
  }
  const cache='out/.art-cache.json';
  let previous:Record<string,Cached>={};
  if (local(cache)) {
    try { previous=readJson(path.join(root,cache)); }
    catch { previous={}; }
  }
  const engine='resvg-js@'+require('@resvg/resvg-js/package.json').version+':2';
  const next:Record<string,Cached>={};
  const pending=new Map<string,Buffer>();
  let pixels=0;
  const results=items.map(({id,source,width,height,scale,themeVars,pos})=>{
    if (next[id] || local('assets/textures/'+id+'.png'))
      fail(pos('id'),'ART_DUPLICATE','重复纹理 '+id,'确保 ID 唯一且不覆盖手工 PNG');
    pixels+=width*height*scale*scale;
    if (Math.max(width,height)*scale>2048 || pixels>16777216)
      fail(pos(scale===2?'scale':width>height?'width':'height'),'ART_SIZE','超出纹理预算','单边最多 2048，项目美术总计最多 16M 像素');
    const file='out/'+id+'.png', dest=path.join(root,file);
    const input='assets/art/'+source;
    const inline=generated.get(id);
    const info=inline?{size:Buffer.byteLength(inline)}:local(input);
    if (!info) fail(pos('source'),'ART_SOURCE','找不到 '+input,'检查本地 SVG 文件名和大小写');
    if (info.size>512*1024)
      fail({...origin,file:input},'CONTENT_LIMIT','SVG 超过 512 KiB','精简路径或拆分图层');
    const bytes=inline?Buffer.from(inline):readFileSync(path.join(root,input));
    const svg={...(vectors.get(id)?.loc??{...origin,file:input}),text:bytes.toString('utf8')};
    if (!isUtf8(bytes)) fail(location(svg,svg.text.indexOf('\uFFFD')),'ART_ENCODING','SVG 编码无效','请使用 UTF-8');
    safeSvg(svg);
    const vars=new Map(theme);
    for (const [k,v] of Object.entries(themeVars??{})) vars.set(k.replace(/^--/,''),v);
    const tokens:Record<string,string>=Object.create(null);
    let expanded=bytes.length;
    const resolved=svg.text.replace(/var\(\s*--([\w-]+)\s*\)|\{\{\s*theme\.([\w-]+)\s*\}\}/g,(match,a,b,offset)=>{
      let name=a??b;
      const seen=new Set<string>();
      while (true) {
        const value=vars.get(name);
        if (!value || seen.has(name) || !/^(?:#[a-f\d]{3,8}|[a-z]+|[-.\d]+%?|var\(--[\w-]+\)|rgba?\([\d\s.,%]+\))$/i.test(value))
          fail(location(svg,offset),'ART_TOKEN','未定义、循环或不安全的变量 --'+name,'在 src/themes/*.css 的 :root 声明颜色或数值');
        tokens['--'+name]=value;
        if (!value.startsWith('var(')) {
          expanded+=value.length-match.length;
          if (expanded>512*1024) fail(location(svg,offset),'ART_SIZE','变量展开后超过 512 KiB','缩短变量值或减少引用');
          return value;
        }
        seen.add(name);
        name=value.slice(6,-1);
      }
    });
    if (resolved!==svg.text) safeSvg({...svg,text:resolved});
    const key=digest({engine,source:sha256(bytes),tokens,width,height,scale});
    const old=previous?.[id];
    const hit=!!local(file) && old?.key===key && fileSha256(dest)===old.sha256;
    let hash=old?.sha256;
    let png:Buffer|undefined;
    if (!hit) {
      png=raster(svg,resolved,width*scale,height*scale,scale);
      hash=sha256(png);
      if (write) pending.set(dest,png);
    }
    next[id]={key,sha256:hash,tokens};
    const result={id,file,hit,...next[id]};
    if (!write && png) registerRaster(result,png);
    return result;
  });
  if (write) {
    for (const [dest,png] of pending) writeAtomic(dest,png);
    if (pending.size || digest(previous)!==digest(next)) writeJson(path.join(root,cache),next);
  }
  return results;
}
