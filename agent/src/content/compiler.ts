import { designPlan } from './design.ts';
import type { Design } from './design.ts';
import { compileRules, hudElements } from './rules.ts';
import { DiagnosticBag, CompileError, fail, projectReader } from './source.ts';
import type { Diagnostic, Source, Where } from './source.ts';
import { projectTheme, tokens } from './themes/index.ts';
import { hosts, hostSpec } from './hosts.ts';
import { expand } from './template.ts';
import type { View } from './template.ts';
import { bindVisual } from './dynamic-style.ts';
import { children, constrain, edges } from './layout.ts';
import { rich, hitPadding, transformBox } from './rich.ts';
import type { Visual } from './style.ts';
import { reactive } from './reactive.ts';
import type { Template, AssetRef } from './reactive.ts';
import { validShape, parse } from './expr.ts';
import type { Shape } from './expr.ts';
import { resolveStyle, flowStyle, textureId, visual } from './style.ts';

export { COMPONENTS } from './template.ts';
export { CSS_PROPERTIES } from './style.ts';
export type { Diagnostic } from './source.ts';

export interface Provider {
  states: Record<string, Shape>;
  actions: string[];
  slots?: Record<string,boolean>;
}
export interface Slot {
  wardrobe?:string; id: string; index: number; x: number; y: number; label: string; color: string; locked: boolean;
}
export interface Widget {
  id: string; kind: 'BUTTON'|'LABEL'|'BAR'|'RING'|'PANEL'|'IMAGE'|'INPUT'|'SCROLL'|'MODEL_VIEW'; x: number; y: number;
  width: number; height: number; text: string; color: string;
  style?:Visual; scrollParentId?:string;
  ringColorArgb?:string; trackColorArgb?:string; thickness?:number; textureId?:string;
  textureAssetId?:string; fit?:string; tintArgb?:string;
  placeholder?:string; value?:string; maxLength?:number; focusedColorArgb?:string;
  contentHeight?:number; scrollBarColorArgb?:string;
  modelId?:string; animClip?:string; autoRotate?:boolean; yaw?:number; pitch?:number; scale?:number;
  action?: string; enabled?: string; progress?: number|string;
}
export const anchors = ['top-left','top-center','top-right','bottom-left','bottom-center','bottom-right'];
export const rarities = ['MYTHIC','LEGENDARY','EPIC','RARE','*'];
const tooltipFields:Record<string,Shape> = {
  title:'string',subtitle:'string',rarity:'string',badge:'string',flavor:'string',stats:{type:'list',item:'string'},
  details:{type:'list',item:'string'},detailHint:'string',compareTitle:'string',
};
export const tooltipProvider:Provider = { actions:[], states:{ item:{ type:'object', fields:{
  ...tooltipFields,compare:{type:'object',fields:tooltipFields},
} } } };
export interface Screen {
  hide?:string[]; skin?:{title:string;sizes:number[];types:string[]};
  host?: ReturnType<typeof hostSpec>;
  anchor?:string; offsetX?:number; offsetY?:number; matchRarity?:string;
  reactive?:Template; version: 1|2; modal?:boolean; id: string; provider: string; title: string; width: number; height: number;
  inventory: { x: number; y: number }|null; slots: Slot[]; widgets: Widget[];
}
export interface Compilation {
  design?:Design;
  diagnostics: Diagnostic[];
  assets?: AssetRef[];
  screen?: Screen;
  provider?: Provider;
  sourceMap?: Record<string,Where>;
}

const validId = (v: unknown) => typeof v === 'string' && /^[a-zA-Z_][a-zA-Z0-9_.-]{0,47}$/.test(v);

function contract(source: Source): Provider {
  let value;
  try { value = JSON.parse(source.text); }
  catch { fail(source, 'PROVIDER_JSON', '无法解析 provider 的 JSON'); }
  const record = (v: unknown) => v !== null && typeof v === 'object' && !Array.isArray(v);
  if (!record(value) || Object.keys(value).some(k=>!['states','actions','slots'].includes(k)) ||
      !record(value.states) || !Object.entries(value.states).every(([k,t])=>validId(k) && validShape(t)) ||
      !Array.isArray(value.actions) || !value.actions.every(validId) || new Set(value.actions).size !== value.actions.length ||
      ('slots' in value && (!record(value.slots) || !Object.entries(value.slots).every(([i,locked])=>/^(?:0|[1-9]\d?)$/.test(i) && +i <= 53 && typeof locked === 'boolean'))))
    fail(source,'PROVIDER_CONTRACT','契约需要 states 类型表、actions 名称数组及可选的 slots 索引到锁定状态的映射');
  return value;
}

function bounded(v: string, limit: number, loc: Where, label: string) {
  if (typeof v !== 'string' || !v.isWellFormed() || Buffer.byteLength(v) > limit)
    fail(loc,'UI_TEXT_LIMIT',label + ' 必须是有效文本，最多 ' + limit + ' 个 UTF-8 字节');
  return v;
}

function integer(view: View, key: string, max = 4096) {
  const text = view.attrs[key];
  if (!/^\d+$/.test(text) || +text > max) fail(view.loc,'UI_INTEGER',key + ' 必须是 0..' + max + ' 的整数');
  return +text;
}

function layout(root: View, provider: Provider, assets:AssetRef[], bag:DiagnosticBag, template?:Template): Compilation {
  const diagnostics: Diagnostic[] = [];
  const sourceMap: Record<string,Where> = Object.create(null);
  const slots: Slot[] = [];
  const widgets: Widget[] = [];
  let timingId='';
  const interactive=root.tag==='Radial' || root.tag==='WorldPanel' && 'interactive' in root.attrs && root.attrs.interactive!=='false';
  const overlay = root.tag !== 'Screen';
  const modal = overlay || 'modal' in root.attrs && root.attrs.modal!=='false';
  if ('modal' in root.attrs && !['','true','false'].includes(root.attrs.modal)
      || modal && ('inventory-x' in root.attrs || 'inventory-y' in root.attrs))
    fail(root.loc,'UI_INVENTORY','modal 弹窗不能显示背包');
  const version = root.attrs.version ?? (modal?'2':'1');
  if (!['1','2'].includes(version) || modal && version==='1') fail(root.loc,'UI_VERSION','请使用 version="2" 启用富控件');
  const inventory = modal ? null : { x:integer(root,'inventory-x'), y:integer(root,'inventory-y') };
  const indexes = new Set<number>();
  const hits = inventory ? [{ ...inventory, width:162, height:76, name:'背包', parent:'', guards:new Map<string,boolean>() }] : [];
  let inputs = 0, models = 0;

  function place(view: View, x: number, y: number, css = resolveStyle(view.style), parent='', box?:{width:number;height:number},guards=new Map<string,boolean>()) {
    const condition=view.binding?.visibleExpr;
    if (template && Array.isArray(condition) && (condition[0]==='==' || condition[0]==='!=') && Array.isArray(condition[1]) &&
        condition[1][0]==='get' && Object.hasOwn(template.refs,String(condition[1][1])) && !Array.isArray(condition[2])) {
      guards=new Map(guards).set(JSON.stringify(condition.slice(1)),condition[0]==='==');
    }
    const { tag, attrs, loc, text } = view;
    const { id } = attrs;
    if (view!==root && [...hosts,'Hud','Tooltip'].includes(tag)) fail(loc,'UI_ROOT','Hud 和 Tooltip 只能用于根节点');
    if (overlay && !(interactive && tag==='Button') && ['Button','ItemSlot','TextInput','ScrollList'].includes(tag)) fail(loc,'UI_CONTROL','常驻显示层不接受输入控件');
    if (!validId(id)) fail(loc,'UI_ID','每个节点都需要稳定 ID','字母或下划线开头，允许字母、数字、_、.、-，最长 48 位');
    if (Object.hasOwn(sourceMap,id)) fail(loc,'UI_DUPLICATE_ID','重复 ID ' + id);
    sourceMap[id] = loc;
    const value = (k:string) => css.get(k)?.value;
    const px = (k:string) => parseInt(value(k) ?? '0',10);
    if (version==='1' && ('toggle' in attrs || ['CooldownRing','Image','TextInput','ScrollList','ModelView'].includes(tag) ||
        [...css.keys()].some(k=>!k.startsWith('--') && !['left','top','width','height','gap','color','position','display','flex-direction'].includes(k))
        || value('display')==='grid' || value('width')?.endsWith('%')))
      fail(loc,'UI_VERSION','富控件和扩展样式需要 version="2"');
    if ((view===root || version==='1') && (value('width')?.endsWith('%') || value('height')?.endsWith('%'))) fail(loc,'UI_SIZE','根节点必须指定整数 px 尺寸');
    const width = box?.width ?? constrain(css,'width',px('width') || (tag === 'ItemSlot' && !css.has('width') ? 18 : 0));
    const height = box?.height ?? constrain(css,'height',px('height') || (tag === 'ItemSlot' && !css.has('height') ? 18 : 0));
    if (width<=0 || height<=0 || width>4096 || height>4096) fail(loc,'UI_SIZE','需要正整数 width 和 height','在样式中设置宽高，如 width: 72px; height: 23px');
    if (view.binding) {
      bindVisual(view,css);
      if (view===root && ('safe-area' in attrs || tag==='Screen' && 'anchor' in attrs)) {
        if ('anchor' in attrs && !anchors.includes(attrs.anchor) && !/^center(?:-(left|right))?$/.test(attrs.anchor)) fail(loc,'UI_ANCHOR','无效锚点');
        view.binding.anchor=attrs.anchor??'center';
        view.binding.safeArea='safe-area' in attrs?integer(view,'safe-area',4096):8;
      }
      Object.assign(view.binding,flowStyle(css));
      if (tag==='div'||tag==='Screen') Object.assign(view.binding,{group:true,x,y,width,height});
    }
    if ('shader' in attrs) {
      if (version!=='2' || !validId(attrs.shader)) fail(loc,'UI_SHADER','需要 v2 和有效着色器名称');
      assets.push({...loc,node:id,kind:'shaders',id:attrs.shader});
    }
    const color = (value('color') ?? '#FFFFFF').toUpperCase();
    const state = (key:string, type?:string) => {
      if (!Object.hasOwn(provider.states,key) || (type && provider.states[key] !== type))
        fail(loc,'UI_STATE','未声明状态或类型不匹配：' + key, '需要 ' + (type ?? '已声明的') + ' 状态');
      return key;
    };
    for (const [key,decl] of css) if (key==='background-image' || key.endsWith(':background-image')) {
      if (!['Screen','Tooltip','Panel','Button'].includes(tag)) fail(decl.loc,'CSS_TEXTURE','仅支持 Screen、Tooltip、Panel 和 Button 背景贴图');
      assets.push({...decl.loc,node:id,kind:'textures',id:textureId(decl.value),background:true});
    }
    if ((css.has('border-image-slice') || value('background-repeat')==='repeat') && tag!=='Image' && !css.has('background-image'))
      fail(loc,'CSS_TEXTURE','切片和平铺需要背景贴图或 Image');
    let contentHeight = height;
    if (tag === 'Screen') {
      const style=visual(css);
      if (style.bgTexture || style.hoverTexture || style.disabledTexture || !root.attrs.design && version==='2' && (view.dynamic || style.bgArgb || style.backdropBlur || style.glowRadius || style.borderArgb)) {
        const backdrop='_screenBackground';
        sourceMap[backdrop]=loc;
        widgets.push({id:backdrop,kind:'PANEL',x:0,y:0,width,height,text:'',color,style});
        if (template && view.binding) {
          template.nodes.unshift({id:backdrop,style:view.binding.style,color:view.binding.color});
          delete view.binding.style;
          delete view.binding.color;
        }
      }
      if (view !== root || px('left') || px('top')) fail(loc,'UI_ROOT','Screen 只能作为原点处的根节点');
      if (inventory && (inventory.x + 162 > width || inventory.y + 76 > height)) fail(loc,'UI_INVENTORY','玩家背包超出界面','背包需要 162×76 GUI px');
    } else if (tag === 'ItemSlot') {
      if (modal || parent) fail(loc,'UI_SLOT','弹窗或滚动区中不允许物品槽');
      const wardrobe=attrs.slot?.match(/^wardrobe:([a-z][a-z0-9_]{0,47})$/)?.[1];
      if ('slot' in attrs && (!wardrobe || slots.some(s=>s.wardrobe===wardrobe) || 'match-title' in root.attrs))
        fail(loc,'UI_SLOT','衣柜槽位无效或重复');
      const index = wardrobe && !('index' in attrs) ? indexes.size : integer(view,'index',53);
      if (indexes.has(index)) fail(loc,'UI_DUPLICATE_SLOT','槽位索引重复 ' + index);
      indexes.add(index);
      if (width !== 18 || height !== 18) fail(loc,'UI_SLOT_SIZE','物品槽尺寸固定为 18×18');
      if ('locked' in attrs && !['','true','false'].includes(attrs.locked)) fail(loc,'UI_LOCK','locked 必须为 true 或 false');
      const locked = 'locked' in attrs && attrs.locked !== 'false';
      if (wardrobe && locked) fail(loc,'UI_SLOT','衣柜槽不能锁定');
      if (!wardrobe && provider.slots && provider.slots[index] !== locked) fail(loc,'UI_SLOT_CONTRACT','槽位未注册或锁定状态不一致');
      if (version==='2' && [...css.keys()].some(k=>/^(hover:|background|border|inner-border|shadow|glow|hairline|backdrop|iridescence|opacity)/.test(k))) {
        const frame='_slotFrame'+index;
        if (sourceMap[frame] || widgets.length>=64) fail(loc,'UI_LIMIT','槽位样式面板超出预算或重名');
        sourceMap[frame]=loc;
        widgets.push({id:frame,kind:'PANEL',x,y,width,height,text:'',color,style:visual(css)});
        template?.nodes.push({id:frame});
      }
      slots.push({ ...(wardrobe?{wardrobe}:{}),id,index,x,y,label:bounded(attrs.label ?? '',128,loc,'槽位名称'),color,locked });
    } else if (tag !== 'div') {
      const kinds:Record<string,Widget['kind']> = {Label:'LABEL',Button:'BUTTON',ProgressBar:'BAR',CooldownRing:'RING',Panel:'PANEL',
        ScrollList:'SCROLL',Image:'IMAGE',TextInput:'INPUT',ModelView:'MODEL_VIEW',Hud:'PANEL',Tooltip:'PANEL',TimingBar:'BAR',WorldPanel:'PANEL',Toast:'PANEL',Overlay:'PANEL',Radial:'PANEL'};
      const kind = kinds[tag];
      const widget: Widget = { id,kind,x,y,width,height,text:bounded(text,512,loc,'组件文本'),color };
      const literal = text.replace(/\{\{([^{}]*)\}\}/g,(_,key)=>{ state(key); return ''; });
      if (/\{\{|\}\}/.test(literal)) fail(loc,'UI_BINDING','无法解析状态引用');
      if (kind === 'BUTTON') {
        if (!view.action || !view.binding?.setRef && !provider.actions.includes(view.action)) fail(loc,'UI_ACTION','按钮必须绑定已注册动作',provider.actions.join(', '));
        widget.action = view.action;
        if (!template && ':enabled' in attrs) widget.enabled = state(attrs[':enabled'],'boolean');
      }
      if (kind === 'BAR' || kind === 'RING') {
        if (tag==='TimingBar') {
          if (timingId || root.tag!=='Overlay' || view.attrs['v-for']) fail(loc,'UI_HOST','每个 Overlay 只能包含一个 TimingBar');
          timingId=id;
          widget.progress=0;
        } else if (template && ':progress' in attrs && !('progress' in attrs)) widget.progress=0;
        else if (':progress' in attrs && !('progress' in attrs)) widget.progress = state(attrs[':progress'],'number');
        else if (!(':progress' in attrs) && /^(?:0(?:\.\d+)?|1(?:\.0+)?)$/.test(attrs.progress)) widget.progress = +attrs.progress;
        else fail(loc,'UI_PROGRESS','progress 必须为 0..1 的常量或 :progress 数值状态');
      }
      if (version==='2') {
        if (parent && tag==='ScrollList') fail(loc,'UI_SCROLL','不允许嵌套滚动区');
        if (parent) widget.scrollParentId = parent;
        if (tag==='TextInput' && ++inputs>16 || tag==='ModelView' && ++models>8)
          fail(loc,'UI_LIMIT','每屏最多 16 个输入框和 8 个模型');
        rich(view,css,widget);
        contentHeight = widget.contentHeight ?? height;
      }
      if (widgets.push(widget) > 64) fail(loc,'UI_LIMIT','单屏最多支持 64 个控件');
    }

    if (['ItemSlot','Button','TextInput','ScrollList'].includes(tag)) {
      const {padX,padY}=hitPadding(view,css,width,height);
      const overlap = hits.find(h=>h.parent===parent && x-padX < h.x+h.width && x+width+padX > h.x && y-padY < h.y+h.height && y+height+padY > h.y
        && ![...guards].some(([key,value])=>h.guards.get(key)===!value));
      if (overlap) fail(loc,'UI_OVERLAP','交互区域与 ' + overlap.name + ' 重叠');
      hits.push({x:x-padX,y:y-padY,width:width+2*padX,height:height+2*padY,name:id,parent,guards});
    }
    if ((root.attrs.title || !widgets.some(w=>w.id==='_screenBackground')) && (!root.attrs.design || root.attrs.title) && !overlay && tag !== 'Screen' && tag !== 'div' && !parent && y < 25 && !root.style.has('background-image'))
      diagnostics.push({...loc,severity:'warning',code:'UI_HEADER',message:'控件进入标题栏区域',hint:'建议移到 y ≥ 25'});
    for (const c of children(view,css,width,contentHeight,bag)) {
      const {child,s,m} = c;
      if (child.invalid) continue;
      bag.recover(()=>{
        if (child.binding && c.flow && view.binding?.children?.some(n=>n.listExpr!==undefined||n.visibleExpr!==undefined))
          child.binding.flow=true;
        const {dx,dy,width,height}=transformBox(child,s,c);
        const scroll = tag==='ScrollList';
        if (view.binding?.rowHeight && (height>view.binding.rowHeight || dy!==0))
          fail(child.loc,'UI_LIST','虚拟行须从 y=0 开始且不能高于 row-height');
        if (child.binding?.flow) {
          const pad=edges(css,'padding');
          child.binding.flowBox=[(scroll?0:x)+pad.l,(scroll?0:y)+pad.t,
            m.l+parseInt(s.get('left')?.value??'0')+dx-c.dx,m.t+parseInt(s.get('top')?.value??'0')+dy-c.dy,
            c.width+m.l+m.r,c.height+m.t+m.b];
        }
        const {padX,padY}=hitPadding(child,s,width,height);
        if (dx<padX || dy<padY || dx+width+padX+m.r>c.limitX || dy+height+padY+m.b>c.limitY)
          fail(child.loc,'UI_BOUNDS','控件超出父容器 '+id,'检查尺寸、位置、间距与滚动内容高度');
        place(child,(scroll?0:x)+dx,(scroll?0:y)+dy,s,scroll?id:parent,{width,height},guards);
      });
    }
    return {width,height};
  }

  if (root.style.has('transform')) fail(root.loc,'CSS_TRANSFORM','宿主不能变换');
  const {width,height} = place(root,0,0);
  if (bag.errors.length) return {diagnostics:bag.errors};
  if (!hosts.includes(root.tag) && provider.slots && Object.keys(provider.slots).length !== slots.filter(s=>!s.wardrobe).length)
    fail(root.loc,'UI_SLOT_CONTRACT','界面缺少契约中声明的槽位');
  const screen: Screen = { version:version==='2'?2:1, ...(modal?{modal:true}:{}), id:root.attrs.id, provider:root.attrs.provider,
    title:bounded(root.attrs.title,256,root.loc,'标题'),width,height,inventory,slots,widgets,...(template?{reactive:template}:{}) };
  if (hosts.includes(root.tag)) {
    if (root.tag==='Radial' && !widgets.some(w=>w.kind==='BUTTON')) fail(root.loc,'UI_HOST','轮盘需要选项按钮');
    screen.host=hostSpec(root,timingId);
  }
  if (Object.keys(root.attrs).some(k=>k.startsWith('match-')) && root.tag==='Screen') {
    const title=root.attrs['match-title'];
    const sizes=root.attrs['match-size']?.split('|').map(Number)??[];
    const types=(root.attrs['match-type']??'CHEST').split('|');
    if (!title || title.length>192 || sizes.some(n=>!Number.isInteger(n)||n<1||n>54) ||
        types.some(t=>!['CHEST','HOPPER','DISPENSER','DROPPER','SHULKER_BOX','BARREL'].includes(t)))
      fail(root.loc,'UI_MATCH','检查标题正则、容器类型和槽位数');
    try { new RegExp(title,'u'); } catch { fail(root.loc,'UI_MATCH','无效的标题正则'); }
    if (widgets.some(w=>w.kind==='BUTTON'||w.kind==='INPUT')) fail(root.loc,'UI_MATCH','换皮窗口不能添加业务输入控件');
    if (sizes.some(size=>slots.filter(s=>s.index<size).length!==size)) fail(root.loc,'UI_MATCH','换皮窗口必须展示对应容器的全部槽位');
    screen.skin={title,sizes,types};
  }
  if (root.tag==='Hud') {
    if ('hide' in root.attrs) {
      screen.hide=root.attrs.hide.split(',').map(s=>s.trim().toLowerCase());
      if (screen.hide.some(name=>!hudElements.includes(name))) fail(root.loc,'UI_HIDE','未知的原版 HUD 元素');
    }
    const offset = (key:string) => {
      const raw=root.attrs[key] ?? '0';
      if (!/^-?\d+$/.test(raw) || Math.abs(+raw)>4096) fail(root.loc,'UI_OFFSET','偏移量必须是 -4096..4096 的整数');
      return +raw;
    };
    if (!anchors.includes(root.attrs.anchor)) fail(root.loc,'UI_ANCHOR','无效锚点，可选 '+anchors.join(', '));
    Object.assign(screen,{anchor:root.attrs.anchor,offsetX:offset('offset-x'),offsetY:offset('offset-y')});
  } else if (root.tag==='Tooltip') {
    if (!rarities.includes(root.attrs['match-rarity'])) fail(root.loc,'UI_RARITY','无效稀有度，可选 '+rarities.join(', '));
    screen.matchRarity=root.attrs['match-rarity'];
  }
  const design=designPlan(root,screen,provider);
  if (design) sourceMap['design_'+design.key]=root.loc;
  if (Buffer.byteLength(JSON.stringify(screen,null,2)) >= 128*1024)
    fail(root.loc,'CONTENT_LIMIT','屏幕文件超过 128 KiB','减少节点数量或缩短文本');
  return {screen,diagnostics,provider,sourceMap,...(design?{design}:{})};
}

export function compileScreen(root: string, entry: string, rules?:ReturnType<typeof compileRules>,vectors?:import("./inline-svg.ts").Vectors,deps?:Set<string>): Compilation {
  const start = { file:'.',line:1,column:1 };
  const bag=new DiagnosticBag();
  try {
    const reader=projectReader(root);
    const read:typeof reader=(file,from)=>{
      const source=reader(file,from);
      deps?.add(source.file);
      return source;
    };
    const {view,actions,hasDefs} = expand(read(entry,start),read,bag,vectors);
    const theme=projectTheme(root);
    if (theme) for (const [key,value] of Object.entries(tokens(theme))) {
      if (!view.style.has('--'+key)) view.style.set('--'+key,{value,loc:view.loc});
    }
    if (![...hosts,'Screen','Hud','Tooltip'].includes(view.tag)) fail(view.loc,'UI_ROOT','入口模板需要 Screen、Hud、Tooltip、WorldPanel、Radial、Toast 或 Overlay 根节点');
    if ('match-title' in view.attrs) {
      if (view.attrs.provider && view.attrs.provider!=='skin') fail(view.loc,'UI_MATCH','换皮窗口由原插件处理业务');
      view.attrs.provider='skin';
      view.attrs.title ??= '';
      view.attrs.version ??= '2';
    }
    if (view.tag==='Screen' && (view.attrs.version==='2'||'modal' in view.attrs)) view.attrs.title??='';
    if (view.tag!=='Screen') {
      view.attrs.version ??= '2';
      view.attrs.title = '';
      if (view.tag==='Tooltip') view.attrs.provider='tooltip';
    }
    if (!validId(view.attrs.provider)) fail(view.loc,'UI_PROVIDER','需要有效的 provider 标识');
    const rule=(rules??compileRules(root)).get(view.attrs.provider);
    if (rule) deps?.add(rule.file);
    const game=rule?.pack.games.find(g=>g.screen===view.attrs.id);
    if (game) view.attrs.key=game.key;
    const provider:Provider = view.attrs.provider==='skin' ? {actions:[],states:{}} : view.tag==='Tooltip' ? tooltipProvider : rule?.contract??contract(read('providers/' + view.attrs.provider + '.json',start));
    for (const action of actions) bag.recover(()=>{
      if (!provider.actions.includes(action.id))
        fail(action.loc,'UI_ACTION','契约未声明动作 ' + action.id, '可用动作：' + provider.actions.join(', '));
    });
    const assets:AssetRef[]=[];
    const template=reactive(view,hasDefs,provider,assets,bag);
    function collect(v:View) {
      if (v.invalid) return;
      if (v.tag==='Image' || v.tag==='ModelView' || v.tag==='CooldownRing') {
        const image=v.tag!=='ModelView', kind=image?'textures':'blueprints';
        const id=v.attrs.src??v.attrs['texture-id']??v.attrs[image?'texture-asset-id':'model-id'];
        if (v.attrs.audio) assets.push({...v.loc,kind:'sounds',id:v.attrs.audio.slice(6)});
        if (id && !(id==='dynamic' && (v.binding?.textureId!==undefined || v.binding?.modelId!==undefined))) assets.push({...(v.positions.get('asset:'+id)??v.loc),kind,id});
        const binding=v.attrs[image?':texture':':model'];
        if (binding) {
          const pos=v.positions.get(binding)??v.loc;
          const expr=parse(binding,pos);
          const ir=image?v.binding?.textureId:v.binding?.modelId;
          if (expr.type==='StringLiteral') assets.push({...pos,column:pos.column+1,kind,id:expr.value});
          else if (typeof ir==='string') assets.push({...pos,kind,id:ir});
          else assets.push({...pos,kind});
        }
      }
      v.children.forEach(collect);
    }
    collect(view);
    return {...layout(view,provider,assets,bag,template),assets};
  } catch (e) {
    if (e instanceof CompileError) return { diagnostics:[...new Set([...bag.errors,e.diagnostic])] };
    if (e instanceof Error && 'code' in e && e.code === 'ENOENT')
      return { diagnostics:[{ ...start, file:entry, severity:'error', code:'CONTENT_READ', message:'找不到项目根目录' }] };
    if (e instanceof RangeError) return { diagnostics:[{ ...start, file:entry, severity:'error', code:'CONTENT_LIMIT', message:'源文件嵌套过深' }] };
    throw e;
  }
}
