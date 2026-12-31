import type { Node } from '@babel/types';
import { createHash } from 'node:crypto';
import { fail } from './source.ts';
import type { Where } from './source.ts';
import { identifier, literal, parse } from './expr.ts';
import type { Scalar, Typed } from './expr.ts';
import type { Definition } from './reactive-contract.ts';

export type ComponentDefId = string;
export type ComponentInstanceId = string;
export type NodeId = string;
export type ProviderActionId = string;

type Prop = {type:'number'|'string'|'boolean';required:boolean;alias?:string;fallback?:Scalar};
type Input = Prop & {init:Node;loc:Where};
export type Instance = {
  file:ComponentDefId; id:ComponentInstanceId; parent?:Instance;
  locals?:string[]; defs:Definition[]; inputs:Map<string,Input>; aliases:Map<string,Typed>; names:Map<string,string>;
};

export function derived(instance:ComponentInstanceId, name:string, state=false):NodeId {
  const key=JSON.stringify([instance,name]);
  const hash=createHash('sha256').update(key).digest('hex').slice(0,16);
  if (state) return '_i'+hash+'_'+name.slice(0,28);
  const id=instance+'.'+name;
  return id.length<=48?id:'_n'+hash+'_'+name.slice(0,28);
}

export function propsOf(id:Node, call:Extract<Node,{type:'CallExpression'}>,loc:Where) {
  const props=new Map<string,Prop>();
  const type=call.typeParameters?.params[0];
  if (call.arguments.length || call.typeParameters?.params.length!==1 || type?.type!=='TSTypeLiteral' ||
      id.type!=='Identifier' && id.type!=='ObjectPattern' || id.typeAnnotation)
    fail(loc,'UI_PROPS','使用 const props = defineProps<{ title: string }>() 或静态解构');
  if (type.members.length>64) fail(loc,'CONTENT_LIMIT','最多 64 个 prop');
  for (const field of type.members) {
    if (field.type!=='TSPropertySignature' || field.computed || field.key.type!=='Identifier' ||
        !identifier(field.key.name) || props.has(field.key.name))
      fail(loc,'UI_PROPS','需要唯一的静态 prop 名称');
    const kind=field.typeAnnotation?.typeAnnotation.type;
    const scalar=kind==='TSNumberKeyword'?'number':kind==='TSStringKeyword'?'string':kind==='TSBooleanKeyword'?'boolean':undefined;
    if (!scalar) fail(loc,'UI_PROPS','prop 仅支持 string、number、boolean');
    const name=field.key.name;
    props.set(name,{type:scalar,required:!field.optional,alias:id.type==='Identifier'?id.name+'.'+name:undefined});
  }
  if (id.type==='ObjectPattern') for (const p of id.properties) {
    if (p.type!=='ObjectProperty' || p.computed || p.key.type!=='Identifier') fail(loc,'UI_PROPS','仅允许静态解构');
    const prop=props.get(p.key.name);
    const local=p.value.type==='AssignmentPattern'?p.value.left:p.value;
    if (!prop || prop.alias || local.type!=='Identifier') fail(loc,'UI_PROPS','无效的 prop 解构');
    prop.alias=local.name;
    if (p.value.type==='AssignmentPattern') {
      prop.fallback=literal(p.value.right,loc);
      if (typeof prop.fallback!==prop.type) fail(loc,'UI_PROPS','默认值类型错误 '+p.key.name);
      prop.required=false;
    }
  }
  return props;
}

export function inputsOf(props:Map<string,Prop>,attrs:Record<string,string>,positions:Map<string,Where>,loc:Where) {
  const inputs=new Map<string,Input>();
  for (const [name,prop] of props) {
    const kebab=name.replace(/[A-Z]/g,c=>'-'+c.toLowerCase());
    const keys=[...new Set([name,':'+name,kebab,':'+kebab])].filter(k=>Object.hasOwn(attrs,k));
    if (keys.length>1 || !keys.length && prop.required) fail(loc,'UI_PROPS',(keys.length?'重复':'缺少必填')+' prop '+name);
    const key=keys[0],raw=attrs[key];
    const pos=(key?.startsWith(':')?positions.get(raw):positions.get('attr:'+key))??loc;
    const value=!key?prop.fallback??(prop.type==='string'?'':prop.type==='boolean'?false:0):
      prop.type==='boolean' && raw===''?true:raw;
    const init=parse(key?.startsWith(':')?raw:JSON.stringify(value),pos);
    inputs.set(name,{...prop,init,loc:pos});
    if (key) delete attrs[key];
  }
  return inputs;
}

export function applyDefaults(props:Map<string,Prop>,node:Node,loc:Where) {
  if (node.type!=='ObjectExpression') fail(loc,'UI_PROPS','默认值必须是静态对象');
  for (const p of node.properties) {
    if (p.type!=='ObjectProperty' || p.computed || p.key.type!=='Identifier') fail(loc,'UI_PROPS','默认值必须是静态字段');
    const prop=props.get(p.key.name);
    if (!prop || prop.fallback!==undefined) fail(loc,'UI_PROPS','未知或重复的默认值 '+p.key.name);
    prop.fallback=literal(p.value,loc);
    if (typeof prop.fallback!==prop.type) fail(loc,'UI_PROPS','默认值类型错误 '+p.key.name);
    prop.required=false;
  }
}
