import postcss from 'postcss';
import { at, fail, DiagnosticBag } from './source.ts';
import type { Source, Where } from './source.ts';

export const CSS_PROPERTIES = ['min-width','max-width','min-height','max-height','backdrop-filter','border-gradient','hairline-width','inner-border-color',
  'glow-color','glow-radius','iridescence','font-size','font-family','letter-spacing','font-weight','left','top','width','height','color','position','display','flex-direction','gap',
  'justify-content','align-items','padding','margin','flex-grow','grid-template-columns','background-image','background','background-color',
  'border-gradient-end','corner-color','corner-size','text-shadow','shadow-color','shadow-offset-x','shadow-offset-y','shadow-spread',
  'hover-sound','click-sound','border-image-slice','background-repeat','text-overflow','white-space','border','border-width','border-color','border-radius','opacity','text-align','transform','transition','animation'];
export const ANIMATIONS = ['fade-in','slide-up','scale-in','pulse'];
type Value = { value: string; loc: Where };
export type Declarations = Map<string, Value>;
type Rule = { selector: string; rank: number; declarations: Declarations; state: string };
export type Stylesheet = Rule[];
const color = /^#[a-f\d]{6}(?:[a-f\d]{2})?$/i;
const length = (v:string, max=4096) => /^(0|\d+px)$/.test(v) && parseInt(v) <= max;
const url = /^url\(\s*(["']?)((?:[\w-][\w.-]*\/){0,7}[\w-][\w.-]*)\1\s*\)$/;
export function textureId(v:string) {
  const id=url.exec(v)?.[2];
  return id && id.length<=256 && !id.includes('..') ? id : undefined;
}
function gradient(value:string) {
  const match=/^linear-gradient\(([^()]*)\)$/i.exec(value);
  if (!match) return;
  const parts=match[1].split(',').map(p=>p.trim());
  let angle=180;
  if (/^to bottom$/i.test(parts[0])) parts.shift();
  else if (/^[+-]?\d*\.?\d+deg$/i.test(parts[0])) angle=parseFloat(parts.shift()!);
  if (Math.abs(angle)>360 || ![2,3].includes(parts.length) || !parts.every(c=>color.test(c))) return;
  // GLSL uses (cos, sin) in y-down GUI space. CSS zero points up.
  return {angle:((angle+270)%360+360)%360,start:parts[0],mid:parts.length===3?parts[1]:undefined,end:parts.at(-1)};
}
const scale = /^scale\((\d*\.?\d+)\)$/;
function transform(value:string) {
  let factor:number|undefined, skewX:number|undefined, skewY:number|undefined;
  for (const part of value.split(/\s+(?=[a-z]+\()/i)) {
    const size=scale.exec(part);
    if (size && factor===undefined && +size[1]>=.25 && +size[1]<=4) { factor=+size[1]; continue; }
    const m=/^skew\(\s*([+-]?\d*\.?\d+)deg(?:\s*,\s*([+-]?\d*\.?\d+)deg)?\s*\)$/.exec(part);
    if (!m || skewX!==undefined) return;
    const [x,y]=[+m[1],Number(m[2]??0)];
    if (Math.max(Math.abs(x),Math.abs(y))>Math.atan(.8)*180/Math.PI) return;
    skewX=Math.tan(x*Math.PI/180);
    skewY=Math.tan(y*Math.PI/180);
  }
  return {factor,skewX,skewY};
}
export function baseScale(css:Declarations) {
  return transform(css.get('transform')?.value??'')?.factor??1;
}
const font=(s:string)=>s.replace(/^(["'])(.*)\1$/,'$2');
const pxRange=(s:string,min:number,max:number)=>/^(?:0|-?\d*\.?\d+px)$/.test(s) && parseFloat(s)>=min && parseFloat(s)<=max;
const choices: Record<string,string[]> = {
  'background-repeat':['repeat','stretch'],'text-overflow':['ellipsis','clip'],'white-space':['normal','nowrap'],
  display:['flex','grid'], 'flex-direction':['row','column'], position:['absolute','relative'],
  'justify-content':['start','end','flex-start','flex-end','center','space-between','space-evenly','space-around'],
  'align-items':['start','end','flex-start','flex-end','center','stretch'], 'text-align':['left','center','right'],
};
export function tracks(value:string) {
  const repeat = /^repeat\((\d+),\s*(1fr|\d+px)\)$/.exec(value);
  return repeat ? +repeat[1] <= 64 ? Array<string>(+repeat[1]).fill(repeat[2]) : [] : value.split(/\s+/);
}
function duration(value:string) {
  const m = /(?:^|\s)(\d*\.?\d+)(ms|s)(?:\s|$)/.exec(value);
  return m ? Math.round(+m[1]*(m[2] === 's' ? 1000 : 1)) : -1;
}
function soundId(value:string) {
  const id=value.replace(/^(['"])(.*)\1$/,'$2');
  return id.length<=256 && !id.includes('..') && /^(?:[\w.-]+:)?[\w.-]+(?:\/[\w.-]+)*$/.test(id)?id:undefined;
}
function valid(key:string,v:string):boolean {
  if (Object.hasOwn(choices,key)) return choices[key].includes(v);
  switch (key) {
    case 'height': case 'width': return length(v) || /^\d*\.?\d+%$/.test(v) && parseFloat(v) <= 100;
    case 'padding': case 'margin': return v.split(/\s+/).length <= 4 && v.split(/\s+/).every(s=>length(s));
    case 'flex-grow': return /^\d*\.?\d+$/.test(v) && +v <= 4096;
    case 'grid-template-columns': {
      const cols = tracks(v);
      return cols.length > 0 && cols.length <= 64 && cols.every(s=>s === '1fr' || length(s) && parseInt(s)>0);
    }
    case 'color': return /^#[a-f\d]{6}$/i.test(v);
    case 'text-shadow': {
      const [x,y,blur,ink,...rest]=v.split(/\s+/);
      return !rest.length && !!ink && color.test(ink) && length(blur,4) && [x,y].every(n=>length(n.replace(/^-/,''),16));
    }
    case 'corner-size': case 'shadow-spread': return length(v,16);
    case 'shadow-offset-x': case 'shadow-offset-y': return length(v.replace(/^-/,''),16);
    case 'hover-sound': case 'click-sound':
      return !!soundId(v);
    case 'border-gradient-end': case 'corner-color': case 'shadow-color':
    case 'border-color': case 'background-color': return color.test(v);
    case 'border-image-slice': return /^(?:\d+|\d+(?:\s+\d+){3})$/.test(v) && v.split(/\s+/).every(n=>+n<=4096);
    case 'background-image': return !!textureId(v);
    case 'background': return v==='transparent' || color.test(v) || !!gradient(v);
    case 'border-width': return length(v,32);
    case 'border-radius': return length(v,256);
    case 'border': {
      const [w,style,c,...extra] = v.split(/\s+/);
      return length(w,32) && style === 'solid' && color.test(c) && !extra.length;
    }
    case 'transform': return !!transform(v);
    case 'border-gradient': return !!gradient(v);
    case 'backdrop-filter': return pxRange(/^blur\(([^()]*)\)$/.exec(v)?.[1]??'',0,32);
    case 'hairline-width': return pxRange(v,0,32);
    case 'inner-border-color': case 'glow-color': return color.test(v);
    case 'glow-radius': return pxRange(v,0,64);
    case 'iridescence': return /^\d*\.?\d+$/.test(v) && +v<=1;
    case 'font-size': return pxRange(v,0,256) && parseFloat(v)>0;
    case 'letter-spacing': return pxRange(v,-8,64);
    case 'font-weight': return /^(normal|bold|[1-9]00)$/.test(v);
    case 'font-family': return font(v).length<=256 && !font(v).includes('..') &&
      /^(?:[a-z0-9_.-]+:)?[a-z0-9_.-]+(?:\/[a-z0-9_.-]+)*$/.test(font(v));
    case 'opacity': return /^\d*\.?\d+$/.test(v) && +v <= 1;
    case 'transition': return /^(?:(?:all|background(?:-color)?|color|border-color|transform)\s+)?\d*\.?\d+(?:ms|s)(?:\s+ease-in-out)?$/.test(v)
      && duration(v) <= 10000;
    case 'animation': return ANIMATIONS.includes(v.split(/\s+/)[0]) && /^\S+\s+\d*\.?\d+(?:ms|s)(?:\s+ease-out)?(?:\s+(?:both|forwards|infinite))?$/.test(v)
      && duration(v)>0 && duration(v)<=60000 && (!v.endsWith('infinite') || v.startsWith('pulse '));
    default: return length(v);
  }
}
function validate(key:string,value:string,loc:Where) {
  if (/^--[\w-]+$/.test(key)) return;
  if (!CSS_PROPERTIES.includes(key)) fail(loc,'CSS_PROPERTY','未知样式属性 ' + key,CSS_PROPERTIES.join(', '));
  if (!/^var\(--[\w-]+\)$/.test(value) && !valid(key,value))
    fail(loc,'CSS_VALUE','不支持的样式值 ' + key + ': ' + value,'检查属性值、单位和范围，参见 content_schema');
}

function keyframes(rule:postcss.AtRule, src:Source) {
  const name = rule.params;
  const frames:Record<string,string[]> = {
    'fade-in':['opacity:0','opacity:1'], 'slide-up':['transform:translateY(12px)','transform:translateY(0)'],
    'scale-in':['transform:scale(0.75)','transform:scale(1)'], pulse:['transform:scale(1)','transform:scale(1.035)','transform:scale(1)']
  };
  const loc = at(src,rule.source!.start!);
  if (rule.name !== 'keyframes' || !Object.hasOwn(frames,name) || !rule.nodes)
    fail(loc,'CSS_RULE','只支持预设 @keyframes',ANIMATIONS.join(', '));
  const expected = frames[name];
  const steps = rule.nodes.filter(n=>n.type!=='comment');
  if (steps.length !== expected.length) fail(loc,'CSS_KEYFRAMES','关键帧数量不匹配',expected.join(' → '));
  steps.forEach((step,i)=>{
    const position = i===0 ? ['0%','from'] : i===steps.length-1 ? ['100%','to'] : ['50%'];
    const d = step.type==='rule' ? step.nodes.filter(n=>n.type!=='comment') : [];
    if (step.type!=='rule' || !position.includes(step.selector) || d.length!==1 || d[0].type!=='decl' || d[0].important ||
        d[0].prop+':'+d[0].value !== expected[i])
      fail(at(src,step.source!.start!),'CSS_KEYFRAMES','关键帧与预设不一致',position[0]+' { '+expected[i]+' }');
  });
}

export function parseCss(src: Source, inline = false, bag?:DiagnosticBag): Stylesheet {
  let root;
  try {
    if (inline) src = {...src,column:src.column-1};
    root = postcss.parse(inline ? '*{' + src.text + '}' : src.text, { from: undefined });
  } catch (e) {
    if (e instanceof postcss.CssSyntaxError) fail(at(src, { line: e.line ?? 1, column: e.column ?? 1 }), 'CSS_PARSE', e.reason);
    throw e;
  }
  const rules:Stylesheet = [];
  for (const rule of root.nodes) {
    if (rule.type === 'comment') continue;
    const origin = at(src,rule.source!.start!);
    if (rule.type === 'atrule' && !inline) { keyframes(rule,src); continue; }
    if (rule.type !== 'rule') fail(origin,'CSS_RULE','仅支持普通 CSS 规则与预设关键帧');
    const declarations:Declarations = new Map();
    for (const d of rule.nodes) {
      if (d.type === 'comment') continue;
      const loc = at(src,d.source!.start!);
      if (d.type !== 'decl' || d.important) fail(loc,'CSS_RULE','仅支持普通属性声明');
      if (bag) {
        if (!bag.recover(()=>{ validate(d.prop,d.value,loc); return true; })) continue;
      } else validate(d.prop,d.value,loc);
      const image=textureId(d.value);
      if (image && (d.prop==='background-image' || d.prop.startsWith('--'))) {
        const prefix=(d.prop+(d.raws.between??':')+d.value.slice(0,d.value.indexOf(image,4))).split('\n');
        loc.line+=prefix.length-1;
        loc.column=(prefix.length===1?loc.column:1)+prefix.at(-1)!.length;
      }
      if (d.prop==='border' && !d.value.startsWith('var(')) {
        const [width,,color] = d.value.split(/\s+/);
        declarations.set('border-width',{value:width,loc});
        declarations.set('border-color',{value:color,loc});
      } else declarations.set(d.prop==='background-color' ? 'background' : d.prop,{value:d.value,loc});
    }
    for (const raw of rule.selectors) {
      const m = /^([.#]?[a-zA-Z_][\w-]*|:root|\*)(?::(hover|active|disabled))?$/.exec(raw);
      if (!m) {
        const reject=()=>fail(origin,'CSS_SELECTOR','不支持的选择器 '+raw,'使用标签、.class、#id、* 或 :root');
        if (bag) bag.recover(reject); else reject();
        continue;
      }
      const [,selector,state=''] = m;
      for (const [key,d] of declarations) {
        if (state && !(key==='background-image' && state!=='active') && !(state==='disabled' ? key==='opacity' : ['background','border-color','color','transform'].includes(key)))
        {
          const reject=()=>fail(d.loc,'CSS_STATE','此状态不支持 '+key,'hover/active 支持颜色和 scale，disabled 支持 opacity，hover/disabled 支持背景贴图');
          if (bag) bag.recover(reject); else reject();
        }
      }
      rules.push({selector,state,rank:selector==='*'?0:selector[0]==='#'?3:/^[.:]/.test(selector)?2:1,declarations});
    }
  }
  return rules.sort((a,b)=>a.rank-b.rank);
}

export function select(sheet: Stylesheet, tag: string, attrs: Record<string,string>, loc: Where, root: boolean, bag?:DiagnosticBag) {
  const matches = new Set(['*',tag,...(attrs.class ?? '').split(/\s+/).map(c=>'.'+c)]);
  if (attrs.id) matches.add('#'+attrs.id);
  if (root) matches.add(':root');
  const style:Declarations = new Map();
  for (const rule of sheet) if (matches.has(rule.selector))
    for (const [key,decl] of rule.declarations) style.set(rule.state ? rule.state+':'+key : key,decl);
  if (attrs.style) for (const rule of parseCss({...loc,text:attrs.style},true,bag))
    for (const [key,decl] of rule.declarations) style.set(key,decl);
  return style;
}

export function resolveStyle(decls:Declarations,parent?:Declarations) {
  const resolved:Declarations = new Map();
  for (const [key,decl] of parent ?? []) if (key.startsWith('--') || key==='color') resolved.set(key,decl);
  for (const [key,decl] of decls) resolved.set(key,decl);
  for (const [key,decl] of resolved) {
    if (key.startsWith('--')) continue;
    let target = decl;
    const seen = new Set<string>();
    while (target.value.startsWith('var(')) {
      const name = /^var\((--[\w-]+)\)$/.exec(target.value)?.[1];
      if (!name || !resolved.has(name) || seen.has(name)) fail(target.loc,'CSS_VARIABLE','变量未定义或循环引用：'+target.value);
      seen.add(name);
      target = resolved.get(name)!;
    }
    validate(key.split(':').at(-1)!,target.value,target.loc);
    if (key.includes(':') && (gradient(target.value) || key.endsWith(':transform') && !scale.test(target.value)))
      fail(target.loc,'CSS_STATE','状态背景只支持纯色，状态变换只支持 scale');
    if (key==='border') {
      const [width,,color] = target.value.split(/\s+/);
      resolved.set('border-width',{...target,value:width});
      resolved.set('border-color',{...target,value:color});
    }
    resolved.set(key,target.value==='transparent'?{...target,value:'#00000000'}:target);
  }
  return resolved;
}

export function visual(css:Declarations) {
  const v = (k:string) => css.get(k)?.value;
  const pixels=(key:string)=>v(key)===undefined?undefined:parseInt(v(key)!);
  const sound=(key:string)=>v(key)==='none'?undefined:soundId(v(key)??'');
  const background = v('background');
  const image=(key:string)=>textureId(v(key+'background-image')??'');
  const colors = gradient(background ?? '');
  const edge=gradient(v('border-gradient')??'');
  if (edge && colors && edge.angle!==colors.angle) fail(css.get('border-gradient')!.loc,'CSS_VALUE','背景和边框渐变须共用角度');
  const affine=transform(v('transform')??'');
  const decimal=(key:string)=>v(key)===undefined?undefined:parseFloat(v(key)!);
  const animation = v('animation');
  const state = (name:string) => {
    const bgArgb = v(name+':background'), borderArgb = v(name+':border-color'), textColorArgb = v(name+':color');
    const transform = v(name+':transform');
    return bgArgb || borderArgb || textColorArgb || transform ?
      {bgArgb,borderArgb,textColorArgb,scale:transform ? +scale.exec(transform)![1] : 1} : undefined;
  };
  const slice=v('border-image-slice')?.split(/\s+/).map(Number);
  return {
    backdropBlur:v('backdrop-filter')?parseFloat(v('backdrop-filter')!.slice(5)):undefined,
    hairlineWidth:decimal('hairline-width'),innerBorderArgb:v('inner-border-color'),
    glowArgb:v('glow-color'),glowRadius:decimal('glow-radius'),iridescence:decimal('iridescence'),
    fontSize:decimal('font-size'),fontFamily:v('font-family')?font(v('font-family')!):undefined,
    letterSpacing:decimal('letter-spacing'),fontWeight:v('font-weight')==='normal'?400:v('font-weight')==='bold'?700:Number(v('font-weight'))||undefined,
    bold:v('font-weight')?v('font-weight')==='bold'||Number(v('font-weight'))>=600:undefined,
    skewX:affine?.skewX,skewY:affine?.skewY,gradientAngle:colors?.angle??edge?.angle,
    bgMidArgb:colors?.mid,borderMidArgb:edge?.mid,
    borderGradientEndArgb:edge?.end??v('border-gradient-end'),cornerColorArgb:v('corner-color'),cornerSize:pixels('corner-size'),
    shadowArgb:v('shadow-color'),shadowOffsetX:pixels('shadow-offset-x'),shadowOffsetY:pixels('shadow-offset-y'),
    shadowSpread:pixels('shadow-spread'),hoverSound:sound('hover-sound'),clickSound:sound('click-sound'),
    nineSlice:slice?.length===1?Array<number>(4).fill(slice[0]):slice,
    repeat:v('background-repeat')==='repeat'||undefined,
    textOverflow:v('white-space')==='normal'?'WRAP':v('text-overflow')?.toUpperCase(),
    bgTexture:image(''),hoverTexture:image('hover:'),disabledTexture:image('disabled:'),
    bgArgb:colors?.start ?? background,bgGradientEndArgb:colors?.end,borderArgb:edge?.start??v('border-color'),
    borderWidth:parseInt(v('border-width') ?? '0'),borderRadius:parseInt(v('border-radius') ?? '0'),
    opacity:Number(v('opacity') ?? 1),textAlign:v('text-align')?.toUpperCase(),hoverStyle:state('hover'),activeStyle:state('active'),
    disabledOpacity:Number(v('disabled:opacity') ?? .45),transitionMs:duration(v('transition') ?? '0ms'),
    animation:animation?.split(/\s+/)[0].toUpperCase().replace('-','_'),animDurationMs:animation ? duration(animation) : 0,
  } satisfies Visual;
}
type Interaction = {bgArgb?:string; borderArgb?:string; textColorArgb?:string; scale:number};
export interface Visual {
  toggle?:boolean;
  backdropBlur?:number; hairlineWidth?:number; innerBorderArgb?:string; glowArgb?:string; glowRadius?:number;
  iridescence?:number; fontSize?:number; fontFamily?:string; letterSpacing?:number; fontWeight?:number; bold?:boolean;
  skewX?:number; skewY?:number; gradientAngle?:number; bgMidArgb?:string; borderMidArgb?:string;
  shader?:string;
  borderGradientEndArgb?:string; cornerColorArgb?:string; cornerSize?:number;
  shadowArgb?:string; shadowOffsetX?:number; shadowOffsetY?:number; shadowSpread?:number;
  hoverSound?:string; clickSound?:string;
  nineSlice?:number[]; repeat?:boolean; textOverflow?:string;
  bgTexture?:string; hoverTexture?:string; disabledTexture?:string;
  hoverStyle?:Interaction; activeStyle?:Interaction;
  bgArgb?:string; bgGradientEndArgb?:string; borderArgb?:string; borderWidth:number; borderRadius:number;
  opacity:number; textAlign?:string; disabledOpacity:number; transitionMs:number; animation?:string; animDurationMs:number;
}

export function flowStyle(css:Declarations) {
  const value=(key:string)=>css.get(key)?.value;
  const grid=value('display')==='grid';
  return {
    direction:grid?'grid':value('display')==='flex'?value('flex-direction')??'row':undefined,
    gap:parseInt(value('gap')??'0'),
    gridCols:grid?tracks(value('grid-template-columns')??'1fr').length:undefined,
  };
}
