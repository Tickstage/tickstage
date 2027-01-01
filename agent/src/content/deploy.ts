import { execFileSync } from 'node:child_process';
import { lstatSync, mkdirSync, readFileSync, rmdirSync, unlinkSync } from 'node:fs';
import path from 'node:path';
import { checkedBundle, local, state } from './integrity.ts';
import { requireStage } from '../revisions.ts';
import type { ToolDef } from '../tools.ts';
import { EXIT, isInside, readJson, realish, sha256, ToolError, writeAtomic } from '../util.ts';
import { assetPath } from './bundle.ts';

const link='plugins/TickstageLink/', model='plugins/TickstageModel/';
const skill='plugins/TickstageSkill/', mobs='plugins/TickstageMobs/';

function targets(source:string,id:string,hasModel:boolean) {
  if (source.startsWith('timelines/'+id+'.') && /^[a-zA-Z_][\w.-]{0,47}\.timeline\.json$/.test(source.slice(id.length+11))) return [link+source];
  if (source.startsWith('portals/'+id+'.') && /^[a-zA-Z_][\w.-]{0,47}\.json$/.test(source.slice(id.length+9))) return [link+source];
  if (source.startsWith('rules/'+id+'.') && /^[a-zA-Z_][\w.-]{0,47}\.json$/.test(source.slice(id.length+7))) return [link+source];
  if (source==='content/'+id+'.players.json' || source==='content/'+id+'.props.json') return [link+source];
  if (/^content\/[a-zA-Z_][\w.-]*\.(screen|hud|tooltip)\.json$/.test(source)) return [link+source];
  if (source.startsWith('assets/') && assetPath.test(source.slice(7))) {
    const asset=source.slice(7);
    return [link+asset,...(hasModel && asset.startsWith('blueprints/') && /\.(bbmodel|motion\.json)$/.test(asset)?[model+asset]:[])];
  }
  if (source==='gameplay/mobs/'+id+'.yml') return [mobs+source.slice(9)];
  const prefix='gameplay/skills/'+id+'-';
  if (source.startsWith(prefix) && /^[a-z0-9_-]+\.yml$/.test(source.slice(prefix.length))) return [skill+source.slice(9)];
  if (/^(?:gameplay\/(?:offline|delivery)\/|sourcemaps\/|tests\/|capabilities\.json$)/.test(source)) return [];
  throw new ToolError('deploy_path','不支持的部署文件 '+source,EXIT.INVALID);
}

function reload(cwd:string,command:string,expected:string) {
  const response=JSON.parse(execFileSync('mct',['server','exec','--wait','1',command],{cwd,encoding:'utf8',timeout:30000}));
  const output:string[]=response.data?.output??[];
  return {command,ok:response.success===true && output.some(line=>line.includes(expected)),output};
}

export const deploy:ToolDef['handler']=(args,env)=>{
  const root=realish(path.resolve(env.cwd,args.project));
  const server=realish(path.resolve(env.cwd,args.server));
  const cwd=args.mctProject?realish(path.resolve(env.cwd,args.mctProject)):undefined;
  if (env.mcp && [server,cwd].some(dir=>dir && !env.ws.roots.some(r=>isInside(dir,r))))
    throw new ToolError('outside_workspace','部署目标不在工作区内');
  requireStage(lstatSync(server,{throwIfNoEntry:false})?.isDirectory(),'missing_server','需要 Paper 服务器目录');
  if (cwd) {
    requireStage(local(cwd,'mct.json'),'missing_bench','需要 mct 工程目录');
    const config=readJson<any>(path.join(cwd,'mct.json'));
    const names=config.profiles?.[config.defaultProfile]?.servers;
    requireStage(names?.length===1 && path.resolve(cwd,'run',names[0])===server,'wrong_server','mct 默认服务器与部署目标不一致');
  }
  if (args.dryRun) return install(root,server,cwd,true);
  const lock=path.join(server,'.tickstage-deploy.lock');
  try { mkdirSync(lock); }
  catch (e) {
    if ((e as NodeJS.ErrnoException).code==='EEXIST')
      throw new ToolError('deploy_busy','部署锁已存在，确认没有其他部署任务后再清理 '+lock,EXIT.RUNTIME);
    throw e;
  }
  try { return install(root,server,cwd,false); }
  finally { rmdirSync(lock); }
};

function install(root:string,server:string,cwd:string|undefined,dryRun:boolean) {
  const bundle=checkedBundle(root);
  const {id,bundleSha256}=bundle;
  const hasModel=local(server,model.slice(0,-1),true);
  const receipt='.tickstage-deployed-'+id+'.json';
  const old=new Map<string,string>();
  const previous=local(server,receipt)?readFileSync(path.join(server,receipt)):undefined;
  if (previous) {
    let receiptData:unknown;
    try { receiptData=JSON.parse(previous.toString()); }
    catch { throw new ToolError('deploy_state','无法解析部署记录 '+receipt,EXIT.INVALID); }
    const parsed=state.safeParse(receiptData);
    requireStage(parsed.success && parsed.data.id===id,'deploy_state','部署记录不匹配');
    for (const f of parsed.data.files) {
      const source=f.path.startsWith(link)?f.path.slice(link.length):f.path.startsWith(model)?f.path.slice(model.length):'';
      const key=source?(source.startsWith('content/')||source.startsWith('rules/')||source.startsWith('portals/')||source.startsWith('timelines/')?source:'assets/'+source):'gameplay/'+f.path.split('/').slice(2).join('/');
      requireStage(targets(key,id,true).includes(f.path) && !old.has(f.path),'deploy_state','非法受管路径 '+f.path);
      old.set(f.path,f.sha256);
    }
  }
  const next=new Map<string,{source:string;sha256:string}>();
  for (const f of bundle.files) for (const target of targets(f.path,id,hasModel))
    next.set(target,{source:f.path,sha256:f.sha256});
  const files=[...next.keys()].sort().map(path=>({path,sha256:next.get(path)!.sha256}));
  const operations:{action:string;path:string;source?:string;sha256?:string}[]=[];
  const undo=new Map<string,Buffer|undefined>();
  const all=[...new Set([...old.keys(),...next.keys()])].sort();
  for (const key of all) {
    const current=local(server,key)?readFileSync(path.join(server,key)):undefined;
    const wanted=next.get(key);
    if (current) {
      requireStage(old.has(key) && sha256(current)===old.get(key),'deploy_conflict','已有未受管文件或本地修改 '+key);
      if (wanted?.sha256===old.get(key)) continue;
    } else if (!wanted) continue;
    undo.set(key,current);
    operations.push({action:wanted?current?'update':'create':'delete',path:key,...wanted});
  }
  const record=Buffer.from(JSON.stringify({version:1,id,bundleSha256,files},null,2)+'\n');
  if (!previous?.equals(record)) operations.push({action:'record',path:receipt,sha256:sha256(record)});
  const commands=[
    [link,'tlink reload','success=true'],[model,'tmodel reload','TickstageModel loaded'],
    [skill,'tskill reload','已重载 全部技能'],[mobs,'tmobs reload','reload OK'],
  ].filter(([prefix])=>cwd && all.some(k=>k.startsWith(prefix)));
  const plan={server,id,bundleSha256,operations,commands:commands.map(c=>c[1])};
  if (dryRun) return {exitCode:EXIT.OK,data:{ok:true,status:'planned',dryRun:true,...plan}};
  const applied:string[]=[];
  undo.set(receipt,previous);
  function restore() {
    for (const key of applied.reverse()) {
      const data=undo.get(key),dest=path.join(server,key);
      if (data) writeAtomic(dest,data);
      else unlinkSync(dest);
    }
  }
  try {
    for (const op of operations) {
      const dest=path.join(server,op.path);
      if (op.action==='delete') unlinkSync(dest);
      else {
        const data=op.source?readFileSync(path.join(bundle.dir,op.source)):record;
        requireStage(sha256(data)===op.sha256,'bundle_integrity','构建产物已变化 '+op.source);
        writeAtomic(dest,data);
      }
      applied.push(op.path);
    }
  } catch (e) {
    restore();
    throw e;
  }
  function run([,command,expected]:string[]) {
    try { return reload(cwd!,command,expected); }
    catch (e) { return {command,ok:false,error:String(e)}; }
  }
  const reloads:ReturnType<typeof run>[]=[];
  for (const command of commands) {
    const result=run(command);
    reloads.push(result);
    if (!result.ok) {
      restore();
      const rejected=command[0]===link && 'output' in result && result.output.some(line=>line.includes('success=false'));
      const recovery=commands.slice(0,reloads.length-(rejected?1:0)).map(run);
      return {exitCode:EXIT.RUNTIME,data:{ok:false,status:'reload_failed',installed:false,...plan,reloads,recovery}};
    }
  }
  return {exitCode:EXIT.OK,data:{ok:true,status:'deployed',installed:true,...plan,reloads}};
}
