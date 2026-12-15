import { mkdirSync, mkdtempSync, readFileSync, readdirSync, realpathSync, rmSync, rmdirSync } from 'node:fs';
import { createHash } from 'node:crypto';
import path from 'node:path';
import { callTool, defaultWorkspace } from '../src/tools.ts';
import { toolchain } from '../src/backend.ts';

export const STUDIO = path.resolve(import.meta.dirname, '../..');
export const AGENT = path.join(STUDIO, 'agent');

const created: string[] = [];
process.on('exit', () => {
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

export function cacheOf(items: any[]): Record<string, string> {
  return Object.fromEntries(items.map((x) => [x.target, x.cache]));
}
