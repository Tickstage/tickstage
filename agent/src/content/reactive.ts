import { motion } from './motion.ts';
import type { Node } from '@babel/types';
import { fail, scriptPosition } from './source.ts';
import type { Where, Source } from './source.ts';
import type { Provider } from './compiler.ts';
import type { Instance } from './instance.ts';
import type { DiagnosticBag } from './source.ts';
import type { View } from './template.ts';
import { compileExpr, literal, parse, pathOf, identifier } from './expr.ts';
import type { Expr, Scalar, Shape, Typed } from './expr.ts';

export type Definition = {name:string;kind:string;init:Node;loc:Where;source:Source};
export type AssetRef = Where & {background?:boolean;kind:'sounds'|'particles'|'textures'|'blueprints'|'shaders';id?:string};
export type Step = {kind:string;name?:string;value?:Scalar};
export type Binding = {
  motion?:ReturnType<typeof motion>;confirmHost?:string;handoff?:string;
  id:string; children?:Binding[]; group?:boolean; flow?:boolean; x?:number;y?:number;width?:number;height?:number;
  style?:Record<string,Expr>;color?:Expr;locals?:string[];anchor?:string;safeArea?:number;
  flowBox?:number[]; rowHeight?:number; overscan?:number;
  direction?:string;gap?:number;gridCols?:number;columns?:number[];
  visibleExpr?:Expr;showExpr?:Expr;listExpr?:Expr;itemVar?:string;keyExpr?:Expr;refName?:string;
  enabled?:Expr;active?:Expr;text?:Expr;progress?:Expr;modelId?:Expr;textureId?:Expr;
  setRef?:string;value?:Expr;params?:Record<string,Expr>;
};
export type Template = {refs:Record<string,Scalar>;computed:Record<string,Expr>;nodes:Binding[];actionChains:Record<string,Record<string,Step[]>>};

function properties(n:Node,loc:Where) {
  if (n.type!=='ObjectExpression') fail(loc,'UI_ACTION','需要静态对象');
  const props = new Map<string,Node>();
  for (const p of n.properties) {
    if (p.type!=='ObjectProperty' || p.computed || p.key.type!=='Identifier' || !identifier(p.key.name) || props.has(p.key.name))
      fail(loc,'UI_ACTION','参数必须为唯一的静态字段');
    props.set(p.key.name,p.value);
  }
  return props;
}

function feedback(n:Node,loc:Where,refs:Template['refs'],assets:AssetRef[],owner:Instance) {
  const chain:Record<string,Step[]> = Object.create(null);
  for (const [branch,handler] of properties(n,loc)) {
    if (!['onSuccess','onFailure'].includes(branch)) fail(loc,'UI_CHAIN','未知分支 '+branch);
    const body = handler.type==='ArrowFunctionExpression' && !handler.params.length && !handler.async ? handler.body : handler;
    const steps = body.type==='ArrayExpression'?body.elements:body.type==='BlockStatement'?body.body:[body];
    if (steps.length>16) fail(loc,'UI_CHAIN','最多 16 步');
    chain[branch]=steps.map(step=>{
      const n = step?.type==='ExpressionStatement'?step.expression:step;
      if (!n || n.type!=='CallExpression') fail(loc,'UI_CHAIN','仅允许声明式反馈');
      const kinds = new Map([['audio.play','sound'],['effects.play','particles'],['camera.shake','shake'],['toast','toast'],['setRef','setRef'],['close','close']]);
      const kind = kinds.get(pathOf(n.callee));
      if (kind==='close' && !n.arguments.length) return {kind};
      if (kind==='toast' && !n.arguments.length) return {kind,value:''};
      if (kind==='setRef' && n.arguments.length===2) {
        const name=owner.names.get(pathOf(n.arguments[0]))??'',value=literal(n.arguments[1],loc);
        if (owner.locals?.includes(name)) fail(loc,'UI_CHAIN','反馈没有列表项地址，不能赋值局部 ref');
        if (typeof refs[name]===typeof value) return {kind,name,value};
      }
      if (!kind || n.arguments.length!==1) fail(loc,'UI_CHAIN','不支持的反馈动作或参数');
      const value=literal(n.arguments[0],loc);
      if ((kind==='sound'||kind==='particles') && typeof value==='string') {
        const at=scriptPosition(loc,n.arguments[0].loc!.start);
        assets.push({...at,column:at.column+1,kind:kind==='sound'?'sounds':'particles',id:value});
      }
      if (kind==='shake' && typeof value==='number' && value>=0 && value<=1 ||
          kind==='toast' && typeof value==='string' && value.length<=128 ||
          ['sound','particles'].includes(kind) && typeof value==='string' && /^[\w./:-]{1,128}$/.test(value)) return {kind,value};
      fail(loc,'UI_CHAIN','反馈参数不合法');
    });
  }
  return chain;
}

export function reactive(root:View,hasDefs:boolean,provider:Provider,assets:AssetRef[],bag:DiagnosticBag):Template|undefined {
  const rich=(root.attrs.version??('modal' in root.attrs?'2':'1'))==='2';
  function uses(v:View):boolean {
    return v.instance.inputs.size>0 || Object.keys(v.attrs).some(k=>k.startsWith('v-') || ['virtual','row-height','overscan','motion','confirm-host','handoff',':class',':style','safe-area','anchor',':text',':model',':texture',':active',':disabled',':key'].includes(k)) ||
      !!v.attrs['@click'] && !v.action || rich && (
        [':enabled',':progress'].some(k=>k in v.attrs && !Object.hasOwn(provider.states,v.attrs[k])) ||
        [...v.text.matchAll(/\{\{(.*?)\}\}/gs)].some(m=>!Object.hasOwn(provider.states,m[1]))) || v.children.some(uses);
  }
  if (root.tag==='Screen' && !hasDefs && !uses(root)) return;
  if (!rich) fail(root.loc,hasDefs?'UI_VERSION':'UI_ATTRIBUTE','响应式模板需要 version="2"');
  for (const name of Object.keys(provider.states)) if (!identifier(name)) fail(root.loc,'UI_STATE','响应式变量需要合法标识符 '+name);
  const env = new Map(Object.entries(provider.states));
  const refs:Template['refs']=Object.create(null),computed:Template['computed']=Object.create(null),actionChains:Template['actionChains']=Object.create(null);
  // Aliases can share subtrees. Charge each use before serializing the expanded IR.
  let remaining=65536;
  function charge(ir:Expr,loc:Where,depth=0) {
    if (--remaining<0 || depth>24) fail(loc,'CONTENT_LIMIT','展开后表达式超过预算或 24 层');
    if (Array.isArray(ir)) for (const child of ir.slice(1)) charge(child,loc,depth+1);
  }
  const initialized=new Set<Instance>();
  function initialize(owner:Instance,scope:Map<string,Shape>,repeated:boolean) {
    if (initialized.has(owner)) return;
    if (owner.parent) initialize(owner.parent,scope,repeated);
    const {aliases,names}=owner;
    if (repeated && owner.parent) owner.locals=[];
    for (const [key,input] of owner.inputs) {
      const value=compileExpr(input.init,scope,input.loc,0,owner.parent?.aliases);
      charge(value.ir,input.loc);
      if (value.type!==input.type) fail(input.loc,'UI_PROPS',key+' 需要 '+input.type);
      if (input.alias) aliases.set(input.alias,value);
    }
    for (const def of owner.defs) {
      const {kind,init,loc,source}=def;
      if (kind==='chain') {
        if (owner.locals) fail(loc,'UI_CHAIN','列表实例不支持全局反馈链');
        if (actionChains[def.name]) fail(loc,'UI_CHAIN','同一动作只能声明一条反馈链');
        actionChains[def.name]=feedback(init,source,refs,assets,owner);
        continue;
      }
      const name=names.get(def.name)!;
      if (!identifier(def.name) || env.has(name) || Object.hasOwn(refs,name) || Object.hasOwn(computed,name))
        fail(loc,'UI_STATE','重复或非法变量 '+def.name);
      let type:Shape;
      if (kind==='ref') {
        const value=aliases.get(pathOf(init))?.ir??literal(init,loc);
        if (Array.isArray(value)) fail(loc,'UI_LITERAL','ref 初值需要静态标量');
        refs[name]=value;
        owner.locals?.push(name);
        type=typeof value as Shape;
      } else {
        if (init.type!=='ArrowFunctionExpression' || init.async || init.params.length) fail(loc,'UI_EXPRESSION','computed 需要无参数箭头函数');
        const v=compileExpr(init.body,scope,source,0,aliases);
        charge(v.ir,loc);
        if (owner.locals) { aliases.set(def.name,v); continue; }
        computed[name]=v.ir;
        type=v.type;
      }
      aliases.set(def.name,{ir:['get',name],type});
      if (Object.keys(refs).length>64 || Object.keys(computed).length>64) fail(loc,'CONTENT_LIMIT','最多 64 个 ref 和 64 个 computed');
    }
    initialized.add(owner);
  }
  const calls=new Set<string>();
  function walk(v:View,outer:Map<string,Shape>,depth:number,repeated=false):Binding {
    const {attrs:a,loc}=v;
    const node:Binding={id:a.id};
    if ('motion' in a) {
      node.motion=motion(a.motion,loc,provider);
      if (v.tag==='Screen' && (!('modal' in a) || node.motion.some(t=>!['enter','leave'].includes(t.signal)||!['x','y','scale','opacity'].includes(t.track))))
        fail(loc,'UI_MOTION','弹窗宿主支持 enter/leave x、y、scale、opacity');
      if (node.motion.some(t=>t.track==='number') && v.tag!=='Label') fail(loc,'UI_MOTION','number 需要 Label');
      if (v.tag==='div') fail(loc,'UI_MOTION','请在可绘制控件上声明 motion');
    }
    for(const key of ['confirm-host','handoff']) if(key in a) {
      if(depth || (key==='confirm-host')!==('modal' in a && a.modal!=='false') || !/^[a-zA-Z_][\w.-]{0,47}$/.test(a[key])) fail(loc,'UI_MOTION','无效宿主');
      node[key==='handoff'?'handoff':'confirmHost']=a[key];
    }
    v.binding=node;
    const scope=new Map(outer);
    const owner=(key:string)=>v.owners.get(key)??v.instance;
    const expr=(s:string,key:string)=>{
      initialize(owner(key),scope,repeated);
      const pos=v.positions.get(s)??loc;
      return compileExpr(parse(s,pos),scope,pos,0,owner(key).aliases);
    };
    const expect=(e:Typed,type?:Shape)=>{
      if (type?e.type!==type:typeof e.type!=='string') fail(loc,'UI_STATE','表达式类型不匹配，需要 '+(type??'标量'));
      return e.ir;
    };
    if (depth>16) fail(loc,'CONTENT_LIMIT','模板嵌套过深');
    if ('v-for' in a) {
      const match=/^([a-zA-Z_]\w{0,47})\s+in\s+(.+)$/.exec(a['v-for']);
      if (match && root.tag==='Tooltip' && /^item\.(?:compare\.)?(?:stats|details)$/.test(match[2])) a[':key'] ??= match[1];
      if (!match || scope.has(match[1]) || owner('v-for').names.has(match[1]) || !a[':key']) fail(loc,'UI_LIST','请使用 v-for="item in items" 和 :key="item.id"');
      const list=expr(match[2],'v-for');
      if (typeof list.type!=='object' || list.type.type!=='list') fail(loc,'UI_LIST','v-for 需要 list');
      node.listExpr=list.ir;
      node.itemVar=match[1];
      scope.set(match[1],list.type.item);
      const key=expr(a[':key'],':key');
      if (!['string','number'].includes(String(key.type))) fail(loc,'UI_LIST','key 需要字符串或数字');
      node.keyExpr=key.ir;
      repeated=true;
    } else if (':key' in a) fail(loc,'UI_LIST',':key 需要 v-for');
    const fresh=!initialized.has(v.instance);
    initialize(v.instance,scope,repeated);
    for(const t of node.motion??[]) if(t.signal.startsWith('change:')) {
      const key=t.signal.slice(7), alias=v.instance.aliases.get(key);
      const name=v.instance.names.get(key)??key;
      if (!['string','number','boolean'].includes(String(alias?.type??provider.states[key])) ||
          !(Object.hasOwn(refs,name)||Object.hasOwn(computed,name)||Object.hasOwn(provider.states,name)) ||
          v.instance.locals?.includes(name)) fail(loc,'UI_MOTION','change 需要全局标量 '+key);
      t.signal='change:'+name;
    }
    if (fresh && v.instance.locals?.length) node.locals=v.instance.locals;
    if (a[':style']!==undefined || a[':class']!==undefined) {
      const fields=(key:string)=>{
        const result=new Map<string,Typed>();
        if (!(key in a)) return result;
        const pos=v.positions.get(a[key])??loc;
        for (const [name,ast] of properties(parse(a[key],pos),pos)) {
          const value=compileExpr(ast,scope,pos,0,owner(key).aliases);
          charge(value.ir,pos);
          result.set(name,value);
        }
        return result;
      };
      v.dynamic={classes:fields(':class'),style:fields(':style')};
    }
    if (repeated && ['TextInput','ScrollList','ItemSlot'].includes(v.tag)) fail(loc,'UI_LIST','不能重复 '+v.tag);
    if ('v-if' in a) node.visibleExpr=expect(expr(a['v-if'],'v-if'),'boolean');
    if ('v-show' in a) node.showExpr=expect(expr(a['v-show'],'v-show'),'boolean');
    if ('v-model' in a) {
      const model=owner('v-model').names.get(a['v-model'])??'';
      if (typeof refs[model]!=='string') fail(loc,'UI_MODEL','v-model 需要字符串 ref');
      node.refName=model;
      a.value=String(refs[node.refName]);
    }
    if (':enabled' in a && ':disabled' in a) fail(loc,'UI_STATE','不能同时指定 enabled 和 disabled');
    if (':enabled' in a) node.enabled=expect(expr(a[':enabled'],':enabled'),'boolean');
    if (':disabled' in a) node.enabled=['!',expect(expr(a[':disabled'],':disabled'),'boolean')];
    if (':active' in a) node.active=expect(expr(a[':active'],':active'),'boolean');
    if (':progress' in a) node.progress=expect(expr(a[':progress'],':progress'),'number');
    if (':model' in a) { node.modelId=expect(expr(a[':model'],':model'),'string'); a['model-id']??='dynamic'; }
    if (':texture' in a) { node.textureId=expect(expr(a[':texture'],':texture'),'string'); a[v.tag==='CooldownRing'?'texture-id':'texture-asset-id']??='dynamic'; }
    if (':text' in a && v.text) fail(loc,'UI_TEXT','不能同时设置 :text 和子文本');
    if (':text' in a) node.text=expect(expr(a[':text'],':text'));
    if (v.text.includes('{{')) {
      const parts=v.text.split(/\{\{(.*?)\}\}/gs);
      node.text=parts.reduce<Expr>((ir,s,i)=>s?['+',ir,i%2?expect(expr(s,'text')):s]:ir,'');
      v.text='';
    }
    if (a['@click'] && !v.action) {
      const pos=v.positions.get(a['@click'])??loc;
      const h=parse(a['@click'],pos);
      const handler=owner('@click');
      if (h.type==='AssignmentExpression' && h.operator==='=' && h.left.type==='Identifier' && Object.hasOwn(refs,handler.names.get(h.left.name)??'')) {
        node.setRef=handler.names.get(h.left.name)!;
        node.value=expect(compileExpr(h.right,scope,pos,0,handler.aliases),typeof refs[node.setRef] as Shape);
        v.action='local';
      } else if (h.type==='CallExpression' && h.callee.type==='MemberExpression' && !h.callee.computed &&
          h.callee.object.type==='Identifier' && h.callee.property.type==='Identifier' && h.callee.property.name==='execute' && h.arguments.length<=2) {
        const action=v.actions.get(h.callee.object.name)?.id;
        if (!action || action==='local') fail(loc,'UI_ACTION','未声明动作');
        v.action=action;
        if (h.arguments.length) {
          const props=properties(h.arguments[0],loc);
          if (props.size>16) fail(loc,'UI_ACTION','最多 16 个参数');
          node.params=Object.fromEntries([...props].map(([k,n])=>[k,expect(compileExpr(n,scope,pos,0,handler.aliases))]));
        }
        if (h.arguments[1]) {
          if (actionChains[action]) fail(loc,'UI_CHAIN','同一动作只能声明一条反馈链');
          actionChains[action]=feedback(h.arguments[1],pos,refs,assets,handler);
        }
      } else fail(loc,'UI_HANDLER','需要 ref 赋值或已注册动作的 execute 调用');
    }
    if (v.action && !node.setRef) {
      if (v.action==='local') fail(loc,'UI_ACTION','local 为本地赋值保留');
      calls.add(v.action);
    }
    for (const key of ['text','value','visibleExpr','showExpr','enabled','active','progress','listExpr','keyExpr','textureId','modelId'] as const)
      if (node[key]!==undefined) charge(node[key],loc);
    for (const value of Object.values(node.params??{})) charge(value,loc);
    if (v.children.length>64) fail(loc,'CONTENT_LIMIT','每个容器最多 64 个子节点');
    if (v.children.length) {
      node.children=[];
      for (const child of v.children) {
        if (child.tag==='ItemSlot') {
          if (repeated) fail(child.loc,'UI_LIST','不能重复 ItemSlot');
          initialize(child.instance,scope,repeated);
          continue;
        }
        const binding=bag.recover(()=>walk(child,scope,depth+1,repeated));
        if (binding) node.children.push(binding);
        else child.invalid=true;
      }
    }
    if ('virtual' in a) {
      const row=node.children?.[0];
      node.rowHeight=Number(a['row-height']);
      node.overscan=Number(a.overscan??2);
      if (!['','true','virtual'].includes(a.virtual) || node.children?.length!==1 || !row?.listExpr || row.visibleExpr!==undefined ||
          !Number.isInteger(node.rowHeight)||node.rowHeight<1||node.rowHeight>255||
          !Number.isInteger(node.overscan)||node.overscan<0||node.overscan>16)
        fail(loc,'UI_LIST','virtual 需要单个 v-for 行、row-height 1..255 和 overscan 0..16，请先过滤数据');
    } else if ('overscan' in a || 'row-height' in a) fail(loc,'UI_LIST','需要 virtual');
    return node;
  }
  const nodes=[walk(root,env,0)];
  if (!bag.errors.length) for (const key of Object.keys(actionChains)) if (!calls.has(key)) fail(root.loc,'UI_CHAIN','反馈链没有绑定按钮 '+key);
  return {refs,computed,nodes,actionChains};
}
