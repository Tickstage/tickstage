import { NodeTypes, type TemplateChildNode } from '@vue/compiler-dom';
import { compileExpr, literal, parse, type Shape } from './expr.ts';
import { evaluator } from './evaluate.ts';
import { fail, type Where } from './source.ts';
import type { Instance } from './instance.ts';
import { sha256 } from '../util.ts';

export type Vectors=Map<string,{svg:string,width:number,height:number,scale:1|2|3|4,loc:Where,themeVars:Record<string,string>}>;
export function vector(children:TemplateChildNode[],attrs:Record<string,string>,instance:Instance,loc:Where,vectors:Vectors,vars:Map<string,string>) {
  const width=Number(attrs.width),height=Number(attrs.height);
  if (![width,height].every(n=>Number.isInteger(n)&&n>0&&n<=2048)) fail(loc,'ART_SIZE','Svg 需要 1..2048 的 width 和 height');
  if (attrs.scale!==undefined && !/^[1-4]$/.test(attrs.scale)) fail(loc,'ART_SIZE','Svg scale 仅支持 1..4');
  const scale=Math.min(Number(attrs.scale??3),Math.floor(2048/Math.max(width,height))) as 1|2|3|4;
  const values=new Map<string,unknown>(),types=new Map<string,Shape>();
  let budget=4096,bytes=0;
  const output:string[]=[];
  function emit(s:string) {
    bytes+=Buffer.byteLength(s);
    if (bytes>524288) fail(loc,'CONTENT_LIMIT','SVG 展开超过 512 KiB');
    output.push(s);
  }
  function value(expr:string) {
    const prop=[...instance.inputs.values()].find(p=>p.alias===expr);
    if (prop) return literal(prop.init,prop.loc);
    return evaluator(values)(compileExpr(parse(expr,loc),types,loc).ir);
  }
  function walk(nodes:TemplateChildNode[],depth:number) {
    if (depth>24) fail(loc,'CONTENT_LIMIT','SVG 嵌套过深');
    for (const node of nodes) {
      if (node.type===NodeTypes.COMMENT || node.type===NodeTypes.TEXT&&!node.content.trim()) continue;
      if (node.type!==NodeTypes.ELEMENT || !/^(g|circle|rect|line|path|polygon|polyline|ellipse|defs|linearGradient|radialGradient|stop|clipPath)$/.test(node.tag))
        fail(loc,'ART_UNSAFE','Svg 仅支持静态形状和渐变');
      const loop=node.props.find(p=>p.type===NodeTypes.DIRECTIVE&&p.name==='for');
      const match=loop?.type===NodeTypes.DIRECTIVE?/^([a-zA-Z_]\w*) in (\d{1,3})$/.exec(loop.exp?.loc.source.trim()??''):null;
      if (loop&&(!match||types.has(match[1])||+match[2]<1||+match[2]>512)) fail(loc,'ART_LOOP','使用 i in 1..512');
      for(let i=1;i<=(match?+match[2]:1);i++) {
        if (--budget<0) fail(loc,'CONTENT_LIMIT','SVG 最多 4096 个元素');
        if(match){values.set(match[1],i);types.set(match[1],'number');}
        emit('<'+node.tag);
        for(const p of node.props) {
          if(p===loop)continue;
          const name=p.type===NodeTypes.ATTRIBUTE?p.name:p.name==='bind'?p.arg?.loc.source:'';
          if(!name||!/^[a-zA-Z][\w-]*$/.test(name)||/^on/i.test(name))fail(loc,'ART_UNSAFE','无效 SVG 属性');
          const s=String(p.type===NodeTypes.ATTRIBUTE?p.value?.content??'':value(p.exp?.loc.source.trim()??''));
          if(/[<>"&]/.test(s))fail(loc,'ART_UNSAFE','非法 SVG 属性值');
          emit(' '+name+'="'+s+'"');
        }
        emit('>');walk(node.children,depth+1);emit('</'+node.tag+'>');
      }
      if(match){values.delete(match[1]);types.delete(match[1]);}
    }
  }
  const box=attrs.viewBox??'0 0 '+width+' '+height;
  if(!/^[-.\d ,]+$/.test(box))fail(loc,'ART_SIZE','非法 viewBox');
  emit('<svg viewBox="'+box+'">');walk(children,0);emit('</svg>');
  const svg=output.join('');
  const themeVars:Record<string,string>=Object.create(null);
  for (const match of svg.matchAll(/var\(\s*(--[\w-]+)\s*\)/g)) {
    let key=match[1];
    while (vars.has(key) && !(key in themeVars)) {
      const token=themeVars[key]=vars.get(key)!;
      key=/^var\((--[\w-]+)\)$/.exec(token)?.[1]??'';
    }
  }
  const id='art/svg_'+sha256(Buffer.from(JSON.stringify([svg,width,height,scale,themeVars])));
  vectors.set(id,{svg,width,height,scale,loc,themeVars});
  if(vectors.size>96)fail(loc,'ART_SIZE','内联 SVG 超出 96 项');
  return id;
}
