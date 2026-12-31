import { fail } from './source.ts';
import type { View } from './template.ts';
import type { Widget } from './screen-contract.ts';
import { baseScale, visual } from './style.ts';
import type { Declarations } from './style.ts';

export function rich(view:View,css:Declarations,w:Widget) {
  const {attrs:a,loc} = view;
  const error = (key:string):never=>fail(loc,'UI_ATTRIBUTE','无效的 '+key,'检查 content_schema、资源名及长度限制');
  const num = (key:string,min:number,max:number,fallback?:number)=>{
    const v = a[key] ?? String(fallback);
    if (!/^-?\d*\.?\d+$/.test(v) || +v<min || +v>max) error(key);
    return +v;
  };
  const asset = (key:string)=>{
    if (key in a && 'src' in a) error(key);
    const v = a[key] ?? a.src;
    if (!v || !/^[a-zA-Z0-9_./:-]{1,256}$/.test(v) || v.includes('..') || v.startsWith('/')) error(key);
    return v;
  };
  const text = (key:string)=>{
    const v = a[key] ?? '';
    if (Buffer.byteLength(v)>256 || !v.isWellFormed() || /[\x00-\x1f\x7f-\x9f]/.test(v)) error(key);
    return v;
  };
  const color = (key:string,fallback:string)=>{
    const v = a[key] ?? fallback;
    if (!/^#[a-f\d]{6}(?:[a-f\d]{2})?$/i.test(v)) error(key);
    return v;
  };
  w.style = visual(css);
  // A transparent label has no box to shade. Reuse the existing wire shadow fields.
  const shadow=css.get('text-shadow');
  if (shadow) {
    if (w.kind!=='LABEL' || w.style.bgArgb && w.style.bgArgb!=='#00000000' || w.style.shadowArgb)
      fail(shadow.loc,'CSS_VALUE','text-shadow 仅适用于无底色且无盒阴影的 Label');
    const [x,y,blur,ink]=shadow.value.split(/\s+/);
    Object.assign(w.style,{shadowArgb:ink,shadowOffsetX:parseInt(x),shadowOffsetY:parseInt(y),shadowSpread:parseInt(blur)});
  }
  if ('toggle' in a) {
    if (!['','true','false'].includes(a.toggle)) error('toggle');
    Object.assign(w.style,{toggle:a.toggle!=='false'});
  }
  if (a.shader) w.style.shader=a.shader;
  switch (w.kind) {
    case 'RING':
      const ringColor=(key:string,fallback:string)=>{
        if (key in a && key+'-argb' in a) error(key);
        return color(key in a?key:key+'-argb',fallback);
      };
      w.thickness=num('thickness',1,256,3);
      if (!Number.isInteger(w.thickness)) error('thickness');
      w.ringColorArgb=ringColor('ring-color',css.get('color')?.value??'#72EBCC');
      w.trackColorArgb=ringColor('track-color','#34425B');
      if ('src' in a || 'texture-id' in a) w.textureId=asset('texture-id');
      break;
    case 'IMAGE':
      w.textureAssetId = asset('texture-asset-id');
      if (a.src?.startsWith('clip/')) {
        const play='autoplay' in a && a.autoplay!=='false';
        const loop='loop' in a?Number(a.loop!=='false'):'auto';
        w.textureAssetId+=':'+Number(play)+':'+loop+':'+(a.audio?.slice(6)??'');
      }
      w.fit = (a.fit ?? 'contain').toUpperCase();
      if (!['CONTAIN','STRETCH','COVER'].includes(w.fit)) error('fit');
      w.tintArgb = color('tint','#FFFFFF');
      break;
    case 'INPUT':
      w.maxLength = num('max-length',1,256,256);
      w.value = text('value');
      if (!Number.isInteger(w.maxLength) || [...w.value].length>w.maxLength) error('max-length');
      w.placeholder = text('placeholder');
      w.focusedColorArgb = color('focused-color','#FFCC66');
      break;
    case 'SCROLL':
      w.contentHeight = num('content-height',w.height,65535,view.binding?w.height:undefined);
      if (!Number.isInteger(w.contentHeight)) error('content-height');
      w.scrollBarColorArgb = color('scroll-bar-color','#B49262');
      break;
    case 'MODEL_VIEW':
      w.modelId = asset('model-id');
      w.animClip = text('anim-clip');
      if (!['','true','false'].includes(a['auto-rotate'] ?? '')) error('auto-rotate');
      w.autoRotate = 'auto-rotate' in a && a['auto-rotate']!=='false';
      w.yaw = num('yaw',-360,360,0);
      w.pitch = num('pitch',-360,360,0);
      w.scale = num('scale',.01,16,1);
      break;
  }
}

// Static scale changes the leaf box around its center. ModelView.scale stays in model space.
type Box={dx:number;dy:number;width:number;height:number};
export function transformBox(view:View,css:Declarations,box:Box):Box {
  if (!css.has('transform')) return box;
  if (['ItemSlot','ScrollList','TextInput','div'].includes(view.tag) || view.children.length)
    fail(view.loc,'CSS_TRANSFORM','基础变换仅支持独立叶控件，不能变换容器、输入框或槽位');
  const factor=baseScale(css);
  const width=Math.round(box.width*factor),height=Math.round(box.height*factor);
  return {width,height,dx:box.dx+Math.round((box.width-width)/2),dy:box.dy+Math.round((box.height-height)/2)};
}

// UiMotion.contains uses the inverse shear. Reserve its full AABB during static placement.
export function hitPadding(view:View,css:Declarations,width:number,height:number) {
  if (view.tag!=='Button' || !css.has('transform')) return {padX:0,padY:0};
  const {skewX=0,skewY=0}=visual(css);
  return {padX:Math.ceil(Math.abs(skewX)*height/2),padY:Math.ceil(Math.abs(skewY)*width/2)};
}
