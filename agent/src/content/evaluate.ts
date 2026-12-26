import type { Expr, Shape } from './expr.ts';
import type { Binding } from './reactive.ts';
import type { Screen, Widget } from './compiler.ts';
import { ToolError, EXIT } from '../util.ts';

export function matches(type:Shape,value:unknown):boolean {
  if (typeof type==='string') return typeof value===type && (type!=='number'||Number.isFinite(value)) &&
    (typeof value!=='string'||value.isWellFormed() && Buffer.byteLength(value)<=512);
  if (type.type==='list') return Array.isArray(value) && value.length<=256 && value.every(v=>matches(type.item,v));
  return !!value && typeof value==='object' && !Array.isArray(value) && Object.keys(value).length===Object.keys(type.fields).length &&
    Object.entries(type.fields).every(([k,t])=>Object.hasOwn(value,k)&&matches(t,(value as Record<string,unknown>)[k]));
}

function invalid(reason:string):never { throw new ToolError('invalid_preview_state',reason,EXIT.INVALID); }

export function evaluator(vars:Map<string,unknown>) {
  let budget=65536;
  function run(ir:Expr,depth=0):any {
    if (depth>24 || --budget<0) invalid('超出表达式预算');
    if (!Array.isArray(ir)) return ir;
    const [op,x,y,z]=ir;
    if (op==='get') {
      const [key,...path]=String(x).split('.');
      let v:any=vars.get(key);
      for (const k of path) v=v!=null && Object.hasOwn(v,k)?v[k]:null;
      return v;
    }
    const a=run(x,depth+1);
    if (op==='?:') return run(a?y:z,depth+1);
    if (op==='&&') return a && run(y,depth+1);
    if (op==='||') return a || run(y,depth+1);
    if (op==='filter'||op==='find'||op==='count') {
      if (!Array.isArray(a)||a.length>256) invalid('列表长度超限');
      const key=String(y),old=vars.get(key),had=vars.has(key);
      const results=[];
      try {
        for (const item of a) {
          vars.set(key,item);
          if (run(z,depth+1)) {
            if (op==='find') return item;
            results.push(item);
          }
        }
      } finally { if (had) vars.set(key,old); else vars.delete(key); }
      return op==='find'?null:op==='count'?results.length:results;
    }
    const b=y===undefined?undefined:run(y,depth+1);
    const safe=(n:number)=>Number.isFinite(n)?n:0;
    const bounded=(s:string)=>Buffer.byteLength(s)>512?invalid('结果文本超过 512 字节'):s;
    switch (op) {
      case '!': return !a;
      case 'neg': return -a;
      case '+': return typeof a==='string'||typeof b==='string'?bounded(String(a??'')+String(b??'')):safe(a+b);
      case '-': return safe(a-b);
      case '*': return safe(a*b);
      case '/': return safe(a/b);
      case '%': return safe(a%b);
      case '==': return a===b;
      case '!=': return a!==b;
      case '<': return a<b;
      case '<=': return a<=b;
      case '>': return a>b;
      case '>=': return a>=b;
      case 'lower': return bounded((a??'').toLowerCase());
      case 'trim': return (a??'').trim();
      case 'len': return a?.length??0;
      case 'contains': return (a??'').includes(b??'');
      case 'min': return Math.min(a,b);
      case 'max': return Math.max(a,b);
      case 'round': return Math.round(a);
      case 'floor': return Math.floor(a);
      case 'clamp': return Math.max(b,Math.min(a,run(z,depth+1)));
      default: invalid('非法表达式');
    }
  }
  return run;
}

export function expandWidgets(screen:Screen,state:Record<string,unknown>) {
  const template=screen.reactive!;
  const env=new Map(Object.entries({...template.refs,...state}));
  const run=evaluator(env);
  for (const [key,ir] of Object.entries(template.computed)) env.set(key,run(ir));
  const widgets=new Map(screen.widgets.map(w=>[w.id,w]));
  const out:(Omit<Widget,'enabled'>&{enabled?:boolean})[]=[];
  let budget=1024,models=0;
  function expand(nodes:Binding[],parent:Partial<Binding>,dx:number,dy:number,suffix:string) {
    const {direction,gap=0,gridCols=1}=parent;
    let cursor=0,row=0,index=0,rowHeight=0,firstX=-1,firstY=-1;
    for (const n of nodes) {
      const w=widgets.get(n.id);
      const x=w?.x??n.x!,y=w?.y??n.y!,width=w?.width??n.width!,height=w?.height??n.height!;
      if (n.flow && firstX<0) { firstX=x; firstY=y; }
      const list=n.listExpr===undefined?[null]:run(n.listExpr);
      if (!Array.isArray(list)||list.length>256) invalid('需要 256 项以内的列表');
      const keys=new Set<string>();
      let visible=0;
      for (const item of list) {
        if (--budget<0) invalid('模板展开超过 1024 项');
        let tail=suffix;
        if (n.itemVar) {
          env.set(n.itemVar,item);
          const key=String(run(n.keyExpr!));
          if (keys.has(key)) invalid('列表主键重复 '+key);
          keys.add(key);
          tail+=':'+key.length+':'+key;
        }
        if (n.visibleExpr!==undefined && !run(n.visibleExpr)) continue;
        let left=x+dx,top=y+dy;
        if (n.flow) {
          if (direction==='row') { left=firstX+dx+cursor; cursor+=width+gap; }
          else if (direction==='grid') {
            left=firstX+dx+cursor; top=firstY+dy+row;
            cursor+=(parent.columns?.[index%gridCols]??width)+gap; rowHeight=Math.max(rowHeight,height);
            if (++index%gridCols===0) { cursor=0; row+=rowHeight+gap; rowHeight=0; }
          } else { top=firstY+dy+cursor; cursor+=height+gap; }
        } else top+=visible*(height+gap);
        visible++;
        if (n.showExpr!==undefined && !run(n.showExpr)) continue;
        if (w) {
          if (w.kind==='MODEL_VIEW' && ++models>8) invalid('最多 8 个模型');
          const active=n.active!==undefined && run(n.active)?w.style?.activeStyle:undefined;
          const style=active&&w.style?{...w.style,bgArgb:active.bgArgb??w.style.bgArgb,bgGradientEndArgb:active.bgArgb??w.style.bgGradientEndArgb,
            borderArgb:active.borderArgb??w.style.borderArgb}:w.style;
          const value=n.refName?String(env.get(n.refName)):w.value;
          if (n.refName && (Buffer.byteLength(value!)>256 || [...value!].length>w.maxLength!)) invalid('输入内容过长');
          out.push({...w,id:w.id+tail,x:left,y:top,style,value,color:active?.textColorArgb??w.color,
            enabled:w.kind==='BUTTON'?(n.enabled===undefined||!!run(n.enabled)):undefined,
            text:n.text===undefined?w.text:String(run(n.text)??''),
            modelId:n.modelId===undefined?w.modelId:run(n.modelId),
            textureId:n.textureId!==undefined && w.kind==='RING'?run(n.textureId):w.textureId,
            textureAssetId:n.textureId===undefined || w.kind==='RING'?w.textureAssetId:run(n.textureId),
            progress:n.progress===undefined?w.progress:Math.max(0,Math.min(1,run(n.progress)))});
        }
        const scroll=w?.kind==='SCROLL';
        if (n.children) expand(n.children,n,scroll?0:left-x,scroll?0:top-y,tail);
      }
      if (n.itemVar) env.delete(n.itemVar);
    }
  }
  expand(template.nodes,{},0,0,'');
  for (const w of out) if (w.kind==='SCROLL') w.contentHeight=Math.max(w.height,...out.filter(c=>c.scrollParentId===w.id).map(c=>c.y+c.height));
  return out;
}
