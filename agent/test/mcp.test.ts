import assert from 'node:assert/strict';
import { spawn, spawnSync } from 'node:child_process';
import { mkdirSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import { test } from 'node:test';
import { AGENT, backendEnv, isAlive, openMcp, reap, tmpWorkspace, trackChild } from './helpers.ts';
import { fixture } from './helpers.ts';


const MCP = path.join(AGENT, 'src/mcp.ts');
const CLI = path.join(AGENT, 'src/cli.ts');

function cli(cwd: string, args: string[]): { code: number; json: any } {
  const r = spawnSync(process.execPath, [CLI, ...args], { cwd, encoding: 'utf8', env: backendEnv(), timeout: 10 * 60 * 1000 });
  return { code: r.status ?? -1, json: JSON.parse(r.stdout) };
}

async function rawSession(cwd: string, messages: any[], o: { timeoutMs?: number; onSpawn?: (pid: number) => void } = {}): Promise<any[]> {
  const child = spawn(process.execPath, [MCP, '--root', '.'], { cwd, stdio: ['pipe', 'pipe', 'pipe'], env: backendEnv() });
  trackChild(child.pid);
  if (child.pid) o.onSpawn?.(child.pid);
  child.stderr.resume();
  const replies: any[] = [];
  let buf = '';
  let timer: NodeJS.Timeout | undefined;
  const want = messages.filter((m) => m.id !== undefined).length;
  try {
    await new Promise<void>((resolve, reject) => {
      timer = setTimeout(() => reject(new Error(`MCP 超时：${replies.length}/${want} 条回复`)), o.timeoutMs ?? 60000);
      child.stdout.on('data', (d) => {
        buf += d;
        let i;
        try {
          while ((i = buf.indexOf('\n')) >= 0) {
            const line = buf.slice(0, i);
            buf = buf.slice(i + 1);
            if (!line.trim()) continue;
            const msg = JSON.parse(line);
            assert.equal(msg.jsonrpc, '2.0', `stdout 混入非协议内容：${line.slice(0, 200)}`);
            replies.push(msg);
            if (replies.length === want) resolve();
          }
        } catch (e) {
          reject(e);
        }
      });
      child.on('error', reject);
      child.on('exit', () => resolve());
      for (const m of messages) child.stdin.write(JSON.stringify(m) + '\n');
    });
  } finally {
    clearTimeout(timer);
    child.stdin.end();
    if (child.pid && !(await reap(child.pid))) throw new Error(`MCP 子进程 ${child.pid} 未能退出`);
  }
  return replies;
}

test('裸 JSON-RPC：initialize → initialized → tools/list → tools/call', async () => {
  const ws = tmpWorkspace();
  const r = await rawSession(ws, [
    { jsonrpc: '2.0', id: 1, method: 'initialize', params: { protocolVersion: '2025-06-18', capabilities: {}, clientInfo: { name: 'raw-test', version: '0' } } },
    { jsonrpc: '2.0', method: 'notifications/initialized' },
    { jsonrpc: '2.0', id: 2, method: 'tools/list' },
    { jsonrpc: '2.0', id: 3, method: 'tools/call', params: { name: 'project_schema', arguments: { topic: 'guide' } } },
    { jsonrpc: '2.0', id: 4, method: 'tools/call', params: { name: 'render', arguments: { project: 'nope', bogus: true } } },
    { jsonrpc: '2.0', id: 5, method: 'tools/call', params: { name: 'create_project', arguments: { dir: 'p' } } },
    { jsonrpc: '2.0', id: 6, method: 'tools/call', params: { name: 'project_validate', arguments: { project: '../outside' } } },
  ]);
  const byId = Object.fromEntries(r.map((m) => [m.id, m]));
  assert.equal(byId[1].result.serverInfo.name, 'studio-agent');
  assert.ok(byId[1].result.capabilities.tools);
  assert.match(byId[1].result.instructions, /project_schema/);
  const list = byId[2].result.tools;
  assert.deepEqual(list.map((t: any) => t.name).sort(), [
    'content_build', 'content_bundle', 'content_check', 'content_deploy', 'content_inspect', 'content_preview', 'content_schema', 'content_test',
    'encounter_direct', 'encounter_query', 'encounter_simulate', 'project_balance',
    'project_compile', 'project_schema', 'project_validate', 'render',
  ]);
  assert.ok(list.every((t: any) => t.inputSchema.type === 'object' && t.description));
  assert.equal(byId[3].result.structuredContent.files['tickstage.project.json'].version, 1);
  assert.equal(byId[4].result.structuredContent.errors[0].code, 'invalid_argument');
  assert.equal(byId[5].result.structuredContent.errors[0].code, 'unknown_tool');
  assert.equal(byId[6].result.structuredContent.errors[0].code, 'outside_workspace');
});

test('宿主从空目录写入文件，CLI 与 MCP 校验同一工程', async t => {
  const ws = tmpWorkspace();
  const { client } = await openMcp(t, { root: ws, cwd: AGENT, name: 'author' });
  const guide: any = await client.callTool({ name: 'project_schema', arguments: { topic: 'guide' } });
  for (const [name, data] of Object.entries(guide.structuredContent.files)) {
    const file = path.join(ws, name);
    mkdirSync(path.dirname(file), { recursive: true });
    writeFileSync(file, JSON.stringify(data));
  }
  const result: any = await client.callTool({ name: 'project_validate', arguments: { project: '.' } });
  assert.equal(result.isError, false, JSON.stringify(result.structuredContent));
  assert.deepEqual(result.structuredContent, cli(ws, ['project_validate', '--project', '.']).json);
  for (const name of ['project_apply', 'read_file', 'write_file', 'patch_json', 'export', 'iterate_auto']) {
    const r: any = await client.callTool({ name, arguments: {} });
    assert.equal(r.structuredContent.errors[0].code, 'unknown_tool');
  }
});

test('CLI 退出码区分参数错误和内容错误', () => {
  const ws = tmpWorkspace();
  assert.equal(cli(ws, ['nope']).code, 2);
  assert.equal(cli(ws, ['validate']).code, 2);
  fixture(ws, 'p');
  writeFileSync(path.join(ws, 'p/scene/pulse.json'), '{');
  const v = cli(ws, ['validate', '--project', 'p']);
  assert.equal(v.code, 1);
  assert.equal(v.json.diagnostics[0].source.file, 'scene/pulse.json');
  assert.equal(cli(ws, ['help', 'render']).json.name, 'render');
});

test('backendEnv：只带 SDK 默认变量与后端配置，剔除无关环境与凭据', () => {
  const env = backendEnv({
    PATH: '/bin', HOME: '/h', SHELL: '/bin/zsh', TERM: 'xterm', USER: 'u', LOGNAME: 'u',
    STUDIO_ROOT: '/r', STUDIO_BIN: '/r/studio', STUDIO_COMBAT_CORE_JAR: '/r/core.jar', TICKSTAGE_BIN: '/r/tickstage', COMBAT_SKIP_BUILD: '1',
    CARGO_TARGET_DIR: '/t', JAVA_HOME: '/jdk', TMPDIR: '/tmp/x', PYTHONDONTWRITEBYTECODE: '1',
    AWS_SECRET_ACCESS_KEY: 's', GITHUB_TOKEN: 's', OPENAI_API_KEY: 's', STUDIO_API_TOKEN: 's', STUDIO_UPLOAD_SECRET: 's', NPM_CONFIG_USERCONFIG: '/n',
    NODE_OPTIONS: '--require=/evil.js', SSH_AUTH_SOCK: '/sock', BASH_FUNC_x: '() { :; }', STUDIO_FN: '() { :; }',
  });
  assert.deepEqual(Object.keys(env).sort(), [
    'CARGO_TARGET_DIR', 'COMBAT_SKIP_BUILD', 'HOME', 'JAVA_HOME', 'LOGNAME', 'PATH', 'PYTHONDONTWRITEBYTECODE', 'SHELL',
    'STUDIO_BIN', 'STUDIO_COMBAT_CORE_JAR', 'STUDIO_ROOT', 'TERM', 'TICKSTAGE_BIN', 'TMPDIR', 'USER',
  ]);
  assert.equal(env.STUDIO_BIN, '/r/studio');
});

test('用例中途断言失败：openMcp 登记的 after 钩子关掉服务器并确认退出', async () => {
  const ws = tmpWorkspace();
  const hooks: (() => Promise<void>)[] = [];
  let pid = 0;
  await assert.rejects(
    (async () => {
      const h = await openMcp({ after: (fn) => hooks.push(fn) }, { root: ws, cwd: ws, name: 'fail-test' });
      pid = h.pid;
      await h.client.listTools();
      assert.fail('模拟断言失败');
    })(),
    /模拟断言失败/,
  );
  assert.ok(isAlive(pid), '钩子运行前服务器仍在');
  assert.equal(hooks.length, 1);
  await hooks[0]();
  await hooks[0]();
  assert.throws(() => process.kill(pid, 0), { code: 'ESRCH' }, `子进程 ${pid} 仍在运行`);
});

test('裸 JSON-RPC 会话超时：先报错，返回前子进程已退出', async () => {
  const ws = tmpWorkspace();
  let pid = 0;
  await assert.rejects(rawSession(ws, [{ jsonrpc: '2.0', id: 99, result: {} }], { timeoutMs: 1500, onSpawn: (p) => (pid = p) }), /MCP 超时/);
  assert.ok(pid > 0);
  assert.throws(() => process.kill(pid, 0), { code: 'ESRCH' }, `子进程 ${pid} 仍在运行`);
});
