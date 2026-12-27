import { compileTimelines } from './content/timeline.ts';
import { compileModels } from './content/models.ts';
import { CompileError } from './content/source.ts';
import { execFileSync } from 'node:child_process';
import { mkdirSync, statSync } from 'node:fs';
import path from 'node:path';
import { z } from 'zod';
import { projectReader } from './content/source.ts';
import { EXIT, isInside, realish, ToolError } from './util.ts';
import type { ToolDef } from './tools.ts';

const id=z.string().regex(/^#[^\r\n]+$/);
const name=z.string().regex(/^[a-zA-Z_][\w.-]{0,47}$/);
const cmd=z.string().min(1).max(2048).regex(/^[^\r\n\0]+$/);
const step=z.discriminatedUnion('action',[
  z.strictObject({action:z.enum(['radialSelect','timingPress']),id,key:z.string().regex(/^[a-zA-Z0-9]$/).optional()}),
  z.strictObject({action:z.literal('open'),screen:name}),
  z.strictObject({action:z.literal('showHud'),hud:name}),
  z.strictObject({action:z.enum(['click','hover','clearInput','expectVisible','expectHidden','expectNotClipped','expectEnabled','expectDisabled','expectFocused','backspace']),id}),
  z.strictObject({action:z.literal('type'),id,text:z.string().max(256)}),
  z.strictObject({action:z.literal('scroll'),id,delta:z.number().min(-100).max(100)}),
  z.strictObject({action:z.literal('waitTicks'),n:z.int().min(0).max(1200)}),
  z.strictObject({action:z.literal('serverCmd'),cmd}),
  z.strictObject({action:z.enum(['playTimeline','stopTimeline','expectTimeline']),timeline:name}),
  z.strictObject({action:z.literal('runRule'),rule:name}),
  z.strictObject({action:z.literal('screenshot'),path:z.string().regex(/^[\w.-]+(?:\/[\w.-]+)*\.png$/).refine(p=>!p.split('/').includes('..'))}),
  z.strictObject({action:z.literal('expectServerOutput'),cmd,contains:z.string().min(1)}),
  z.strictObject({action:z.literal('expectText'),id,contains:z.string().optional(),equals:z.string().optional()})
    .refine(v=>(v.contains===undefined)!==(v.equals===undefined)),
  z.strictObject({action:z.literal('expectValue'),id,equals:z.union([z.string(),z.number(),z.boolean()])}),
  z.strictObject({action:z.literal('expectHudNode'),id,contains:z.string()}),
  z.strictObject({action:z.enum(['close','inventory'])}),
]);
export const spec=z.strictObject({steps:z.array(step).min(1).max(512)});
const snapshot=z.object({
  sourceMap:z.record(z.string(),z.record(z.string(),z.unknown())).optional(),
  guiScale:z.number().positive(),guiWidth:z.number().positive(),guiHeight:z.number().positive(),activeScreen:z.string(),
  nodes:z.array(z.object({
    id:z.string(),layer:z.string(),kind:z.string(),text:z.string(),value:z.unknown(),visible:z.boolean(),
    clipped:z.boolean(),lineCount:z.number().optional(),focused:z.boolean().optional(),enabled:z.boolean(),owner:z.string().optional(),bounds:z.tuple([z.number(),z.number(),z.number(),z.number()]),
  })),
});
export interface Driver {
  inspect():z.infer<typeof snapshot>;
  console(command:string):string;
  input(...args:string[]):void;
  wait(ticks:number):void;
  screenshot(file:string):string;
}

export function runContentTest(raw:unknown,driver:Driver,player:string) {
  const {steps}=spec.parse(raw);
  const results:Record<string,unknown>[]=[];
  const execute=(cmd:string)=>driver.console(cmd.replaceAll('{player}',player));
  for (const s of steps) {
    const action=s.action;
    const result:Record<string,unknown>={step:results.length+1,action};
    try {
      switch (s.action) {
        case 'open':
        case 'showHud': {
          const open=s.action==='open';
          const target=open?s.screen:s.hud;
          const output=execute('tlink '+(open?'open ':'hud show ')+target+' '+player);
          if (!output.includes((open?'Opened ':'HUD show ')+target)) throw Error(output || '未收到服务端确认');
          result.target=target;
          break;
        }
        case 'close': case 'inventory': driver.input('key','press',s.action==='close'?'esc':'e'); break;
        case 'serverCmd': result.output=execute(s.cmd); break;
        case 'playTimeline':
        case 'stopTimeline':
        case 'expectTimeline': {
          const op=s.action==='playTimeline'?'play':s.action==='stopTimeline'?'stop':'status';
          const out=execute('tlink timeline '+op+' '+player+(op==='status'?'':' '+s.timeline));
          if (!out.includes(op==='status'?s.timeline+'@':(op==='play'?'Started ':'Stopped ')+s.timeline)) throw Error(out);
          result.output=out;
          break;
        }
        case 'runRule': {
          const output=execute('tlink run '+player+' '+s.rule);
          if (!output.includes('Applied '+s.rule)) throw Error(output || '服务端未确认规则');
          result.rule=s.rule;
          break;
        }
        case 'expectServerOutput': {
          const output=execute(s.cmd);
          if (!output.includes(s.contains)) throw Error('未找到 '+s.contains+'，实际输出 '+output);
          result.contains=s.contains;
          break;
        }
        case 'waitTicks': driver.wait(s.n); break;
        case 'screenshot': result.path=driver.screenshot(s.path); break;
        case 'radialSelect': {
          const key=s.key??'v';
          driver.input('key','down',key);
          try {
            const options=driver.inspect().nodes.filter(n=>n.layer==='radial' && n.kind==='BUTTON' && n.id===s.id.slice(1) && n.visible && n.enabled);
            if (options.length!==1) throw Error('轮盘选项不可用 '+s.id);
            const [x,y,w,h]=options[0].bounds;
            driver.input('mouse-move',String(Math.floor(x+w/2)),String(Math.floor(y+h/2)));
            driver.wait(2);
          } catch (e) {
            driver.input('key','press','esc');
            throw e;
          } finally { driver.input('key','up',key); }
          break;
        }
        default: {
          const inspect=()=>{
            const frame=driver.inspect();
            const matches=frame.nodes.filter(n=>n.id===s.id.slice(1) && (action!=='expectHudNode'||n.layer==='hud'));
            if (matches.length>1) throw Error('选择器不唯一 '+s.id);
            const n=matches[0];
            Object.assign(result,{id:s.id,guiScale:frame.guiScale,activeScreen:frame.activeScreen,bounds:n?.bounds,text:n?.text,value:n?.value,
              clipped:n?.clipped,focused:n?.focused,lineCount:n?.lineCount});
            if (n?.owner) result.source=frame.sourceMap?.[n.owner]?.[n.id.split(':')[0]];
            return n;
          };
          const check=(n:ReturnType<typeof inspect>)=>{
            if (s.action==='expectHidden') return !n?.visible;
            if (!n?.visible) return false;
            switch (s.action) {
              case 'expectFocused': return n.focused===true;
              case 'expectEnabled': return n.enabled;
              case 'expectDisabled': return !n.enabled;
              case 'expectNotClipped': return !n.clipped;
              case 'expectText': return s.contains!==undefined?n.text.includes(s.contains):n.text===s.equals;
              case 'expectValue': return n.value===s.equals;
              case 'expectHudNode': return n.text.includes(s.contains);
              default: return true;
            }
          };
          let node=inspect();
          for (let attempt=0;attempt<4 && !check(node);attempt++) {
            driver.wait(2);
            node=inspect();
          }
          if (!check(node)) throw Error('未满足 '+JSON.stringify(s)+'，实际 '+JSON.stringify(node));
          if (action.startsWith('expect')) break;
          if (node.clipped || !node.enabled && action!=='hover') throw Error('控件被裁剪或禁用 '+s.id);
          if (s.action==='timingPress') {
            if (node.layer!=='overlay' || node.kind!=='TIMING_BAR') throw Error('需要节奏条 '+s.id);
            driver.input('key','press',s.key??'g');
            break;
          }
          if (s.action==='backspace') {
            if (node.kind!=='INPUT' || !node.focused) throw Error('需要已聚焦的输入框 '+s.id);
            driver.input('key','press','backspace');
            break;
          }
          const [x,y,w,h]=node.bounds;
          const point=[String(Math.floor(x+w/2)),String(Math.floor(y+h/2))];
          if (s.action==='scroll') driver.input('scroll',...point,'--delta',String(s.delta));
          else {
            driver.input('mouse-move',...point);
            if (s.action==='hover') break;
            if (['type','clearInput'].includes(action) && node.kind!=='INPUT') throw Error('需要输入框 '+s.id);
            driver.input('click',...point);
            if (s.action==='type') driver.input('type',s.text);
            if (s.action==='clearInput') {
              for (const _ of String(node.value)) driver.input('key','press','right');
              for (const _ of String(node.value)) driver.input('key','press','backspace');
            }
          }
        }
      }
      results.push(result);
    } catch (error) {
      try { result.screenshot=driver.screenshot('failure-'+Date.now()+'.png'); }
      catch (capture) { result.captureError=String(capture); }
      return {ok:false,results,failed:{...result,error:String(error)}};
    }
  }
  return {ok:true,results};
}

function mctDriver(cwd:string,selected?:string) {
  function mct(...args:string[]) {
    const response=JSON.parse(execFileSync('mct',args,{cwd,encoding:'utf8',timeout:75000,maxBuffer:4*1024*1024}));
    if (!response.success || response.data.success===false) throw Error(JSON.stringify(response.error??response.data.error));
    return response.data.data??response.data;
  }
  const console=(command:string):string=>mct('server','exec','--wait','0.25',command).output.join('\n');
  const player=selected??console('list').match(/players online:\s*(\w+)\s*$/m)?.[1];
  if (!player) throw Error('请用 --player 指定一个在线玩家');
  const driver:Driver={
    console,
    inspect() {
      const output=console('tlink inspect '+player);
      const match=output.match(/\[Server thread\/INFO\]: UI_INSPECTOR (\{.*\})/);
      if (!match) throw Error(output || 'Inspector 未响应');
      const data=JSON.parse(match[1]);
      if (data.error) throw Error(data.error);
      return snapshot.parse(data);
    },
    input(...args) { mct('input',...args); },
    wait(ticks) { mct('wait','--ticks',String(ticks)); },
    screenshot(file) {
      const out=realish(path.resolve(cwd,file));
      if (!isInside(out,cwd) || !out.endsWith('.png')) throw Error('截图必须位于 mct 工程内');
      mkdirSync(path.dirname(out),{recursive:true});
      mct('screenshot','--output',out);
      return out;
    },
  };
  return {driver,player};
}

export const CONTENT_TEST:ToolDef={
  name:'content_test',title:'运行实机界面测试',writes:'outputs',idempotent:false,
  description:'仅在可信隔离服执行 tests/*.test.json。会运行测试中的服务端控制台命令并操作真实玩家。截图相对 mct 工程，需开启 inspector.enabled。',
  inputSchema:{type:'object',additionalProperties:false,required:['project','test'],properties:{
    project:{type:'string',minLength:1},test:{type:'string',minLength:1},mctProject:{type:'string',minLength:1},
    player:{type:'string',pattern:'^[a-zA-Z0-9_]{1,16}$'},
  }},
  handler(args,env) {
    const root=realish(path.resolve(env.cwd,args.project));
    const cwd=realish(path.resolve(env.cwd,args.mctProject??root));
    const fromCwd=path.resolve(env.cwd,args.test);
    const file=path.relative(root,isInside(fromCwd,path.join(root,'tests'))?fromCwd:path.resolve(root,args.test));
    if (env.mcp && !env.ws.roots.some(r=>isInside(cwd,r)))
      throw new ToolError('outside_workspace','mct 工程目录不在工作区内');
    if (!/^tests\/.+\.test\.json$/.test(file)) throw new ToolError('invalid_test','需要 tests/*.test.json',EXIT.INVALID);
    if (!statSync(path.join(cwd,'mct.json'),{throwIfNoEntry:false})?.isFile())
      throw new ToolError('missing_bench','请指定 mct 工程目录',EXIT.INVALID);
    try {
      compileModels(root,false);
      compileTimelines(root);
      const data=JSON.parse(projectReader(root)(file,{file:'.',line:1,column:1}).text);
      const {driver,player}=mctDriver(cwd,args.player);
      const result=runContentTest(data,driver,player);
      return {exitCode:result.ok?EXIT.OK:EXIT.RUNTIME,data:{...result,player,status:result.ok?'passed':'failed'}};
    } catch (error) { if (error instanceof CompileError) return {exitCode:EXIT.INVALID,data:{ok:false,diagnostics:[error.diagnostic]}}; throw new ToolError('content_test',String(error),EXIT.INVALID); }
  },
};
