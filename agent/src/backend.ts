/**
 * 已有后端的唯一调用点：studio（Rust 出片 CLI）、studio-fx（交付打包器）、SDK CLI（可信 TS）、ffmpeg。
 * - 只用 argv 数组 spawn，不经 shell；传给后端的输入只有本工具合成的 .json 路径或已核验的脚本路径。
 * - 不触发 cargo 构建：二进制缺失时报 unavailable 并给出构建命令。
 * - 后端 stdout 必须是 JSON，否则报 backend_error；ok 以「解析出的 ok」与退出码共同判定。
 */
import { spawnSync } from 'node:child_process';
import { existsSync, readdirSync, statSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { AGENT_VERSION, fileSha256, sha256 } from './util.ts';

export const STUDIO_ROOT = process.env.STUDIO_ROOT
  ? path.resolve(process.env.STUDIO_ROOT)
  : path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');

const nativeDir = path.join(process.env.CARGO_TARGET_DIR ?? path.join(STUDIO_ROOT, 'target'), 'release');
export const paths = {
  project: process.env.TICKSTAGE_PROJECT_BIN ?? path.join(nativeDir, 'tickstage-project'),
  compiler: process.env.TICKSTAGE_COMPILE_BIN ?? path.join(nativeDir, 'tickstage-compile'),
  studio: process.env.STUDIO_BIN ?? path.join(process.env.CARGO_TARGET_DIR ?? path.join(STUDIO_ROOT, 'target'), 'release/studio'),
  studioFx: process.env.STUDIO_FX_BIN ?? path.join(STUDIO_ROOT, 'delivery/packer/target/release/studio-fx'),
  sdkCli: path.join(STUDIO_ROOT, 'sdk/src/cli.ts'),
  sdkSrc: path.join(STUDIO_ROOT, 'sdk/src'),
  node: process.env.STUDIO_NODE ?? process.execPath,
  ffmpeg: process.env.STUDIO_FFMPEG ?? 'ffmpeg',
  ffprobe: process.env.STUDIO_FFPROBE ?? 'ffprobe',
};

export const BUILD_HINTS = {
  studio: 'cargo build --release -p studio-cli（在仓库根下；生成 tickstage 与兼容名 studio）',
  studioFx: 'cargo build --release（在 delivery/packer/ 下）',
  ffmpeg: '安装 ffmpeg 并放入 PATH，或设置 STUDIO_FFMPEG',
};

export interface RunResult {
  ok: boolean;
  exitCode: number;
  json?: any;
  stdout: string;
  stderr: string;
  ms: number;
  argv: string[];
}

export interface RunOpts { cwd?: string; timeoutMs?: number; env?: Record<string, string> }

function run(bin: string, args: string[], o: RunOpts = {}): RunResult {
  for (const a of args) {
    if (typeof a !== 'string') throw new Error('参数必须是字符串');
  }
  const t0 = Date.now();
  const r = spawnSync(bin, args, {
    cwd: o.cwd,
    encoding: 'utf8',
    maxBuffer: 256 * 1024 * 1024,
    timeout: o.timeoutMs ?? 30 * 60 * 1000,
    env: { ...process.env, STUDIO_ROOT, STUDIO_SKIP_BUILD: '1', ...o.env },
  });
  const ms = Date.now() - t0;
  const stdout = r.stdout ?? '';
  let json: any;
  try {
    json = stdout.trim() ? JSON.parse(stdout) : undefined;
  } catch {
    json = undefined;
  }
  const exitCode = r.status ?? (r.error ? 127 : 1);
  return { ok: exitCode === 0 && (json?.ok ?? true) !== false, exitCode, json, stdout, stderr: (r.stderr ?? '') + (r.error ? String(r.error) : ''), ms, argv: [bin, ...args] };
}

/** 调用 studio（Rust）。args 第一个是子命令。 */
export function studio(args: string[], o: RunOpts = {}): RunResult {
  return run(paths.studio, args, o);
}

export function studioFx(args: string[], o: RunOpts = {}): RunResult {
  return run(paths.studioFx, args, o);
}

/** 只在 trust 校验通过后调用：执行可信 TS 脚本构建场景。 */
export function sdk(args: string[], o: RunOpts = {}): RunResult {
  return run(paths.node, [paths.sdkCli, ...args], o);
}

export function ffmpeg(args: string[], o: RunOpts = {}): RunResult {
  const r = run(paths.ffmpeg, ['-hide_banner', '-loglevel', 'error', '-y', ...args], o);
  return { ...r, ok: r.exitCode === 0 };
}

export function ffprobe(args: string[], o: RunOpts = {}): RunResult {
  return run(paths.ffprobe, ['-v', 'error', '-of', 'json', ...args], o);
}

/** 后端 JSON 失败输出 → 统一错误数组。 */
export function backendErrors(r: RunResult, stage: string): any[] {
  if (r.json && Array.isArray(r.json.errors) && r.json.errors.length) return r.json.errors;
  // 子阶段（如 render 的 portable 便携包）把错误放在嵌套对象里
  for (const v of Object.values<any>(r.json ?? {})) {
    if (v && typeof v === 'object' && Array.isArray(v.errors) && v.errors.length) return v.errors.map((e: any) => ({ ...e, stage: v.stage ?? stage }));
  }
  if (r.json === undefined) {
    return [{ code: 'backend_error', message: `${path.basename(r.argv[0])} 没有输出 JSON（退出码 ${r.exitCode}）`, stage, stderr: r.stderr.slice(-2000) }];
  }
  return [{ code: 'backend_error', message: `${path.basename(r.argv[0])} 失败（退出码 ${r.exitCode}）`, stage, stderr: r.stderr.slice(-2000) }];
}

// ---------- 工具链指纹（进入缓存键） ----------

interface Fingerprint {
  available: boolean;
  path: string;
  sha256?: string;
  version?: string;
  hint?: string;
}

let fpCache: { key: string; value: Toolchain } | undefined;

export interface Toolchain {
  agent: string;
  project: Fingerprint;
  compiler: Fingerprint;
  studio: Fingerprint;
  studioFx: Fingerprint;
  sdk: Fingerprint;
  node: Fingerprint;
  ffmpeg: Fingerprint;
}

function binFp(p: string, hint: string): Fingerprint {
  if (!existsSync(p)) return { available: false, path: p, hint };
  return { available: true, path: p, sha256: fileSha256(p) };
}

function sdkFp(): Fingerprint {
  if (!existsSync(paths.sdkCli)) return { available: false, path: paths.sdkSrc };
  const files = readdirSync(paths.sdkSrc).filter((f) => f.endsWith('.ts')).sort();
  const h = sha256(files.map((f) => `${f}\0${fileSha256(path.join(paths.sdkSrc, f))}`).join('\n'));
  return { available: true, path: paths.sdkSrc, sha256: h };
}

function ffmpegFp(): Fingerprint {
  const r = spawnSync(paths.ffmpeg, ['-version'], { encoding: 'utf8' });
  if (r.status !== 0) return { available: false, path: paths.ffmpeg, hint: BUILD_HINTS.ffmpeg };
  const version = (r.stdout.split('\n')[0] ?? '').trim();
  return { available: true, path: paths.ffmpeg, version, sha256: sha256(version) };
}

/**
 * 工具链指纹按文件 mtime 记忆（同一进程内二进制被上游重编后会重新计算）。
 */
export function toolchain(): Toolchain {
  const stamp = [paths.studio, paths.studioFx, paths.sdkCli, paths.project, paths.compiler]
    .map((p) => {
      try {
        const s = statSync(p);
        return `${p}:${s.mtimeMs}:${s.size}`;
      } catch {
        return `${p}:none`;
      }
    })
    .join('|');
  if (fpCache?.key === stamp) return fpCache.value;
  const value: Toolchain = {
    agent: AGENT_VERSION,
    project: binFp(paths.project, 'local/build.sh --out DIR --parts project'),
    compiler: binFp(paths.compiler, 'local/build.sh --out DIR --parts compiler'),
    studio: binFp(paths.studio, BUILD_HINTS.studio),
    studioFx: binFp(paths.studioFx, BUILD_HINTS.studioFx),
    sdk: sdkFp(),
    node: { available: true, path: paths.node, version: process.versions.node, sha256: sha256(`node-${process.versions.node.split('.')[0]}`) },
    ffmpeg: ffmpegFp(),
  };
  fpCache = { key: stamp, value };
  return value;
}


let limitsCache: unknown;
try {
  const { pathToFileURL } = await import('node:url');
  limitsCache = (await import(pathToFileURL(path.join(paths.sdkSrc, 'validate.ts')).href)).LIMITS;
} catch {
  limitsCache = undefined;
}

/** SDK 维护的场景上限（与 core 同步，由 SDK 测试保证）。 */
export function sdkLimits(): unknown {
  return limitsCache;
}

export function requireBackend(name: 'studio' | 'studioFx' | 'ffmpeg'): Fingerprint {
  const fp = toolchain()[name];
  if (!fp.available) {
    throw new BackendUnavailable(name, fp);
  }
  return fp;
}

export class BackendUnavailable extends Error {
  backend: string;
  fp: Fingerprint;
  constructor(backend: string, fp: Fingerprint) {
    super(`后端 ${backend} 不可用：${fp.path} 不存在。${fp.hint ?? ''}`);
    this.backend = backend;
    this.fp = fp;
  }
}

/** 统一工程与编译器仅接受本机构建目录中的固定入口，不触发构建。 */
export function native(name: 'project' | 'compiler', args: string[], cwd?: string): any {
  const fp = toolchain()[name];
  if (!fp.available) throw new BackendUnavailable(name, fp);
  const r = run(fp.path, args, { cwd, timeoutMs: 120000 });
  if (!r.json || (!r.ok && r.json.ok !== false)) throw new Error(`${name} exited ${r.exitCode}: ${r.stderr.slice(-500)}`);
  return r.json;
}
