#!/usr/bin/env node
import { realpathSync, watch } from 'node:fs';
import path from 'node:path';
import { parseArgs } from 'node:util';
import { projectReader } from './content/source.ts';
import {devCompiler} from './content-tools.ts';
import { toolEnv } from './tools.ts';
import { writeJson } from './util.ts';

const { values } = parseArgs({ options: {
  project: { type: 'string', default: '.' },
  screen: { type: 'string' },
  'state-file': { type: 'string' },
} });
const root = realpathSync(values.project);
const env = toolEnv(root);
const stateFile = values['state-file'];
const current = 'out/content-dev/current.json';

const compile=devCompiler(root,env);
const changes=new Set<string>();
function rebuild() {
  try {
    const fixture = stateFile
      ? JSON.parse(projectReader(root)(stateFile, { file: '.', line: 1, column: 1 }).text)
      : {};
    const args = { project: '.', preview: values.screen ? { ...fixture, screen: values.screen } : fixture };
    const data=compile([...changes],values.screen || stateFile ? args.preview : undefined);
    changes.clear();
    if (data.ok) writeJson(path.join(root, current), data);
    console.log(JSON.stringify(data));
  } catch (e) {
    console.log(JSON.stringify({ ok: false, status: 'invalid', message: String(e) }));
  }
}

let pending: NodeJS.Timeout;
watch(root, { recursive: true }, (_event, filename) => {
  if (filename && ['out', 'dist', 'node_modules', '.git', '.studio-agent'].includes(filename.split(path.sep)[0])) return;
  changes.add(filename||'*');
  clearTimeout(pending);
  pending = setTimeout(rebuild, 150);
});
rebuild();
