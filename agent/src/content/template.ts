import { vector, type Vectors } from './inline-svg.ts';
import { literal } from './expr.ts';
import { designNode, designRoot } from './design.ts';
import { parse as parseVue, NodeTypes } from '@vue/compiler-dom';
import type { ElementNode, TemplateChildNode } from '@vue/compiler-dom';
import { parse as parseTs } from '@babel/parser';
import { derived, propsOf, inputsOf, applyDefaults } from './instance.ts';
import type { Instance, ProviderActionId, ComponentDefId } from './instance.ts';
import { at, fail, DiagnosticBag } from './source.ts';
import type { Where, Source, Reader } from './source.ts';
import { parseCss, select } from './style.ts';

import type { Definition, Binding } from './reactive.ts';

import { hosts } from './hosts.ts';

const host = ['id','class','style','version','provider','ttl','priority'];
const common = ['motion',':style',':class','id','class','style','v-if','v-show','v-for',':key',':active'];
export const COMPONENTS: Record<string,string[]> = {
  CooldownRing: [...common,':progress','progress','ring-color','ring-color-argb','track-color','track-color-argb','text','thickness',':text','texture-id','src',':texture'],
  Clip: [...common,'src','audio','autoplay','loop','fit','tint'],
  Svg: [...common,'width','height','viewBox','scale','fit','tint'],
  Image: [...common,'shader',':texture','src','texture-asset-id','fit','tint'],
  TextInput: [...common,'v-model','placeholder','value','max-length','focused-color'],
  ScrollList: [...common,'content-height','scroll-bar-color','virtual','row-height','overscan'],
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
  Button: [...common,'toggle','shader',':disabled',':text','@click',':enabled'],
  ProgressBar: [...common,':progress','progress'],
};

for (const tag of ['Screen','Container','Hud']) COMPONENTS[tag].push(':style',':class','safe-area');
for (const tag of ['Screen','Container']) COMPONENTS[tag].push('anchor','confirm-host','handoff');
COMPONENTS.Screen.push('motion');
for (const tag of ['Screen','Radial','Hud']) COMPONENTS[tag].push(...designRoot);
for (const tag of ['Panel','Button','TextInput','Image','Label']) COMPONENTS[tag].push(...designNode);

export type View = {
  tag: string;
  attrs: Record<string,string>;
  loc: Where;
  sheet:ReturnType<typeof parseCss>;
  dynamic?:{classes:Map<string,import('./expr.ts').Typed>;style:Map<string,import('./expr.ts').Typed>};
  style: ReturnType<typeof select>;
  children: View[];
  text: string;
  action?: ProviderActionId;
  instance:Instance;
  owners:Map<string,Instance>;
  slots?:Map<string,View>;
  actions:Map<string,{id:string;loc:Where}>;
  invalid?:boolean;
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
  let props:ReturnType<typeof propsOf>|undefined;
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
      if (init?.type==='CallExpression' && init.callee.type==='Identifier' && ['defineProps','withDefaults'].includes(init.callee.name)) {
        if (props) fail(loc,'UI_PROPS','重复 defineProps');
        if (init.callee.name==='withDefaults') {
          const [decl,defaults]=init.arguments;
          if (init.arguments.length!==2 || init.typeParameters || decl.type!=='CallExpression' ||
              decl.callee.type!=='Identifier' || decl.callee.name!=='defineProps')
            fail(loc,'UI_PROPS','withDefaults 需要 defineProps 和静态对象');
          props=propsOf(id,decl,loc);
          applyDefaults(props,defaults,loc);
        } else props=propsOf(id,init,loc);
        continue;
      }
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
  return { actions, imports, defs, props:props??new Map() };
}

function readUnit(file: Source, read: Reader, bag:DiagnosticBag) {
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
  return { source,root, sheet:style ? parseCss(style,false,bag) : [], ...bindings(script ?? {...file,text:''},read) };
}

type Unit = ReturnType<typeof readUnit>;

export function expand(file: Source, read: Reader, bag=new DiagnosticBag(),vectors:Vectors=new Map()) {
  const units = new Map<ComponentDefId,Unit>();
  const visiting = new Set<string>();
  let count = 0, instances=0, states=0;
  let hasDefs=false;

  const deferred=new WeakMap<View,(vars:Map<string,string>)=>string>();
  function unit(src: Source, caller?: View): View {
    if (visiting.has(src.file)) fail(caller?.loc ?? src, 'COMPONENT_CYCLE', '组件循环引用 ' + src.file);
    if (++instances>512 || visiting.size>=32) fail(src,'CONTENT_LIMIT','组件实例数量或嵌套超限');
    visiting.add(src.file);
    try {
      const u = units.get(src.file) ?? readUnit(src,read,bag);
      units.set(src.file,u);
      const id=caller?.attrs.id??'';
      if (caller && !caller.attrs.id && (u.defs.length || u.props.size))
        fail(caller.loc,'UI_ID','有状态或声明 props 的组件需要显式实例 id');
      const inputs=inputsOf(u.props,caller?.attrs??{},caller?.positions??new Map(),caller?.loc??src);
      const instance:Instance={file:src.file,id,parent:caller?.instance,inputs,defs:u.defs,aliases:new Map(),names:new Map()};
      for (const def of u.defs) {
        if (def.kind!=='chain') {
          if (++states>128) fail(def.loc,'CONTENT_LIMIT','实例状态超过 128');
          instance.names.set(def.name,caller?derived(JSON.stringify([src.file,id]),def.name,true):def.name);
        }
        hasDefs=true;
      }
      const slots=caller?.slots??new Map<string,View>();
      if (caller && (caller.children.length || caller.text)) {
        if (slots.has('default')) fail(caller.loc,'UI_SLOT','重复默认插槽');
        slots.set('default',caller);
      }
      const result=element(u.root,u,instance,slots,caller);
      if (slots.size) fail(caller?.loc??src,'UI_SLOT','没有对应插槽 '+[...slots.keys()].join(', '));
      return result;
    } finally { visiting.delete(src.file); }
  }

  function element(el:ElementNode,u:Unit,instance:Instance,slots:Map<string,View>,caller?:View):View {
    const attrs = attrsOf(el);
    for (const key of Object.keys(attrs)) {
      const normalized = key.replace(/[A-Z]/g,c=>'-'+c.toLowerCase());
      if (normalized!==key && COMPONENTS[el.tag]?.includes(normalized)) {
        if (normalized in attrs) fail(at(u.source,el.loc.start),'UI_ATTRIBUTE','属性重复 '+normalized);
        attrs[normalized] = attrs[key];
        delete attrs[key];
      }
    }
    const local={...attrs};
    if (caller) Object.assign(attrs,caller.attrs);
    else if (instance.parent && attrs.id) {
      if (!/^[a-zA-Z_][\w.-]{0,47}$/.test(attrs.id)) fail(at(u.source,el.loc.start),'UI_ID','非法局部 ID');
      attrs.id=derived(instance.id,attrs.id);
    }
    const loc = caller?.loc ?? at(u.source,el.loc.start,attrs.id);
    if (++count > 512) fail(loc,'CONTENT_LIMIT','展开后组件数量超过 512');
    const inline = el.props.find(p=>p.type===NodeTypes.ATTRIBUTE && p.name==='style');
    const origin = inline?.type===NodeTypes.ATTRIBUTE && inline.value ? at(u.source,inline.value.loc.start,attrs.id) : loc;
    const style = select(u.sheet,el.tag,local,origin,el === u.root,bag);
    if (caller) for (const [k,d] of caller.style) style.set(k,d);
    const positions=new Map<string,Where>();
    for (const p of el.props) if (p.type===NodeTypes.DIRECTIVE && p.exp)
      positions.set(p.exp.loc.source.trim(),at(u.source,p.exp.loc.start,attrs.id));
    for (const p of el.props) if (p.type===NodeTypes.ATTRIBUTE && p.value && (u.imports.has(el.tag) || ['src','texture-asset-id','model-id','texture-id','textureAssetId','textureId','modelId'].includes(p.name))) {
      const pos=at(u.source,p.value.loc.start,attrs.id);
      positions.set('attr:'+p.name,{...pos,column:pos.column+Number(/^["']/.test(p.value.loc.source))});
      positions.set('asset:'+p.value.content,{...pos,column:pos.column+Number(/^["']/.test(p.value.loc.source))});
    }
    if (caller) for (const [key,pos] of caller.positions) positions.set(key,pos);
    const owners=new Map<string,Instance>();
    if (caller) for (const key of Object.keys(caller.attrs)) owners.set(key,caller.owners.get(key)??caller.instance);
    const view: View = { sheet:caller?.attrs[':class']?caller.sheet:u.sheet,instance,owners,tag:el.tag==='Container'?'Screen':el.tag, attrs, loc, style, positions, actions:caller?.attrs['@click']?caller.actions:u.actions, text:'', children:[] };
    const imported = u.imports.get(el.tag);
    if (!imported && !Object.hasOwn(COMPONENTS,el.tag))
      fail(loc,'UI_COMPONENT','未识别的组件 ' + el.tag,'检查组件名和 import 语句');
    if (!imported) for (const key of Object.keys(attrs)) {
      const plain=key.slice(1);
      if (key.startsWith(':') && !COMPONENTS[el.tag].includes(key) && COMPONENTS[el.tag].includes(plain) &&
          !['id','style','class','version','provider'].includes(plain)) {
        const input=[...instance.inputs.values()].find(i=>i.alias===attrs[key]);
        if (!input || plain in attrs) fail(loc,'UI_ATTRIBUTE','静态属性需要唯一的字面量 prop '+plain);
        const value=literal(input.init,input.loc);
        attrs[plain]=String(value);
        positions.set('asset:'+attrs[plain],{...input.loc,node:attrs.id});
        delete attrs[key];
        continue;
      }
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
    function append(target:View,children:TemplateChildNode[]) {
      for (const child of children) {
        const pos=at(u.source,child.loc.start,attrs.id);
        if (child.type===NodeTypes.COMMENT) continue;
        if (child.type===NodeTypes.TEXT) target.text+=child.content;
        else if (child.type===NodeTypes.INTERPOLATION) {
          const expr=child.content.loc.source.trim();
          target.positions.set(expr,at(u.source,child.content.loc.start,attrs.id));
          target.text+='{{'+expr+'}}';
        } else if (child.type===NodeTypes.ELEMENT && child.tag==='slot') {
          const a=attrsOf(child), name=a.name??'default';
          if (!instance.parent || Object.keys(a).some(k=>k!=='name') || !/^[\w-]+$/.test(name))
            fail(pos,'UI_SLOT','需要静态 slot 名称');
          const supplied=slots.get(name);
          if (supplied) {
            slots.delete(name);
            if (supplied.text) {
              target.text+=supplied.text;
              target.owners.set('text',supplied.owners.get('text')??supplied.instance);
              for (const [key,value] of supplied.positions) target.positions.set(key,value);
            }
            target.children.push(...supplied.children);
          } else append(target,child.children);
        } else if (child.type===NodeTypes.ELEMENT && imported && child.tag==='template') {
          const [key]=Object.keys(attrsOf(child));
          if (child.props.length!==1 || !/^#[\w-]+$/.test(key) || attrsOf(child)[key] || target.slots?.has(key.slice(1)))
            fail(pos,'UI_SLOT','需要唯一静态 <template #name>');
          const slot:View={...target,text:'',children:[],positions:new Map(),owners:new Map()};
          append(slot,child.children);
          slot.text=slot.text.trim();
          (target.slots??=new Map()).set(key.slice(1),slot);
        } else if (child.type===NodeTypes.ELEMENT) {
          const node=bag.recover(()=>element(child,u,instance,slots));
          if (node) target.children.push(node);
        } else fail(pos,'TEMPLATE_NODE','不支持的模板节点');
      }
    }
    if (el.tag==='Svg') {
      view.tag='Image';
      const geometry={...attrs};
      deferred.set(view,vars=>vector(el.children,geometry,instance,loc,vectors,vars));
      for(const key of ['width','height']) if(!style.has(key)) style.set(key,{value:attrs[key]+'px',loc});
      delete attrs.width;delete attrs.height;delete attrs.viewBox;delete attrs.scale;
    } else append(view,el.children);
    view.text=view.text.trim();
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
  // Component roots inherit the caller's static custom properties.
  function bake(node:View,inherited:Map<string,string>) {
    const vars=new Map(inherited);
    for (const [name,d] of node.style) if (name.startsWith('--')) vars.set(name,d.value);
    const render=deferred.get(node);
    if (render) node.attrs.src=render(vars);
    for (const child of node.children) bake(child,vars);
  }
  bake(view,new Map());
  const actions = [...units.values()].flatMap(u => [...u.actions.values()]);
  return {view,actions,hasDefs};
}
