import { createHash, randomUUID } from 'node:crypto';
import { existsSync, lstatSync, mkdirSync, readdirSync, readFileSync, realpathSync, renameSync, statSync, writeFileSync } from 'node:fs';
import path from 'node:path';

/** 工具层自身版本：进入所有缓存键，算法变化时递增。 */
export const AGENT_VERSION = '0.1.0';

export const EXIT = { OK: 0, INVALID: 1, USAGE: 2, RUNTIME: 3 } as const;

/** 工具调用中可预期的失败：携带结构化错误，CLI/MCP 原样返回。 */
export class ToolError extends Error {
  code: string;
  exitCode: number;
  details: Record<string, unknown>;
  constructor(code: string, message: string, exitCode: number = EXIT.USAGE, details: Record<string, unknown> = {}) {
    super(message);
    this.code = code;
    this.exitCode = exitCode;
    this.details = details;
  }
}

export function sha256(data: string | Buffer | Uint8Array): string {
  return createHash('sha256').update(data).digest('hex');
}

export function fileSha256(file: string): string {
  return sha256(readFileSync(file));
}

/** 键序固定的 JSON，用于哈希。 */
export function stableStringify(v: unknown): string {
  if (Array.isArray(v)) return '[' + v.map(stableStringify).join(',') + ']';
  if (v && typeof v === 'object') {
    const o = v as Record<string, unknown>;
    return '{' + Object.keys(o).filter((k) => o[k] !== undefined).sort().map((k) => JSON.stringify(k) + ':' + stableStringify(o[k])).join(',') + '}';
  }
  return JSON.stringify(v ?? null);
}

/** 所有阶段缓存键的唯一入口，统一混入工具层版本。 */
export function keyOf(parts: Record<string, unknown>): string {
  return sha256(stableStringify({ ...parts, agentVersion: AGENT_VERSION }));
}

export function ensureDir(d: string): void {
  mkdirSync(d, { recursive: true });
}

/** 原子写：先写临时文件再改名。 */
export function writeAtomic(file: string, data: string | Buffer): void {
  ensureDir(path.dirname(file));
  const tmp = `${file}.tmp-${randomUUID()}`;
  writeFileSync(tmp, data, { flag: 'wx' });
  renameSync(tmp, file);
}

export function writeJson(file: string, v: unknown): void {
  writeAtomic(file, JSON.stringify(v, null, 2) + '\n');
}

export function readJson<T = unknown>(file: string): T {
  return JSON.parse(readFileSync(file, 'utf8')) as T;
}

export function tryReadJson<T = unknown>(file: string): T | undefined {
  try {
    return readJson<T>(file);
  } catch {
    return undefined;
  }
}

/** 目录内容哈希（相对路径 + 文件哈希，排序后）。跳过隐藏文件。 */
export function dirSha256(dir: string): string {
  const files: string[] = [];
  const walk = (d: string) => {
    for (const e of readdirSync(d, { withFileTypes: true }).sort((a, b) => a.name.localeCompare(b.name))) {
      if (e.name.startsWith('.')) continue;
      const p = path.join(d, e.name);
      if (e.isDirectory()) walk(p);
      else if (e.isFile()) files.push(p);
    }
  };
  walk(dir);
  return sha256(files.map((f) => `${path.relative(dir, f)}\0${fileSha256(f)}`).join('\n'));
}

export function isInside(child: string, parent: string): boolean {
  const rel = path.relative(parent, child);
  return rel === '' || (!rel.startsWith('..') && !path.isAbsolute(rel));
}

/** realpath，不存在时取最近存在祖先的 realpath 再拼回剩余部分。 */
export function realish(p: string): string {
  const abs = path.resolve(p);
  let cur = abs;
  const rest: string[] = [];
  while (!existsSync(cur)) {
    if (lstatSync(cur, { throwIfNoEntry: false })?.isSymbolicLink()) {
      throw new ToolError('path_outside_project', '拒绝未解析的符号链接');
    }
    rest.unshift(path.basename(cur));
    const up = path.dirname(cur);
    if (up === cur) break;
    cur = up;
  }
  return path.join(realpathSync(cur), ...rest);
}

export function isDir(p: string): boolean {
  try {
    return statSync(p).isDirectory();
  } catch {
    return false;
  }
}

export function isFile(p: string): boolean {
  try {
    return statSync(p).isFile();
  } catch {
    return false;
  }
}

/** 统一的正斜杠相对路径，便于跨平台输出。 */
export function rel(from: string, to: string): string {
  return path.relative(from, to).split(path.sep).join('/');
}

export function levenshtein(a: string, b: string): number {
  const dp = Array.from({ length: a.length + 1 }, (_, i) => [i, ...Array(b.length).fill(0)]);
  for (let j = 1; j <= b.length; j++) dp[0][j] = j;
  for (let i = 1; i <= a.length; i++) {
    for (let j = 1; j <= b.length; j++) {
      dp[i][j] = Math.min(dp[i - 1][j] + 1, dp[i][j - 1] + 1, dp[i - 1][j - 1] + (a[i - 1] === b[j - 1] ? 0 : 1));
    }
  }
  return dp[a.length][b.length];
}

export function nearest(word: string, candidates: string[], maxDist = 3): string | undefined {
  let best: string | undefined;
  let bestD = Infinity;
  for (const c of candidates) {
    const d = levenshtein(word.toLowerCase(), c.toLowerCase());
    if (d < bestD) {
      bestD = d;
      best = c;
    }
  }
  return bestD <= maxDist ? best : undefined;
}

export function fmtTick(t: number): string {
  return String(Math.round(t * 1000) / 1000);
}


/** 后端会自行创建子目录和写文件，调用前拒绝产物树中已有的路径重定向。 */
export function guardOutputs(root: string): void {
  function visit(file: string) {
    const st = lstatSync(file, { throwIfNoEntry: false });
    if (!st) return;
    if (st.isSymbolicLink() || (!st.isDirectory() && (!st.isFile() || st.nlink > 1))) {
      throw new ToolError('unsafe_output', '产物目录含链接或特殊文件 ' + rel(root, file));
    }
    if (st.isDirectory()) for (const entry of readdirSync(file)) visit(path.join(file, entry));
  }
  visit(path.join(root, 'out'));
  visit(path.join(root, '.studio-agent'));
}
