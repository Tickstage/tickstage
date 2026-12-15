/**
 * 战斗后端的唯一调用点：combat/core 的 jar、combat/ai/bridge-core 的 jar（BridgeMain 与 combat-ai CLI 的 validate/explain/schema）、
 * combat/director 的二进制。只用固定的 argv 数组 spawn，不经 shell，不触发 mvn/cargo 构建；产物缺失时报 unavailable。
 * 导入本模块不做任何探测或 spawn：全部惰性执行，按文件 mtime/size 记忆。
 */
import { spawnSync } from 'node:child_process';
import { closeSync, existsSync, fstatSync, openSync, readSync, readdirSync, statSync } from 'node:fs';
import path from 'node:path';
import { STUDIO_ROOT } from './backend.ts';
import type { RunResult } from './backend.ts';
import { fileSha256, sha256 } from './util.ts';

/** 战斗适配层版本：只进入战斗相关缓存键（不动 AGENT_VERSION，旧项目的缓存不受影响）。 */
export const COMBAT_ADAPTER_VERSION = 'combat-0.1.0';

export const combatPaths = () => ({
  java: process.env.STUDIO_JAVA ?? 'java',
  coreJar: process.env.STUDIO_COMBAT_CORE_JAR ?? path.join(STUDIO_ROOT, 'combat/core/target/studio-combat-core-1.0.0.jar'),
  coreSrc: path.join(STUDIO_ROOT, 'combat/core/src/main'),
  bridgeJar: process.env.STUDIO_COMBAT_BRIDGE_JAR ?? path.join(STUDIO_ROOT, 'combat/ai/bridge-core/target/combat-ai-bridge-core-0.1.0.jar'),
  bridgeSrc: [path.join(STUDIO_ROOT, 'combat/ai/bridge-core/src/main'), path.join(STUDIO_ROOT, 'combat/ai/src/main'), path.join(STUDIO_ROOT, 'combat/core/src/main')],
  studioAi: process.env.STUDIO_COMBAT_STUDIO_AI ?? path.join(STUDIO_ROOT, 'combat/ai/bridge-core/studio-ai'),
  /** studio-ai 运行时的 classpath（含 StudioAi 的 jar 或已编译 classes 目录）；未设置时只检查共享 bridge jar。 */
  aiRuntime: process.env.STUDIO_COMBAT_AI_RUNTIME,
  aiRuntimeSrc: [path.join(STUDIO_ROOT, 'combat/ai/bridge-core/src/main'), path.join(STUDIO_ROOT, 'combat/ai/src/main'), path.join(STUDIO_ROOT, 'combat/core/src/main')],
  director: process.env.STUDIO_DIRECTOR_BIN ?? path.join(STUDIO_ROOT, 'combat/director/target/release/studio-director'),
  directorSrc: path.join(STUDIO_ROOT, 'combat/director/src'),
});

export const COMBAT_BUILD_HINTS = {
  coreJar: 'cd studio/combat/core && mvn -o -q package -DskipTests（本工具不会替你构建）',
  bridgeJar: 'cd studio/combat/ai/bridge-core && mvn -o -q package -DskipTests',
  director: 'cd studio/combat/director && cargo build --release',
  java: '安装 JDK 21 并放入 PATH，或设置 STUDIO_JAVA',
  aiRuntime: '设置 STUDIO_COMBAT_AI_RUNTIME=<含 studio/combat/ai/bridge/runtime/StudioAi.class 的 jar 或 classes 目录>（例如 combat/paper 构建出的插件 jar）；本工具不构建、不执行 studio-ai 启动脚本',
};

/** JVM 统一参数：限制堆，降低批测内存。不影响确定性（digest 只算状态字节）。 */
const JVM_OPTS = ['-Xmx768m', '-XX:+UseSerialGC', '-Xss4m'];

export interface BinFp {
  available: boolean;
  path: string;
  sha256?: string;
  bytes?: number;
  mtime?: string;
  /** 源码比产物新：产物可能落后于源码（只提示，不自动构建）。 */
  stale?: boolean;
  hint?: string;
}

function newestMtime(dirs: string[]): number {
  let newest = 0;
  const walk = (d: string) => {
    let entries;
    try {
      entries = readdirSync(d, { withFileTypes: true });
    } catch {
      return;
    }
    for (const e of entries) {
      const p = path.join(d, e.name);
      if (e.isDirectory()) walk(p);
      else if (e.isFile()) {
        try {
          newest = Math.max(newest, statSync(p).mtimeMs);
        } catch {
          // 并行开发中文件可能在列目录与 stat 之间消失
        }
      }
    }
  };
  dirs.forEach(walk);
  return newest;
}

const fpMemo = new Map<string, { stamp: string; fp: BinFp }>();
function fileFp(p: string, srcDirs: string[], hint: string): BinFp {
  let st;
  try {
    st = statSync(p);
  } catch {
    return { available: false, path: p, hint };
  }
  if (!st.isFile()) return { available: false, path: p, hint };
  const stamp = `${st.mtimeMs}:${st.size}`;
  const m = fpMemo.get(p);
  if (m?.stamp === stamp) return m.fp;
  let sha: string;
  try {
    sha = fileSha256(p);
  } catch (e) {
    return { available: false, path: p, hint: `${hint}（读取失败，可能正在重编：${(e as Error).message}）` };
  }
  const fp: BinFp = { available: true, path: p, sha256: sha, bytes: st.size, mtime: new Date(st.mtimeMs).toISOString(), stale: newestMtime(srcDirs) > st.mtimeMs };
  fpMemo.set(p, { stamp, fp });
  return fp;
}

let javaMemo: { java: string; fp: BinFp & { version?: string } } | undefined;
function javaFp(): BinFp & { version?: string } {
  const java = combatPaths().java;
  if (javaMemo?.java === java) return javaMemo.fp;
  const r = spawnSync(java, ['-version'], { encoding: 'utf8' });
  const text = `${r.stderr ?? ''}${r.stdout ?? ''}`;
  const fp = r.status === 0
    ? { available: true, path: java, version: (text.split('\n')[0] ?? '').trim(), sha256: sha256(text.split('\n').slice(0, 3).join('\n')) }
    : { available: false, path: java, hint: COMBAT_BUILD_HINTS.java };
  javaMemo = { java, fp };
  return fp;
}

export interface CombatToolchain {
  adapter: string;
  java: BinFp & { version?: string };
  core: BinFp;
  bridge: BinFp;
  director: BinFp;
}

export function combatToolchain(): CombatToolchain {
  const p = combatPaths();
  return {
    adapter: COMBAT_ADAPTER_VERSION,
    java: javaFp(),
    core: fileFp(p.coreJar, [p.coreSrc], COMBAT_BUILD_HINTS.coreJar),
    bridge: fileFp(p.bridgeJar, p.bridgeSrc, COMBAT_BUILD_HINTS.bridgeJar),
    director: fileFp(p.director, [p.directorSrc], COMBAT_BUILD_HINTS.director),
  };
}

/** 版本哈希摘要（进入结果与缓存键）。 */
export function versionStamp(tc: CombatToolchain, which: ('core' | 'bridge' | 'director')[]): Record<string, string | undefined> {
  const out: Record<string, string | undefined> = { adapter: tc.adapter, java: tc.java.version };
  for (const w of which) out[w === 'core' ? 'coreJar' : w === 'bridge' ? 'bridgeJar' : 'director'] = tc[w].sha256;
  return out;
}

export class CombatUnavailable extends Error {
  backend: string;
  hint?: string;
  constructor(backend: string, message: string, hint?: string) {
    super(message);
    this.backend = backend;
    this.hint = hint;
  }
}

export function requireCombat(name: 'core' | 'bridge' | 'director'): BinFp {
  const tc = combatToolchain();
  if (name !== 'director' && !tc.java.available) throw new CombatUnavailable('java', `java 不可用（${tc.java.path}）`, COMBAT_BUILD_HINTS.java);
  const fp = tc[name];
  if (!fp.available) throw new CombatUnavailable(name, `${name} 后端产物不存在：${fp.path}`, fp.hint);
  return fp;
}

function run(bin: string, args: string[], o: { cwd?: string; timeoutMs?: number } = {}): RunResult {
  for (const a of args) if (typeof a !== 'string') throw new Error('参数必须是字符串');
  const t0 = Date.now();
  const r = spawnSync(bin, args, { cwd: o.cwd ?? STUDIO_ROOT, encoding: 'utf8', maxBuffer: 64 * 1024 * 1024, timeout: o.timeoutMs ?? 10 * 60 * 1000, env: { ...process.env, COMBAT_SKIP_BUILD: '1' } });
  const ms = Date.now() - t0;
  const stdout = r.stdout ?? '';
  let json: any;
  try {
    json = stdout.trim().startsWith('{') ? JSON.parse(stdout) : undefined;
  } catch {
    json = undefined;
  }
  const exitCode = r.status ?? (r.error ? 127 : 1);
  return { ok: exitCode === 0 && (json?.ok ?? true) !== false, exitCode, json, stdout, stderr: (r.stderr ?? '') + (r.error ? String(r.error) : ''), ms, argv: [bin, ...args] };
}

/** combat/core CLI：validate / describe / schema / simulate / sweep / diff。 */
export function core(args: string[], o: { timeoutMs?: number } = {}): RunResult {
  requireCombat('core');
  const p = combatPaths();
  return run(p.java, [...JVM_OPTS, '-jar', p.coreJar, ...args], o);
}

/** combat/ai/bridge-core 的 BridgeMain run（外部策略驱动真实 core 规则）。 */
export function bridgeRun(args: string[], o: { timeoutMs?: number } = {}): RunResult {
  requireCombat('bridge');
  const p = combatPaths();
  return run(p.java, [...JVM_OPTS, '-cp', p.bridgeJar, 'studio.combat.ai.bridge.BridgeMain', 'run', ...args], o);
}

/** 只允许 combat-ai CLI 中不经参考模拟器（ArenaSim）的子命令。 */
const AI_SAFE = new Set(['validate', 'explain', 'schema']);
export function aiCli(cmd: string, args: string[]): RunResult {
  if (!AI_SAFE.has(cmd)) throw new Error(`combat-ai 子命令 ${cmd} 不在允许列表（run/whatif/counterfactual/experiment 使用参考模拟器 ArenaSim，不接）`);
  requireCombat('bridge');
  const p = combatPaths();
  return run(p.java, [...JVM_OPTS, '-cp', p.bridgeJar, 'studio.combat.ai.cli.Main', cmd, ...args]);
}

/**
 * combat/director：validate / plan（JSON、无需 GPU）与 render / still（GPU 出片，输出只写调用方给的工具产物目录）。
 * fixture 只生成导演夹具（手写轨迹，非战斗），不经本工具。
 */
export const DIRECTOR_WIRED = ['validate', 'plan', 'render', 'still'] as const;
const DIRECTOR_SAFE = new Set<string>(DIRECTOR_WIRED);
export function director(cmd: string, args: string[], o: { timeoutMs?: number } = {}): RunResult {
  if (!DIRECTOR_SAFE.has(cmd)) throw new Error(`director 子命令 ${cmd} 未接入`);
  requireCombat('director');
  return run(combatPaths().director, [cmd, ...args], o);
}

/** director 的真实入口探测：二进制存在 + 用法行列出 plan/validate；文档与 schema 如实报告缺失。 */
let directorProbeMemo: { key: string; value: Record<string, unknown> } | undefined;
export function probeDirector(): Record<string, unknown> {
  const fp = combatToolchain().director;
  const key = fp.sha256 ?? 'none';
  if (directorProbeMemo?.key === key) return directorProbeMemo.value;
  let value: Record<string, unknown>;
  if (!fp.available) {
    value = { available: false, reason: `studio-director 二进制不存在（${fp.path}）`, hint: fp.hint };
  } else {
    const r = run(fp.path, []);
    const usage = `${r.stderr}${r.stdout}`.trim();
    const m = /<([a-z|]+)>/.exec(usage);
    const commands = m ? m[1].split('|') : [];
    const docs = ['docs/director.md', 'combat/director/README.md'].filter((f) => existsSync(path.join(STUDIO_ROOT, f)));
    value = {
      available: commands.includes('plan') && commands.includes('validate'),
      renderAvailable: commands.includes('render') && commands.includes('still'),
      binary: path.relative(STUDIO_ROOT, fp.path),
      sha256: fp.sha256?.slice(0, 16),
      stale: fp.stale,
      usage: usage.slice(0, 300),
      commands,
      wired: DIRECTOR_WIRED.filter((c) => commands.includes(c)),
      gpu: 'render/still 需要 GPU 适配器；不预先探测，首次出片时由 director 报告 perf.adapter，初始化失败报 unavailable',
      notWired: commands.filter((c) => !DIRECTOR_SAFE.has(c)).map((c) => ({ command: c, reason: c === 'fixture' ? '只生成导演夹具（手写轨迹，非 AI 战斗），不作为可用能力' : '本工具未接线' })),
      help: `二进制没有 --help（无参数时只打印一行用法）；子命令说明在 ${docs.length ? `${docs.join('、')} 与 ` : ''}src/bin/studio-director.rs 头注释`,
      docs: docs.length ? docs : null,
      schema: null,
      schemaNote: `CLI 没有 schema 子命令，没有机器可读的 JSON Schema；shot/visuals/stage 格式只有文字说明（${docs.length ? `${docs[0]} §3–§5、` : ''}src/shot.rs、examples/director）`,
    };
  }
  directorProbeMemo = { key, value };
  return value;
}

// ---------------- studio-ai 运行时（combat-ai 档案挂在 core Simulation 上，core 唯一结算） ----------------

export const STUDIO_AI_MAIN = 'studio.combat.ai.bridge.runtime.StudioAi';
export const STUDIO_AI_ENTRY = 'studio/combat/ai/bridge/runtime/StudioAi.class';
/** 适配器依赖的子命令；缺任何一个都不算可用的新 runtime。 */
export const STUDIO_AI_REQUIRED = ['validate', 'run', 'sweep', 'explain', 'whatif'] as const;
const STUDIO_AI_SAFE = new Set<string>([...STUDIO_AI_REQUIRED, 'help']);

export interface AiRuntimeFp extends BinFp {
  /** env = STUDIO_COMBAT_AI_RUNTIME 显式指定；bridge-jar = 未指定时检查的共享 bridge jar。 */
  source: 'env' | 'bridge-jar';
  kind: 'jar' | 'classes' | 'missing';
  /** classpath 里是否真有 StudioAi.class（按 zip 中央目录或文件存在判断，不看文件名）。 */
  entry: boolean;
  commands?: string[];
  missingCommands?: string[];
  docs?: string | null;
  reason?: string;
}

/** 读 zip 中央目录，判断是否含某个条目（jar 是 zip；不解压、不执行）。 */
export function zipHasEntry(file: string, entry: string): boolean {
  const fd = openSync(file, 'r');
  try {
    const size = fstatSync(fd).size;
    const tailLen = Math.min(size, 65557);
    const tail = Buffer.alloc(tailLen);
    readSync(fd, tail, 0, tailLen, size - tailLen);
    let eocd = -1;
    for (let i = tailLen - 22; i >= 0; i--) {
      if (tail.readUInt32LE(i) === 0x06054b50) {
        eocd = i;
        break;
      }
    }
    if (eocd < 0) throw new Error('不是 zip/jar（没有中央目录结尾记录）');
    const cdSize = tail.readUInt32LE(eocd + 12);
    const cdOff = tail.readUInt32LE(eocd + 16);
    if (cdOff + cdSize > size) throw new Error('中央目录越界（可能是 zip64 或文件损坏）');
    const cd = Buffer.alloc(cdSize);
    readSync(fd, cd, 0, cdSize, cdOff);
    const want = Buffer.from(entry, 'utf8');
    for (let i = 0; i + 46 <= cd.length;) {
      if (cd.readUInt32LE(i) !== 0x02014b50) throw new Error('中央目录记录损坏');
      const n = cd.readUInt16LE(i + 28);
      const m = cd.readUInt16LE(i + 30);
      const k = cd.readUInt16LE(i + 32);
      if (n === want.length && cd.subarray(i + 46, i + 46 + n).equals(want)) return true;
      i += 46 + n + m + k;
    }
    return false;
  } finally {
    closeSync(fd);
  }
}

const treeMemo = new Map<string, { stamp: string; sha: string; bytes: number; mtime: number }>();
function treeFp(dir: string): { sha: string; bytes: number; mtime: number } {
  const files: string[] = [];
  let bytes = 0;
  let mtime = 0;
  const walk = (d: string) => {
    for (const e of readdirSync(d, { withFileTypes: true })) {
      const p = path.join(d, e.name);
      if (e.isDirectory()) walk(p);
      else if (e.isFile()) {
        const st = statSync(p);
        files.push(p);
        bytes += st.size;
        mtime = Math.max(mtime, st.mtimeMs);
      }
    }
  };
  walk(dir);
  const stamp = `${files.length}:${bytes}:${mtime}`;
  const m = treeMemo.get(dir);
  if (m?.stamp === stamp) return m;
  files.sort();
  const sha = sha256(files.map((f) => `${path.relative(dir, f).split(path.sep).join('/')}\0${fileSha256(f)}`).join('\n'));
  const v = { stamp, sha, bytes, mtime };
  treeMemo.set(dir, v);
  return v;
}

const helpMemo = new Map<string, { json?: any; error?: string }>();
function studioAiHelp(java: string, cp: string, sha: string): { json?: any; error?: string } {
  const key = `${java}:${sha}`;
  const hit = helpMemo.get(key);
  if (hit) return hit;
  const r = run(java, [...JVM_OPTS, '-cp', cp, STUDIO_AI_MAIN, 'help']);
  const v = r.json?.tool === 'studio-ai' ? { json: r.json } : { error: `help 没有返回 studio-ai 的命令表（退出码 ${r.exitCode}）：${(r.stderr || r.stdout).trim().slice(-400)}` };
  helpMemo.set(key, v);
  return v;
}

/**
 * 当前 studio-ai 后端的身份：显式配置（STUDIO_COMBAT_AI_RUNTIME）优先，否则检查共享 bridge jar。
 * 判定只看内容：classpath 里必须真有 StudioAi.class、java 可用、help 返回 studio-ai 命令表且含全部必需子命令。
 * 旧 bridge jar（只有 BridgeMain / CoreBridge）报 entry=false，不会被当成新 runtime。stale 只提示源码比产物新。
 */
export function aiRuntime(): AiRuntimeFp {
  const p = combatPaths();
  const source: AiRuntimeFp['source'] = p.aiRuntime ? 'env' : 'bridge-jar';
  const target = p.aiRuntime ? path.resolve(STUDIO_ROOT, p.aiRuntime) : p.bridgeJar;
  const miss = (reason: string): AiRuntimeFp => ({ available: false, path: target, source, kind: 'missing', entry: false, reason, hint: COMBAT_BUILD_HINTS.aiRuntime });
  let st;
  try {
    st = statSync(target);
  } catch {
    return miss(source === 'env' ? `STUDIO_COMBAT_AI_RUNTIME 指向的路径不存在：${target}` : `未设置 STUDIO_COMBAT_AI_RUNTIME，共享 bridge jar 也不存在：${target}`);
  }
  let fp: AiRuntimeFp;
  if (st.isDirectory()) {
    const t = treeFp(target);
    fp = { available: false, path: target, source, kind: 'classes', sha256: t.sha, bytes: t.bytes, mtime: new Date(t.mtime).toISOString(), stale: newestMtime(p.aiRuntimeSrc) > t.mtime, entry: existsSync(path.join(target, STUDIO_AI_ENTRY)) };
  } else {
    const f = fileFp(target, p.aiRuntimeSrc, COMBAT_BUILD_HINTS.aiRuntime);
    if (!f.available) return miss(f.hint ?? `读不了 ${target}`);
    let entry = false;
    let zipError: string | undefined;
    try {
      entry = zipHasEntry(target, STUDIO_AI_ENTRY);
    } catch (e) {
      zipError = (e as Error).message;
    }
    fp = { ...f, available: false, source, kind: 'jar', entry };
    if (zipError) return { ...fp, reason: `${target} 无法按 jar 读取：${zipError}`, hint: COMBAT_BUILD_HINTS.aiRuntime };
  }
  if (!fp.entry) {
    const what = source === 'bridge-jar' ? '共享 bridge jar 是旧版（只有 BridgeMain / CoreBridge / combat-ai CLI），不含' : 'STUDIO_COMBAT_AI_RUNTIME 指向的 classpath 不含';
    return { ...fp, reason: `${what} ${STUDIO_AI_ENTRY}；不会把它当成 studio-ai runtime`, hint: COMBAT_BUILD_HINTS.aiRuntime };
  }
  const java = javaFp();
  if (!java.available) return { ...fp, reason: `java 不可用（${java.path}）`, hint: COMBAT_BUILD_HINTS.java };
  const h = studioAiHelp(java.path, target, fp.sha256!);
  if (!h.json) return { ...fp, reason: h.error, hint: COMBAT_BUILD_HINTS.aiRuntime };
  const commands = Object.keys(h.json.commands ?? {});
  const missingCommands = STUDIO_AI_REQUIRED.filter((c) => !commands.includes(c));
  const docs = typeof h.json.docs === 'string' && existsSync(path.join(STUDIO_ROOT, h.json.docs)) ? h.json.docs : null;
  if (missingCommands.length) return { ...fp, commands, missingCommands, docs, reason: `StudioAi 缺少子命令 ${missingCommands.join(', ')}（版本过旧？）`, hint: COMBAT_BUILD_HINTS.aiRuntime };
  return { ...fp, available: true, commands, docs };
}

export function requireAiRuntime(): AiRuntimeFp {
  const fp = aiRuntime();
  if (!fp.available) throw new CombatUnavailable('studio-ai', fp.reason ?? 'studio-ai runtime 不可用', fp.hint);
  return fp;
}

/** StudioAi 子命令（固定 argv、不经 shell、不经启动脚本，所以不会触发 mvn）。cwd 由调用方给（相对路径按它解析）。 */
export function studioAi(cmd: string, args: string[], o: { cwd?: string; timeoutMs?: number; fp?: AiRuntimeFp } = {}): RunResult & { runtime: AiRuntimeFp } {
  if (!STUDIO_AI_SAFE.has(cmd)) throw new Error(`studio-ai 子命令 ${cmd} 不在允许列表`);
  const fp = o.fp ?? requireAiRuntime();
  return { ...run(combatPaths().java, [...JVM_OPTS, '-cp', fp.path, STUDIO_AI_MAIN, cmd, ...args], o), runtime: fp };
}

/**
 * capabilities 用的探测结果：后端身份（来源、路径、sha256、stale）、命令表与不可用原因。
 * 另报 bridge-core/target/classes 与启动脚本是否存在，但不默认使用：编译目录随启动脚本的 mvn 重编而变，需要时显式指定。
 */
export function probeStudioAi(): Record<string, unknown> {
  const p = combatPaths();
  const fp = aiRuntime();
  const classes = path.join(path.dirname(p.studioAi), 'target/classes');
  const compiled = existsSync(path.join(classes, STUDIO_AI_ENTRY));
  return {
    available: fp.available,
    present: fp.entry,
    source: fp.source,
    kind: fp.kind,
    path: path.isAbsolute(fp.path) && fp.path.startsWith(STUDIO_ROOT) ? path.relative(STUDIO_ROOT, fp.path) : fp.path,
    sha256: fp.sha256?.slice(0, 16),
    stale: fp.stale,
    staleNote: fp.stale ? 'combat/ai 或 core 的源码比这个产物新：结果来自产物构建时的代码（只提示，不自动构建）' : undefined,
    commands: fp.commands,
    missingCommands: fp.missingCommands,
    docs: fp.docs ?? (existsSync(path.join(STUDIO_ROOT, 'docs/ai-runtime.md')) ? 'docs/ai-runtime.md' : null),
    reason: fp.available ? undefined : fp.reason,
    hint: fp.available ? undefined : fp.hint,
    configuredBy: 'STUDIO_COMBAT_AI_RUNTIME（jar 或 classes 目录）；未设置时只检查共享 bridge jar',
    notUsedByDefault: {
      classes: compiled ? path.relative(STUDIO_ROOT, classes) : null,
      launcher: existsSync(p.studioAi) ? path.relative(STUDIO_ROOT, p.studioAi) : null,
      why: '编译目录会被启动脚本按需 mvn 重编、并行开发中随时变化，启动脚本会触发构建；都不作默认后端。要用它们时显式设置 STUDIO_COMBAT_AI_RUNTIME',
    },
    adapterPoint: 'agent/src/combat-runtime.ts：policy kind "studio-ai" 的 config 指向项目内 studio.combat.ai.runtime 文件；encounter_simulate / sweep / validate / query / diff 经 StudioAi 的 run / sweep / validate / explain / whatif',
  };
}
