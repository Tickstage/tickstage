/**
 * 协议层验证：裸 JSON-RPC 握手（不经 SDK 客户端）、官方 SDK 客户端、CLI 与 MCP 同表同结果。
 */
import assert from 'node:assert/strict';
import { spawn, spawnSync } from 'node:child_process';
import { existsSync } from 'node:fs';
import path from 'node:path';
import { test } from 'node:test';
import { Client } from '@modelcontextprotocol/sdk/client/index.js';
import { StdioClientTransport } from '@modelcontextprotocol/sdk/client/stdio.js';
import { AGENT, tmpWorkspace } from './helpers.ts';
import { combatToolchain } from '../src/combat-backend.ts';

const MCP = path.join(AGENT, 'src/mcp.ts');
const CLI = path.join(AGENT, 'src/cli.ts');

function cli(cwd: string, args: string[]): { code: number; json: any } {
  const r = spawnSync(process.execPath, [CLI, ...args], { cwd, encoding: 'utf8' });
  return { code: r.status ?? -1, json: JSON.parse(r.stdout) };
}

/** 逐行收发 JSON-RPC；断言 stdout 每一行都是合法 JSON-RPC 消息。 */
async function rawSession(cwd: string, messages: any[]): Promise<any[]> {
  const child = spawn(process.execPath, [MCP, '--root', '.'], { cwd, stdio: ['pipe', 'pipe', 'pipe'] });
  const replies: any[] = [];
  let buf = '';
  const want = messages.filter((m) => m.id !== undefined).length;
  const done = new Promise<void>((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error('MCP 超时')), 60000);
    child.stdout.on('data', (d) => {
      buf += d;
      let i;
      while ((i = buf.indexOf('\n')) >= 0) {
        const line = buf.slice(0, i);
        buf = buf.slice(i + 1);
        if (!line.trim()) continue;
        const msg = JSON.parse(line);
        assert.equal(msg.jsonrpc, '2.0', `stdout 混入非协议内容：${line.slice(0, 200)}`);
        replies.push(msg);
        if (replies.length === want) {
          clearTimeout(timer);
          resolve();
        }
      }
    });
    child.on('exit', () => resolve());
  });
  for (const m of messages) child.stdin.write(JSON.stringify(m) + '\n');
  await done;
  child.kill();
  return replies;
}

test('裸 JSON-RPC：initialize → initialized → tools/list → tools/call', async () => {
  const ws = tmpWorkspace();
  const r = await rawSession(ws, [
    { jsonrpc: '2.0', id: 1, method: 'initialize', params: { protocolVersion: '2025-06-18', capabilities: {}, clientInfo: { name: 'raw-test', version: '0' } } },
    { jsonrpc: '2.0', method: 'notifications/initialized' },
    { jsonrpc: '2.0', id: 2, method: 'tools/list' },
    { jsonrpc: '2.0', id: 3, method: 'tools/call', params: { name: 'capabilities', arguments: {} } },
    { jsonrpc: '2.0', id: 4, method: 'tools/call', params: { name: 'render', arguments: { project: 'nope', bogus: true } } },
    { jsonrpc: '2.0', id: 5, method: 'tools/call', params: { name: 'create_project', arguments: { dir: 'p' } } },
    { jsonrpc: '2.0', id: 6, method: 'tools/call', params: { name: 'validate', arguments: { project: 'p' } } },
  ]);
  const byId = Object.fromEntries(r.map((m) => [m.id, m]));
  assert.equal(byId[1].result.serverInfo.name, 'studio-agent');
  assert.ok(byId[1].result.capabilities.tools);
  assert.match(byId[1].result.instructions, /capabilities/);
  const names = byId[2].result.tools.map((t: any) => t.name);
  for (const n of ['capabilities', 'schema', 'examples', 'create_project', 'validate', 'render', 'report', 'compare', 'select', 'export', 'verify_package']) assert.ok(names.includes(n), n);
  assert.ok(!names.some((n: string) => /shell|exec|deploy|upload/.test(n)), '不提供 shell/部署类工具');
  assert.ok(byId[2].result.tools.every((t: any) => t.inputSchema?.type === 'object' && t.description.length > 20));
  assert.equal(byId[3].result.isError, false);
  const ctc = combatToolchain();
  assert.equal(byId[3].result.structuredContent.modules.combat.available, ctc.java.available && ctc.core.available);
  assert.ok(byId[3].result.structuredContent.modules.combat.adapterPoint);
  assert.equal(byId[4].result.isError, true);
  assert.equal(byId[4].result.structuredContent.errors[0].code, 'invalid_argument');
  assert.equal(byId[5].result.isError, false);
  assert.equal(byId[6].result.structuredContent.status, 'valid');
});

test('官方 SDK 客户端 + CLI/MCP 同表同结果', async () => {
  const ws = tmpWorkspace();
  const client = new Client({ name: 'sdk-test', version: '0' });
  await client.connect(new StdioClientTransport({ command: process.execPath, args: [MCP, '--root', '.'], cwd: ws, stderr: 'pipe' }));
  const listed = await client.listTools();
  const cliTools = cli(ws, ['tools']).json.tools;
  assert.deepEqual(
    listed.tools.map((t) => ({ name: t.name, description: t.description, inputSchema: t.inputSchema })),
    cliTools.map((t: any) => ({ name: t.name, description: t.description, inputSchema: t.inputSchema })),
    'MCP tools/list 与 CLI tools 来自同一张表',
  );
  const viaMcp: any = await client.callTool({ name: 'create_project', arguments: { dir: 'a' } });
  assert.equal(viaMcp.isError, false);
  const viaCli = cli(ws, ['create_project', '--dir', 'b']);
  assert.equal(viaCli.code, 0);
  assert.deepEqual({ ...viaMcp.structuredContent, project: 'x', next: [] }, { ...viaCli.json, project: 'x', next: [] });

  const vm: any = await client.callTool({ name: 'validate', arguments: { project: 'a', variants: '*' } });
  const vc = cli(ws, ['validate', '--project', 'b', '--variants', '*']);
  const strip = (d: any) => ({ status: d.status, targets: d.targets.map((t: any) => ({ ...t, sceneId: undefined, sceneSha256: undefined, inputsSha256: undefined })), counts: d.counts });
  assert.deepEqual(strip(vm.structuredContent), strip(vc.json));
  await client.close();
});

test('CLI 退出码：用法错误 2、校验失败 1、成功 0', () => {
  const ws = tmpWorkspace();
  assert.equal(cli(ws, ['nope']).code, 2);
  assert.equal(cli(ws, ['validate']).code, 2);
  assert.equal(cli(ws, ['create_project', '--dir', 'p']).code, 0);
  assert.equal(cli(ws, ['patch_json', '--project', 'p', '--file', 'scene/pulse.json', '--json', '{"ops":[{"op":"set","pointer":"/emitters/0/end","value":999}]}']).code, 0);
  const v = cli(ws, ['validate', '--project', 'p']);
  assert.equal(v.code, 1);
  assert.equal(v.json.diagnostics[0].source.file, 'scene/pulse.json');
  assert.equal(cli(ws, ['help', 'render']).json.name, 'render');
});

test('主机在别处启动服务器（cwd 不在工作区）：相对路径按 --root 解析', async () => {
  const ws = tmpWorkspace();
  const client = new Client({ name: 'cwd-test', version: '0' });
  await client.connect(new StdioClientTransport({ command: process.execPath, args: [MCP, '--root', ws], cwd: path.dirname(AGENT), stderr: 'pipe' }));
  const c: any = await client.callTool({ name: 'create_project', arguments: { dir: 'p' } });
  assert.equal(c.isError, false, JSON.stringify(c.structuredContent));
  assert.ok(existsSync(path.join(ws, 'p/studio.project.json')));
  const v: any = await client.callTool({ name: 'validate', arguments: { project: 'p' } });
  assert.equal(v.structuredContent.status, 'valid', JSON.stringify(v.structuredContent));
  const out: any = await client.callTool({ name: 'create_project', arguments: { dir: '../escape' } });
  assert.equal(out.isError, true);
  assert.equal(out.structuredContent.errors[0].code, 'outside_workspace');
  await client.close();
});
