import { visualValue } from './dynamic-style.ts';
import type { Expr, Shape } from './expr.ts';
import type { Binding } from './reactive-contract.ts';
import type { Screen, Widget } from './screen-contract.ts';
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

/** Optional preview host. No state is shared by separate previews or component definitions. */
export class PreviewSession {
  locals=new Map<string,unknown>();
  actions=new Map<string,{address:string;value:unknown}>();
  click(id:string) {
    const action=this.actions.get(id);
    if (!action) return false;
    this.locals.set(action.address,action.value);
    this.actions.clear();
    return true;
  }
  close() { this.locals.clear(); this.actions.clear(); }
}

export function expandWidgets(screen:Screen,state:Record<string,unknown>,session?:PreviewSession,offsets:Record<string,number>={}) {
  const addresses=new Map<string,string>();
  const next=new PreviewSession();
  session?.actions.clear();
  const template=screen.reactive!;
  const env=new Map(Object.entries({...template.refs,...state}));
  const run=evaluator(env);
  for (const [key,ir] of Object.entries(template.computed)) env.set(key,run(ir));
  const visual=(field:string,ir:Expr)=>visualValue(field,run(ir))??invalid('非法视觉值 '+field);
  const widgets=new Map(screen.widgets.map(w=>[w.id,w]));
  const out:(Omit<Widget,'enabled'>&{enabled?:boolean})[]=[];
  const extents=new Map<string,number>();
  let budget=1024,models=0,instances=0,locals=0;
  function expand(nodes:Binding[],parent:Partial<Binding>,dx:number,dy:number,suffix:string,hidden=false) {
    const {direction,gap=0,gridCols=1}=parent;
    let cursor=0,row=0,index=0,rowHeight=0,firstX=-1,firstY=-1;
    for (const n of nodes) {
      const w=widgets.get(n.id);
      const x=w?.x??n.x!,y=w?.y??n.y!,width=w?.width??n.width!,height=w?.height??n.height!;
      if (n.flow && firstX<0) { firstX=x; firstY=y; }
      const list=n.listExpr===undefined?[null]:run(n.listExpr);
      if (!Array.isArray(list)||list.length>256) invalid('需要 256 项以内的列表');
      const keys=new Set<string>();
      const stride=parent.rowHeight??0, extra=parent.overscan??2;
      const viewport=stride?widgets.get(parent.id!)!.height:0;
      const extent=stride*list.length;
      const offset=Math.max(0,Math.min(extent-viewport,Math.floor(offsets[parent.id!]??0)));
      if(stride) extents.set(parent.id!,extent);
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
        for (const name of n.locals??[]) {
          const address=name+tail;
          addresses.set(name,address);
          env.set(name,session?.locals.get(address)??template.refs[name]);
        }
        const leave=()=>{
          for (const name of n.locals??[]) {
            env.set(name,template.refs[name]);
            addresses.delete(name);
          }
        };
        if (n.visibleExpr!==undefined && !run(n.visibleExpr)) { leave(); continue; }
        for (const name of n.locals??[]) next.locals.set(addresses.get(name)!,env.get(name));
        if (n.locals && (++instances>256 || (locals+=n.locals.length)>1024)) invalid('局部状态超过预算');
        if(stride && (visible<Math.floor(offset/stride)-extra || visible>=Math.ceil((offset+viewport)/stride)+extra)) {
          visible++; leave(); continue;
        }
        let left=x+dx,top=y+dy;
        const [ox,oy,ix,iy,advanceW,advanceH]=n.flowBox??[firstX,firstY,0,0,width,height];
        if (stride) top=visible*stride;
        else if (n.flow) {
          if (direction==='row') { left=ox+ix+dx+cursor; cursor+=advanceW+gap; }
          else if (direction==='grid') {
            left=ox+ix+dx+cursor; top=oy+iy+dy+row;
            cursor+=(parent.columns?.[index%gridCols]??width)+gap; rowHeight=Math.max(rowHeight,advanceH);
            if (++index%gridCols===0) { cursor=0; row+=rowHeight+gap; rowHeight=0; }
          } else { top=oy+iy+dy+cursor; cursor+=advanceH+gap; }
        } else top+=visible*(height+gap);
        visible++;
        const hide=hidden || n.showExpr!==undefined && !run(n.showExpr);
        if (w && !hide) {
          if (w.kind==='MODEL_VIEW' && ++models>8) invalid('最多 8 个模型');
          const resolved=n.style?{...w.style,...Object.fromEntries(Object.entries(n.style).map(([k,ir])=>[k,visual(k,ir)]))}:w.style;
          const on=n.active!==undefined && !!run(n.active);
          const active=on?w.style?.activeStyle:undefined;
          const style=active&&resolved?{...resolved,bgArgb:active.bgArgb??resolved.bgArgb,bgGradientEndArgb:active.bgArgb??resolved.bgGradientEndArgb,
            borderArgb:active.borderArgb??resolved.borderArgb}:resolved;
          const value=n.refName?String(env.get(n.refName)):w.value;
          if (n.refName && (Buffer.byteLength(value!)>256 || [...value!].length>w.maxLength!)) invalid('输入内容过长');
          const enabled=w.kind==='BUTTON'?(n.enabled===undefined||!!run(n.enabled)):undefined;
          if (n.setRef && n.value!==undefined) {
            const value=run(n.value),address=addresses.get(n.setRef);
            if (address && enabled) next.actions.set(w.id+tail,{address,value});
          }
          out.push({...w,...(w.style?.toggle?{on}:{}),id:w.id+tail,x:left,y:top,style,value,color:active?.textColorArgb??(n.color===undefined?w.color:visual('color',n.color) as string),
            enabled,
            text:n.text===undefined?w.text:String(run(n.text)??''),
            modelId:n.modelId===undefined?w.modelId:run(n.modelId),
            textureId:n.textureId!==undefined && w.kind==='RING'?run(n.textureId):w.textureId,
            textureAssetId:n.textureId===undefined || w.kind==='RING'?w.textureAssetId:run(n.textureId),
            progress:n.progress===undefined?w.progress:Math.max(0,Math.min(1,run(n.progress)))});
        }
        const scroll=w?.kind==='SCROLL';
        if (n.children) expand(n.children,n,scroll?0:left-x,scroll?0:top-y,tail,hide);
        leave();
      }
      if (n.itemVar) env.delete(n.itemVar);
    }
  }
  expand(template.nodes,{},0,0,'');
  for (const w of out) if (w.kind==='SCROLL') w.contentHeight=Math.max(w.height,extents.get(w.id)??0,...out.filter(c=>c.scrollParentId===w.id).map(c=>c.y+c.height));
  const hits:{x:number;y:number;right:number;bottom:number;parent?:string}[]=[];
  for (const slot of screen.slots??[]) hits.push({x:slot.x,y:slot.y,right:slot.x+18,bottom:slot.y+18});
  for (const w of out) if (['BUTTON','INPUT','SCROLL'].includes(w.kind)) {
    const px=Math.ceil(Math.abs(w.style?.skewX??0)*w.height/2),py=Math.ceil(Math.abs(w.style?.skewY??0)*w.width/2);
    const box={x:w.x-px,y:w.y-py,right:w.x+w.width+px,bottom:w.y+w.height+py,parent:w.scrollParentId};
    if (hits.some(b=>b.parent===box.parent && b.x<box.right && box.x<b.right && b.y<box.bottom && box.y<b.bottom)) invalid('重排后交互区域重叠');
    hits.push(box);
  }
  if (session) { session.locals=next.locals; session.actions=next.actions; }
  return out;
}
