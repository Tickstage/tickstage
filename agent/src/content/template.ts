import { designNode, designRoot } from './design.ts';
import { parse as parseVue, NodeTypes } from '@vue/compiler-dom';
import type { ElementNode, TemplateChildNode } from '@vue/compiler-dom';
import { parse as parseTs } from '@babel/parser';
import { at, fail } from './source.ts';
import type { Where, Source, Reader } from './source.ts';
import { parseCss, select } from './style.ts';

import type { Definition, Binding } from './reactive.ts';

import { hosts } from './hosts.ts';

const host = ['id','class','style','version','provider','ttl','priority'];
const common = ['id','class','style','v-if','v-show','v-for',':key',':active'];
export const COMPONENTS: Record<string,string[]> = {
  CooldownRing: [...common,':progress','progress','ring-color','ring-color-argb','track-color','track-color-argb','text','thickness',':text','texture-id','src',':texture'],
  Clip: [...common,'src','audio','autoplay','loop','fit','tint'],
  Image: [...common,'shader',':texture','src','texture-asset-id','fit','tint'],
  TextInput: [...common,'v-model','placeholder','value','max-length','focused-color'],
  ScrollList: [...common,'content-height','scroll-bar-color'],
  ModelView: [...common,':model','src','model-id','anim-clip','auto-rotate','yaw','pitch','scale'],
  WorldPanel: [...host,'anchor','entity','yaw','scale','distance','interactive'],
  Toast: [...host,'dedupe'],
  Radial: [...host,'key'],
  Overlay: [...host,'key'],
  TimingBar: common,
  Hud: ['hide','id','class','style','version','provider','anchor','offset-x','offset-y'],
  Tooltip: ['id','class','style','version','match-rarity'],
  Container: ['id','class','style','version','provider','title','inventory-x','inventory-y','match-title','match-size','match-type'],
  Screen: ['id','class','style','version','modal','provider','title','inventory-x','inventory-y'],
  ItemSlot: ['slot','id','class','style','index','label','locked'],
  Label: [...common,':text'], Panel: [...common,'shader'], div: common,
  Button: [...common,'shader',':disabled',':text','@click',':enabled'],
  ProgressBar: [...common,':progress','progress'],
};

for (const tag of ['Screen','Radial','Hud']) COMPONENTS[tag].push(...designRoot);
for (const tag of ['Panel','Button','TextInput','Image','Label']) COMPONENTS[tag].push(...designNode);

export type View = {
  tag: string;
  attrs: Record<string,string>;
  loc: Where;
  style: ReturnType<typeof select>;
  children: View[];
  text: string;
  action?: string;
  actions:Map<string,{id:string;loc:Where}>;
  binding?:Binding;
  positions:Map<string,Where>;
};

function parse(source: Source, sfc: boolean) {
  return parseVue(source.text, {
    parseMode: sfc ? 'sfc' : 'html',
    onError(e) { fail(at(source, e.loc?.start ?? {line:1,column:1}), 'TEMPLATE_PARSE', e.message); }
  }).children;
}

function attrsOf(el: ElementNode) {
  const attrs: Record<string,string> = Object.create(null);
  for (const p of el.props) {
    if (p.type === NodeTypes.ATTRIBUTE) attrs[p.name] = p.value?.content ?? '';
    else attrs[p.rawName ?? 'v-' + p.name] = p.exp?.loc.source.trim() ?? '';
  }
  return attrs;
}

function singleRoot(nodes: TemplateChildNode[], loc: Where) {
  const roots = nodes.filter(n => n.type !== NodeTypes.COMMENT);
  if (roots.length !== 1 || roots[0].type !== NodeTypes.ELEMENT)
    fail(loc, 'TEMPLATE_ROOT', '模板必须有一个根元素');
  return roots[0];
}

function bindings(source: Source, read: Reader) {
  let ast;
  try {
    ast = parseTs(source.text, { sourceType:'module', plugins:['typescript'] });
  } catch (error) {
    const e = error as SyntaxError & { loc: {line:number;column:number} };
    if (!e.loc) throw error;
    fail(at(source,{line:e.loc.line,column:e.loc.column + 1}), 'TS_PARSE', e.message);
  }
  const actions = new Map<string,{ id:string; loc:Where }>();
  const defs:Definition[]=[];
  const imports = new Map<string,Source>();
  for (const s of ast.program.body) {
    const loc = at(source,{ line:s.loc!.start.line, column:s.loc!.start.column + 1 });
    if (s.type === 'ImportDeclaration' && s.specifiers.length === 1 &&
        s.specifiers[0].type === 'ImportDefaultSpecifier' && s.source.value.endsWith('.tick') &&
        s.importKind !== 'type' && !s.attributes?.length) {
      const name = s.specifiers[0].local.name;
      if (Object.hasOwn(COMPONENTS,name) || name === 'useAction' || name === 'slot')
        fail(loc, 'TS_IMPORT', '不能覆盖内置名称 ' + name);
      imports.set(name, read(s.source.value, loc));
      continue;
    }
    if (s.type === 'VariableDeclaration' && s.kind === 'const' && s.declarations.length === 1) {
      const { id,init } = s.declarations[0];
      if (id.type==='Identifier' && !id.typeAnnotation && init?.type==='CallExpression' && init.callee.type==='Identifier' &&
          ['ref','computed'].includes(init.callee.name) && !init.typeParameters && init.arguments.length===1) {
        defs.push({name:id.name,kind:init.callee.name,init:init.arguments[0],loc,source});
        continue;
      }
      if (id.type === 'Identifier' && !id.typeAnnotation && id.name !== 'useAction' &&
          init?.type === 'CallExpression' && init.callee.type === 'Identifier' &&
          init.callee.name === 'useAction' && !init.typeParameters && [1,2].includes(init.arguments.length) &&
          init.arguments[0].type === 'StringLiteral') {
        if (init.arguments[1]) defs.push({name:init.arguments[0].value,kind:'chain',init:init.arguments[1],loc,source});
        actions.set(id.name,{ id:init.arguments[0].value,loc });
        continue;
      }
    }
    fail(loc, 'TS_UNSUPPORTED', '不允许执行动态脚本', "仅支持组件导入及 ref、computed、useAction 的 const 声明");
  }
  return { actions, imports, defs };
}

function readUnit(file: Source, read: Reader) {
  const blocks = new Map<string, Source>();
  for (const n of parse(file,true)) {
    if (n.type === NodeTypes.COMMENT) continue;
    const loc = at(file,n.loc.start);
    if (n.type !== NodeTypes.ELEMENT || !['template','style','script'].includes(n.tag) || blocks.has(n.tag))
      fail(loc,'SFC_BLOCK','仅支持各一个 template、style scoped、script setup lang="ts"');
    const attrs = attrsOf(n);
    const allowed = n.tag === 'style' ? ['scoped','src'] : n.tag === 'script' ? ['setup','lang','src'] : ['src'];
    if (Object.keys(attrs).some(k=>!allowed.includes(k)) ||
        (n.tag === 'script' && (attrs.lang !== 'ts' || attrs.setup !== '')) ||
        (n.tag === 'style' && attrs.scoped !== ''))
      fail(loc,'SFC_ATTR','检查 ' + n.tag + ' 标签属性','使用 <style scoped> 或 <script setup lang="ts">');
    const inner = n.innerLoc!;
    if ('src' in attrs && inner.source.trim()) fail(loc,'SFC_SRC','src 和内嵌内容不能同时使用');
    blocks.set(n.tag, 'src' in attrs ? read(attrs.src,loc) : { ...at(file,inner.start), text:inner.source });
  }
  const source = blocks.get('template');
  if (!source) fail(file,'SFC_TEMPLATE','缺少 template');
  const script = blocks.get('script');
  const style = blocks.get('style');
  const root = singleRoot(parse(source,false),source);
  return { source,root, sheet:style ? parseCss(style) : [], ...bindings(script ?? {...file,text:''},read) };
}

type Unit = ReturnType<typeof readUnit>;

export function expand(file: Source, read: Reader) {
  const units = new Map<string,Unit>();
  const visiting = new Set<string>();
  let count = 0;

  function unit(src: Source, caller?: View): View {
    if (visiting.has(src.file)) fail(caller?.loc ?? src, 'COMPONENT_CYCLE', '组件循环引用 ' + src.file);
    visiting.add(src.file);
    const u = units.get(src.file) ?? readUnit(src,read);
    units.set(src.file,u);
    const result = element(u.root,u,caller);
    visiting.delete(src.file);
    return result;
  }

  function element(el: ElementNode, u: Unit, caller?: View): View {
    const attrs = attrsOf(el);
    for (const key of Object.keys(attrs)) {
      const normalized = key.replace(/[A-Z]/g,c=>'-'+c.toLowerCase());
      if (normalized!==key && COMPONENTS[el.tag]?.includes(normalized)) {
        if (normalized in attrs) fail(at(u.source,el.loc.start),'UI_ATTRIBUTE','属性重复 '+normalized);
        attrs[normalized] = attrs[key];
        delete attrs[key];
      }
    }
    if (caller) Object.assign(attrs,caller.attrs);
    const loc = caller?.loc ?? at(u.source,el.loc.start,attrs.id);
    if (++count > 512) fail(loc,'CONTENT_LIMIT','展开后组件数量超过 512');
    const inline = el.props.find(p=>p.type===NodeTypes.ATTRIBUTE && p.name==='style');
    const origin = inline?.type===NodeTypes.ATTRIBUTE && inline.value ? at(u.source,inline.value.loc.start,attrs.id) : loc;
    const style = select(u.sheet,el.tag,attrs,origin,el === u.root);
    if (caller) for (const [k,d] of caller.style) style.set(k,d);
    const positions=new Map<string,Where>();
    for (const p of el.props) if (p.type===NodeTypes.DIRECTIVE && p.exp)
      positions.set(p.exp.loc.source.trim(),at(u.source,p.exp.loc.start,attrs.id));
    for (const p of el.props) if (p.type===NodeTypes.ATTRIBUTE && p.value && ['src','texture-asset-id','model-id','texture-id','textureAssetId','textureId','modelId'].includes(p.name)) {
      const pos=at(u.source,p.value.loc.start,attrs.id);
      positions.set('asset:'+p.value.content,{...pos,column:pos.column+Number(/^["']/.test(p.value.loc.source))});
    }
    if (caller) for (const [key,pos] of caller.positions) positions.set(key,pos);
    const view: View = { tag:el.tag==='Container'?'Screen':el.tag, attrs, loc, style, positions, actions:caller?.actions??u.actions, text:'', children:[] };
    const imported = u.imports.get(el.tag);
    if (!imported && !Object.hasOwn(COMPONENTS,el.tag))
      fail(loc,'UI_COMPONENT','未识别的组件 ' + el.tag,'检查组件名和 import 语句');
    if (!imported) for (const key of Object.keys(attrs)) {
      if (!COMPONENTS[el.tag].includes(key)) fail(loc,'UI_ATTRIBUTE','不支持属性 ' + key,COMPONENTS[el.tag].join(', '));
    }
    if (el.tag==='Clip') {
      if (!/^clip\/[\w-]{1,64}$/.test(attrs.src) || ('audio' in attrs && !/^sound\/[\w-]{1,64}$/.test(attrs.audio)))
        fail(loc,'UI_ATTRIBUTE','Clip 需要 clip/名称 和可选的 sound/名称');
      for (const name of ['autoplay','loop']) if (name in attrs && !['','true','false'].includes(attrs[name]))
        fail(loc,'UI_ATTRIBUTE','无效的 '+name);
      view.tag='Image';
    }
    if ('@click' in attrs) {
      view.action = caller?.action ?? u.actions.get(attrs['@click'])?.id;
      if (!view.action && /^[\w$]+$/.test(attrs['@click'])) fail(loc,'UI_HANDLER','未声明动作 ' + attrs['@click'],'在 script 中用 const 声明 useAction 绑定');
    }
    let hasSlot = false;
    for (const child of el.children) {
      const pos = at(u.source,child.loc.start,attrs.id);
      if (child.type === NodeTypes.COMMENT) continue;
      if (child.type === NodeTypes.TEXT) view.text += child.content;
      else if (child.type === NodeTypes.INTERPOLATION) view.text += '{{' + child.content.loc.source.trim() + '}}';
      else if (child.type === NodeTypes.ELEMENT && child.tag === 'slot') {
        if (!caller || hasSlot || child.props.length || child.children.length) fail(pos,'UI_SLOT','组件仅支持单个默认 <slot />');
        hasSlot = true;
        view.text += caller.text;
        view.children.push(...caller.children);
      } else if (child.type === NodeTypes.ELEMENT) view.children.push(element(child,u));
      else fail(pos,'TEMPLATE_NODE','不支持的模板节点');
    }
    view.text = view.text.trim();
    if (caller && (caller.text || caller.children.length) && !hasSlot) fail(loc,'UI_SLOT','组件没有 <slot /> 接收内容');
    if (imported) return unit(imported,view);
    if (view.tag==='CooldownRing' && 'text' in attrs) {
      if (view.text || ':text' in attrs) fail(loc,'UI_TEXT','不能同时设置 text 和其他文字');
      view.text=attrs.text;
    }
    if (view.children.length && ![...hosts,'Screen','Hud','Tooltip','div','Panel','ScrollList'].includes(view.tag))
      fail(loc,'UI_CHILDREN',view.tag + ' 不能包含控件');
    if (view.text && !['Label','Button','CooldownRing'].includes(view.tag)) fail(loc,'UI_TEXT',view.tag + ' 不能包含文字');
    return view;
  }

  const view = unit(file);
  const actions = [...units.values()].flatMap(u => [...u.actions.values()]);
  return {view,actions,defs:[...units.values()].flatMap(u=>u.defs)};
}
