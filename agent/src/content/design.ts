import type { Provider, Screen, Widget } from './compiler.ts';
import type { View } from './template.ts';
import { fail } from './source.ts';
import type { Where } from './source.ts';

export const designRoot = ['design','design-center','design-scale','design-enter','design-exit','design-skew',
  'design-confirm','design-success','design-radii','design-delay','design-charset'];
export const designNode = ['design-motion','design-range','design-shift','design-zoom','design-glow','design-sweep','design-wipe','design-when','design-reveal','design-stroke','design-midpoint','design-font','design-size','design-spacing','design-confirmed','design-number',
  'design-prefix','design-duration','design-fade','design-dim','design-spin','design-flight','design-shape'];
export const designGuide = {
  example:'examples/content/design',
  usage:'在 modal Screen、Hud、Radial 根节点指定 design="唯一名称"。使用现有 .tick 组件、slot、CSS 变量以及 ref、computed、useAction。content_build 和 content_bundle 返回 clientPack，需单独安装为客户端资源包。服务器仍使用普通界面和规则。',
  root: {design:'[a-z0-9_]{1,41}', 'design-center':'设计中心 x y，默认 960 540', 'design-scale':'每 GUI px 的设计像素数，默认 3',
    'design-enter':'毫秒 初始比例', 'design-exit':'毫秒 结束比例 [目标中心X 目标中心Y]', 'design-skew':'横切 纵切',
    'design-confirm':'确认退场的服务端 HUD id', 'design-success':'购买成功等布尔状态名', 'design-radii':'轮盘内径与外径的半径值', 'design-delay':'入场延时毫秒', 'design-charset':'额外预生成字符'},
  motion:{'design-motion':'通道 毫秒(1–10000)。通道可用 enter、leave、success、state:数字字段、hover:按钮、focus:输入、active:按钮、visible:控件',
    'design-range':'通道子区间，0 ≤ 起点 < 终点 ≤ 1','design-shift':'终点位移 x y，仅装饰图层','design-zoom':'起始倍率 终止倍率，仅装饰图层',
    'design-glow':'#RRGGBB 强度(0–1)','design-sweep':'#RRGGBB 光带宽度(1–4096)','design-wipe':'横向遮罩羽化宽度(0–512)，需要 design-fade',
    'design-when':'hover/active/focus/visible:控件名，仅装饰层','design-reveal':'按通道进度淡入，仅装饰层'},
  layers:{'design-stroke':'字形描边宽度，0–2 个图集像素','design-midpoint':'横向渐变中间色 #RRGGBB，需背景渐变','design-font':'sans 或 serif', 'design-size':'设计字号', 'design-spacing':'设计字距', 'design-number':'滚动数值的服务端状态名',
    'design-prefix':'滚动数值前缀', 'design-duration':'滚动毫秒', 'design-confirmed':'服务端确认后替换的按钮文字',
    'design-fade':'淡变毫秒', 'design-dim':'v-if 隐藏后的残留透明度', 'design-spin':'每秒弧度',
    'design-flight':'终点X 终点Y 弧高 毫秒 结束比例，Panel/Image 配合 design-success', 'design-shape':'Panel 的 diamond、rule 或 star 装饰'},
  coordinates:'1920×1080 等比适配。CSS 布局使用 GUI px，按 design-scale 转为设计坐标。层顺序与模板一致。Radial 按钮从正右方顺时针排列。',
  limits:'固定布局，支持 Panel、Label、Button、TextInput、PNG Image 和 div。动态列表、滚动区、槽位、动态纹理与模型请使用普通界面。预览显示旧布局。'
};
export type DesignItem = {
  widget:Widget; attrs:Record<string,string>; loc:Where;
  x:number;y:number;w:number;h:number;
  font:'sans'|'serif';stroke:number;size:number;spacing:number;fade:number;dim:number;spin:number;duration:number;
  flight?:number[];sector?:number;motion:Motion;
};
export type Design = {key:string; loc:Where; skin:Record<string,unknown>; items:DesignItem[]; scale:number; charset:string};

function numbers(v:View,name:string,defaults:number[],ranges:[number,number][],optionalLength=0) {
  const raw=v.attrs[name];
  if (raw===undefined) return defaults;
  const values=raw.trim().split(/\s+/);
  if ((values.length!==ranges.length && values.length!==optionalLength) ||
      values.some((s,i)=>!/^[-+]?\d*\.?\d+$/.test(s)||+s<ranges[i][0]||+s>ranges[i][1]))
    fail(v.loc,'DESIGN_VALUE','设计参数不合法 '+name+'='+raw);
  return values.map(Number);
}
const time:[number,number]=[1,5000], factor:[number,number]=[.05,8], pos:[number,number]=[-4096,4096];

type Motion={
  source?:string; duration?:number; startAt?:number; endAt?:number;
  shiftX?:number; shiftY?:number; scale?:number; scaleDelta?:number;
  wipe?:boolean; feather?:number; when?:string; reveal?:boolean;
  glowColor?:string; glow?:number; sweepColor?:string; stripe?:number;
};
function effects(v:View,w:Widget,screen:Screen,provider:Provider,success:string|undefined,fade:number,dim:number):Motion {
  const a=v.attrs,loc=v.loc;
  const bad=(key:string):never=>fail(loc,'DESIGN_MOTION','设计动效参数不合法 '+key);
  const interactive=w.kind==='INPUT'||w.kind==='BUTTON';
  function predicate(s:string){
    const [op,id,...extra]=s.split(':');
    const target=screen.widgets.find(item=>item.id===id);
    if(extra.length||!target)return false;
    switch(op){
      case 'hover':return screen.host?.kind!=='RADIAL' && (target.kind==='BUTTON'||target.kind==='INPUT');
      case 'active':return target.kind==='BUTTON';
      case 'focus':return target.kind==='INPUT';
      case 'visible':return true;
      default:return false;
    }
  }
  const m:Motion={};
  if('design-motion' in a){
    const [source,ms,...rest]=a['design-motion'].trim().split(/\s+/);
    if(rest.length || !/^\d+$/.test(ms) || +ms<1 || +ms>10000)bad('design-motion');
    if(source!=='enter' && source!=='leave' && !(source==='success'&&success)
      && !(source.startsWith('state:')&&provider.states[source.slice(6)]==='number')
      && !predicate(source))bad('design-motion');
    if('design-number' in a && 'design-duration' in a && +ms!==+a['design-duration'])bad('design-duration');
    Object.assign(m,{source,duration:+ms});
  }
  if('design-when' in a){
    if(interactive||!predicate(a['design-when'])||v.binding?.visibleExpr!==undefined)bad('design-when');
    m.when=a['design-when'];
  }
  if('design-wipe' in a){
    const [feather]=numbers(v,'design-wipe',[],[[0,512]]);
    if(fade<=0||dim>0||!m.when&&v.binding?.visibleExpr===undefined)bad('design-wipe');
    Object.assign(m,{wipe:true,feather});
  }
  if('design-range' in a){
    const [startAt,endAt]=numbers(v,'design-range',[],[[0,1],[0,1]]);
    if(!m.source||startAt>=endAt)bad('design-range');
    Object.assign(m,{startAt,endAt});
  }
  if('design-shift' in a){
    if(!m.source||interactive)bad('design-shift');
    [m.shiftX,m.shiftY]=numbers(v,'design-shift',[],[pos,pos]);
  }
  if('design-zoom' in a){
    if(!m.source||interactive)bad('design-zoom');
    const [scale,end]=numbers(v,'design-zoom',[],[factor,factor]);
    Object.assign(m,{scale,scaleDelta:end-scale});
  }
  if('design-reveal' in a){
    if(!m.source||interactive||!['','true'].includes(a['design-reveal']))bad('design-reveal');
    m.reveal=true;
  }
  for(const key of ['design-glow','design-sweep']){
    if(!(key in a))continue;
    const [color,n,...rest]=a[key].trim().split(/\s+/);
    if(rest.length||!/^#[a-f0-9]{6}$/i.test(color)||!/^\d*\.?\d+$/.test(n))bad(key);
    if(key==='design-glow'){
      if(+n>1)bad(key);
      Object.assign(m,{glowColor:color,glow:+n});
    }else{
      if(!m.source||+n<1||+n>4096)bad(key);
      Object.assign(m,{sweepColor:color,stripe:+n});
    }
  }
  return m;
}

export function designPlan(root:View,screen:Screen,provider:Provider):Design|undefined {
  const a=root.attrs, key=a.design;
  const views=new Map<string,View>();
  function visit(v:View) {
    views.set(v.attrs.id,v);
    if (key===undefined && Object.keys(v.attrs).some(k=>k.startsWith('design-')))
      fail(v.loc,'DESIGN_ROOT','design-* 需要在根节点指定 design');
    if (key!==undefined && (v.tag==='div' && Object.keys(v.attrs).some(k=>k.startsWith('design-')) ||
        ['v-for',':texture','shader','v-show'].some(k=>k in v.attrs)||v.binding?.flow))
      fail(v.loc,'DESIGN_LAYOUT','设计图层仅支持固定布局和静态纹理，隐藏请在控件上使用 v-if');
    v.children.forEach(visit);
  }
  visit(root);
  if(key===undefined)return;
  if (!/^[a-z0-9_]{1,41}$/.test(key)||!screen.modal||screen.version!==2||!['Screen','Hud','Radial'].includes(root.tag))
    fail(root.loc,'DESIGN_ROOT','设计名称限 1–41 位小写字母、数字、下划线，需要 v2 modal Screen、Radial 或 Hud');
  if(screen.widgets.length>=64 || [...views.keys()].some(k=>k.startsWith('design_')))
    fail(root.loc,'DESIGN_MARKER','设计页面须为 design_ 标志保留一个控件及名称前缀');
  const [x,y]=numbers(root,'design-center',[960,540],[pos,pos]);
  const [scale]=numbers(root,'design-scale',[3],[factor]);
  const [enter,fromScale]=numbers(root,'design-enter',[240,.85],[time,factor]);
  const [exit,toScale,toX,toY]=numbers(root,'design-exit',[220,.9],[time,factor,pos,pos],2);
  const [delay]=numbers(root,'design-delay',[0],[[0,10000]]);
  const [skewX,skewY]=numbers(root,'design-skew',[0,0],[[-.75,.75],[-.75,.75]]);
  const [innerRadius,outerRadius]=numbers(root,'design-radii',[132,279],[[0,539],[1,540]]);
  const radial=root.tag==='Radial';
  if(innerRadius>=outerRadius || (!radial&&'design-radii' in a))
    fail(root.loc,'DESIGN_RADIAL','轮盘必须满足 0 ≤ 内半径 < 外半径 ≤ 540');
  const confirmHost=a['design-confirm'],success=a['design-success'];
  if(confirmHost!==undefined&&!/^[\w.-]{1,48}$/.test(confirmHost)||success!==undefined&&provider.states[success]!=='boolean')
    fail(root.loc,'DESIGN_BINDING','请检查确认 HUD id 及服务端布尔状态');
  const skin={x,y,enter,fromScale,exit,toScale,toX,toY,skewX,skewY,delay,confirmHost,success,
    fadeFrom:confirmHost ? .45:0,...(radial?{innerRadius,outerRadius,startAngle:0}:{})};
  let index=0;
  const count=screen.widgets.filter(w=>w.kind==='BUTTON').length;
  if(radial&&(count<2||count>12))fail(root.loc,'DESIGN_RADIAL','设计轮盘需 2–12 个按钮');
  const items=screen.widgets.map(widget=>{
    const v=views.get(widget.id);
    if(!v||!['PANEL','LABEL','BUTTON','INPUT','IMAGE'].includes(widget.kind)||widget.style?.bgTexture||
        widget.style?.hoverTexture||widget.style?.disabledTexture||widget.textureAssetId?.startsWith('clip/'))
      fail(v?.loc??root.loc,'DESIGN_WIDGET','设计图层不支持此控件或背景贴图，请使用普通 PNG Image');
    const attrs=v.attrs, loc=v.loc;
    const w=widget.width*scale,h=widget.height*scale;
    if(w>4096||h>4096)fail(loc,'DESIGN_LIMIT','组件纹理尺寸超过 4096');
    const font=attrs['design-font']??'sans';
    if(font!=='sans'&&font!=='serif')fail(loc,'DESIGN_FONT','可用字体为 sans 或 serif');
    const [stroke]=numbers(v,'design-stroke',[0],[[0,2]]);
    if('design-stroke' in attrs && !['INPUT','LABEL','BUTTON'].includes(widget.kind))
      fail(loc,'DESIGN_FONT','design-stroke 只能用于文字组件');
    if('design-midpoint' in attrs && (!/^#[0-9a-f]{6}$/i.test(attrs['design-midpoint'])||!widget.style?.bgGradientEndArgb))
      fail(loc,'DESIGN_GRADIENT','design-midpoint 需要背景渐变和 #RRGGBB 中间色');
    const [size]=numbers(v,'design-size',[Math.min(512,9*scale)],[[1,512]]);
    const [spacing]=numbers(v,'design-spacing',[0],[[0,64]]);
    const [fade]=numbers(v,'design-fade',[Math.min(5000,widget.style?.transitionMs??0)],[[0,5000]]);
    const [dim]=numbers(v,'design-dim',[0],[[0,1]]);
    const [spin]=numbers(v,'design-spin',[0],[[-64,64]]);
    const [duration]=numbers(v,'design-duration',[630],[time]);
    const flight=numbers(v,'design-flight',[],[pos,pos,pos,time,factor]);
    if(flight.length && (!success||!['PANEL','IMAGE'].includes(widget.kind)))fail(loc,'DESIGN_FLIGHT','飞行图层须为 Panel 或 Image 且根节点声明 design-success');
    if('design-number' in attrs && (widget.kind!=='LABEL'||provider.states[attrs['design-number']]!=='number'))
      fail(loc,'DESIGN_BINDING','design-number 需要 Label 及声明的数字状态');
    if ('design-shape' in attrs && (widget.kind!=='PANEL'||!['star','diamond','rule'].includes(attrs['design-shape'])))
      fail(loc,'DESIGN_SHAPE','Panel 支持 star、diamond 或 rule');
    let dx=(widget.x+widget.width/2-screen.width/2)*scale,dy=(widget.y+widget.height/2-screen.height/2)*scale;
    let sector;
    if(radial&&widget.kind==='BUTTON'){
      sector=index++; const angle=sector*2*Math.PI/count;
      dx=Math.cos(angle)*(innerRadius+outerRadius)/2;dy=Math.sin(angle)*(innerRadius+outerRadius)/2;
    }
    const motion=effects(v,widget,screen,provider,success,fade,dim);
    if((motion.glowColor||motion.sweepColor||flight.length) && widget.kind==='PANEL'
        && !attrs['design-shape']&&!widget.style?.borderArgb&&!widget.style?.bgArgb)
      fail(loc,'DESIGN_MOTION','面板效果需要底色、边框或形状');
    return {widget,attrs,loc,motion,x:dx,y:dy,w,h,font,stroke,size,spacing,fade,dim,spin,duration,flight:flight.length?flight:undefined,sector};
  });
  const id='design_'+key;
  const cover=root.tag==='Screen' && !screen.title;
  screen.widgets.unshift({id,kind:'PANEL',x:0,y:0,width:cover?screen.width:1,height:cover?screen.height:1,
    color:'#FFFFFF',text:'',style:{opacity:0,borderRadius:0,borderWidth:0,disabledOpacity:.45,
      transitionMs:0,animDurationMs:0,...(cover?{backdropBlur:1}:{})}});
  screen.reactive?.nodes.unshift({id});
  return {key,skin,items,loc:root.loc,scale,charset:a['design-charset']??''};
}
