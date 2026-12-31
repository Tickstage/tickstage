#!/usr/bin/env node
import { realpathSync, watch } from 'node:fs';
import path from 'node:path';
import { parseArgs } from 'node:util';
import { projectReader } from './content/source.ts';
import {pushBuild,reloadPaper} from './content/dev-push.ts';
import {devCompiler} from './content-tools.ts';
import { toolEnv } from './tools.ts';
import { writeJson } from './util.ts';

const { values } = parseArgs({ options: {
  project: { type: 'string', default: '.' },
  push:{type:'string'}, 'reload-url':{type:'string'}, 'reload-token':{type:'string'},
  preview: { type: 'boolean' },
  screen: { type: 'string' },
  'state-file': { type: 'string' },
} });
const root = realpathSync(values.project);
const env = toolEnv(root);
const stateFile = values['state-file'];
const current = 'out/content-dev/current.json';

const fast=!!(values.push || values['reload-url']) && !(values.preview || values.screen || stateFile);
const compile=devCompiler(root,env,{preview:!fast,delta:!fast});
const changes=new Set<string>();
let running=false, queued=false;
async function rebuild() {
  if (running) { queued=true; return; }
  running=true;
  const start=performance.now();
  let pushed=false,reloaded=false;
  const timingMs:Record<string,number>={};
  try {
    const fixture = stateFile
      ? JSON.parse(projectReader(root)(stateFile, { file: '.', line: 1, column: 1 }).text)
      : {};
    const args = { project: '.', preview: values.screen ? { ...fixture, screen: values.screen } : fixture };
    const data=compile([...changes],values.preview || values.screen || stateFile ? args.preview : undefined);
    changes.clear();
    Object.assign(timingMs,data.timingMs);
    let changeset;
    if (data.ok && values.push) {
      const t=performance.now();
      changeset=pushBuild(root,values.push,data);
      pushed=true;
      timingMs.push=performance.now()-t;
    }
    if (data.ok && values['reload-url']) {
      const t=performance.now();
      await reloadPaper(values['reload-url'],values['reload-token']);
      reloaded=true;
      timingMs.reload=performance.now()-t;
    }
    timingMs.total=performance.now()-start;
    const result={...data,pushed,reloaded,changeset,timingMs};
    if (data.ok) writeJson(path.join(root,current),result);
    console.log(JSON.stringify(result));
  } catch (e) {
    console.log(JSON.stringify({ ok: false, status:'invalid',message:String(e),pushed,reloaded,timingMs:{...timingMs,total:performance.now()-start} }));
  } finally {
    running=false;
    if (queued) { queued=false; void rebuild(); }
  }
}

let pending: NodeJS.Timeout;
watch(root, { recursive: true }, (_event, filename) => {
  if (filename && ['out', 'dist', 'node_modules', '.git', '.studio-agent'].includes(filename.split(path.sep)[0])) return;
  if (values.push && filename && path.resolve(root,filename).startsWith(path.resolve(values.push)+path.sep)) return;
  changes.add(filename||'*');
  clearTimeout(pending);
  pending = setTimeout(rebuild, 150);
});
rebuild();
