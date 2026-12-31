import { parseExpression } from '@babel/parser';
import type { Node } from '@babel/types';
import { fail, scriptPosition } from './source.ts';
import type { Where } from './source.ts';

export type Scalar = string|number|boolean;
export type Shape = 'string'|'number'|'boolean'|{type:'object';fields:Record<string,Shape>}|{type:'list';item:Shape};
export type Expr = Scalar|Expr[];
export type Env = Map<string,Shape>;
export type Typed = {ir:Expr;type:Shape};
export const identifier = (s:string)=>/^[a-zA-Z_]\w{0,47}$/.test(s);

export function validShape(s:unknown,depth=0):s is Shape {
  if (depth>12) return false;
  if (typeof s==='string') return ['string','boolean','number'].includes(s);
  if (!s || typeof s!=='object' || Object.keys(s).length!==2 || !('type' in s)) return false;
  if (s.type==='list') return 'item' in s && validShape(s.item,depth+1);
  if (s.type!=='object' || !('fields' in s) || !s.fields || typeof s.fields!=='object' || Array.isArray(s.fields)) return false;
  return Object.keys(s.fields).length>0 && Object.entries(s.fields).every(([k,v])=>identifier(k)&&validShape(v,depth+1));
}

export function parse(text:string,loc:Where) {
  try { return parseExpression(text,{plugins:['typescript']}); }
  catch (e) { fail(loc,'UI_EXPRESSION',String(e)); }
}

export function literal(n:Node,loc:Where):Scalar {
  if (n.type==='StringLiteral' && Buffer.byteLength(n.value)<=512 && n.value.isWellFormed() ||
      n.type==='BooleanLiteral' || n.type==='NumericLiteral' && Number.isFinite(n.value)) return n.value;
  if (n.type==='UnaryExpression' && n.operator==='-' && n.argument.type==='NumericLiteral' && Number.isFinite(n.argument.value)) return -n.argument.value;
  fail(loc,'UI_LITERAL','需要字符串、有限数字或布尔字面量');
}

export function pathOf(n:Node):string {
  if (n.type==='Identifier') return n.name;
  if (n.type==='MemberExpression' && !n.computed && n.property.type==='Identifier') {
    const base = pathOf(n.object);
    if (base) return base+'.'+n.property.name;
  }
  return '';
}

export function compileExpr(n:Node,env:Env,origin:Where,depth=0,aliases?:ReadonlyMap<string,Typed>):Typed {
  const loc = n.loc?scriptPosition(origin,n.loc.start):origin;
  const error = (why:string):never=>fail(loc,'UI_EXPRESSION',why,'只支持纯表达式、声明的字段和白名单函数');
  if (depth>24) error('表达式嵌套超过 24 层');
  const sub = (child:Node,scope=env,local=aliases)=>compileExpr(child,scope,origin,depth+1,local);
  function op(key:string,args:Typed[]):Typed {
    const ir = [key,...args.map(a=>a.ir)];
    const types = args.map(a=>a.type);
    const [a,b,c] = types;
    const matches = (...expected:Shape[])=>expected.length===types.length && expected.every((e,i)=>e===types[i]);
    if (key==='?:' && a==='boolean' && JSON.stringify(b)===JSON.stringify(c)) return {ir,type:b};
    if (key==='+' && types.includes('string') && types.every(t=>typeof t==='string')) return {ir,type:'string'};
    if (['==','!='].includes(key) && typeof a==='string' && a===b ||
        ['&&','||'].includes(key) && matches('boolean','boolean') || key==='!' && matches('boolean') ||
        ['<','>','<=','>='].includes(key) && matches('number','number') ||
        key==='contains' && matches('string','string')) return {ir,type:'boolean'};
    if (['trim','lower'].includes(key) && matches('string')) return {ir,type:'string'};
    if (['+','-','*','/','%','min','max'].includes(key) && matches('number','number') ||
        ['neg','round','floor'].includes(key) && matches('number') ||
        key==='clamp' && matches('number','number','number') ||
        key==='len' && (matches('string') || args.length===1 && typeof a==='object' && a.type==='list')) return {ir,type:'number'};
    return error('不支持的运算或参数类型 '+key);
  }
  if (n.type==='MemberExpression' && !n.computed && n.property.type==='Identifier' && n.property.name==='length' && !pathOf(n.object))
    return op('len',[sub(n.object)]);
  if (n.type==='Identifier' || n.type==='MemberExpression') {
    const path = pathOf(n);
    const [key,...fields] = path.split('.');
    const alias=aliases?.get(path);
    if (alias) return alias;
    const base=aliases?.get(key);
    let type = base?.type??env.get(key);
    if (!type || path.length>256) return error('未声明变量 '+path);
    for (const field of fields) {
      if (typeof type!=='object' || type.type!=='object' || !Object.hasOwn(type.fields,field)) {
        if (field==='length' && n.type==='MemberExpression' && n.property.type==='Identifier' && n.property.name===field)
          return op('len',[sub(n.object)]);
        return error('未知字段 '+path);
      }
      type=type.fields[field];
    }
    if (base && Array.isArray(base.ir) && base.ir[0]==='get')
      return {ir:['get',[base.ir[1],...fields].join('.')],type};
    return {ir:['get',path],type};
  }
  if (n.type==='StringLiteral' || n.type==='BooleanLiteral' || n.type==='NumericLiteral')
    return {ir:literal(n,loc),type:typeof n.value as Shape};
  if (n.type==='UnaryExpression' && ['!','-'].includes(n.operator)) return op(n.operator==='-'?'neg':'!',[sub(n.argument)]);
  if (n.type==='LogicalExpression' || n.type==='BinaryExpression')
    return op(n.operator.replace('===','==').replace('!==','!='),[sub(n.left),sub(n.right)]);
  if (n.type==='ConditionalExpression') return op('?:',[sub(n.test),sub(n.consequent),sub(n.alternate)]);
  if (n.type==='CallExpression' && !n.typeParameters) {
    const f = n.callee;
    let key=pathOf(f);
    const args:Node[] = [...n.arguments];
    if (f.type==='MemberExpression' && !f.computed && f.property.type==='Identifier') {
      const method = f.property.name;
      if (['Math.min','Math.max','Math.floor','Math.round','Math.clamp'].includes(key)) key=method;
      else {
        const names = new Map([['filter','filter'],['find','find'],['count','count'],['includes','contains'],['trim','trim'],['toLowerCase','lower']]);
        key=names.get(method)??'';
        args.unshift(f.object);
      }
    }
    if (['filter','find','count'].includes(key)) {
      if (args.length<2 || args.length>3) return error('列表操作需要列表和谓词');
      const list = sub(args[0]);
      if (typeof list.type!=='object' || list.type.type!=='list') return error('需要 list');
      const fn=args[1];
      const [variable,predicate] = args.length===2 && fn.type==='ArrowFunctionExpression' && !fn.async && fn.params.length===1 ?
        [fn.params[0],fn.body] : [fn,args[2]];
      if (variable.type!=='Identifier' || !identifier(variable.name) || !predicate) return error('需要单参数箭头函数');
      const local=new Map(aliases);
      for (const key of local.keys()) if (key.split('.')[0]===variable.name) local.delete(key);
      const pred=sub(predicate,new Map(env).set(variable.name,list.type.item),local);
      if (pred.type!=='boolean') return error('列表谓词必须为布尔值');
      return {ir:[key,list.ir,variable.name,pred.ir],type:key==='count'?'number':key==='find'?list.type.item:list.type};
    }
    if (!['lower','trim','contains','len','min','max','floor','round','clamp'].includes(key)) return error('不支持调用 '+pathOf(f));
    return op(key,args.map(a=>sub(a)));
  }
  return error('不支持 '+n.type);
}
