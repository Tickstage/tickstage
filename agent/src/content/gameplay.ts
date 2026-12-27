import path from 'node:path';
import { cpSync, mkdirSync, rmSync } from 'node:fs';
import { parse } from '@babel/parser';
import type { Node } from '@babel/types';
import { z } from 'zod';
import { materialize } from '../author-data.ts';
import { COMPILE_TOOL } from '../project-compile.ts';
import { requireStage } from '../revisions.ts';
import { writeJson } from '../util.ts';
import { projectReader, fail, scriptPosition } from './source.ts';
import type { Source } from './source.ts';
import { literal } from './expr.ts';

export function definitions(root:string,entry:string,locations?:Map<object,Map<string,Source | ReturnType<typeof scriptPosition>>>,author="defineRules") {
  const read=projectReader(root);
  const modules=new Map<string,Map<string,unknown>>();
  const active=new Set<string>();
  function load(src:Source) {
    if (active.has(src.file)) fail(src,'GAMEPLAY_IMPORT','循环引用');
    const cached=modules.get(src.file);
    if (cached) return cached;
    active.add(src.file);
    const exports=new Map<string,unknown>(), scope=new Map<string,unknown>();
    const loc=(n:Node)=>scriptPosition(src,n.loc!.start);
    function value(n:Node):unknown {
      if (n.type==='TSSatisfiesExpression'||n.type==='TSAsExpression') return value(n.expression);
      if (n.type==='Identifier' && scope.has(n.name)) return scope.get(n.name);
      if (n.type==='MemberExpression' && !n.computed && n.property.type==='Identifier') {
        const obj=value(n.object);
        if (obj && typeof obj==='object' && Object.hasOwn(obj,n.property.name)) return Reflect.get(obj,n.property.name);
        fail(loc(n),'GAMEPLAY_FIELD','未知字段 '+n.property.name);
      }
      if (locations && n.type==='CallExpression' && n.callee.type==='Identifier' &&
          ['defineQuest','defineMinigame'].includes(n.callee.name) && n.arguments.length===1) return value(n.arguments[0]);
      if (n.type==='ArrayExpression') {
        const items=n.elements.map(e=>e?value(e):fail(loc(n),'GAMEPLAY_ARRAY','数组不能留空'));
        locations?.set(items,new Map(n.elements.map((e,i)=>[String(i),loc(e!)])));
        return items;
      }
      if (n.type==='ObjectExpression') {
        const record:Record<string,unknown>=Object.create(null);
        locations?.set(record,new Map());
        for (const p of n.properties) {
          if (p.type!=='ObjectProperty'||p.computed||p.key.type!=='Identifier' && p.key.type!=='StringLiteral')
            fail(loc(p),'GAMEPLAY_OBJECT','只支持静态字段');
          const key=p.key.type==='Identifier'?p.key.name:p.key.value;
          if (Object.hasOwn(record,key)||key==='__proto__') fail(loc(p),'GAMEPLAY_FIELD','非法或重复字段 '+key);
          locations?.get(record)?.set(key,loc(p.value));
          record[key]=value(p.value);
        }
        return record;
      }
      return literal(n,loc(n));
    }
    let body;
    try { body=parse(src.text,{sourceType:'module',plugins:['typescript']}).program.body; }
    catch (e) { fail(src,'GAMEPLAY_PARSE',String(e)); }
    for (const statement of body) {
      if (statement.type==='ImportDeclaration') {
        if (statement.importKind==='type') continue;
        if (locations && author!=='project' && statement.source.value==='#stage' && statement.specifiers.every(s=>s.type==='ImportSpecifier' &&
            s.imported.type==='Identifier' && s.local.name===s.imported.name &&
            [author,'defineQuest','defineMinigame'].includes(s.local.name))) continue;
        if (statement.source.value==='#stage' && statement.specifiers.length===1 && statement.specifiers[0].type==='ImportSpecifier' &&
            statement.specifiers[0].imported.type==='Identifier' && statement.specifiers[0].imported.name==='project' &&
            statement.specifiers[0].local.name==='project') {
          scope.set('project',null);
          continue;
        }
        if (!/^\.\.?\/.+\.ts$/.test(statement.source.value)) fail(loc(statement),'GAMEPLAY_IMPORT','只支持项目内 .ts 引用');
        const dep=load(read(statement.source.value,src));
        for (const s of statement.specifiers) {
          if (s.type!=='ImportSpecifier'||s.imported.type!=='Identifier'||!dep.has(s.imported.name))
            fail(loc(s),'GAMEPLAY_IMPORT','需要已导出的常量');
          scope.set(s.local.name,dep.get(s.imported.name));
        }
        continue;
      }
      const exported=statement.type==='ExportNamedDeclaration';
      const n=exported?statement.declaration:statement;
      if (n?.type==='TSTypeAliasDeclaration'||n?.type==='TSInterfaceDeclaration') continue;
      if (n?.type==='VariableDeclaration' && n.kind==='const') {
        for (const d of n.declarations) {
          if (d.id.type!=='Identifier'||!d.init) fail(loc(d),'GAMEPLAY_CONST','需要具名常量');
          const item=value(d.init);
          scope.set(d.id.name,item);
          if (exported) exports.set(d.id.name,item);
        }
        continue;
      }
      if (n?.type==='ExportDefaultDeclaration') {
        const c=n.declaration;
        if (c.type==='CallExpression' && c.callee.type==='Identifier' && (locations && author!=='project'?c.callee.name===author:c.callee.name==='project' && scope.get('project')===null) && c.arguments.length===1) {
          exports.set('default',value(c.arguments[0]));
          continue;
        }
      }
      fail(loc(statement),'GAMEPLAY_STATIC','仅支持声明式常量与 export default project({...})，不执行工程脚本');
    }
    active.delete(src.file);
    modules.set(src.file,exports);
    return exports;
  }
  const result=load(read(entry,{file:'.',line:1,column:1}));
  let count=0;
  const limit=(item:unknown,depth:number)=>{
    requireStage(depth<64 && ++count<100000,'gameplay_limit','玩法数据超出展开限制');
    if (item && typeof item==='object') for (const child of Object.values(item)) limit(child,depth+1);
  };
  limit([...result.values()],0);
  return result;
}

const packSchema=z.strictObject({
  skills:z.record(z.string().regex(/^[a-z0-9_-]+$/),z.looseObject({id:z.string().min(1)})).optional(),
  mobs:z.record(z.string().regex(/^[a-z0-9_-]+$/),z.looseObject({model:z.looseObject({id:z.string()}).optional()})).optional(),
});

export function gameplay(root:string,dir:string,project:{id:string;namespace:string;assets:string},entry:string) {
  const result=definitions(root,entry);
  const draft=result.get('default') as Parameters<typeof materialize>[0];
  requireStage(draft?.id===project.id && draft.namespace===project.namespace,'gameplay_project','玩法 id 和 namespace 必须与工程一致');
  const offline=path.join(dir,'gameplay/offline');
  mkdirSync(offline,{recursive:true});
  const {warnings}=materialize(draft,offline,path.join(root,project.assets));
  const built=COMPILE_TOOL.handler({mode:'compile',targets:['studio-combat'],project:offline},
    {cwd:offline,ws:{roots:[offline],trustedScriptRoots:[]}});
  requireStage(built.data.ok && built.data.verification?.ok,'gameplay_compile','studio-combat 编译失败',built.data);
  cpSync(path.join(offline,built.data.delivery),path.join(dir,'gameplay/delivery'),{recursive:true});
  rmSync(path.join(offline,'out'),{recursive:true,force:true});
  rmSync(path.join(offline,'.studio-agent'),{recursive:true,force:true});
  const parsed=packSchema.safeParse(result.get('packs')??{});
  if (!parsed.success) fail({file:entry,line:1,column:1},'GAMEPLAY_PACK',parsed.error.message);
  const {skills,mobs}=parsed.data;
  for (const [name,skill] of Object.entries(skills??{}))
    writeJson(path.join(dir,'gameplay/skills',project.id+'-'+name+'.yml'),skill);
  if (mobs) writeJson(path.join(dir,'gameplay/mobs',project.id+'.yml'),{mobs});
  return {warnings,models:Object.values(mobs??{}).flatMap(m=>m.model?[m.model.id]:[]),skills:!!skills,mobs:!!mobs};
}
