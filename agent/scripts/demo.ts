import { cpSync, mkdirSync, mkdtempSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import { Client } from '@modelcontextprotocol/sdk/client/index.js';
import { StdioClientTransport } from '@modelcontextprotocol/sdk/client/stdio.js';

const root = path.resolve(import.meta.dirname, '../..');
const option = process.argv.indexOf('--out');
const parent = option < 0 ? path.join(root, 'out/agent-demo') : path.resolve(process.argv[option + 1]);
mkdirSync(parent, { recursive: true });
const work = mkdtempSync(path.join(parent, 'run-'));
const project = 'prism-choir';
for (const id of [project, 'lantern-orbit']) {
  cpSync(path.join(root, 'examples/projects', id), path.join(work, id), { recursive: true, filter: p => !['out', '.studio-agent'].includes(path.basename(p)) });
}
const client = new Client({ name: 'tickstage-demo', version: '1' });
const transport = new StdioClientTransport({ command: process.execPath, args: [path.join(root, 'agent/src/mcp.ts'), '--root', work], cwd: work });
async function call(name: string, args: Record<string, unknown>) {
  const result = await client.callTool({ name, arguments: args }, undefined, { timeout: 600000 });
  const data = result.structuredContent as Record<string, any>;
  writeFileSync(path.join(work, name + '.json'), JSON.stringify(data, null, 2));
  if (result.isError) throw Error(name + ': ' + JSON.stringify(data).slice(0, 1500));
  console.log(name, data.status ?? 'ok');
  return data;
}
console.log(work);
try {
  await client.connect(transport);
  const { tools } = await client.listTools();
  console.log(tools.map(t => t.name), JSON.stringify(tools).length);
  await call('project_schema', { topic: 'guide' });
  await call('project_validate', { project });
  await call('render', { project: 'lantern-orbit', outputs: 'preview' });
  const { runId: run } = await call('encounter_simulate', { project, seed: 7 });
  await call('encounter_query', { project, run, types: ['release'] });
  await call('encounter_direct', { project, run, mode: 'render', range: { fromTick: 10, toTick: 210 }, autoSlowmo: false, sound: true });
  await call('project_balance', { project, seeds: [7, 11] });
  await call('project_compile', { project, mode: 'check', targets: ['studio-combat'] });
} finally {
  await client.close();
}
