import type { Node } from '@babel/types';
import { fail, scriptPosition } from './source.ts';
import type { Where, Source } from './source.ts';
import type { Provider } from './compiler.ts';
import type { View } from './template.ts';
import { compileExpr, literal, parse, pathOf, identifier } from './expr.ts';
import type { Expr, Scalar, Shape, Typed } from './expr.ts';

export type Definition = {name:string;kind:string;init:Node;loc:Where;source:Source};
export type AssetRef = Where & {background?:boolean;kind:'sounds'|'particles'|'textures'|'blueprints'|'shaders';id?:string};
export type Step = {kind:string;name?:string;value?:Scalar};
export type Binding = {
  id:string; children?:Binding[]; group?:boolean; flow?:boolean; x?:number;y?:number;width?:number;height?:number;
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

function feedback(n:Node,loc:Where,refs:Template['refs'],assets:AssetRef[]) {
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
        const name=pathOf(n.arguments[0]),value=literal(n.arguments[1],loc);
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

export function reactive(root:View,defs:Definition[],provider:Provider,assets:AssetRef[]):Template|undefined {
  const rich=(root.attrs.version??('modal' in root.attrs?'2':'1'))==='2';
  function uses(v:View):boolean {
    return Object.keys(v.attrs).some(k=>k.startsWith('v-') || [':text',':model',':texture',':active',':disabled',':key'].includes(k)) ||
      !!v.attrs['@click'] && !v.action || rich && (
        [':enabled',':progress'].some(k=>k in v.attrs && !Object.hasOwn(provider.states,v.attrs[k])) ||
        [...v.text.matchAll(/\{\{(.*?)\}\}/gs)].some(m=>!Object.hasOwn(provider.states,m[1]))) || v.children.some(uses);
  }
  if (root.tag==='Screen' && !defs.length && !uses(root)) return;
  if (!rich) fail(root.loc,defs.length?'UI_VERSION':'UI_ATTRIBUTE','响应式模板需要 version="2"');
  for (const name of Object.keys(provider.states)) if (!identifier(name)) fail(root.loc,'UI_STATE','响应式变量需要合法标识符 '+name);
  const env = new Map(Object.entries(provider.states));
  const refs:Template['refs']=Object.create(null),computed:Template['computed']=Object.create(null),actionChains:Template['actionChains']=Object.create(null);
  for (const {name,kind,init,loc,source} of defs) {
    if (kind==='chain') {
      if (actionChains[name]) fail(loc,'UI_CHAIN','同一动作只能声明一条反馈链');
      actionChains[name]=feedback(init,source,refs,assets);
      continue;
    }
    if (!identifier(name) || env.has(name)) fail(loc,'UI_STATE','重复或非法变量 '+name);
    if (kind==='ref') {
      refs[name]=literal(init,loc);
      env.set(name,typeof refs[name] as Shape);
    } else {
      if (init.type!=='ArrowFunctionExpression' || init.async || init.params.length) fail(loc,'UI_EXPRESSION','computed 需要无参数箭头函数');
      const v=compileExpr(init.body,env,source);
      computed[name]=v.ir;
      env.set(name,v.type);
    }
  }
  if (Object.keys(refs).length>64 || Object.keys(computed).length>64) fail(root.loc,'CONTENT_LIMIT','最多 64 个 ref 和 64 个 computed');
  const calls=new Set<string>();
  function walk(v:View,outer:Map<string,Shape>,depth:number,repeated=false):Binding {
    const {attrs:a,loc}=v;
    const node:Binding={id:a.id};
    v.binding=node;
    const scope=new Map(outer);
    const expr=(s:string)=>{
      const pos=v.positions.get(s)??loc;
      return compileExpr(parse(s,pos),scope,pos);
    };
    const expect=(e:Typed,type?:Shape)=>{
      if (type?e.type!==type:typeof e.type!=='string') fail(loc,'UI_STATE','表达式类型不匹配，需要 '+(type??'标量'));
      return e.ir;
    };
    if (depth>16) fail(loc,'CONTENT_LIMIT','模板嵌套过深');
    if ('v-for' in a) {
      const match=/^([a-zA-Z_]\w{0,47})\s+in\s+(.+)$/.exec(a['v-for']);
      if (match && root.tag==='Tooltip' && /^item\.(?:compare\.)?(?:stats|details)$/.test(match[2])) a[':key'] ??= match[1];
      if (!match || scope.has(match[1]) || !a[':key']) fail(loc,'UI_LIST','请使用 v-for="item in items" 和 :key="item.id"');
      const list=expr(match[2]);
      if (typeof list.type!=='object' || list.type.type!=='list') fail(loc,'UI_LIST','v-for 需要 list');
      node.listExpr=list.ir;
      node.itemVar=match[1];
      scope.set(match[1],list.type.item);
      const key=expr(a[':key']);
      if (!['string','number'].includes(String(key.type))) fail(loc,'UI_LIST','key 需要字符串或数字');
      node.keyExpr=key.ir;
      repeated=true;
    } else if (':key' in a) fail(loc,'UI_LIST',':key 需要 v-for');
    if (repeated && ['TextInput','ScrollList','ItemSlot'].includes(v.tag)) fail(loc,'UI_LIST','不能重复 '+v.tag);
    if ('v-if' in a) node.visibleExpr=expect(expr(a['v-if']),'boolean');
    if ('v-show' in a) node.showExpr=expect(expr(a['v-show']),'boolean');
    if ('v-model' in a) {
      if (typeof refs[a['v-model']]!=='string') fail(loc,'UI_MODEL','v-model 需要字符串 ref');
      node.refName=a['v-model'];
      a.value=String(refs[node.refName]);
    }
    if (':enabled' in a && ':disabled' in a) fail(loc,'UI_STATE','不能同时指定 enabled 和 disabled');
    if (':enabled' in a) node.enabled=expect(expr(a[':enabled']),'boolean');
    if (':disabled' in a) node.enabled=['!',expect(expr(a[':disabled']),'boolean')];
    if (':active' in a) node.active=expect(expr(a[':active']),'boolean');
    if (':progress' in a) node.progress=expect(expr(a[':progress']),'number');
    if (':model' in a) { node.modelId=expect(expr(a[':model']),'string'); a['model-id']??='dynamic'; }
    if (':texture' in a) { node.textureId=expect(expr(a[':texture']),'string'); a[v.tag==='CooldownRing'?'texture-id':'texture-asset-id']??='dynamic'; }
    if (':text' in a && v.text) fail(loc,'UI_TEXT','不能同时设置 :text 和子文本');
    if (':text' in a) node.text=expect(expr(a[':text']));
    if (v.text.includes('{{')) {
      const parts=v.text.split(/\{\{(.*?)\}\}/gs);
      node.text=parts.reduce<Expr>((ir,s,i)=>s?['+',ir,i%2?expect(expr(s)):s]:ir,'');
      v.text='';
    }
    if (a['@click'] && !v.action) {
      const pos=v.positions.get(a['@click'])??loc;
      const h=parse(a['@click'],pos);
      if (h.type==='AssignmentExpression' && h.operator==='=' && h.left.type==='Identifier' && Object.hasOwn(refs,h.left.name)) {
        node.setRef=h.left.name;
        node.value=expect(compileExpr(h.right,scope,pos),typeof refs[h.left.name] as Shape);
        v.action='local';
      } else if (h.type==='CallExpression' && h.callee.type==='MemberExpression' && !h.callee.computed &&
          h.callee.object.type==='Identifier' && h.callee.property.type==='Identifier' && h.callee.property.name==='execute' && h.arguments.length<=2) {
        const action=v.actions.get(h.callee.object.name)?.id;
        if (!action || action==='local') fail(loc,'UI_ACTION','未声明动作');
        v.action=action;
        if (h.arguments.length) {
          const props=properties(h.arguments[0],loc);
          if (props.size>16) fail(loc,'UI_ACTION','最多 16 个参数');
          node.params=Object.fromEntries([...props].map(([k,n])=>[k,expect(compileExpr(n,scope,pos))]));
        }
        if (h.arguments[1]) {
          if (actionChains[action]) fail(loc,'UI_CHAIN','同一动作只能声明一条反馈链');
          actionChains[action]=feedback(h.arguments[1],pos,refs,assets);
        }
      } else fail(loc,'UI_HANDLER','需要 ref 赋值或已注册动作的 execute 调用');
    }
    if (v.action && !node.setRef) {
      if (v.action==='local') fail(loc,'UI_ACTION','local 为本地赋值保留');
      calls.add(v.action);
    }
    if (v.children.length>64) fail(loc,'CONTENT_LIMIT','每个容器最多 64 个子节点');
    if (v.children.length) node.children=v.children.filter(c=>c.tag!=='ItemSlot').map(c=>walk(c,scope,depth+1,repeated));
    return node;
  }
  const nodes=[walk(root,env,0)];
  for (const key of Object.keys(actionChains)) if (!calls.has(key)) fail(root.loc,'UI_CHAIN','反馈链没有绑定按钮 '+key);
  return {refs,computed,nodes,actionChains};
}
