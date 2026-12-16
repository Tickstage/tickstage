/** 仅由宿主 --trace 开启。参数可含完整作品，记录只留在第一个工作区根内。 */
import { appendFileSync, closeSync, constants, fstatSync, openSync } from 'node:fs';
import path from 'node:path';
import type { ToolEnv, ToolOutput } from './tools.ts';
import { ensureDir, EXIT, realish } from './util.ts';

export function tracedCall(via: 'cli' | 'mcp', enabled: boolean, call: (name: string, args: unknown, env: ToolEnv) => ToolOutput, name: string, args: unknown, env: ToolEnv): ToolOutput {
  if (!enabled) return call(name, args, env);
  const root = env.ws.roots[0];
  const file = 'tickstage.calls.jsonl';
  let fd: number | undefined;
  try {
    ensureDir(root);
    if (realish(root) !== root) throw new Error('工作区已变化');
    fd = openSync(path.join(root, file), constants.O_WRONLY | constants.O_CREAT | constants.O_APPEND | constants.O_NOFOLLOW | constants.O_NONBLOCK, 0o600);
    const st = fstatSync(fd);
    if (!st.isFile() || st.nlink !== 1) throw new Error('需要独立的普通文件');
  } catch {
    if (fd !== undefined) closeSync(fd);
    return { exitCode: EXIT.USAGE, data: { ok: false, status: 'usage', errors: [{ code: 'trace_unavailable', message: '无法安全打开 ' + file + '，未调用工具' }] } };
  }
  try {
    const result = call(name, args, { ...env, traceFile: path.join(root, file) });
    const { status, runId, revision, id, delivery, sources } = result.data;
    try {
      appendFileSync(fd, JSON.stringify({ at: new Date().toISOString(), via, name, args, exitCode: result.exitCode, status, runId, revision, id, delivery, sources }) + '\n');
    } catch {
      result.data.traceWarning = '调用已执行，但记录写入失败';
    }
    return result;
  } finally { closeSync(fd); }
}
