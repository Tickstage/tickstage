import type { Typed, Expr } from './expr.ts';
import type { View } from './template.ts';
import { resolveStyle, visual, type Declarations } from './style.ts';
import { fail } from './source.ts';

export const dynamicFields={
  fontWeight:'fontWeight',opacity:'opacity',background:'bgArgb',borderColor:'borderArgb',glowRadius:'glowRadius',
  backdropBlur:'backdropBlur',iridescence:'iridescence',skewX:'skewX',skewY:'skewY',color:'color',
  glowColor:'glowArgb',borderWidth:'borderWidth',borderRadius:'borderRadius',innerBorderColor:'innerBorderArgb'
};
const ranges:Record<string,[number,number]>={
  opacity:[0,1],iridescence:[0,1],glowRadius:[0,64],backdropBlur:[0,32],skewX:[-.8,.8],skewY:[-.8,.8],
  borderRadius:[0,256],borderWidth:[0,32]
};
export function visualValue(field:string,value:unknown) {
  if (field==='bold' && typeof value==='boolean') return value;
  if (field==='fontWeight') return value==='normal'?400:value==='bold'?700:
    typeof value==='number' && value>=100 && value<=900 && value%100===0?value:undefined;
  if (field==='color' || field.endsWith('Argb')) {
    if (typeof value==='string' && /^#[\da-f]{6}(?:[\da-f]{2})?$/i.test(value)) return value;
    if (typeof value==='number' && Number.isInteger(value) && value>=-2147483648 && value<=4294967295)
      return '#'+(value>>>0).toString(16).padStart(8,'0');
  } else if (Object.hasOwn(ranges,field)) {
    const [lo,hi]=ranges[field];
    if (typeof value==='number' && value>=lo && value<=hi && (!field.startsWith('border') || Number.isInteger(value))) return value;
  }
  return undefined;
}
const cssKeys=new Map(Object.keys(dynamicFields).map(k=>[k.replace(/[A-Z]/g,c=>'-'+c.toLowerCase()),k]));
cssKeys.set('backdrop-filter','backdropBlur');
export function bindVisual(v:View,css:Declarations) {
  if (!v.dynamic) return;
  const {loc,binding:n}=v;
  if (!n || v.tag==='div') fail(loc,'UI_STYLE','动态样式需要可绘制控件');
  const base:Record<string,unknown>=visual(css);
  base.color=css.get('color')?.value??'#FFFFFF';
  base.bgArgb??=['Button','Panel','Screen'].includes(v.tag)&&!base.bgTexture?'#1B273D':
    ['TextInput','ProgressBar','ScrollList'].includes(v.tag)?'#080D19':'#00000000';
  base.borderArgb??='#445570';
  const out:Record<string,Expr>=Object.create(null);
  function put(key:string,value:Typed,condition?:Expr) {
    if (!Object.hasOwn(dynamicFields,key)) fail(loc,'UI_STYLE','不支持动态属性 '+key);
    const field=dynamicFields[key as keyof typeof dynamicFields];
    const color=field.endsWith('Argb')||field==='color';
    if (value.type!=='number' && !((color || field==='fontWeight') && value.type==='string')) fail(loc,'UI_STYLE','动态属性类型错误 '+key);
    if (!Array.isArray(value.ir) && visualValue(field,value.ir)===undefined) fail(loc,'UI_STYLE','视觉值越界 '+key);
    if (field.startsWith('skew') && (v.children.length || ['Screen','TextInput','ScrollList','Hud'].includes(v.tag)))
      fail(loc,'CSS_TRANSFORM','剪切仅支持独立叶控件');
    if (field==='fontWeight' && value.type==='string') {
      const ir=Array.isArray(value.ir)?['?:',['==',value.ir,'bold'],700,['?:',['==',value.ir,'normal'],400,0]] as Expr:visualValue(field,value.ir) as number;
      value={ir,type:'number'};
    }
    out[field]=condition===undefined?value.ir:['?:',condition,value.ir,out[field]??base[field]??(color?'#00000000':field==='opacity'?1:field==='fontWeight'?400:0)] as Expr;
  }
  for (const [name,condition] of v.dynamic.classes) {
    const rules=v.sheet.filter(r=>r.selector==='.'+name);
    if (!rules.length || condition.type!=='boolean') fail(loc,'UI_STYLE','类名不存在或条件非布尔值 '+name);
    for (const rule of rules) {
      const decl=resolveStyle(rule.declarations,css);
      const style=visual(decl);
      for (const k of rule.declarations.keys()) {
        const key=cssKeys.get(k);
        if (!key || rule.state || k==='background' && style.bgGradientEndArgb) fail(loc,'UI_STYLE','动态类仅支持白名单视觉属性 '+k);
        const ir=k==='color'?decl.get(k)!.value:style[dynamicFields[key as keyof typeof dynamicFields] as keyof typeof style] as Expr;
        put(key,{ir,type:typeof ir==='string'?'string':'number'},condition.ir);
      }
    }
  }
  for (const [key,value] of v.dynamic.style) put(key,value);
  if ('fontWeight' in out) out.bold=['>=',out.fontWeight,600];
  function checkDepth(ir:Expr,depth=0) {
    if (depth>24) fail(loc,'CONTENT_LIMIT','动态样式表达式深度超过 24');
    if (Array.isArray(ir)) for (const child of ir.slice(1)) checkDepth(child,depth+1);
  }
  for (const value of Object.values(out)) checkDepth(value);
  if ('color' in out) { n.color=out.color; delete out.color; }
  if (Object.keys(out).length) n.style=out;
}
