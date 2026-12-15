import { mkdirSync, mkdtempSync, readFileSync, readdirSync, realpathSync, rmSync, rmdirSync } from 'node:fs';
import { createHash } from 'node:crypto';
import path from 'node:path';
import { Client } from '@modelcontextprotocol/sdk/client/index.js';
import { StdioClientTransport } from '@modelcontextprotocol/sdk/client/stdio.js';
import { callTool, defaultWorkspace } from '../src/tools.ts';
import { toolchain } from '../src/backend.ts';

export const STUDIO = path.resolve(import.meta.dirname, '../..');
export const AGENT = path.join(STUDIO, 'agent');
export const MCP_ENTRY = path.join(AGENT, 'src/mcp.ts');

/** 本进程启动、尚未确认退出的子进程；只兜底清理这些 pid。 */
const ownChildren = new Set<number>();

const created: string[] = [];
process.on('exit', () => {
  for (const pid of ownChildren) {
    try {
      process.kill(pid, 'SIGKILL');
    } catch {
      // 已退出
    }
  }
  if (process.env.KEEP_TEST_WS) return;
  for (const d of created) rmSync(d, { recursive: true, force: true });
  try {
    rmdirSync(path.join(AGENT, 'test-work'));
  } catch {
    // 其他测试进程还在用
  }
});

/**
 * 测试工作区放在 agent/test-work 下（已 gitignore），进程退出时删除；KEEP_TEST_WS=1 保留排查。
 * 不能放在 . 开头的目录：后端的便携包会拒绝经过隐藏目录的分层引用。
 */
export function tmpWorkspace(prefix = 'ws-'): string {
  const base = path.join(AGENT, 'test-work');
  mkdirSync(base, { recursive: true });
  const d = realpathSync(mkdtempSync(path.join(base, prefix)));
  created.push(d);
  return d;
}

export function tool(cwd: string, name: string, args: Record<string, unknown> = {}, trusted: string[] = []) {
  return callTool(name, args, { ws: defaultWorkspace(cwd, [cwd], trusted), cwd });
}

export const canRender = (() => {
  const tc = toolchain();
  return tc.studio.available && tc.ffmpeg.available;
})();

export const canExport = toolchain().studioFx.available;

/** 源文件（不含产物）哈希表。 */
export function sourceHashes(dir: string): Record<string, string> {
  const out: Record<string, string> = {};
  const walk = (d: string) => {
    for (const e of readdirSync(d, { withFileTypes: true })) {
      if (e.name === 'out' || e.name.startsWith('.')) continue;
      const p = path.join(d, e.name);
      if (e.isDirectory()) walk(p);
      else out[path.relative(dir, p)] = createHash('sha256').update(readFileSync(p)).digest('hex');
    }
  };
  walk(dir);
  return out;
}

export function dirHash(d: string): string {
  const h = createHash('sha256');
  const walk = (x: string) => {
    for (const e of readdirSync(x, { withFileTypes: true }).sort((a, b) => a.name.localeCompare(b.name))) {
      const p = path.join(x, e.name);
      if (e.isDirectory()) walk(p);
      else h.update(path.relative(d, p) + '\0').update(readFileSync(p));
    }
  };
  walk(d);
  return h.digest('hex');
}

const BACKEND_ENV_PREFIX = /^(STUDIO|TICKSTAGE|COMBAT)_/;
const BACKEND_ENV_EXTRA = ['CARGO_TARGET_DIR', 'JAVA_HOME', 'PYTHONDONTWRITEBYTECODE', 'TMPDIR', 'LANG', 'LC_ALL', 'LC_CTYPE'];
/** 与 SDK getDefaultEnvironment() 的 POSIX 清单一致。 */
const SDK_DEFAULT_ENV = ['HOME', 'LOGNAME', 'PATH', 'SHELL', 'TERM', 'USER'];
const SECRET_LIKE = /TOKEN|SECRET|PASSW|CREDENTIAL|API_?KEY|PRIVATE|AUTH|COOKIE|SESSION/i;

/**
 * 子进程（MCP 服务器）用的环境：SDK 默认安全变量 + 后端配置（STUDIO_* / TICKSTAGE_* / COMBAT_* 等），
 * 不带其余环境；名字像凭据的变量即使带后端前缀也剔除。
 */
export function backendEnv(source: NodeJS.ProcessEnv = process.env): Record<string, string> {
  const env: Record<string, string> = {};
  for (const [k, v] of Object.entries(source)) {
    if (v === undefined || v.startsWith('()') || SECRET_LIKE.test(k)) continue;
    if (SDK_DEFAULT_ENV.includes(k) || BACKEND_ENV_PREFIX.test(k) || BACKEND_ENV_EXTRA.includes(k)) env[k] = v;
  }
  return env;
}

export function isAlive(pid: number): boolean {
  try {
    process.kill(pid, 0);
    return true;
  } catch (e: any) {
    return e.code === 'EPERM';
  }
}

/** 等自己启动的子进程退出；超时先 SIGTERM 再 SIGKILL。返回是否确认已退出。 */
export async function reap(pid: number, ms = 5000): Promise<boolean> {
  for (const sig of [null, 'SIGTERM', 'SIGKILL'] as const) {
    if (sig && isAlive(pid)) {
      try {
        process.kill(pid, sig);
      } catch {
        // 已退出
      }
    }
    const until = Date.now() + ms;
    while (isAlive(pid) && Date.now() < until) await new Promise((r) => setTimeout(r, 50));
    if (!isAlive(pid)) {
      ownChildren.delete(pid);
      return true;
    }
  }
  return false;
}

export function trackChild(pid: number | undefined | null): void {
  if (pid) ownChildren.add(pid);
}

export interface McpHandle {
  client: Client;
  pid: number;
  /** 服务器 stderr 末尾（排查用；同时持续读走，避免管道写满阻塞服务器）。 */
  stderr: () => string;
  /** 幂等；关闭客户端并确认子进程已退出。 */
  close: () => Promise<void>;
}

/** 以 backendEnv() 启动 stdio MCP 服务器并连上官方 SDK 客户端。 */
export async function startMcp(o: { root: string; cwd: string; name?: string; env?: Record<string, string> }): Promise<McpHandle> {
  const transport = new StdioClientTransport({ command: process.execPath, args: [MCP_ENTRY, '--root', o.root], cwd: o.cwd, env: o.env ?? backendEnv(), stderr: 'pipe' });
  let tail = '';
  transport.stderr?.on('data', (d) => {
    tail = (tail + d).slice(-8192);
  });
  const client = new Client({ name: o.name ?? 'test', version: '0' });
  // SDK 的 close() 会清掉进程句柄，pid 须在连接后立即记下，正文里先调过 client.close() 也能确认退出
  let pid: number | null = null;
  let closing: Promise<void> | undefined;
  const close = () =>
    (closing ??= (async () => {
      const p = pid ?? transport.pid;
      await client.close().catch(() => {});
      if (p && !(await reap(p))) throw new Error(`MCP 子进程 ${p} 未能退出`);
    })());
  try {
    await client.connect(transport);
  } catch (e) {
    trackChild(transport.pid);
    await close().catch(() => {});
    throw e;
  }
  pid = transport.pid!;
  trackChild(pid);
  return { client, pid, stderr: () => tail, close };
}

/** 测试结束（含断言失败、超时）时由 node:test 的 after 钩子关闭服务器。 */
export async function openMcp(t: { after: (fn: () => Promise<void>) => void }, o: Parameters<typeof startMcp>[0]): Promise<McpHandle> {
  const h = await startMcp(o);
  t.after(() => h.close());
  return h;
}

export function cacheOf(items: any[]): Record<string, string> {
  return Object.fromEntries(items.map((x) => [x.target, x.cache]));
}
