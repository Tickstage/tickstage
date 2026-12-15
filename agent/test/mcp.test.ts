/**
 * 协议层验证：裸 JSON-RPC 握手（不经 SDK 客户端）、官方 SDK 客户端、CLI 与 MCP 同表同结果。
 */
import assert from 'node:assert/strict';
import { spawn, spawnSync } from 'node:child_process';
import { existsSync } from 'node:fs';
import path from 'node:path';
import { test } from 'node:test';
import { AGENT, backendEnv, isAlive, openMcp, reap, tmpWorkspace, trackChild } from './helpers.ts';
import { combatToolchain } from '../src/combat-backend.ts';
import { toolchain } from '../src/backend.ts';

const MCP = path.join(AGENT, 'src/mcp.ts');
const CLI = path.join(AGENT, 'src/cli.ts');

function cli(cwd: string, args: string[]): { code: number; json: any } {
  const r = spawnSync(process.execPath, [CLI, ...args], { cwd, encoding: 'utf8', env: backendEnv(), timeout: 10 * 60 * 1000 });
  return { code: r.status ?? -1, json: JSON.parse(r.stdout) };
}

/**
 * 逐行收发 JSON-RPC；断言 stdout 每一行都是合法 JSON-RPC 消息。
 * 无论成功、协议断言失败还是超时，返回前都确认子进程已退出；onSpawn 供回归测试拿 pid。
 */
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

test('官方 SDK 客户端 + CLI/MCP 同表同结果', async (t) => {
  const ws = tmpWorkspace();
  const { client } = await openMcp(t, { root: '.', cwd: ws, name: 'sdk-test' });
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
  assert.equal(vm.structuredContent.status, 'valid', JSON.stringify(vm.structuredContent));
  const strip = (d: any) => ({ status: d.status, targets: d.targets.map((x: any) => ({ ...x, sceneId: undefined, sceneSha256: undefined, inputsSha256: undefined })), counts: d.counts });
  assert.deepEqual(strip(vm.structuredContent), strip(vc.json));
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

test('主机在别处启动服务器（cwd 不在工作区）：相对路径按 --root 解析', async (t) => {
  const ws = tmpWorkspace();
  const { client } = await openMcp(t, { root: ws, cwd: path.dirname(AGENT), name: 'cwd-test' });
  const c: any = await client.callTool({ name: 'create_project', arguments: { dir: 'p' } });
  assert.equal(c.isError, false, JSON.stringify(c.structuredContent));
  assert.ok(existsSync(path.join(ws, 'p/tickstage.project.json')));
  const v: any = await client.callTool({ name: 'validate', arguments: { project: 'p' } });
  assert.equal(v.structuredContent.status, 'valid', JSON.stringify(v.structuredContent));
  const out: any = await client.callTool({ name: 'create_project', arguments: { dir: '../escape' } });
  assert.equal(out.isError, true);
  assert.equal(out.structuredContent.errors[0].code, 'outside_workspace');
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

test('MCP 子进程看到的后端配置与测试进程一致（STUDIO_* 经 backendEnv 传入）', async (t) => {
  const ws = tmpWorkspace();
  const { client } = await openMcp(t, { root: ws, cwd: path.dirname(AGENT), name: 'env-test' });
  const c: any = await client.callTool({ name: 'capabilities', arguments: {} });
  assert.equal(c.isError, false);
  const tc = toolchain();
  const ctc = combatToolchain();
  const b = c.structuredContent.backends;
  assert.deepEqual(
    { studio: [b.studio.available, b.studio.sha256], studioFx: [b.studioFx.available, b.studioFx.sha256], combat: c.structuredContent.modules.combat.available },
    { studio: [tc.studio.available, tc.studio.sha256?.slice(0, 16)], studioFx: [tc.studioFx.available, tc.studioFx.sha256?.slice(0, 16)], combat: ctc.java.available && ctc.core.available },
  );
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
  // 发一条服务器不会回复的「响应」消息（带 id），等待必然超时
  await assert.rejects(rawSession(ws, [{ jsonrpc: '2.0', id: 99, result: {} }], { timeoutMs: 1500, onSpawn: (p) => (pid = p) }), /MCP 超时/);
  assert.ok(pid > 0);
  assert.throws(() => process.kill(pid, 0), { code: 'ESRCH' }, `子进程 ${pid} 仍在运行`);
});
