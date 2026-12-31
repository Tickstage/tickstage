import type { Screen } from './screen-contract.ts';
import type { bindScreen } from '../content-preview.ts';

type Bound=ReturnType<typeof bindScreen>;
export type Viewport={width:number;height:number;guiScale?:number};

export function placement(screen:Screen|Bound,viewport:Viewport) {
  const guiScale=viewport.guiScale??3;
  const gw=Math.ceil(viewport.width/guiScale),gh=Math.ceil(viewport.height/guiScale);
  const root=screen.reactive?.nodes.find(n=>n.safeArea!==undefined);
  if (root) {
    const margin=Math.min(root.safeArea!,Math.floor((Math.min(gw,gh)-1)/2));
    const scale=Math.fround(Math.min(1,(gw-2*margin)/screen.width,(gh-2*margin)/screen.height));
    const dx=gw-Math.round(Math.fround(screen.width*scale)),dy=gh-Math.round(Math.fround(screen.height*scale));
    const anchor=root.anchor!;
    const clamp=(v:number,max:number)=>Math.max(margin,Math.min(max-margin,v));
    const x=clamp((anchor.endsWith('left')?0:anchor.endsWith('right')?dx:Math.floor(dx/2))+(screen.offsetX??0),dx);
    const y=clamp((anchor.startsWith('top')?0:anchor.startsWith('bottom')?dy:Math.floor(dy/2))+(screen.offsetY??0),dy);
    return {x,y,scale,guiScale};
  }
  const margin=Math.min(screen.anchor || screen.matchRarity?4:8,Math.floor((Math.min(gw,gh)-1)/2));
  const scale=Math.min(1,(gw-2*margin)/screen.width,(gh-2*margin)/screen.height);
  const dx=gw-screen.width*scale,dy=gh-screen.height*scale;
  const clamp=(p:number,max:number)=>Math.max(margin,Math.min(max-margin,Math.round(p)));
  const x=screen.anchor?clamp((screen.anchor.endsWith('left')?0:screen.anchor.endsWith('right')?dx:dx/2)+(screen.offsetX??0),dx):
    screen.inventory?gw/2+(Math.trunc((gw-screen.width)/2)-gw/2)*scale:Math.round(dx/2);
  const y=screen.anchor?clamp((screen.anchor.startsWith('top')?0:dy)+(screen.offsetY??0),dy):
    screen.inventory?gh/2+(Math.trunc((gh-screen.height)/2)-gh/2)*scale:Math.round(dy/2);
  if (screen.host?.kind==='TOAST') return {x:clamp(dx-10,dx),y:10,scale,guiScale};
  if (screen.host?.kind==='OVERLAY') return {x,y:clamp(screen.host.timingId?gh*.683-screen.height/2:dy-48,dy),scale,guiScale};
  return {x,y,scale,guiScale};
}

export function contains(x:number,y:number,w:number,h:number,skewX:number,skewY:number,scale=1) {
  const px=(x-w/2)/scale,py=(y-h/2)/scale,det=1-skewX*skewY;
  const a=(px-skewX*py)/det+w/2,b=(py-skewY*px)/det+h/2;
  return a>=0 && a<w && b>=0 && b<h;
}

export function previewBounds(screen:Bound,viewport:Viewport) {
  const {x,y,scale}=placement(screen,viewport);
  const widgets=new Map(screen.widgets.map(w=>[w.id,w]));
  const bounds=(left:number,top:number,w:number,h:number)=>{
    const l=Math.floor(x+left*scale),t=Math.floor(y+top*scale);
    return [l,t,Math.floor(x+(left+w)*scale)-l,Math.floor(y+(top+h)*scale)-t];
  };
  return Object.fromEntries([
    ...screen.widgets.map(w=>{
      const parent=widgets.get(w.scrollParentId??'');
      return [w.id,bounds(w.x+(parent?.x??0),w.y+(parent?.y??0),w.width,w.height)];
    }),
    ...screen.slots.map(s=>[s.id,bounds(s.x,s.y,16,16)]),
  ]);
}

export function textLines(value:string,width:number,height:number,overflow='CLIP') {
  const lines:string[]=[];
  const advance=(c:string)=>/[^\x00-\xff]/u.test(c)?9:"!.,:;i|'".includes(c)?2:' lI[]'.includes(c)?4:6;
  const take=(s:string,limit:number)=>{
    let line='',used=0;
    for (const c of s) {
      used+=advance(c);
      if (used>limit) break;
      line+=c;
    }
    return line;
  };
  if (overflow!=='WRAP') {
    const fit=take(value,width);
    if (overflow==='ELLIPSIS' && fit!==value && width>=9) return [take(value,width-9)+'…'];
    return [fit];
  }
  const max=Math.max(1,Math.floor(height/9));
  for (let rest=value;rest && lines.length<max;) {
    let line=take(rest.split('\n',1)[0],width);
    if (!line && !rest.startsWith('\n')) break;
    if (line.length<rest.length && /[a-z0-9]$/i.test(line) && /[a-z0-9]/i.test(rest[line.length]) && line.lastIndexOf(' ')>0)
      line=line.slice(0,line.lastIndexOf(' '));
    lines.push(line);
    rest=rest.slice(line.length).replace(/^ *(?:\n)?/,'');
  }
  return lines;
}

function cuts(size:number,start:number,end:number,min:number) {
  if (start+end>size-min) {
    start=Math.round((size-min)*start/(start+end));
    end=size-min-start;
  }
  return [0,start,size-end,size];
}

export function patches(width:number,height:number,sw:number,sh:number,slice=[0,0,0,0],repeat=false) {
  const [top,right,bottom,left]=slice;
  const u=cuts(sw,left,right,1),v=cuts(sh,top,bottom,1);
  const x=cuts(width,u[1],sw-u[2],0),y=cuts(height,v[1],sh-v[2],0);
  const tw=u[2]-u[1],th=v[2]-v[1];
  const tile=repeat && (2+Math.ceil((x[2]-x[1])/tw))*(2+Math.ceil((y[2]-y[1])/th))<=4096;
  const cells=[];
  for (let j=0;j<3;j++) for (let i=0;i<3;i++) {
    const w=x[i+1]-x[i],h=y[j+1]-y[j];
    if (w && h) cells.push({x:x[i],y:y[j],w,h,u:u[i],v:v[j],sw:u[i+1]-u[i],sh:v[j+1]-v[j],
      tw:tile && i===1?tw:w,th:tile && j===1?th:h});
  }
  return cells;
}
