import type { DiagnosticBag } from './source.ts';
import { fail } from './source.ts';
import { resolveStyle, tracks } from './style.ts';
import type { Declarations } from './style.ts';
import type { View } from './template.ts';

const px = (s:Declarations,k:string) => parseInt(s.get(k)?.value ?? '0');
export function edges(s:Declarations,k:string) {
  const [t,r=t,b=t,l=r] = (s.get(k)?.value ?? '0').split(/\s+/).map(n=>parseInt(n));
  return {t,r,b,l};
}
function split(total:number, parts:number, at:number) {
  return Math.round(total*(at+1)/parts)-Math.round(total*at/parts);
}

export function constrain(css:Declarations,key:'width'|'height',size:number) {
  const min=px(css,'min-'+key),max=css.has('max-'+key)?px(css,'max-'+key):4096;
  if (min>max) fail(css.get('min-'+key)!.loc,'UI_SIZE','最小尺寸超过最大尺寸');
  return Math.max(min,Math.min(max,size));
}

export function children(view:View,css:Declarations,width:number,height:number,bag?:DiagnosticBag) {
  const padding = edges(css,'padding');
  const inner = width-padding.l-padding.r, tall = height-padding.t-padding.b;
  const gap = px(css,'gap');
  const style = (k:string)=>css.get(k)?.value;
  const grid = style('display')==='grid', flex = style('display')==='flex';
  const row = style('flex-direction')!=='column';
  const cols = tracks(style('grid-template-columns') ?? '1fr');
  const free = inner-gap*(cols.length-1)-cols.reduce((n,c)=>n+(c==='1fr'?0:parseInt(c)),0);
  if (inner<0 || tall<0 || grid && free<0) fail(view.loc,'UI_BOUNDS','布局超出 '+view.attrs.id,'检查 padding、列宽与 gap');
  const fractions = cols.filter(c=>c==='1fr').length;
  let fraction = 0, index = 0;
  const sizes = cols.map(c=>c==='1fr'?split(free,fractions,fraction++):parseInt(c));
  if (grid && view.binding) view.binding.columns=sizes;
  const widthLimit = width-padding.r, heightLimit = height-padding.b;
  const items = view.children.flatMap(child=>{
    const s = bag?bag.recover(()=>resolveStyle(child.style,css)):resolveStyle(child.style,css);
    if (!s) return [];
    const flow = (grid || flex) && s.get('position')?.value!=='absolute';
    const col = grid && flow ? index++%cols.length : -1;
    const m = edges(s,'margin');
    const base = col<0 ? inner : sizes[col];
    const fallback = child.tag==='ItemSlot'?18:0;
    const w = s.get('width')?.value;
    const width = w ? w.endsWith('%') ? Math.round(base*parseFloat(w)/100) : parseInt(w) :
      fallback || (col>=0 || flow && !row && style('align-items')==='stretch' ? base-m.l-m.r : 0);
    const height = s.has('height') ? s.get('height')!.value.endsWith('%')?Math.round(tall*parseFloat(s.get('height')!.value)/100):px(s,'height') : fallback || (flow && flex && row && style('align-items')==='stretch' ? tall-m.t-m.b : 0);
    const grow = Number(s.get('flex-grow')?.value ?? 0);
    return {child,s,flow,col,m,width:constrain(s,'width',width),height:constrain(s,'height',height),grow,limitX:widthLimit,limitY:heightLimit,dx:padding.l+m.l+px(s,'left'),dy:padding.t+m.t+px(s,'top')};
  });
  const flow = items.filter(i=>i.flow);
  const align = (space:number,mode?:string) => mode==='center'? Math.round(space/2) : mode?.endsWith('end')?space:0;
  if (grid) {
    let y = 0;
    for (let i=0;i<flow.length;i+=cols.length) {
      const group = flow.slice(i,i+cols.length);
      const h = Math.max(...group.map(c=>c.height+c.m.t+c.m.b));
      for (const c of group) {
        c.dx += sizes.slice(0,c.col).reduce((a,b)=>a+b+gap,0);
        c.dy += y+align(h-c.height-c.m.t-c.m.b,style('align-items'));
        c.limitX=c.dx+sizes[c.col]-c.m.l-px(c.s,'left');
      }
      y += h+gap;
    }
  }
  if (flex) {
    const size = (c:typeof items[number])=>row?c.width+c.m.l+c.m.r:c.height+c.m.t+c.m.b;
    const space = (row?inner:tall)-flow.reduce((sum,c)=>sum+size(c),0)-gap*(flow.length-1);
    const grow = flow.reduce((sum,c)=>sum+c.grow,0);
    const spare = grow ? 0 : Math.max(0,space);
    const justify = style('justify-content');
    let cursor = 0, weight = 0;
    flow.forEach((c,i)=>{
      if (c.grow && space>0) {
        const add = Math.round(space*(weight+c.grow)/grow)-Math.round(space*weight/grow);
        weight += c.grow;
        if (row) c.width=constrain(c.s,'width',c.width+add); else c.height=constrain(c.s,'height',c.height+add);
      }
      const extra = justify==='space-between' ? i/Math.max(1,flow.length-1)*spare :
        justify==='space-evenly' ? (i+1)/(flow.length+1)*spare :
        justify==='space-around' ? (i+.5)/flow.length*spare : align(spare,justify);
      const cross = align(row ? tall-c.height-c.m.t-c.m.b : inner-c.width-c.m.l-c.m.r,style('align-items'));
      c.dx += row ? cursor+Math.round(extra) : cross;
      c.dy += row ? cross : cursor+Math.round(extra);
      cursor += size(c)+gap;
    });
  }
  return items;
}
