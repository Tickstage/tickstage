import { CompileError, fail, projectReader } from './source.ts';
import type { Diagnostic, Source, Where } from './source.ts';
import { expand } from './template.ts';
import type { View } from './template.ts';
import { resolveStyle } from './style.ts';

export { COMPONENTS } from './template.ts';
export { CSS_PROPERTIES } from './style.ts';
export type { Diagnostic } from './source.ts';

export interface Provider {
  states: Record<string, 'string'|'number'|'boolean'>;
  actions: string[];
  slots?: Record<string,boolean>;
}
export interface Slot {
  id: string; index: number; x: number; y: number; label: string; color: string; locked: boolean;
}
export interface Widget {
  id: string; kind: 'BUTTON'|'LABEL'|'BAR'|'PANEL'; x: number; y: number;
  width: number; height: number; text: string; color: string;
  action?: string; enabled?: string; progress?: number|string;
}
export interface Screen {
  version: 1; id: string; provider: string; title: string; width: number; height: number;
  inventory: { x: number; y: number }; slots: Slot[]; widgets: Widget[];
}
export interface Compilation {
  diagnostics: Diagnostic[];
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
      !record(value.states) || !Object.entries(value.states).every(([k,t])=>validId(k) && ['string','boolean','number'].includes(String(t)) && typeof t === 'string') ||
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

function layout(root: View, provider: Provider): Compilation {
  const diagnostics: Diagnostic[] = [];
  const sourceMap: Record<string,Where> = Object.create(null);
  const slots: Slot[] = [];
  const widgets: Widget[] = [];
  const inventory = { x:integer(root,'inventory-x'), y:integer(root,'inventory-y') };
  const indexes = new Set<number>();
  const hits = [{ ...inventory, width:162, height:76, name:'背包' }];

  function place(view: View, x: number, y: number, css = resolveStyle(view.style)) {
    const { tag, attrs, loc, text } = view;
    const { id } = attrs;
    if (!validId(id)) fail(loc,'UI_ID','每个节点都需要稳定 ID','字母或下划线开头，允许字母、数字、_、.、-，最长 48 位');
    if (Object.hasOwn(sourceMap,id)) fail(loc,'UI_DUPLICATE_ID','重复 ID ' + id);
    sourceMap[id] = loc;
    const value = (k:string) => css.get(k)?.value;
    const px = (k:string) => parseInt(value(k) ?? '0',10);
    const width = px('width') || (tag === 'ItemSlot' && !css.has('width') ? 18 : 0);
    const height = px('height') || (tag === 'ItemSlot' && !css.has('height') ? 18 : 0);
    if (!width || !height) fail(loc,'UI_SIZE','需要正整数 width 和 height','在样式中设置宽高，如 width: 72px; height: 23px');
    const color = (value('color') ?? '#FFFFFF').toUpperCase();
    const state = (key:string, type?:string) => {
      if (!Object.hasOwn(provider.states,key) || (type && provider.states[key] !== type))
        fail(loc,'UI_STATE','未声明状态或类型不匹配：' + key, '需要 ' + (type ?? '已声明的') + ' 状态');
      return key;
    };
    if (tag === 'Screen') {
      if (view !== root || px('left') || px('top')) fail(loc,'UI_ROOT','Screen 只能作为原点处的根节点');
      if (inventory.x + 162 > width || inventory.y + 76 > height) fail(loc,'UI_INVENTORY','玩家背包超出界面','背包需要 162×76 GUI px');
    } else if (tag === 'ItemSlot') {
      const index = integer(view,'index',53);
      if (indexes.has(index)) fail(loc,'UI_DUPLICATE_SLOT','槽位索引重复 ' + index);
      indexes.add(index);
      if (width !== 18 || height !== 18) fail(loc,'UI_SLOT_SIZE','物品槽尺寸固定为 18×18');
      if ('locked' in attrs && !['','true','false'].includes(attrs.locked)) fail(loc,'UI_LOCK','locked 必须为 true 或 false');
      const locked = 'locked' in attrs && attrs.locked !== 'false';
      if (provider.slots && provider.slots[index] !== locked) fail(loc,'UI_SLOT_CONTRACT','槽位未注册或锁定状态不一致');
      slots.push({ id,index,x,y,label:bounded(attrs.label ?? '',128,loc,'槽位名称'),color,locked });
    } else if (tag !== 'div') {
      const kind = tag === 'Label' ? 'LABEL' : tag === 'Button' ? 'BUTTON' : tag === 'ProgressBar' ? 'BAR' : 'PANEL';
      const widget: Widget = { id,kind,x,y,width,height,text:bounded(text,512,loc,'组件文本'),color };
      const literal = text.replace(/\{\{([^{}]*)\}\}/g,(_,key)=>{ state(key); return ''; });
      if (/\{\{|\}\}/.test(literal)) fail(loc,'UI_BINDING','无法解析状态引用');
      if (kind === 'BUTTON') {
        if (!view.action || !provider.actions.includes(view.action)) fail(loc,'UI_ACTION','按钮必须绑定已注册动作',provider.actions.join(', '));
        widget.action = view.action;
        if (':enabled' in attrs) widget.enabled = state(attrs[':enabled'],'boolean');
      }
      if (kind === 'BAR') {
        if (':progress' in attrs && !('progress' in attrs)) widget.progress = state(attrs[':progress'],'number');
        else if (!(':progress' in attrs) && /^(?:0(?:\.\d+)?|1(?:\.0+)?)$/.test(attrs.progress)) widget.progress = +attrs.progress;
        else fail(loc,'UI_PROGRESS','progress 必须为 0..1 的常量或 :progress 数值状态');
      }
      if (widgets.push(widget) > 64) fail(loc,'UI_LIMIT','单屏最多支持 64 个控件');
    }

    if (tag === 'ItemSlot' || tag === 'Button') {
      const overlap = hits.find(h=>x < h.x+h.width && x+width > h.x && y < h.y+h.height && y+height > h.y);
      if (overlap) fail(loc,'UI_OVERLAP','交互区域与 ' + overlap.name + ' 重叠');
      hits.push({x,y,width,height,name:id});
    }
    if (tag !== 'Screen' && tag !== 'div' && y < 25)
      diagnostics.push({...loc,severity:'warning',code:'UI_HEADER',message:'控件进入标题栏区域',hint:'建议移到 y ≥ 25'});
    const flex = value('display') === 'flex';
    const row = value('flex-direction') !== 'column';
    let cursor = 0;
    for (const child of view.children) {
      const childStyle = resolveStyle(child.style,css);
      const flowing = flex && childStyle.get('position')?.value !== 'absolute';
      const offset = (key: string) => parseInt(childStyle.get(key)?.value ?? '0',10);
      const dx = offset('left') + (flowing && row ? cursor : 0);
      const dy = offset('top') + (flowing && !row ? cursor : 0);
      const size = place(child,x+dx,y+dy,childStyle);
      if (dx+size.width > width || dy+size.height > height)
        fail(child.loc,'UI_BOUNDS','控件超出父容器 ' + id,'检查宽高、位置及 flex gap');
      if (flowing) cursor += (row ? size.width : size.height) + px('gap');
    }
    return {width,height};
  }

  const {width,height} = place(root,0,0);
  if (provider.slots && Object.keys(provider.slots).length !== slots.length)
    fail(root.loc,'UI_SLOT_CONTRACT','界面缺少契约中声明的槽位');
  const screen: Screen = { version:1, id:root.attrs.id, provider:root.attrs.provider,
    title:bounded(root.attrs.title,256,root.loc,'标题'),width,height,inventory,slots,widgets };
  return {screen,diagnostics,provider,sourceMap};
}

export function compileScreen(root: string, entry: string): Compilation {
  const start = { file:'.',line:1,column:1 };
  try {
    const read = projectReader(root);
    const {view,actions} = expand(read(entry,start),read);
    if (view.tag !== 'Screen') fail(view.loc,'UI_ROOT','入口模板必须以 Screen 为根节点');
    if (!validId(view.attrs.provider)) fail(view.loc,'UI_PROVIDER','需要有效的 provider 标识');
    const provider = contract(read('providers/' + view.attrs.provider + '.json',start));
    for (const action of actions) {
      if (!provider.actions.includes(action.id))
        fail(action.loc,'UI_ACTION','契约未声明动作 ' + action.id, '可用动作：' + provider.actions.join(', '));
    }
    return layout(view,provider);
  } catch (e) {
    if (e instanceof CompileError) return { diagnostics:[e.diagnostic] };
    if (e instanceof Error && 'code' in e && e.code === 'ENOENT')
      return { diagnostics:[{ ...start, file:entry, severity:'error', code:'CONTENT_READ', message:'找不到项目根目录' }] };
    if (e instanceof RangeError) return { diagnostics:[{ ...start, file:entry, severity:'error', code:'CONTENT_LIMIT', message:'源文件嵌套过深' }] };
    throw e;
  }
}
