/**
 * 战斗工具（encounter_*）：studio.encounter v1 的建项目、写修订、校验、单局模拟、批测、diff、回放取回与查询、导演对接。
 * 真实后端只有 combat/core 的 jar、bridge-core 的 BridgeMain（外部策略）与 combat/director 的 validate/plan/still/render，
 * 均经 combat-backend.ts 以固定 argv 调用。产物只写 <project>/out/encounter 与 <project>/.studio-agent/encounter；
 * encounter_direct 的 outDir 另把作品目录复制到工作区内的新目录（出片细节在 combat-direct.ts）。
 */
import { cpSync, existsSync, readFileSync, readdirSync, renameSync, statSync } from 'node:fs';
import { availableParallelism } from 'node:os';
import path from 'node:path';
import { STUDIO_ROOT, toolchain } from './backend.ts';
import * as cb from './combat-backend.ts';
import { COMBAT_MANIFEST, COMBAT_PROJECT_SCHEMA, CombatProject, FORBIDDEN_KEYS, coreDiag, materialize, readJsonSafe } from './combat-project.ts';
import type { Diag, Materialized, Policy } from './combat-project.ts';
import { CAMERA_MODES, DIRECT_LIMITS, DIRECT_VERSION, actorView, composeTakes, depsView, directorDeps, renderOrStill } from './combat-direct.ts';
import { BBMODEL_LIMITS, checkBbmodelText, lookSources, replayActors, verifyActors } from './combat-direct-actors.ts';
import { SOUND_VERSION, probeSound } from './combat-direct-sound.ts';
import type { DirectArgs } from './combat-direct.ts';
import * as rt from './combat-runtime.ts';
import { buildIndex, compactDecision, decisionMatches, eventMatches, scan } from './combat-replay.ts';
import type { ReplayIndex } from './combat-replay.ts';
import { JsonSyntaxError, joinPointer, parseWithPositions, splitPointer } from './jsonpos.ts';
import { resolveIdPointer } from './project.ts';
import type { ToolDef, ToolEnv, ToolOutput } from './tools.ts';
import { EXIT, ToolError, ensureDir, isDir, isFile, isInside, keyOf, readJson, realish, rel, sha256, stableStringify, writeAtomic, writeJson } from './util.ts';

export const COMBAT_EXAMPLES_DIR = path.join(STUDIO_ROOT, 'examples/projects');

export const COMBAT_LIMITS = {
  coreSweepMaxSeeds: 1000,
  bridgeSweepMaxSeeds: 16,
  maxThreads: Math.max(1, Math.min(4, availableParallelism() - 1)),
  queryMaxLimit: 200,
  queryDefaultLimit: 50,
  /** 按缩进 JSON 计（MCP 文本内容是缩进 JSON，structuredContent 另带一份紧凑的）。 */
  resultMaxBytes: 24 * 1024,
  explainMaxDecisions: 5,
  readMaxBytes: 256 * 1024,
};

export const ENCOUNTER_STATUSES = {
  valid: '物化 + core 校验（+ 档案校验）通过',
  invalid: '遭遇、覆盖、输入或档案有误；diagnostics 带 源文件:行:列、后端 path、tick、actor、hint',
  simulated: '单局已由真实后端跑完（或命中缓存），回放按索引返回',
  swept: '批测完成',
  compared: 'diff 完成（firstDivergence 来自 core diff）',
  queried: '查询完成（分页，受 limit 与输出字节上限约束）',
  directed: '同一回放已交给 combat/director（validate / plan / still / render），战斗未重算',
  planned: 'encounter_direct 只计划（dryRun）：依赖已核对、请求已合成、帧数来自 director plan，没有调用 GPU',
  unavailable: '后端产物缺失（含 GPU 初始化失败、studio-ai runtime 未配置或不含 StudioAi），或能力未接入（桥接 whatif 等）；不会伪造结果',
  usage: '参数或引用不对（未知变体/策略/run、越出工作区等），没有执行后端',
  error: '后端进程异常或工具内部错误，附 stderr 尾部',
};

// ---------------- 公共 ----------------

class Unsupported extends Error {
  details: Record<string, unknown>;
  constructor(message: string, details: Record<string, unknown> = {}) {
    super(message);
    this.details = details;
  }
}

function guard(fn: (args: any, env: ToolEnv) => ToolOutput): (args: any, env: ToolEnv) => ToolOutput {
  return (args, env) => {
    try {
      return fn(args, env);
    } catch (e) {
      if (e instanceof cb.CombatUnavailable) {
        return { exitCode: EXIT.RUNTIME, data: { ok: false, status: 'unavailable', errors: [{ code: 'unavailable', backend: e.backend, message: e.message, hint: e.hint }] } };
      }
      if (e instanceof Unsupported) {
        return { exitCode: EXIT.RUNTIME, data: { ok: false, status: 'unavailable', errors: [{ code: 'unsupported', message: e.message, ...e.details }] } };
      }
      if (e instanceof ToolError && Array.isArray(e.details.diagnostics)) {
        const ds = e.details.diagnostics as Diag[];
        return { exitCode: e.exitCode, data: { ok: false, status: e.exitCode === EXIT.INVALID ? 'invalid' : 'usage', diagnostics: ds, counts: counts(ds), errors: [{ code: e.code, message: e.message }] } };
      }
      throw e;
    }
  };
}

function counts(ds: Diag[]) {
  return { errors: ds.filter((d) => d.severity === 'error').length, warnings: ds.filter((d) => d.severity === 'warning').length };
}

function openP(args: { project: string; encounter?: string }, env: ToolEnv): CombatProject {
  if (typeof args.project !== 'string' || !args.project) throw new ToolError('usage', '需要 project');
  return CombatProject.open(path.resolve(env.cwd, args.project), env.ws, args.encounter);
}

function relS(abs: string): string {
  return rel(STUDIO_ROOT, abs);
}

/** 限制结果体积：超出时截断数组并标记。 */
function capItems<T>(items: T[], maxBytes = COMBAT_LIMITS.resultMaxBytes): { items: T[]; truncated: boolean } {
  let size = 2;
  const out: T[] = [];
  for (const it of items) {
    const t = JSON.stringify(it, null, 2);
    const s = t.length + 4 * t.split('\n').length + 2;
    if (size + s > maxBytes && out.length) return { items: out, truncated: true };
    size += s;
    out.push(it);
  }
  return { items: out, truncated: false };
}

function parseSeeds(spec: unknown, fallback: number): number[] {
  if (spec === undefined) return [fallback];
  if (typeof spec === 'number') return [spec];
  if (Array.isArray(spec)) return spec.map(Number);
  const out: number[] = [];
  for (const part of String(spec).split(',').map((s) => s.trim()).filter(Boolean)) {
    const m = /^(\d+)\.\.(\d+)$/.exec(part);
    if (m) {
      const lo = Number(m[1]);
      const hi = Number(m[2]);
      if (!Number.isSafeInteger(hi) || !Number.isSafeInteger(lo)) throw new ToolError('bad_seeds', '种子超出安全整数范围');
      if (hi < lo) throw new ToolError('bad_seeds', `种子区间 ${part} 反了`);
      if (hi - lo > 100000) throw new ToolError('bad_seeds', `种子区间 ${part} 过大`);
      for (let s = lo; s <= hi; s++) out.push(s);
    } else if (/^\d+$/.test(part)) out.push(Number(part));
    else throw new ToolError('bad_seeds', `无法解析种子 "${part}"：用 7、"1..50" 或 "1,5,9"`);
  }
  if (!out.length) throw new ToolError('bad_seeds', '种子为空');
  return [...new Set(out)];
}

// ---------------- 单局（缓存的核心） ----------------

export interface RunRecord {
  runId: string;
  predictionScope: ReturnType<CombatProject['predictionScope']>;
  key: string;
  variant: string;
  policy: string;
  policyKind: string;
  seed: number;
  createdAt: string;
  materialized: { file: string; sha256: string };
  sources: { sha256: string; files: Record<string, string | null> };
  revision: number;
  versions: Record<string, string | undefined>;
  outcome: Record<string, any>;
  perf: Record<string, unknown>;
  reproduce: Record<string, unknown>;
  artifacts: Record<string, any>;
  warnings: Diag[];
  /** 只有 studio-ai 局：配置、暂存副本、指纹、绑定、后端身份（combat-runtime.ts）。 */
  runtime?: Record<string, any>;
}

interface RunResult { record?: RunRecord; cache: 'hit' | 'miss' | 'damaged-rerun'; diagnostics: Diag[]; status: string; dir?: string }

function policyDescriptor(p: CombatProject, name: string, pol: Policy): Record<string, unknown> {
  if (pol.kind === 'studio-ai') return rt.policyDescriptor(p, pol);
  if (pol.kind !== 'utility') return { kind: pol.kind };
  const sha = (f: string) => p.read(f).sha256;
  return {
    kind: 'utility',
    profiles: Object.fromEntries(Object.entries(pol.profiles).sort().map(([a, f]) => [a, sha(f)])),
    teams: Object.fromEntries(Object.entries(pol.teams ?? {}).sort().map(([t, f]) => [t, sha(f)])),
  };
}

/** 外部策略的静态检查：档案指向的 actor 必须存在于物化后的遭遇，档案文件必须是合法 JSON。 */
function checkPolicy(p: CombatProject, name: string, pol: Policy, mat: Materialized): Diag[] {
  const ds: Diag[] = [];
  const manifestPos = p.loadJson(COMBAT_MANIFEST).positions!;
  const at = (ptr: string) => {
    const pos = manifestPos.get(ptr);
    return { file: COMBAT_MANIFEST, pointer: ptr, line: pos?.line, column: pos?.column };
  };
  if (pol.kind === 'studio-ai') return rt.checkRuntimePolicy(p, name, pol, mat, { backend: true }).diagnostics;
  if (pol.kind !== 'utility') return ds;
  const actors: string[] = (mat.encounter?.actors ?? []).map((a: any) => a?.id).filter(Boolean);
  for (const [actor, f] of Object.entries(pol.profiles)) {
    if (!actors.includes(actor)) {
      const near = actors.map((a) => ({ a, d: lev(a, actor) })).sort((x, y) => x.d - y.d)[0];
      ds.push({ code: 'unknown_actor', severity: 'error', stage: 'policy', message: `档案挂在角色 "${actor}" 上，但遭遇里没有这个初始角色（BridgeMain 只能挂载开场就存在的角色，召唤物不行）`, hint: near && near.d <= 3 ? `是不是 "${near.a}"？` : `可选：${actors.join(', ')}`, actor, source: at(joinPointer(['preview', 'policies', name, 'profiles', actor])) });
    }
    try {
      p.loadJson(f);
    } catch (e) {
      if (e instanceof ToolError) ds.push(...((e.details.diagnostics as Diag[]) ?? [{ code: e.code, severity: 'error', stage: 'policy', message: e.message, source: { file: f, pointer: '' } }]));
      else throw e;
    }
  }
  for (const f of Object.values(pol.teams ?? {})) {
    try {
      p.loadJson(f);
    } catch (e) {
      if (e instanceof ToolError) ds.push(...((e.details.diagnostics as Diag[]) ?? []));
      else throw e;
    }
  }
  return ds;
}

function lev(a: string, b: string): number {
  const dp = Array.from({ length: a.length + 1 }, (_, i) => [i, ...Array(b.length).fill(0)]);
  for (let j = 1; j <= b.length; j++) dp[0][j] = j;
  for (let i = 1; i <= a.length; i++) for (let j = 1; j <= b.length; j++) dp[i][j] = Math.min(dp[i - 1][j] + 1, dp[i][j - 1] + 1, dp[i - 1][j - 1] + (a[i - 1] === b[j - 1] ? 0 : 1));
  return dp[a.length][b.length];
}

function runsDir(p: CombatProject): string {
  return p.outDir('runs');
}

function loadRun(p: CombatProject, runId: string): { rec: RunRecord; dir: string } {
  if (!/^[a-z0-9][a-z0-9._@-]*$/i.test(runId)) throw new ToolError('unknown_run', `run id 不合法：${runId}`);
  const dir = path.join(runsDir(p), runId);
  const rec = readJsonSafe(path.join(dir, 'run.json')) as RunRecord | undefined;
  if (!rec) throw new ToolError('unknown_run', `没有 run ${runId}（encounter_replay {} 列出已有 run）`);
  return { rec, dir };
}

function verifyArtifacts(dir: string, rec: RunRecord): boolean {
  for (const a of Object.values<any>(rec.artifacts)) {
    if (!a?.file || !a.sha256) continue;
    const f = path.join(dir, a.file);
    if (!isFile(f) || sha256(readFileSync(f)) !== a.sha256) return false;
  }
  return true;
}

/** set：只用于 studio-ai（StudioAi --set，档案/队伍/投影的内存内修改）。 */
export interface SimOpts { checkpointEvery?: number; noExplain?: boolean; set?: string[] }

export function runSimulation(p: CombatProject, variant: string, policyName: string, seed: number, opts: SimOpts = {}): RunResult {
  const mat = materialize(p, variant);
  if (mat.diagnostics.length) return { cache: 'miss', diagnostics: mat.diagnostics, status: 'invalid' };
  const pol = p.manifest.policies[policyName];
  if (pol.kind === 'studio-ai') {
    if (opts.checkpointEvery !== undefined || opts.noExplain) throw new Unsupported('studio-ai（StudioAi run）没有 checkpointEvery / noExplain 选项', { policy: policyName });
    return rt.runStudioAi(p, variant, policyName, pol, seed, opts.set, mat, runsDir(p));
  }
  if (opts.set?.length) throw new Unsupported('set 只用于 studio-ai 策略（StudioAi --set）', { policy: policyName, policyKind: pol.kind, hint: 'builtin/utility 的改动写进变体 set 或档案文件' });
  const pds = checkPolicy(p, policyName, pol, mat);
  if (pds.some((d) => d.severity === 'error')) return { cache: 'miss', diagnostics: pds, status: 'invalid' };
  if (pol.kind === 'utility' && (opts.checkpointEvery !== undefined && opts.checkpointEvery !== 100 || opts.noExplain)) {
    throw new Unsupported('外部策略（BridgeMain run）固定每 100 tick 一个检查点并总是记录 decision 事件，不支持 checkpointEvery/noExplain', { policy: policyName, adapterPoint: 'combat/ai/bridge-core 的 BridgeMain 增加对应参数后，在 combat-tools.ts runSimulation 的 utility 分支透传' });
  }
  const tc = cb.combatToolchain();
  const backend = pol.kind === 'builtin' ? 'core' : 'bridge';
  cb.requireCombat(backend);
  if (pol.kind === 'utility') {
    // BridgeMain 出错只打印散文；先用 core validate 与 combat-ai validate 拿到带文件/行号的诊断
    const pre: Diag[] = [];
    if (tc.core.available) pre.push(...coreValidate(p, mat, tc).res.errors.map((e: any) => coreDiag(p, mat, e, 'validate')));
    pre.push(...cachedProfileDiags(p, [...new Set(Object.values(pol.profiles))], tc));
    if (pre.some((d) => d.severity === 'error')) return { cache: 'miss', diagnostics: pre, status: 'invalid' };
  }
  const key = keyOf({
    stage: 'encounter-run', scope: p.predictionScope(), adapter: cb.COMBAT_ADAPTER_VERSION, materialized: mat.sha256, seed, policy: policyDescriptor(p, policyName, pol),
    backend: tc[backend].sha256, java: tc.java.sha256, opts: { checkpointEvery: opts.checkpointEvery ?? 100, noExplain: !!opts.noExplain },
  });
  const runId = `${variant}.${policyName}.s${seed}@${key.slice(0, 10)}`;
  const finalDir = path.join(runsDir(p), runId);
  let cache: RunResult['cache'] = 'miss';
  const existing = readJsonSafe(path.join(finalDir, 'run.json')) as RunRecord | undefined;
  if (existing) {
    if (verifyArtifacts(finalDir, existing)) return { record: existing, cache: 'hit', diagnostics: [], status: 'simulated', dir: finalDir };
    renameSync(finalDir, `${finalDir}.damaged-${Date.now()}`);
    cache = 'damaged-rerun';
  }
  const tmp = `${finalDir}.tmp-${process.pid}-${Date.now()}`;
  ensureDir(tmp);
  const replay = path.join(tmp, 'replay.json');
  let r: ReturnType<typeof cb.core>;
  let argv: string[];
  if (pol.kind === 'builtin') {
    argv = ['simulate', mat.file, '--seed', String(seed), '--out', replay];
    if (opts.checkpointEvery !== undefined) argv.push('--checkpoint-every', String(opts.checkpointEvery));
    if (opts.noExplain) argv.push('--no-explain');
    r = cb.core(argv);
  } else {
    argv = [mat.file, '--seed', String(seed), '--out', tmp];
    for (const [a, f] of Object.entries(pol.profiles).sort()) argv.push('--profile', `${a}=${p.resolve(f)}`);
    for (const [t, f] of Object.entries(pol.teams ?? {}).sort()) argv.push('--team', `${t}=${p.resolve(f)}`);
    r = cb.bridgeRun(argv);
  }
  if (!r.ok || !isFile(replay)) {
    const failedDir = `${finalDir}.failed-${Date.now()}`;
    renameSync(tmp, failedDir);
    const ds: Diag[] = r.json?.errors?.length
      ? r.json.errors.map((e: any) => coreDiag(p, mat, e, 'simulate'))
      : [{ code: 'backend_error', severity: 'error', stage: 'simulate', message: `${backend} 退出码 ${r.exitCode}`, stderr: r.stderr.slice(-2000), argv: r.argv.map((a) => (a.startsWith('/') ? relS(a) : a)), evidenceDir: rel(p.root, failedDir) }];
    return { cache, diagnostics: ds, status: r.json?.errors?.length ? 'invalid' : 'error' };
  }
  const decisions = pol.kind === 'utility' ? path.join(tmp, 'decisions.json') : undefined;
  const idx = buildIndex(tmp, replay, decisions && isFile(decisions) ? decisions : undefined);
  const s: any = idx.summary;
  const outcome = pol.kind === 'builtin'
    ? { ...r.json.outcome, rejections: undefined, rejectionSample: (r.json.outcome?.rejections ?? []).slice(0, 10) }
    : { winner: s.winner, reason: s.reason, durationTicks: s.durationTicks, durationSeconds: s.durationSeconds, seed, digest: s.digest, phases: s.phases, stats: s.stats, rejectionCount: idx.eventTypes.reject ?? 0 };
  const warnings: Diag[] = (r.json?.warnings ?? []).map((e: any) => coreDiag(p, mat, e, 'simulate'));
  const javaArgv = (a: string[]) => {
    const head = backend === 'core'
      ? [tc.java.path, '-jar', relS(tc.core.path)]
      : [tc.java.path, '-cp', relS(tc.bridge.path), 'studio.combat.ai.bridge.BridgeMain', 'run'];
    return [...head, ...a.map((x) => (x.startsWith(tmp) ? `<runDir>${x.slice(tmp.length)}` : x.startsWith('/') ? relS(x) : x)).map((x) => x.replace(/=\/.*$/, (m) => `=${relS(m.slice(1))}`))];
  };
  const record: RunRecord = {
    runId, key, predictionScope: p.predictionScope(), variant, policy: policyName, policyKind: pol.kind, seed,
    createdAt: new Date().toISOString(),
    materialized: { file: rel(p.root, mat.file), sha256: mat.sha256 },
    sources: p.sourcesSha(),
    revision: p.revisionCount(),
    versions: cb.versionStamp(tc, [backend]),
    outcome,
    perf: {
      wallMs: r.ms,
      backendTiming: r.json?.timing,
      ticksPerSecondWall: s.durationTicks && r.ms ? Math.round((s.durationTicks / r.ms) * 1000) : undefined,
      replayBytes: idx.replay.bytes,
      decisionsBytes: idx.decisions?.bytes,
      note: '墙钟时间包含 JVM 启动，只作参考，不进入 digest 与缓存键',
    },
    reproduce: {
      cwd: '<STUDIO_ROOT>',
      argv: javaArgv(argv),
      jvmOpts: '工具实际调用还带 -Xmx768m -XX:+UseSerialGC -Xss4m（不影响结果）',
      materializedEncounter: rel(p.root, mat.file),
      equivalentFromSources: ['tickstage-project', 'materialize', '<project>', '--encounter', p.manifest.encounterId,
        ...(p.manifest.variants?.[variant] ? ['--variant', variant] : []), '--out', `<project>/${rel(p.root, mat.file)}`],
      note: '物化文件 = 遭遇 + 外挂 inputs（按清单顺序追加）+ 变体 set（与 core --set 同语义）；按内容哈希命名，可直接交给后端重跑',
    },
    artifacts: {
      replay: { file: 'replay.json', sha256: idx.replay.sha256, bytes: idx.replay.bytes, format: `${idx.replay.format} v${idx.replay.version}` },
      ...(idx.decisions ? { decisions: { file: idx.decisions.file, sha256: idx.decisions.sha256, bytes: idx.decisions.bytes, format: 'studio.combat.ai.decisions v1' } } : {}),
      index: { file: 'index.json' },
    },
    warnings,
  };
  writeJson(path.join(tmp, 'run.json'), record);
  try {
    renameSync(tmp, finalDir);
  } catch {
    // 并发的另一个进程已经写好同一个键：以它为准
    const other = readJsonSafe(path.join(finalDir, 'run.json')) as RunRecord | undefined;
    if (other) return { record: other, cache: 'hit', diagnostics: [], status: 'simulated', dir: finalDir };
    throw new Error(`无法落盘 ${finalDir}`);
  }
  return { record, cache, diagnostics: [], status: 'simulated', dir: finalDir };
}

function runView(p: CombatProject, rr: RunResult): Record<string, unknown> {
  const rec = rr.record!;
  const idx = readJsonSafe(path.join(rr.dir!, 'index.json')) as ReplayIndex | undefined;
  return {
    runId: rec.runId, predictionScope: rec.predictionScope,
    cache: rr.cache,
    variant: rec.variant,
    policy: rec.policy,
    policyKind: rec.policyKind,
    seed: rec.seed,
    outcome: { winner: rec.outcome.winner, reason: rec.outcome.reason, durationTicks: rec.outcome.durationTicks, digest: rec.outcome.digest, phases: rec.outcome.phases, rejectionCount: rec.outcome.rejectionCount },
    stats: rec.outcome.stats,
    perf: rec.perf,
    versions: {
      ...Object.fromEntries(Object.entries(rec.versions).map(([k, v]) => [k, k.endsWith('Jar') || k === 'director' ? v?.slice(0, 16) : v])),
      sources: rec.sources.sha256.slice(0, 16), materialized: rec.materialized.sha256.slice(0, 16), revision: rec.revision,
      revisionNow: p.revisionCount(), note: 'sources/revision 是这局实际运行时的源版本；命中缓存时 revisionNow 可能更大（后来的修订没有改到这局的输入）',
    },
    reproduce: rec.reproduce,
    replay: idx ? { file: rel(p.root, path.join(rr.dir!, 'replay.json')), bytes: idx.replay.bytes, sha256: idx.replay.sha256.slice(0, 16), frames: idx.frames, events: idx.events, eventTypes: idx.eventTypes, decisions: idx.decisions ? { count: idx.decisions.count, byActor: idx.decisions.byActor } : undefined } : undefined,
    warnings: rec.warnings.slice(0, 20),
    runtime: rt.runtimeView(rec),
  };
}

// ---------------- 能力 / schema / 范例 ----------------

const schemaMemo = new Map<string, unknown>();
function backendSchema(kind: 'encounter' | 'replay' | 'profile' | 'decisions'): unknown {
  const tc = cb.combatToolchain();
  const key = `${kind}:${(kind === 'encounter' || kind === 'replay' ? tc.core.sha256 : tc.bridge.sha256) ?? 'none'}`;
  if (schemaMemo.has(key)) return schemaMemo.get(key);
  const r = kind === 'encounter' || kind === 'replay' ? cb.core(['schema', kind]) : cb.aiCli('schema', [kind]);
  if (r.exitCode !== 0) throw new ToolError('backend_error', `schema ${kind} 失败：${r.stderr.slice(-500)}`, EXIT.RUNTIME);
  const v = r.json ?? JSON.parse(r.stdout);
  schemaMemo.set(key, v);
  return v;
}

function capabilities(_args: unknown, env: ToolEnv): ToolOutput {
  const tc = cb.combatToolchain();
  const fp = (f: cb.BinFp) => ({ available: f.available, path: relS(f.path), sha256: f.sha256?.slice(0, 16), stale: f.stale, hint: f.available ? undefined : f.hint });
  const javaOk = tc.java.available;
  return {
    exitCode: EXIT.OK,
    data: {
      ok: true,
      format: 'studio.encounter v1 → studio.replay v1',
      workflow: [
        'encounter_schema / encounter_examples：读格式与范例',
        '从零创作先用 project_schema topic=guide、project_create 和 project_apply，多场遭遇用 encounter 指定 id',
        'encounter_create：在空目录复制范例项目（遭遇 + 档案 + 输入 + 导演配置）',
        'encounter_write：写文件或按 pointer 修改，每次写入记一条修订（.bbmodel 须过严格校验：严格 JSON、大小上限、贴图内嵌 PNG）',
        'encounter_validate：物化（变体 set + 外挂 inputs）→ core validate + 档案校验，错误定位到 源文件:行:列 / 后端 path / tick / actor',
        'encounter_simulate：单局（builtin=core 内置策略，utility=BridgeMain 外部档案策略，studio-ai=StudioAi run：Paper 插件同一份 runtime 配置驱动，core 结算，可选 set），按哈希缓存，回放只返回索引',
        'encounter_sweep：批测（builtin 走 core sweep 并行；utility 逐局串行、上限 16 局；studio-ai 走 StudioAi 原生 sweep，附同种子 core 对照）',
        'encounter_replay：取回某局或某个失败种子的回放索引（失败种子按需重跑并核对 digest）',
        'encounter_query：按角色 / tick 区间 / 事件类型 / 原因查询事件、帧或决策追踪（分页）',
        'encounter_diff：两局对比，core diff 给出首次分歧 tick、主体、字段与事件；studio-ai 同种子两局另附 StudioAi whatif',
        'encounter_direct：把同一回放交给 combat/director（validate / plan / still / render），换相机、慢放、区间、资产只重画不重算战斗；演员可绑定项目内 .bbmodel 模型（archetype=model，出片前后核对真的载入）；render 生成 web 作品目录，可选 sound 配原创合成音（只换声音不重画）',
      ],
      backends: {
        project: { available: toolchain().project.available, sha256: toolchain().project.sha256?.slice(0, 16), hint: toolchain().project.hint },
        java: { available: javaOk, version: tc.java.version, hint: javaOk ? undefined : tc.java.hint },
        core: { ...fp(tc.core), role: 'combat/core：validate / schema / simulate / sweep / diff（studio.encounter → studio.replay）' },
        bridge: { ...fp(tc.bridge), role: 'combat/ai/bridge-core：BridgeMain run（combat-ai 档案驱动真实 core 规则）与 combat-ai 的 validate/explain/schema；不使用参考模拟器 ArenaSim', note: 'bridge jar 自带一份编译进去的 core 源码，可能与 core jar 不是同一次构建；两者哈希分别报告并分别进入缓存键' },
        director: cb.probeDirector(),
        sound: { ...probeSound(), role: 'combat/sound 的 studio-combat-sound：encounter_direct render 的可选配音（原创合成音色 + studio-audio 混音，视频流原样复制）', version: SOUND_VERSION },
        studioAi: cb.probeStudioAi(),
      },
      policies: {
        builtin: { available: javaOk && tc.core.available, backend: 'core simulate/sweep' },
        utility: { available: javaOk && tc.bridge.available, backend: 'BridgeMain run --profile actor=file [--team team=file]', limits: '只能挂载开场就存在的角色；召唤物与未列出的角色仍由 core 内置策略驱动' },
        'studio-ai': rt.policyCapability(),
      },
      unsupported: [
        ...rt.RUNTIME_UNSUPPORTED,
        { feature: 'utility 策略的 checkpointEvery / noExplain', reason: 'BridgeMain 固定 100 tick 检查点并总是记录决策' },
        { feature: 'utility 策略的原生批测', reason: 'BridgeMain 只有 run；本工具逐局串行调用（上限见 limits）' },
        { feature: 'combat-ai CLI 的 whatif / counterfactual / experiment', reason: 'combat-ai 的这些命令跑参考模拟器 ArenaSim，不是真实 core 规则；BridgeMain 也不记录观察。studio-ai 的 whatif（core 逐 tick 结算）经 encounter_diff 接入' },
        { feature: 'director fixture', reason: '只生成导演夹具（手写轨迹，非战斗），不作为能力接入；encounter_direct 只接真实模拟回放' },
        { feature: '特效项目 shots 的 {"director": …} 形态', reason: '战斗回放只经 encounter_direct 交给 director；特效项目（tickstage.project.json）的场景合成里没有导演轨道' },
        { feature: '有声作品的便携包 / 声音重放', reason: '配音作品是 studio-combat-sound 的离线混音，不生成 studio-scene-audio 配置与便携包；report.audio.format=studio.combat.sound 如实区分' },
        { feature: '游戏内实机验证', reason: 'render 是离线预览；工程编译与检查降级使用 project_compile' },
        { feature: '部署 / 启动游戏或服务器', reason: '本工具不做' },
      ],
      limits: { ...COMBAT_LIMITS, director: DIRECT_LIMITS },
      statuses: ENCOUNTER_STATUSES,
      caching: {
        run: '物化遭遇 sha256 + 种子 + 策略描述（档案/队伍文件内容哈希）+ 后端 jar sha256 + java 版本 + 选项 + 适配层版本',
        director: `validate/plan：回放 sha256 + visuals/stage + 导演依赖（模型/编排/演员模型与 sidecar）哈希 + 合成后的镜头请求 + director 二进制 sha256；still/render：再加实际回放字节哈希、tick、平台（${DIRECT_VERSION}）。按机位各自成键；命中前核对产物哈希，被改则改名保留并重画。相机、绑定（骨骼/外观）、资产、演员模型/sidecar 改动只重画，战斗 run 命中缓存`,
        sound: `render 的 sound：画面键 + 无声视频哈希 + 导演报告哈希 + 回放哈希 + 声音映射哈希 + 听者 + studio-combat-sound/studio-audio 源码哈希 + ffmpeg 版本 + 平台（${SOUND_VERSION}）；只换声音时画面命中缓存`,
        sweep: '物化遭遇 + 种子集 + expect + 策略 + 后端哈希（线程数不进键：core 的 aggregateDigest 与线程数无关）',
      },
      policy: {
        shell: '不提供任意命令执行；后端只以固定 argv 调用（java -jar core.jar / java -cp bridge.jar BridgeMain / studio-director validate|plan|still|render / studio-combat-sound render）',
        builds: '不触发 mvn/cargo；产物缺失时报 unavailable 并给出构建命令；产物比源码旧时标 stale',
        writes: '源文件只经 encounter_write（.json/.md/.txt 与严格校验的 .bbmodel；不写其他二进制或任意扩展名）；产物只进 <project>/out/encounter 与 <project>/.studio-agent/encounter；encounter_direct 的 outDir 只发布到工作区内的新目录（在项目内时只能在 out/encounter/gallery/ 下），不覆盖任何文件',
        network: '不部署、不联网、不启动游戏',
        workspaceRoots: env.ws.roots.map((r) => rel(env.cwd, r) || '.'),
      },
      next: ['encounter_schema {}', 'encounter_examples {}', 'encounter_create {"dir":"<空目录>"}'],
    },
  };
}

const TOPIC_DOCS: Record<string, () => unknown> = {
  project: () => ({ schema: COMBAT_PROJECT_SCHEMA, file: COMBAT_MANIFEST, layout: { 'tickstage.project.json': '清单', 'combat/': 'skills、mobs、statuses、drops 和 encounters 拆分定义，project_schema 查看格式', 'inputs/*.json': '外挂输入（Input 数组）', 'profiles/*.json': 'studio.combat.ai.profile', 'director/*.json': '导演 visuals/stage 与 shots', 'out/encounter/': '产物（工具写）', '.studio-agent/encounter/': '物化文件、校验缓存、修订记录（工具写）' } }),
  encounter: () => backendSchema('encounter'),
  replay: () => backendSchema('replay'),
  profile: () => backendSchema('profile'),
  decisions: () => backendSchema('decisions'),
  overrides: () => ({
    where: '清单 preview.encounterVariants.<名>.set：{ "<路径>": <JSON 值> }',
    syntax: '与 combat/core 的 --set 完全相同：key.key[n].key 或 [id=x]（第一个 id 为 x 的数组元素）；可以以 $. 开头；路径必须已存在（只改值）',
    examples: { 'abilities[id=facet_cleave].effects[0].warnTicks': 18, 'actors[id=colossus].hp': 7500, 'actors[id=mender].brain.reactionTicks': 10 },
    applied: '在 TS 里物化成一份文件后交给后端（core 与 BridgeMain 吃同一份）；错误报 bad_override 并定位到清单里那一条',
  }),
  inputs: () => ({
    where: '清单 preview.inputs（全变体共用）与 preview.encounterVariants.<名>.inputs；每个文件是 Input 数组，按顺序追加到遭遇自带 inputs 之后（与 core --inputs 同语义）',
    shape: '{tick, kind: cast|move|hold|release|stop|director, actor?, ability?, target?, point?, op?: phase|spawn|cue|control, phase?, template?, pos?, team?, control?, fx?, note?}',
    note: '输入相关诊断带 tick 与 actor，并映射回输入文件的行列；字段权威定义见 encounter_schema {"topic":"encounter"}',
  }),
  query: () => ({
    sources: { events: '回放事件（studio.replay events）', frames: '逐 tick 帧（可 stride 抽样）', decisions: '外部策略的决策追踪（只有 utility 策略的 run 有）' },
    filters: { actor: '事件：actor 或 target 等于它；帧：只返回该角色；决策：该角色', from: '起始 tick（含）', to: '结束 tick（含）', types: '事件类型数组，如 ["telegraph","interrupt"]', reason: '原因：reject 的 code、interrupt/cancel/despawn 的 reason、phase 的 cause、decision 的 reason 子串；决策里匹配 chosen.option、被拒原因、counterfactual.blockedBy' },
    paging: `limit（默认 ${COMBAT_LIMITS.queryDefaultLimit}，上限 ${COMBAT_LIMITS.queryMaxLimit}）、offset；结果另受 ${COMBAT_LIMITS.resultMaxBytes} 字节上限，超出时 truncated=true 并给 nextOffset`,
    explain: `决策查询 explain:true 时，对前 ${COMBAT_LIMITS.explainMaxDecisions} 条调用 combat-ai explain 给出中文解释`,
  }),
  director: () => ({
    probe: cb.probeDirector(),
    modes: { validate: '规范化 + 诊断（JSON）', plan: '分镜表（JSON，无需 GPU）', still: '单帧 PNG（tick）', render: 'MP4 + 封面 + 关键帧 + 联络表 + 报告 + web 作品目录' },
    overrides: 'focus{tick,lead,hold} | range{fromTick,toTick}、camera{mode,actor,…} | cameras[…]（多机位）、slowmo[{fromTick,toTick,rate}]、autoSlowmo、particles、hud、output{width,height,fps}、segments、keyframes、cover；未给的沿用清单镜头文件',
    cameraModes: CAMERA_MODES,
    limits: DIRECT_LIMITS,
    deps: 'visuals 里 kind=model（.bbmodel，贴图须内嵌）与 kind=choreography（studio.choreography）的 path，以及演员绑定 archetype=model 的 model（.bbmodel）/ sidecar（studio-model/material-tracks），都相对 visuals 文件解析，必须在项目内、大小写精确、不经隐藏段、不在 out/；错误码 dep_missing / dep_case_mismatch / dep_hidden / dep_outside_project / dep_reserved / dep_bad_path / dep_bad_kind / dep_invalid / dep_texture_not_embedded / dep_actor_model_missing / dep_actor_fallback_model，警告 dep_animation_missing / dep_actor_anim_missing / dep_actor_binding_unused / dep_unknown_kind / dep_unrecognized_ref',
    actors: '演员绑定写 {"archetype":"model","model":"x.bbmodel","sidecar":"x.fx.json","rig":{…},"fallback":{"archetype":"humanoid",…}}，放在 actors.byId / byModel / byRole / byTeam / default（docs/director-actors.md）。still/render 前用 director validate 的诊断核对：每个走模型绑定的演员都有 actor.asset 且 sha256 与依赖核对一致、没有 actor.model.fallback；render 提交前再用报告复核。不通过就拒绝（actor_assets），不会把回退外观当模型作品交付。.bbmodel 可经 encounter_write 写入（严格 JSON、≤4MiB、贴图内嵌 PNG ≤1024px、不带外部贴图路径）',
    sound: 'render 可选 sound:true 或 {map?:"<项目内 .json>", listener?:"auto"|"centered"}：对每个成功的 take 调 combat/sound/bin/studio-combat-sound（缺省映射 examples/director/sound/combat.soundmap.json，全部原创合成音色），输入 director 原始的 <id>.mp4 与 <id>.report.json，视频流原样复制。声音单独缓存（画面键 + 无声视频哈希 + 导演报告哈希 + 回放 + 映射 + 听者 + 声音工具源码哈希 + ffmpeg 版本），只换声音不重画。有声作品目录在 out/encounter/director/<run>/sound.<take>@<key>/work/，report.audio 按 web/lib/audio.mjs 的原创规则可复核。工具缺失或任何核对失败：ok=false、不发布、不把无声片当有声作品',
    work: 'render 的每个 take 生成 work/：report.json（web 约定 version 1、status preview；durationTicks 与 stats.filmstrip.ticks 按视频秒×20；render.appearance / render.actors 按本片实际载入的模型演员生成）、preview.mp4（无声）、cover.png、filmstrip.png（单行等分，可点击跳转）、replay.json（回放来源）、director.report.json（去掉本机路径，其余原样；其中 notConnected 的旧固定文案与本片不符时在 render.directorNotesSuperseded 说明）',
    reportVersions: '新版 director 报告带 video.sha256：提交前必须与文件一致（不一致 video_mismatch），结果 video.sha256Recorded 记录它；旧版报告没有该字段，只核对帧数，结果里如实标注为 null（配音结果 video.binding.strength=weak）',
    shotFormat: 'studio.director.shot v1（来源：combat/director/src/shot.rs；CLI 没有 schema 命令）',
    shotExample: readJsonSafe(path.join(COMBAT_EXAMPLES_DIR, 'prism-choir/director/shots/auto.json')),
  }),
  errors: () => ({
    core: 'json_syntax bad_format unsupported_version bad_type bad_value bad_enum bad_id out_of_range too_few missing_field unknown_field bad_override duplicate_id unknown_ref missing_resource outside_arena one_team spawn_cycle too_deep；警告 default_range input_after_end not_controllable（见 docs/combat.md §4.10）',
    agent: {
      manifest_invalid: '清单不符合 schema', json_syntax: '源文件 JSON 语法错误（带行列）', bad_override: '变体 set 路径无法解析', bad_inputs_file: '输入文件不是数组',
      unknown_actor: '档案挂到了不存在的角色', profile_invalid: 'combat-ai 档案校验失败', policy_unavailable: '策略种类未接入', backend_error: '后端非零退出（附 stderr 尾部与证据目录）',
      unknown_run: 'run id 不存在', bad_seeds: '种子写法不对', unsupported: '能力未接入（见 capabilities.unsupported）', digest_mismatch: '取回的失败种子回放与批测轻量运行的 digest 不一致',
      director_deps: '导演依赖有误，拒绝出片（明细在 deps.diagnostics，dep_* 码见 encounter_schema {"topic":"director"}）', director_error: 'director 非零退出（附 stderr 尾部与 .failed-* 证据目录）',
      gpu_unavailable: 'GPU 初始化失败（status=unavailable）', asset_load_failed: '出片报告里有资产加载失败，该 take 不提交为成功', video_mismatch: '编码帧数与 ffprobe 读到的不一致',
      replay_tampered: '回放文件与运行记录的 sha256 不一致，拒绝出片',
      actor_assets: '模型演员没有按核对过的资产载入（actor_model_fallback / actor_asset_mismatch / actor_asset_unconfirmed / actor_binding_mismatch），拒绝出片或不提交', deps_changed: '出图/出片期间导演依赖被改动，产物不提交',
      bbmodel_invalid: 'encounter_write 写 .bbmodel 不合格（非严格 JSON、超限、贴图未内嵌或不是 PNG、外部贴图路径），文件未写', write_denied: '扩展名不允许（只写 .json/.md/.txt 与通过校验的 .bbmodel）',
      sound_unavailable: '请求了配音但声音工具 / python3 / ffmpeg 不可用（出片前就拒绝）', sound_failed: 'studio-combat-sound 失败（附其 errors 与 .failed-* 证据目录）', sound_verify_failed: 'studio-audio 六项核对未全过', sound_not_original: '混音资源不是本次原创音色包', sound_track_mismatch: '有声视频帧数不符或没有音轨', sound_input_changed: '配音输入（无声视频 / 导演报告 / 映射）与记录不符', sound_unaccounted: '有区间内事件没有归宿', bad_camera: '相机参数不全或不认识', bad_range: '区间/tick 越出回放', bad_slowmo: '慢放倍率越界', bad_output: '分辨率或 fps 越界', too_long: '单个 take 帧数超上限', too_many_takes: '机位数超上限',
    },
  }),
  runtime: () => rt.runtimeTopic(),
  statuses: () => ENCOUNTER_STATUSES,
  versions: () => ({
    returned: 'versions：adapter、java、coreJar 或 bridgeJar（sha256）、sources（全部源文件哈希的哈希）、materialized（物化遭遇哈希）、revision（修订序号）',
    reproduce: 'reproduce.argv 可对物化结果重跑；equivalentFromSources 可从拆分定义重新物化，studio-ai 提供对应的 agent 子命令',
  }),
};

function schemaTool(args: { topic?: string }): ToolOutput {
  if (!args.topic) return { exitCode: EXIT.OK, data: { ok: true, topics: Object.keys(TOPIC_DOCS), hint: '先看 project、encounter、overrides、query' } };
  const f = TOPIC_DOCS[args.topic];
  if (!f) throw new ToolError('usage', `未知 topic "${args.topic}"，可选：${Object.keys(TOPIC_DOCS).join(', ')}`);
  return { exitCode: EXIT.OK, data: { ok: true, topic: args.topic, content: f() } };
}

function exampleNames(): string[] {
  if (!isDir(COMBAT_EXAMPLES_DIR)) return [];
  return readdirSync(COMBAT_EXAMPLES_DIR).filter((n) => readJsonSafe(path.join(COMBAT_EXAMPLES_DIR, n, COMBAT_MANIFEST))?.combat?.encounters?.length).sort();
}

function walk(dir: string): string[] {
  const out: string[] = [];
  const w = (d: string) => {
    for (const e of readdirSync(d, { withFileTypes: true }).sort((a, b) => a.name.localeCompare(b.name))) {
      if (e.name.startsWith('.') || (d === dir && e.name === 'out')) continue;
      const p = path.join(d, e.name);
      if (e.isDirectory()) w(p);
      else out.push(rel(dir, p));
    }
  };
  w(dir);
  return out;
}

function examplesTool(args: { name?: string; files?: boolean }): ToolOutput {
  const names = exampleNames();
  if (!args.name) {
    return {
      exitCode: EXIT.OK,
      data: {
        ok: true,
        examples: names.map((n) => {
          const m = readJsonSafe(path.join(COMBAT_EXAMPLES_DIR, n, COMBAT_MANIFEST));
          return { name: n, title: m?.title, note: m?.description, policies: Object.fromEntries(Object.entries<any>(m?.preview?.policies ?? {}).map(([k, v]) => [k, v.kind])), variants: Object.keys(m?.preview?.encounterVariants ?? {}), director: !!m?.preview?.director };
        }),
        next: ['encounter_examples {"name":"<名字>"}', 'encounter_create {"dir":"<空目录>","example":"<名字>"}'],
      },
    };
  }
  if (!names.includes(args.name)) throw new ToolError('usage', `没有范例 "${args.name}"，可选：${names.join(', ')}`);
  const dir = path.join(COMBAT_EXAMPLES_DIR, args.name);
  const listing = walk(dir).map((f) => ({ path: f, bytes: statSync(path.join(dir, f)).size }));
  const files: Record<string, string> = {};
  const want = args.files ? listing : listing.filter((f) => f.path === COMBAT_MANIFEST || f.path.startsWith('combat/') || f.path.startsWith('inputs/'));
  const omitted = want.filter((f) => !/\.(json|md|txt)$/i.test(f.path) || f.bytes > 128 * 1024).map((f) => f.path);
  for (const f of want) if (!omitted.includes(f.path)) files[f.path] = readFileSync(path.join(dir, f.path), 'utf8');
  return { exitCode: EXIT.OK, data: { ok: true, name: args.name, listing, files, omitted: omitted.length ? omitted : undefined, note: args.files ? (omitted.length ? '资产文件（模型等）不内联：大于 128KB 或不是 json/md/txt；encounter_create 会原样复制它们' : undefined) : '只返回清单、遭遇和输入；files:true 返回全部文本文件（档案与导演配置较大）' } };
}

// ---------------- 项目与文件 ----------------

function createTool(args: { dir: string; example?: string; id?: string; title?: string }, env: ToolEnv): ToolOutput {
  const target = realish(path.resolve(env.cwd, args.dir));
  if (!env.ws.roots.some((r) => isInside(target, r))) throw new ToolError('outside_workspace', `${args.dir} 不在工作区内`, EXIT.USAGE);
  if (existsSync(target) && (!isDir(target) || readdirSync(target).length > 0)) {
    throw new ToolError('dir_not_empty', `${args.dir} 已存在且非空；encounter_create 只在空目录或新目录中创建，不覆盖任何文件`, EXIT.USAGE);
  }
  const names = exampleNames();
  const ex = args.example ?? (names.includes('prism-choir') ? 'prism-choir' : names[0]);
  if (!ex || !names.includes(ex)) throw new ToolError('usage', `没有范例 "${ex}"，可选：${names.join(', ')}`);
  cpSync(path.join(COMBAT_EXAMPLES_DIR, ex), target, { recursive: true, filter: (src) => !path.basename(src).startsWith('.') && path.basename(src) !== 'out' });
  const mf = path.join(target, COMBAT_MANIFEST);
  const m = readJson<any>(mf);
  if (args.id) m.id = args.id;
  if (args.title) m.title = args.title;
  writeAtomic(mf, JSON.stringify(m, null, 2) + '\n');
  const p = CombatProject.open(target, env.ws);
  const rev = p.recordRevision({ op: 'create', from: `examples/projects/${ex}`, sources: p.sourcesSha().sha256 });
  const deps = p.manifest.director ? depsView(directorDeps(p)) : undefined;
  return {
    exitCode: EXIT.OK,
    data: { ok: true, status: 'created', project: rel(env.cwd, target) || '.', example: ex, files: walk(target), revision: rev, policies: Object.keys(p.manifest.policies), variants: ['base', ...Object.keys(p.manifest.variants ?? {}).filter((v) => v !== 'base')], director: deps ? { deps } : undefined, next: [`encounter_validate {"project":"${rel(env.cwd, target)}"}`] },
  };
}

function readTool(args: { project: string; path?: string }, env: ToolEnv): ToolOutput {
  const p = CombatProject.openRaw(path.resolve(env.cwd, args.project), env.ws);
  if (!args.path) {
    const files = walk(p.root).map((f) => ({ path: f, bytes: statSync(path.join(p.root, f)).size }));
    return { exitCode: EXIT.OK, data: { ok: true, files, revisions: p.revisionCount() } };
  }
  const abs = p.resolve(args.path);
  const top = rel(p.root, abs).split('/')[0];
  if (top === 'out' || top === '.studio-agent') throw new ToolError('path_reserved', `${args.path} 是工具产物，按索引读取：encounter_replay 看运行记录，encounter_query 分页查事件/帧/决策`);
  if (!isFile(abs)) throw new ToolError('file_missing', `找不到项目文件 ${args.path}`);
  const buf = readFileSync(abs);
  const truncated = buf.length > COMBAT_LIMITS.readMaxBytes;
  return { exitCode: EXIT.OK, data: { ok: true, path: args.path, bytes: buf.length, sha256: sha256(buf), truncated, content: buf.subarray(0, COMBAT_LIMITS.readMaxBytes).toString('utf8') } };
}

interface Op { op: 'set' | 'remove' | 'append'; pointer: string; value?: unknown }

export function applyOps(doc: any, ops: Op[]): { doc: any; changed: string[] } | { error: string; index: number } {
  const root = { v: structuredClone(doc) };
  const changed: string[] = [];
  for (let i = 0; i < ops.length; i++) {
    const o = ops[i];
    if (splitPointer(o.pointer).some((x) => FORBIDDEN_KEYS.has(x))) return { error: `pointer 含禁止的键：${o.pointer}`, index: i };
    const resolved = resolveIdPointer(root.v, o.pointer);
    if (typeof resolved !== 'string') return { error: resolved.error, index: i };
    const segs = splitPointer(resolved);
    if (!segs.length) return { error: '不能替换整个文件（用 content 写整个文件）', index: i };
    let cur: any = root.v;
    for (const s of segs.slice(0, -1)) {
      if (cur === null || typeof cur !== 'object' || !Object.hasOwn(cur, s)) return { error: `路径不存在：${resolved}`, index: i };
      cur = cur[s];
    }
    const last = segs[segs.length - 1];
    if (o.op === 'set') {
      if (Array.isArray(cur)) {
        if (!/^\d+$/.test(last) || Number(last) >= cur.length) return { error: `数组下标越界：${resolved}`, index: i };
        cur[Number(last)] = o.value;
      } else if (cur && typeof cur === 'object') cur[last] = o.value;
      else return { error: `父节点不是对象：${resolved}`, index: i };
    } else if (o.op === 'remove') {
      if (Array.isArray(cur)) {
        if (!/^\d+$/.test(last) || Number(last) >= cur.length) return { error: `数组下标越界：${resolved}`, index: i };
        cur.splice(Number(last), 1);
      } else if (cur && typeof cur === 'object' && Object.hasOwn(cur, last)) delete cur[last];
      else return { error: `字段不存在：${resolved}`, index: i };
    } else {
      const arr = cur?.[last];
      if (!Array.isArray(arr)) return { error: `append 目标不是数组：${resolved}`, index: i };
      arr.push(o.value);
    }
    changed.push(resolved);
  }
  return { doc: root.v, changed };
}

function writeTool(args: { project: string; path: string; content?: string; ops?: Op[]; note?: string }, env: ToolEnv): ToolOutput {
  const p = CombatProject.openRaw(path.resolve(env.cwd, args.project), env.ws);
  if ((args.content === undefined) === (args.ops === undefined)) throw new ToolError('usage', 'content 与 ops 二选一');
  if (!/\.(json|md|txt|bbmodel)$/i.test(args.path)) throw new ToolError('write_denied', `只能写 .json/.md/.txt，以及通过严格校验的 .bbmodel：${args.path}`);
  const bbmodel = /\.bbmodel$/i.test(args.path);
  const abs = p.resolve(args.path, true);
  const before = isFile(abs) ? readFileSync(abs, 'utf8') : undefined;
  let text: string;
  const warnings: Diag[] = [];
  let changed: string[] | undefined;
  if (args.ops) {
    if (before === undefined) throw new ToolError('file_missing', `找不到 ${args.path}（ops 只能改已有文件）`);
    let doc: unknown;
    try {
      doc = parseWithPositions(before).value;
    } catch (e) {
      if (e instanceof JsonSyntaxError) throw new ToolError('json_syntax', `${args.path}:${e.line}:${e.column} ${e.message}；先用 content 修好语法`, EXIT.INVALID);
      throw e;
    }
    const r = applyOps(doc, args.ops);
    if ('error' in r) throw new ToolError('patch_failed', `ops[${r.index}] ${r.error}；文件未改动`, EXIT.INVALID, { op: args.ops[r.index] });
    text = JSON.stringify(r.doc, null, 2) + '\n';
    changed = r.changed;
  } else {
    text = args.content!;
    if (/\.json$/i.test(args.path)) {
      try {
        parseWithPositions(text);
      } catch (e) {
        if (e instanceof JsonSyntaxError) warnings.push({ code: 'json_syntax', severity: 'warning', stage: 'write', message: `已按原样写入，但 JSON 语法有误：${e.message}`, source: { file: args.path, pointer: '', line: e.line, column: e.column } });
        else throw e;
      }
    }
  }
  if (bbmodel) {
    const chk = checkBbmodelText(text);
    const errs = chk.issues.filter((x) => x.severity === 'error');
    if (errs.length) {
      throw new ToolError('bbmodel_invalid', `${args.path} 没有写入：${errs.length} 处不合格（.bbmodel 必须是严格 JSON、≤${BBMODEL_LIMITS.maxBytes} 字节、贴图内嵌 PNG）`, EXIT.INVALID, {
        diagnostics: errs.slice(0, 30).map((x) => ({ code: 'bbmodel_invalid', severity: 'error', stage: 'write', message: x.message, source: { file: args.path, pointer: x.pointer } })),
        limits: BBMODEL_LIMITS,
      });
    }
  }
  if (before === text) {
    return { exitCode: EXIT.OK, data: { ok: true, status: 'unchanged', path: args.path, revision: p.revisionCount(), warnings } };
  }
  writeAtomic(abs, text);
  let sources: string | undefined;
  try {
    sources = CombatProject.open(p.root, env.ws).sourcesSha().sha256;
  } catch {
    sources = undefined;
  }
  const rev = p.recordRevision({ op: args.ops ? 'patch' : 'write', path: args.path, changed, before: before === undefined ? null : sha256(before), after: sha256(text), sources, note: args.note });
  return { exitCode: EXIT.OK, data: { ok: true, status: 'written', path: args.path, revision: rev, sha256: sha256(text), sources: sources?.slice(0, 16), changed, warnings, next: [`encounter_validate {"project":"${args.project}"}`] } };
}

// ---------------- 校验 ----------------

function profileDiags(p: CombatProject, files: string[]): Diag[] {
  if (!files.length) return [];
  const r = cb.aiCli('validate', files.map((f) => p.resolve(f)));
  const ds: Diag[] = [];
  let cur: string | undefined;
  for (const line of `${r.stdout}\n${r.stderr}`.split('\n')) {
    const head = /^(OK|FAIL)\s+(.+)$/.exec(line.trim());
    if (head) {
      cur = head[1] === 'FAIL' ? rel(p.root, head[2].trim()) : undefined;
      continue;
    }
    const m = /^\s+(\$[^:]*):\s*(.+)$/.exec(line);
    if (cur && m) {
      const ptr = m[1].replace(/^\$\.?/, '').split('.').filter(Boolean);
      const pointer = ptr.length ? joinPointer(ptr.flatMap((s) => s.split(/\[(\d+)\]/).filter(Boolean))) : '';
      const pos = p.loadJson(cur).positions?.get(pointer);
      ds.push({ code: 'profile_invalid', severity: 'error', stage: 'profile', message: m[2], path: m[1], source: { file: cur, pointer, line: pos?.line, column: pos?.column } });
    }
  }
  if (r.exitCode !== 0 && !ds.length) ds.push({ code: 'profile_invalid', severity: 'error', stage: 'profile', message: `combat-ai validate 退出码 ${r.exitCode}`, stderr: `${r.stdout}${r.stderr}`.slice(-1500) });
  return ds;
}

/** core validate 的缓存版本；校验工具与外部策略模拟前置检查共用。 */
function coreValidate(p: CombatProject, mat: Materialized, tc: ReturnType<typeof cb.combatToolchain>): { res: any; cache: 'hit' | 'miss' } {
  const key = keyOf({ stage: 'encounter-validate', adapter: cb.COMBAT_ADAPTER_VERSION, materialized: mat.sha256, core: tc.core.sha256 });
  const cacheFile = p.stateDir('validate', `${key.slice(0, 20)}.json`);
  const hit = readJsonSafe(cacheFile);
  if (hit) return { res: hit, cache: 'hit' };
  const r = cb.core(['validate', mat.file]);
  if (!r.json) throw new ToolError('backend_error', `core validate 没有输出 JSON（退出码 ${r.exitCode}）：${r.stderr.slice(-500)}`, EXIT.RUNTIME);
  const res = { ok: r.json.ok, errors: r.json.errors ?? [], warnings: r.json.warnings ?? [], actors: r.json.actors, abilities: r.json.abilities, ms: r.ms };
  writeJson(cacheFile, res);
  return { res, cache: 'miss' };
}

/** 外部策略档案校验，按档案内容与 bridge jar 缓存。 */
function cachedProfileDiags(p: CombatProject, files: string[], tc: ReturnType<typeof cb.combatToolchain>): Diag[] {
  const key = keyOf({ stage: 'encounter-profile-validate', adapter: cb.COMBAT_ADAPTER_VERSION, bridge: tc.bridge.sha256, files: files.map((f) => [f, p.read(f).sha256]) });
  const cacheFile = p.stateDir('validate', `profiles-${key.slice(0, 20)}.json`);
  const hit = readJsonSafe(cacheFile) as Diag[] | undefined;
  if (hit) return hit;
  const ds = profileDiags(p, files);
  writeJson(cacheFile, ds);
  return ds;
}

export function validateTool(args: { project: string; encounter?: string; variants?: string | string[]; policies?: string | string[]; describe?: boolean }, env: ToolEnv): ToolOutput {
  const p = openP(args, env);
  const all = (x: string | string[] | undefined, names: string[], dflt: string) => (x === '*' ? names : x === undefined ? [dflt] : Array.isArray(x) ? x : [x]);
  const variantNames = ['base', ...Object.keys(p.manifest.variants ?? {}).filter((v) => v !== 'base')];
  const variants = all(args.variants, variantNames, p.pick('variant'));
  const policies = all(args.policies, Object.keys(p.manifest.policies), p.pick('policy'));
  variants.forEach((v) => p.pick('variant', v));
  policies.forEach((x) => p.pick('policy', x));
  const tc = cb.combatToolchain();
  const targets: any[] = [];
  const diagnostics: Diag[] = [];
  // A named "base" can itself patch the encounter. The compiler never applies that patch.
  const base = p.manifest.variants?.base;
  const checkSource = args.variants === '*' && (Object.keys(base?.set ?? {}).length > 0 || base?.inputs?.length);
  const checks = variants.map(variant => ({ variant, applyVariant: true }));
  if (checkSource) checks.push({ variant: '(source)', applyVariant: false });
  for (const { variant: v, applyVariant } of checks) {
    const mat = materialize(p, v, applyVariant);
    const policyChecks = () => {
      for (const pn of policies) diagnostics.push(...checkPolicy(p, pn, p.manifest.policies[pn], mat).map((d) => ({ variant: v, policy: pn, ...d })));
    };
    if (mat.diagnostics.length) {
      diagnostics.push(...mat.diagnostics.map((d) => ({ variant: v, ...d })));
      targets.push({ variant: v, status: 'invalid' });
      policyChecks();
      continue;
    }
    const { res, cache } = coreValidate(p, mat, tc);
    const ds = [...res.errors, ...res.warnings].map((e: any) => ({ variant: v, ...coreDiag(p, mat, e, 'validate') }));
    diagnostics.push(...ds);
    targets.push({ variant: v, status: res.ok ? 'valid' : 'invalid', cache, materialized: { file: rel(p.root, mat.file), sha256: mat.sha256.slice(0, 16) }, actors: res.actors, abilities: res.abilities, sets: mat.sets.map((s) => ({ path: s.path, pointer: s.pointer })), inputs: mat.inputRanges });
    policyChecks();
  }
  const profileFiles = [...new Set(policies.flatMap((pn) => {
    const pol = p.manifest.policies[pn];
    return pol.kind === 'utility' ? Object.values(pol.profiles) : [];
  }))];
  const profileValid = profileFiles.filter((f) => {
    try {
      p.loadJson(f);
      return true;
    } catch {
      return false;
    }
  });
  if (profileValid.length && tc.bridge.available && tc.java.available) diagnostics.push(...cachedProfileDiags(p, profileValid, tc));
  else if (profileValid.length) diagnostics.push({ code: 'unavailable', severity: 'warning', stage: 'profile', message: 'bridge jar 不可用，档案未经 combat-ai validate 校验', hint: tc.bridge.hint });
  let describe: unknown;
  if (args.describe) {
    const mat = materialize(p, variants[0]);
    if (!mat.diagnostics.length) {
      const r = cb.core(['describe', mat.file]);
      const text = r.stdout;
      describe = text.length > 24000 ? { truncated: true, text: text.slice(0, 24000) } : (r.json ?? text);
    }
  }
  const c = counts(diagnostics);
  const status = c.errors ? 'invalid' : 'valid';
  const policyFiles = (pn: string) => {
    const pol = p.manifest.policies[pn];
    return pol.kind === 'utility' ? [...Object.values(pol.profiles), ...Object.values(pol.teams ?? {})] : pol.kind === 'studio-ai' && pol.config ? p.runtimeFiles(pol.config) : [];
  };
  const policyStatus = Object.fromEntries(policies.map((pn) => [pn, p.manifest.policies[pn].kind === 'studio-ai' && diagnostics.some((d) => d.policy === pn && (d.code === 'policy_unavailable' || d.code === 'runtime_unavailable')) ? 'unavailable'
    : diagnostics.some((d) => d.severity === 'error' && (d.policy === pn || (d.source && policyFiles(pn).includes(d.source.file)))) ? 'invalid' : 'valid']));
  return {
    exitCode: c.errors ? EXIT.INVALID : EXIT.OK,
    data: {
      ok: !c.errors, status, targets, policies: policyStatus, diagnostics: diagnostics.slice(0, 100), counts: c, describe,
      versions: { sources: p.sourcesSha().sha256.slice(0, 16), revision: p.revisionCount(), coreJar: tc.core.sha256?.slice(0, 16) },
      next: c.errors ? ['按 diagnostics[].source 修改后 encounter_write，再 encounter_validate'] : [`encounter_simulate {"project":"${args.project}"}`],
    },
  };
}

// ---------------- 模拟 / 批测 ----------------

function simulateTool(args: { project: string; variant?: string; policy?: string; seed?: number; checkpointEvery?: number; noExplain?: boolean; set?: string[] }, env: ToolEnv): ToolOutput {
  const p = openP(args, env);
  const variant = p.pick('variant', args.variant);
  const policy = p.pick('policy', args.policy);
  const seed = args.seed ?? p.manifest.defaults?.seed ?? 1;
  const rr = runSimulation(p, variant, policy, seed, { checkpointEvery: args.checkpointEvery, noExplain: args.noExplain, set: args.set });
  if (!rr.record) {
    return { exitCode: rr.status === 'unavailable' || rr.status === 'error' ? EXIT.RUNTIME : EXIT.INVALID, data: { ok: false, status: rr.status, variant, policy, seed, diagnostics: rr.diagnostics, counts: counts(rr.diagnostics) } };
  }
  const v = runView(p, rr);
  return {
    exitCode: EXIT.OK,
    data: { ok: true, status: 'simulated', ...v, next: [`encounter_query {"project":"${args.project}","run":"${rr.record.runId}","types":["telegraph","interrupt","death"]}`, `encounter_diff {"project":"${args.project}","a":{"run":"${rr.record.runId}"},"b":{"variant":"<另一个变体>","seed":${seed}}}`] },
  };
}

function sweepTool(args: { project: string; variant?: string; policy?: string; seeds?: string | number | number[]; expect?: string; threads?: number; set?: string[]; baseline?: 'core' | 'none' }, env: ToolEnv): ToolOutput {
  const p = openP(args, env);
  const variant = p.pick('variant', args.variant);
  const policyName = p.pick('policy', args.policy);
  const pol = p.manifest.policies[policyName];
  const seeds = parseSeeds(args.seeds ?? '1..20', 1);
  const tc = cb.combatToolchain();
  if (pol.kind !== 'studio-ai' && (args.set?.length || args.baseline)) throw new Unsupported('set / baseline 只用于 studio-ai 策略（StudioAi sweep）', { policy: policyName, policyKind: pol.kind });
  const mat = materialize(p, variant);
  if (mat.diagnostics.length) return { exitCode: EXIT.INVALID, data: { ok: false, status: 'invalid', diagnostics: mat.diagnostics, counts: counts(mat.diagnostics) } };
  if (args.expect !== undefined) {
    const teams = [...new Set((mat.encounter?.actors ?? []).map((a: any) => a?.team))];
    if (!teams.includes(args.expect)) throw new ToolError('usage', `expect "${args.expect}" 不是遭遇里的队伍（${teams.join(', ')}）`);
  }
  const sweepsDir = p.outDir('sweeps');
  if (pol.kind === 'studio-ai') {
    if (seeds.length > COMBAT_LIMITS.coreSweepMaxSeeds) throw new ToolError('too_many_seeds', `studio-ai 批测单次最多 ${COMBAT_LIMITS.coreSweepMaxSeeds} 个种子`);
    const threads = Math.max(1, Math.min(args.threads ?? 2, COMBAT_LIMITS.maxThreads));
    const s = rt.sweepStudioAi(p, variant, policyName, pol, seeds, { expect: args.expect, threads, set: args.set, baseline: args.baseline }, mat, sweepsDir);
    if (!s.rec) return { exitCode: s.status === 'invalid' ? EXIT.INVALID : EXIT.RUNTIME, data: { ok: false, status: s.status, variant, policy: policyName, diagnostics: s.diagnostics, counts: counts(s.diagnostics ?? []) } };
    const out = sweepView(args.project, s.rec, s.cache!);
    out.data.runtime = s.rec.runtime;
    out.data.warnings = s.rec.warnings?.length ? s.rec.warnings.slice(0, 20) : undefined;
    return out;
  }
  if (pol.kind === 'builtin') {
    if (seeds.length > COMBAT_LIMITS.coreSweepMaxSeeds) throw new ToolError('too_many_seeds', `core 批测单次最多 ${COMBAT_LIMITS.coreSweepMaxSeeds} 个种子`);
    const threads = Math.max(1, Math.min(args.threads ?? 2, COMBAT_LIMITS.maxThreads));
    const key = keyOf({ stage: 'encounter-sweep', scope: p.predictionScope(), adapter: cb.COMBAT_ADAPTER_VERSION, materialized: mat.sha256, seeds, expect: args.expect ?? null, policy: 'builtin', core: tc.core.sha256, java: tc.java.sha256 });
    const sweepId = `${variant}.${policyName}@${key.slice(0, 10)}`;
    const file = path.join(sweepsDir, sweepId, 'sweep.json');
    let rec = readJsonSafe(file);
    const cache = rec ? 'hit' : 'miss';
    if (!rec) {
      const argv = ['sweep', mat.file, '--seeds', seeds.join(','), '--threads', String(threads), '--per-seed', '--save', 'none', ...(args.expect ? ['--expect', args.expect] : [])];
      const r = cb.core(argv);
      if (!r.json || (r.exitCode !== 0 && r.exitCode !== 1) || !r.json.perSeed) {
        const ds: Diag[] = r.json?.errors?.length ? r.json.errors.map((e: any) => coreDiag(p, mat, e, 'sweep')) : [{ code: 'backend_error', severity: 'error', stage: 'sweep', message: `core sweep 退出码 ${r.exitCode}`, stderr: r.stderr.slice(-1500) }];
        return { exitCode: r.json?.errors?.length ? EXIT.INVALID : EXIT.RUNTIME, data: { ok: false, status: r.json?.errors?.length ? 'invalid' : 'error', diagnostics: ds } };
      }
      const { saved: _s, ...rest } = r.json;
      rec = { sweepId, key, predictionScope: p.predictionScope(), variant, policy: policyName, policyKind: 'builtin', seeds, threads, createdAt: new Date().toISOString(), materialized: { file: rel(p.root, mat.file), sha256: mat.sha256 }, versions: cb.versionStamp(tc, ['core']), sources: p.sourcesSha().sha256, revision: p.revisionCount(), wallMs: r.ms, reproduce: { cwd: '<STUDIO_ROOT>', argv: ['java', '-jar', relS(tc.core.path), ...argv.slice(0, 1), rel(STUDIO_ROOT, mat.file), ...argv.slice(2)] }, result: rest };
      writeJson(file, rec);
    }
    return sweepView(args.project, rec, cache);
  }
  // utility：逐局串行，共享单局缓存
  if (seeds.length > COMBAT_LIMITS.bridgeSweepMaxSeeds) {
    throw new Unsupported(`外部策略批测单次最多 ${COMBAT_LIMITS.bridgeSweepMaxSeeds} 个种子（BridgeMain 没有原生批测，每局一个 JVM）`, { requested: seeds.length, hint: '分批调用；每局结果进单局缓存，下次命中' });
  }
  const t0 = Date.now();
  const per: any[] = [];
  const caches: Record<string, number> = {};
  for (const s of seeds) {
    const rr = runSimulation(p, variant, policyName, s);
    if (!rr.record) return { exitCode: rr.status === 'invalid' ? EXIT.INVALID : EXIT.RUNTIME, data: { ok: false, status: rr.status, seed: s, diagnostics: rr.diagnostics } };
    caches[rr.cache] = (caches[rr.cache] ?? 0) + 1;
    const o = rr.record.outcome;
    per.push({ seed: s, runId: rr.record.runId, winner: o.winner, reason: o.reason, durationTicks: o.durationTicks, phases: o.phases, digest: o.digest, failed: o.reason === 'timeout' || (args.expect !== undefined && o.winner !== args.expect), ms: rr.record.perf.wallMs, cache: rr.cache });
  }
  const winners: Record<string, number> = {};
  const reasons: Record<string, number> = {};
  for (const x of per) {
    winners[x.winner] = (winners[x.winner] ?? 0) + 1;
    reasons[x.reason] = (reasons[x.reason] ?? 0) + 1;
  }
  const d = per.map((x) => x.durationTicks).sort((a, b) => a - b);
  const q = (f: number) => d[Math.min(d.length - 1, Math.floor(f * d.length))];
  const rec = {
    sweepId: `${variant}.${policyName}@${keyOf({ seeds, scope: p.predictionScope(), mat: mat.sha256, expect: args.expect ?? null, pol: policyDescriptor(p, policyName, pol), bridge: tc.bridge.sha256 }).slice(0, 10)}`,
    predictionScope: p.predictionScope(), variant, policy: policyName, policyKind: 'utility', seeds, threads: 1,
    createdAt: new Date().toISOString(), versions: cb.versionStamp(tc, ['bridge']), sources: p.sourcesSha().sha256, revision: p.revisionCount(), wallMs: Date.now() - t0,
    result: {
      runs: per.length, winners, winRate: Object.fromEntries(Object.entries(winners).map(([k, v]) => [k, Math.round((v / per.length) * 1000) / 1000])), reasons,
      durationTicks: { min: d[0], p50: q(0.5), p90: q(0.9), max: d[d.length - 1], mean: Math.round((d.reduce((a, b) => a + b, 0) / d.length) * 10) / 10 },
      cost: { meanMsPerRun: Math.round(per.reduce((a, x) => a + x.ms, 0) / per.length), note: '每局一个 JVM（含启动）；命中缓存的局按首次运行耗时计' },
      expect: args.expect ?? null, failures: per.filter((x) => x.failed).length, failedSeeds: per.filter((x) => x.failed).map((x) => x.seed),
      agentAggregateDigest: sha256(per.map((x) => `${x.seed}:${x.digest}`).join('\n')).slice(0, 16),
      aggregateNote: 'agentAggregateDigest 是本工具按 seed:digest 计算的，不是 core sweep 的 aggregateDigest 算法',
      cacheStats: caches, perSeed: per,
    },
  };
  writeJson(path.join(sweepsDir, rec.sweepId, 'sweep.json'), rec);
  return sweepView(args.project, rec, caches.miss ? 'miss' : 'hit');
}

function sweepView(project: string, rec: any, cache: string): ToolOutput {
  const r = rec.result;
  const per = (r.perSeed ?? []) as any[];
  return {
    exitCode: EXIT.OK,
    data: {
      ok: true, status: 'swept', predictionScope: rec.predictionScope, sweepId: rec.sweepId, cache, variant: rec.variant, policy: rec.policy, policyKind: rec.policyKind,
      runs: r.runs, winners: r.winners, winRate: r.winRate, reasons: r.reasons, finalPhaseReached: r.finalPhaseReached, durationTicks: r.durationTicks, cost: r.cost,
      expect: r.expect, failures: r.failures, failedSeeds: (r.failedSeeds ?? []).slice(0, 50), aggregateDigest: r.aggregateDigest ?? r.agentAggregateDigest,
      perSeedSample: per.slice(0, 10).map((x) => ({ seed: x.seed, winner: x.winner, reason: x.reason, durationTicks: x.durationTicks, digest: x.digest, failed: x.failed })),
      perSeedFile: `out/encounter/sweeps/${rec.sweepId}/sweep.json`,
      versions: { ...rec.versions, sources: String(rec.sources).slice(0, 16), revision: rec.revision, materialized: rec.materialized?.sha256?.slice(0, 16) },
      perf: { wallMs: rec.wallMs, threads: rec.threads },
      reproduce: rec.reproduce,
      next: (r.failedSeeds ?? []).length ? [`encounter_replay {"project":"${project}","sweep":"${rec.sweepId}","seed":${r.failedSeeds[0]}}`] : [],
    },
  };
}

// ---------------- 回放取回 / 查询 ----------------

function listRuns(p: CombatProject, limit: number, offset: number): ToolOutput {
  const dir = runsDir(p);
  const runs = isDir(dir) ? readdirSync(dir).filter((n) => /@[0-9a-f]{10}$/.test(n)).sort() : [];
  const sdir = p.outDir('sweeps');
  const sweeps = isDir(sdir) ? readdirSync(sdir).filter((n) => /@[0-9a-f]{10}$/.test(n)).sort() : [];
  const page = runs.slice(offset, offset + limit).map((id) => {
    const rec = readJsonSafe(path.join(dir, id, 'run.json')) as RunRecord | undefined;
    return rec ? { runId: id, predictionScope: rec.predictionScope, variant: rec.variant, policy: rec.policy, seed: rec.seed, winner: rec.outcome.winner, durationTicks: rec.outcome.durationTicks, digest: rec.outcome.digest, revision: rec.revision } : { runId: id, damaged: true };
  });
  return { exitCode: EXIT.OK, data: { ok: true, status: 'queried', runs: page, total: runs.length, nextOffset: offset + limit < runs.length ? offset + limit : undefined, sweeps } };
}

function replayTool(args: { project: string; run?: string; sweep?: string; seed?: number; limit?: number; offset?: number }, env: ToolEnv): ToolOutput {
  const p = openP(args, env);
  if (!args.run && !args.sweep) return listRuns(p, Math.min(args.limit ?? 50, COMBAT_LIMITS.queryMaxLimit), args.offset ?? 0);
  let rr: RunResult;
  let fromSweep: Record<string, unknown> | undefined;
  if (args.run) {
    const { rec, dir } = loadRun(p, args.run);
    rr = { record: rec, dir, cache: 'hit', diagnostics: [], status: 'simulated' };
  } else {
    if (!/^[a-z0-9][a-z0-9._@-]*$/i.test(args.sweep!)) throw new ToolError('unknown_sweep', `sweep id 不合法：${args.sweep}`);
    const s = readJsonSafe(p.outDir('sweeps', args.sweep!, 'sweep.json'));
    if (!s) throw new ToolError('unknown_sweep', `没有 sweep ${args.sweep}`);
    if (args.seed === undefined) throw new ToolError('usage', '按批测取回需要 seed（可用 failedSeeds 里的值）');
    const per = (s.result.perSeed ?? []).find((x: any) => x.seed === args.seed);
    if (!per) throw new ToolError('usage', `seed ${args.seed} 不在该批测里`);
    rr = runSimulation(p, s.variant, s.policy, args.seed, s.set?.length ? { set: s.set } : {});
    if (!rr.record) return { exitCode: EXIT.INVALID, data: { ok: false, status: rr.status, diagnostics: rr.diagnostics } };
    const match = rr.record.outcome.digest === per.digest;
    fromSweep = { sweepId: args.sweep, seed: args.seed, sweepDigest: per.digest, replayDigest: rr.record.outcome.digest, digestMatchesSweep: match, failed: per.failed };
    if (!match) {
      return { exitCode: EXIT.INVALID, data: { ok: false, status: 'invalid', fromSweep, diagnostics: [{ code: 'digest_mismatch', severity: 'error', stage: 'replay', message: '按需录制的回放与批测轻量运行的 digest 不一致（源文件或后端在批测之后变过？）', hint: '重新 encounter_sweep 后再取' }] } };
    }
  }
  const v = runView(p, rr);
  const idx = readJsonSafe(path.join(rr.dir!, 'index.json')) as ReplayIndex;
  return {
    exitCode: EXIT.OK,
    data: {
      ok: true, status: 'simulated', ...v, fromSweep,
      index: { actors: idx.actors, reasons: idx.reasons, eventsByActor: idx.eventsByActor, checkpoints: idx.checkpoints.length > 40 ? [...idx.checkpoints.slice(0, 20), ...idx.checkpoints.slice(-20)] : idx.checkpoints, decisions: idx.decisions ? { count: idx.decisions.count, byActor: idx.decisions.byActor, rejectReasons: idx.decisions.rejectReasons, failures: idx.decisions.failures } : undefined, file: rel(p.root, path.join(rr.dir!, 'index.json')) },
      note: '回放全文不放进结果；用 encounter_query 按角色/时间/类型/原因分页读取',
      next: [`encounter_query {"project":"${args.project}","run":"${rr.record!.runId}","source":"events","types":["death","phase","interrupt","reject"]}`],
    },
  };
}

function queryTool(args: { project: string; run: string; source?: 'events' | 'frames' | 'decisions'; actor?: string; from?: number; to?: number; types?: string[]; reason?: string; limit?: number; offset?: number; stride?: number; explain?: boolean; full?: boolean }, env: ToolEnv): ToolOutput {
  const p = openP(args, env);
  const { rec, dir } = loadRun(p, args.run);
  let idx = readJsonSafe(path.join(dir, 'index.json')) as ReplayIndex | undefined;
  if (!idx || idx.version !== 2) idx = buildIndex(dir, path.join(dir, 'replay.json'), rec.artifacts.decisions ? path.join(dir, 'decisions.json') : undefined);
  const source = args.source ?? 'events';
  const from = Math.max(0, args.from ?? 0);
  const to = Math.min(args.to ?? idx.durationTicks, idx.durationTicks + 1);
  const limit = Math.min(args.limit ?? COMBAT_LIMITS.queryDefaultLimit, COMBAT_LIMITS.queryMaxLimit);
  const offset = args.offset ?? 0;
  if (args.actor && !idx.actors.some((a: any) => a.id === args.actor) && !(idx.decisions?.byActor ?? {})[args.actor]) {
    const ids = idx.actors.map((a: any) => a.id as string);
    const near = ids.map((a) => ({ a, d: lev(a, args.actor!) })).sort((x, y) => x.d - y.d)[0];
    throw new ToolError('unknown_actor', `回放里没有角色 "${args.actor}"${near && near.d <= 3 ? `（是不是 "${near.a}"？）` : ''}`, EXIT.USAGE, { actors: ids });
  }
  const types = args.types?.length ? new Set(args.types) : undefined;
  if (types) {
    const unknown = [...types].filter((t) => !(t in idx!.eventTypes));
    if (unknown.length && source === 'events') {
      // 未出现的类型不是错误（可能本局没发生），但提示可用类型
    }
  }
  let matched = 0;
  const items: any[] = [];
  let more = false;
  const ledger = source === 'decisions' && rec.policyKind === 'studio-ai' ? rt.ledgerIndex(dir) : undefined;
  if (ledger) {
    // studio-ai 账本（studio.combat.ai.ledger）：types 按结局过滤，reason 匹配 core 拒绝码/诊断/打断原因等
    for (const x of scan(dir, ledger.array, from, to)) {
      if (x.tick < from || x.tick > to) continue;
      if (args.actor && x.actor !== args.actor) continue;
      if (types && !types.has(x.outcome)) continue;
      if (args.reason && !rt.ledgerMatches(x, args.reason)) continue;
      if (matched++ < offset) continue;
      if (items.length >= limit) {
        more = true;
        break;
      }
      items.push(args.full ? x : rt.compactLedger(x));
    }
  } else if (source === 'decisions') {
    if (!idx.arrays.decisions) {
      throw new Unsupported(`run ${rec.runId} 用的是 ${rec.policyKind} 策略，没有外部决策追踪`, { hint: 'core 内置策略的可解释决策在回放事件里：source=events, types=["decision"]（只在选择变化时记录）' });
    }
    for (const x of scan(dir, idx.arrays.decisions, from, to)) {
      if (x.tick < from || x.tick > to) continue;
      if (args.actor && x.actor !== args.actor) continue;
      if (args.reason && !decisionMatches(x, args.reason)) continue;
      if (matched++ < offset) continue;
      if (items.length >= limit) {
        more = true;
        break;
      }
      items.push(args.full ? x : compactDecision(x));
    }
  } else if (source === 'frames') {
    const stride = Math.max(1, args.stride ?? 20);
    for (const f of scan(dir, idx.arrays.frames, from, to)) {
      if (f.tick < from || f.tick > to || f.tick % stride !== 0) continue;
      if (matched++ < offset) continue;
      if (items.length >= limit) {
        more = true;
        break;
      }
      items.push({ tick: f.tick, actors: args.actor ? f.actors.filter((a: any) => a.id === args.actor) : f.actors });
    }
  } else {
    for (const e of scan(dir, idx.arrays.events, from, to)) {
      if (e.tick < from || e.tick > to) continue;
      if (types && !types.has(e.type)) continue;
      if (args.actor && e.actor !== args.actor && e.target !== args.actor) continue;
      if (args.reason && !eventMatches(e, args.reason)) continue;
      if (matched++ < offset) continue;
      if (items.length >= limit) {
        more = true;
        break;
      }
      items.push(e);
    }
  }
  const capped = capItems(items);
  const returned = capped.items.length;
  let explain: unknown;
  if (args.explain) {
    if (source !== 'decisions') throw new ToolError('usage', 'explain 只用于 source="decisions"');
    const n = Math.min(returned, COMBAT_LIMITS.explainMaxDecisions);
    if (ledger) explain = rt.explainLedger(p, rec, dir, capped.items, COMBAT_LIMITS.explainMaxDecisions);
    else if (n) {
      const first = capped.items[0];
      const last = capped.items[n - 1];
      const a = ['--from', String(first.tick), '--to', String(last.tick), '--limit', String(n)];
      if (args.actor) a.unshift('--actor', args.actor);
      const r = cb.aiCli('explain', [path.join(dir, 'decisions.json'), ...a]);
      explain = { text: r.stdout.slice(0, 8000), truncated: r.stdout.length > 8000, backend: 'combat-ai explain（bridge jar 内的 studio.combat.ai.cli.Main）', exitCode: r.exitCode };
    }
  }
  return {
    exitCode: EXIT.OK,
    data: {
      ok: true, status: 'queried', run: rec.runId, source, filter: { actor: args.actor, from, to, types: args.types, reason: args.reason, stride: source === 'frames' ? Math.max(1, args.stride ?? 20) : undefined },
      returned, offset, truncated: capped.truncated, nextOffset: more || capped.truncated ? offset + returned : undefined,
      items: capped.items, explain,
      available: source === 'events' ? { eventTypes: idx.eventTypes, reasons: idx.reasons } : ledger ? rt.ledgerAvailable(ledger) : source === 'decisions' ? { rejectReasons: idx.decisions?.rejectReasons } : { frames: idx.frames },
    },
  };
}

// ---------------- diff ----------------

interface RunSel { run?: string; variant?: string; policy?: string; seed?: number; set?: string[] }

function resolveSel(p: CombatProject, sel: RunSel, fallback?: RunRecord): RunResult {
  if (sel.run) {
    const { rec, dir } = loadRun(p, sel.run);
    return { record: rec, dir, cache: 'hit', diagnostics: [], status: 'simulated' };
  }
  const variant = p.pick('variant', sel.variant ?? fallback?.variant);
  const policy = p.pick('policy', sel.policy ?? fallback?.policy);
  const seed = sel.seed ?? fallback?.seed ?? p.manifest.defaults?.seed ?? 1;
  return runSimulation(p, variant, policy, seed, sel.set?.length ? { set: sel.set } : {});
}

function jsonDiff(a: any, b: any, ptr = '', out: { pointer: string; a: unknown; b: unknown }[] = [], limit = 30): typeof out {
  if (out.length >= limit) return out;
  if (a && b && typeof a === 'object' && typeof b === 'object' && Array.isArray(a) === Array.isArray(b)) {
    for (const k of [...new Set([...Object.keys(a), ...Object.keys(b)])]) jsonDiff(a[k], b[k], `${ptr}/${k}`, out, limit);
    return out;
  }
  if (stableStringify(a) !== stableStringify(b)) out.push({ pointer: ptr, a, b });
  return out;
}

function diffTool(args: { project: string; a: RunSel; b: RunSel; whatif?: boolean | rt.WhatifOpts }, env: ToolEnv): ToolOutput {
  const p = openP(args, env);
  const ra = resolveSel(p, args.a);
  if (!ra.record) return { exitCode: EXIT.INVALID, data: { ok: false, status: ra.status, side: 'a', diagnostics: ra.diagnostics } };
  const rb = resolveSel(p, args.b, ra.record);
  if (!rb.record) return { exitCode: EXIT.INVALID, data: { ok: false, status: rb.status, side: 'b', diagnostics: rb.diagnostics } };
  const A = ra.record;
  const B = rb.record;
  const tc = cb.combatToolchain();
  const key = keyOf({ stage: 'encounter-diff', a: A.artifacts.replay.sha256, b: B.artifacts.replay.sha256, core: tc.core.sha256 });
  const file = p.outDir('diffs', `${key.slice(0, 16)}.json`);
  let res = readJsonSafe(file);
  const cache = res ? 'hit' : 'miss';
  let ms = 0;
  if (!res) {
    const r = cb.core(['diff', path.join(ra.dir!, 'replay.json'), path.join(rb.dir!, 'replay.json')]);
    ms = r.ms;
    if (!r.json || r.json.ok === false) return { exitCode: EXIT.RUNTIME, data: { ok: false, status: 'error', errors: [{ code: 'backend_error', message: `core diff 退出码 ${r.exitCode}`, stderr: r.stderr.slice(-1500), json: r.json }] } };
    res = r.json;
    writeJson(file, { a: A.runId, b: B.runId, result: res });
  } else res = res.result;
  const fd = res.firstDivergence;
  const matA = readJsonSafe(path.join(p.root, A.materialized.file));
  const matB = readJsonSafe(path.join(p.root, B.materialized.file));
  const inputDiff = A.materialized.sha256 === B.materialized.sha256 ? [] : jsonDiff(matA, matB);
  // 任一侧是 studio-ai 时默认附 StudioAi whatif（跑不了时 ran:false 带原因）；whatif:false 关闭
  const whatif = args.whatif === false || (A.policyKind !== 'studio-ai' && B.policyKind !== 'studio-ai' && !args.whatif) ? undefined
    : rt.whatifFor(p, A, B, typeof args.whatif === 'object' ? args.whatif : {});
  return {
    exitCode: EXIT.OK,
    data: {
      ok: true, status: 'compared', predictionScope: { a: A.predictionScope, b: B.predictionScope }, cache,
      a: { runId: A.runId, variant: A.variant, policy: A.policy, seed: A.seed, digest: A.outcome.digest, durationTicks: A.outcome.durationTicks, winner: A.outcome.winner, cache: ra.cache },
      b: { runId: B.runId, variant: B.variant, policy: B.policy, seed: B.seed, digest: B.outcome.digest, durationTicks: B.outcome.durationTicks, winner: B.outcome.winner, cache: rb.cache },
      changed: {
        encounter: inputDiff, seed: A.seed !== B.seed ? [A.seed, B.seed] : undefined, policy: A.policy !== B.policy ? [A.policy, B.policy] : undefined,
        note: 'encounter 列出两份物化遭遇的字段差（pointer 在物化文件里）',
      },
      identical: res.identical,
      headline: res.headline,
      firstDivergence: fd ? {
        tick: fd.tick, seconds: fd.seconds, subjects: fd.subjects, explanation: fd.explanation,
        fieldDiffs: (fd.fieldDiffs ?? []).slice(0, 30),
        eventsOnlyInA: (fd.eventsOnlyInA ?? []).slice(0, 10), eventsOnlyInB: (fd.eventsOnlyInB ?? []).slice(0, 10),
        counts: { fieldDiffs: (fd.fieldDiffs ?? []).length, eventsOnlyInA: (fd.eventsOnlyInA ?? []).length, eventsOnlyInB: (fd.eventsOnlyInB ?? []).length },
      } : null,
      lastCommonCheckpoint: res.lastCommonCheckpoint,
      whatif,
      perf: { diffMs: ms },
      backend: 'core diff（两份 studio.replay）',
      next: fd ? [`encounter_query {"project":"${args.project}","run":"${B.runId}","from":${fd.tick},"to":${fd.tick + 40}}`] : [],
    },
  };
}

// ---------------- director ----------------

function directTool(args: DirectArgs, env: ToolEnv): ToolOutput {
  const p = openP(args, env);
  const mode = args.mode ?? 'plan';
  const probe = cb.probeDirector();
  if (!probe.available) return { exitCode: EXIT.RUNTIME, data: { ok: false, status: 'unavailable', errors: [{ code: 'unavailable', backend: 'director', message: String(probe.reason ?? 'director 不可用'), hint: probe.hint }] } };
  const d = p.manifest.director;
  if (!d) throw new Unsupported('项目清单没有 director 配置（visuals/stage/shots）', { hint: '在 tickstage.project.json 加 preview.director 段；范例见 encounter_examples {"name":"prism-choir"}' });
  const { rec, dir } = loadRun(p, args.run);
  let idx = readJsonSafe(path.join(dir, 'index.json')) as ReplayIndex | undefined;
  if (!idx || idx.version !== 2) idx = buildIndex(dir, path.join(dir, 'replay.json'), rec.artifacts.decisions ? path.join(dir, 'decisions.json') : undefined);
  if (mode === 'still' || mode === 'render') return renderOrStill(p, env, { runId: rec.runId, dir, rec }, idx, args, mode);
  if (args.dryRun || args.outDir !== undefined || args.tick !== undefined || args.sound !== undefined) throw new ToolError('usage', 'dryRun / outDir / tick 只用于 mode=still|render，sound 只用于 mode=render');
  const deps = directorDeps(p);
  const tc = cb.combatToolchain();
  const visSha = p.read(d.visuals).sha256;
  const stageSha = p.read(d.stage).sha256;
  // director validate/plan 也会载入 archetype=model 的演员资产：资产哈希进键，补齐或改动模型后不会返回旧诊断
  const assets = deps.files.map((f) => [f.path, f.sha256]);
  const jobs: { name: string; key: string; shotFile?: string; camera?: unknown }[] = [];
  let shotName: string | undefined;
  if (mode === 'plan') {
    const c = composeTakes(p, idx, args, 'plan');
    shotName = c.shotName;
    for (const t of c.takes) {
      const key = keyOf({ stage: 'encounter-direct', direct: DIRECT_VERSION, mode, replay: rec.artifacts.replay.sha256, visuals: visSha, stage: stageSha, assets, shot: t.doc, director: tc.director.sha256 });
      const shotFile = p.stateDir('director-shots', `${t.name}-${key.slice(0, 20)}.json`);
      if (JSON.stringify(readJsonSafe(shotFile)) !== JSON.stringify({ ...t.doc, id: t.name })) writeJson(shotFile, { ...t.doc, id: t.name });
      jobs.push({ name: t.name, key, shotFile, camera: t.camera });
    }
  } else {
    jobs.push({ name: 'validate', key: keyOf({ stage: 'encounter-direct', direct: DIRECT_VERSION, mode, replay: rec.artifacts.replay.sha256, visuals: visSha, stage: stageSha, assets, director: tc.director.sha256 }) });
  }
  const results: any[] = [];
  for (const j of jobs) {
    const outDir = p.outDir('director', rec.runId, `${mode}${mode === 'plan' ? `.${j.name}` : ''}@${j.key.slice(0, 10)}`);
    const resFile = path.join(outDir, 'result.json');
    let res = readJsonSafe(resFile);
    const cache = res ? 'hit' : 'miss';
    if (!res) {
      const argv = ['--replay', path.join(dir, 'replay.json'), '--visuals', p.resolve(d.visuals), '--stage', p.resolve(d.stage), ...(j.shotFile ? ['--shot', j.shotFile] : [])];
      const r = cb.director(mode, argv);
      if (r.exitCode !== 0 || !r.json) {
        return { exitCode: EXIT.INVALID, data: { ok: false, status: 'invalid', errors: [{ code: 'director_error', message: (r.stderr || r.stdout).trim().slice(-1500), exitCode: r.exitCode, take: j.name }], argv: r.argv.map((a) => (a.startsWith('/') ? relS(a) : a)) } };
      }
      ensureDir(outDir);
      writeAtomic(path.join(outDir, `${mode}.json`), r.stdout);
      const x = r.json;
      const summary = mode === 'validate'
        ? { id: x.id, actors: x.actors, frames: x.frames, events: x.events, instances: (x.instances ?? []).length, canonicalSha256: x.canonicalSha256, diagnostics: (x.diagnostics ?? []).slice(0, 50), diagnosticsTotal: (x.diagnostics ?? []).length }
        : { frames: x.frames, shots: (x.shots ?? []).length, segments: (x.segments ?? []).length, shotKinds: (x.shots ?? []).reduce((o: any, s: any) => ((o[s.kind] = (o[s.kind] ?? 0) + 1), o), {}), firstShots: (x.shots ?? []).slice(0, 8).map((s: any) => ({ kind: s.kind, start: s.start, end: s.end, reason: s.reason, subjectIds: s.subjectIds, event: s.event })) };
      res = { mode, shot: mode === 'plan' ? shotName : undefined, take: mode === 'plan' ? j.name : undefined, camera: j.camera, key: j.key, runId: rec.runId, replaySha256: rec.artifacts.replay.sha256, inputs: { visuals: visSha, stage: stageSha, ...(j.shotFile ? { shot: p.read(rel(p.root, j.shotFile)).sha256 } : {}) }, director: tc.director.sha256, ms: r.ms, summary, output: rel(p.root, path.join(outDir, `${mode}.json`)), argv: r.argv.map((a) => (a.startsWith(dir) ? `<runDir>${a.slice(dir.length)}` : a.startsWith(p.root) ? `<project>${a.slice(p.root.length)}` : a.startsWith('/') ? relS(a) : a)) };
      writeJson(resFile, res);
    }
    results.push({ ...res, cache });
  }
  const first = results[0];
  // validate 的全量诊断里有 actor.asset / actor.model.fallback：模型演员是否真的载入，在这里就能看到（still/render 会据此拒绝）
  let actors: ReturnType<typeof actorView> | undefined;
  if (mode === 'validate' && deps.actors.length) {
    const full = readJsonSafe(path.join(p.root, first.output));
    actors = actorView(verifyActors(full?.diagnostics ?? [], lookSources(p.loadJson(d.visuals).value, replayActors(path.join(dir, 'replay.json'))), deps.actors, 'director validate'));
  }
  return {
    exitCode: EXIT.OK,
    data: {
      ok: true, status: 'directed', cache: first.cache, mode, shot: first.shot, take: first.take, run: rec.runId,
      simulation: { recomputed: false, runId: rec.runId, replaySha256: rec.artifacts.replay.sha256.slice(0, 16), note: '导演只读同一份回放；镜头改动只改变 director 缓存键，不触发战斗重算' },
      summary: first.summary, output: first.output, reproduce: { cwd: '<STUDIO_ROOT>', argv: first.argv },
      takes: results.length > 1 ? results.map((r) => ({ take: r.take, cache: r.cache, camera: r.camera, frames: r.summary.frames, shots: r.summary.shots, shotKinds: r.summary.shotKinds, output: r.output })) : undefined,
      deps: depsView(deps),
      actors,
      versions: { director: String(first.director).slice(0, 16), inputs: Object.fromEntries(Object.entries<string>(first.inputs).map(([k, v]) => [k, v.slice(0, 16)])) },
      perf: { ms: first.ms },
      next: deps.ok ? [`encounter_direct {"project":"${args.project}","run":"${rec.runId}","mode":"render","dryRun":true}`] : ['deps 有错误：render/still 会拒绝，先按 deps.diagnostics 修好'],
    },
  };
}

// ---------------- 注册 ----------------

const ENCOUNTER = { type: 'string', description: 'combat.encounters 中的 id；默认第一场' };
const PROJECT = { type: 'string', description: '战斗项目目录（含 tickstage.project.json，必须在工作区内）' };
const CAMERA_ARG = { type: 'object', additionalProperties: false, required: ['mode'], properties: { label: { type: 'string', pattern: '^[A-Za-z0-9_-]{1,24}$' }, mode: { enum: [...CAMERA_MODES] }, actor: { type: 'string' }, distance: { type: 'number' }, height: { type: 'number' }, side: { type: 'number' }, fov: { type: 'number' }, orbitSpeed: { type: 'number' }, yaw: { type: 'number' }, eye: { type: 'array', items: { type: 'number' }, minItems: 3, maxItems: 3 }, target: { type: 'array', items: { type: 'number' }, minItems: 3, maxItems: 3 }, stiffness: { type: 'number' }, fpIntrusion: { enum: ['push', 'third_person', 'off'] }, keyMoments: { type: 'boolean' } } };
const RUN_SEL = {
  type: 'object', additionalProperties: false,
  properties: { run: { type: 'string', description: '已有 run id' }, variant: { type: 'string' }, policy: { type: 'string' }, seed: { type: 'integer', minimum: 0 }, set: { type: 'array', items: { type: 'string' }, description: '只用于 studio-ai：StudioAi --set（不继承 a）' } },
  description: '{run} 引用已有一局；或 {variant?, policy?, seed?, set?}（缺省继承 a 或清单 defaults，必要时按缓存运行）',
};
const SAI_SET = { type: 'array', maxItems: 32, items: { type: 'string', minLength: 3 }, description: '只用于 studio-ai 策略：StudioAi --set，内存内修改档案/队伍/投影（<actor|template>[@phase].<path>=<json>、team:<team>.<path>=<json>、projection.<开关>=<bool>），不碰源文件，进缓存键' };

export const COMBAT_TOOLS: ToolDef[] = [
  {
    name: 'encounter_capabilities', title: '战斗：能力与限制', writes: 'none',
    description: '战斗工具的第一步。返回 studio.encounter 工作流、真实后端（combat/core jar、bridge-core 的 BridgeMain、combat/director、studio-ai 探测）的可用性与哈希、策略种类（builtin / utility / studio-ai）、未支持能力及接入点、上限、缓存键组成与安全策略。只读。',
    inputSchema: { type: 'object', additionalProperties: false, properties: {} },
    handler: guard(capabilities),
  },
  {
    name: 'encounter_schema', title: '战斗：格式自描述', writes: 'none',
    description: '无参数列出 topic。project（tickstage.project.json 的 JSON Schema）、encounter / replay（core 生成的 JSON Schema）、profile / decisions（combat-ai 的 schema）、overrides（变体 set 语法）、inputs、query（查询过滤与分页）、director（导演探测与镜头格式）、runtime（studio-ai 配置、set 语法、账本字段与错误码）、errors、statuses、versions。只读。',
    inputSchema: { type: 'object', additionalProperties: false, properties: { topic: { type: 'string' } } },
    handler: guard(schemaTool),
  },
  {
    name: 'encounter_examples', title: '战斗：范例项目', writes: 'none',
    description: '列出 examples/projects 下的战斗范例；给 name 返回清单、遭遇与输入文件内容（files:true 返回全部文件）。只读。',
    inputSchema: { type: 'object', additionalProperties: false, properties: { name: { type: 'string' }, files: { type: 'boolean' } } },
    handler: guard(examplesTool),
  },
  {
    name: 'encounter_create', title: '战斗：创建项目', writes: 'project',
    description: '在工作区内的空目录（或新目录）中从范例复制出战斗项目（遭遇 + 档案 + 输入 + 导演配置），可改 id/title，记第 1 条修订。目录非空时拒绝，不覆盖任何文件。',
    inputSchema: { type: 'object', additionalProperties: false, required: ['dir'], properties: { dir: { type: 'string' }, example: { type: 'string' }, id: { type: 'string', pattern: '^[a-z][a-z0-9-]{0,47}$' }, title: { type: 'string' } } },
    handler: guard(createTool),
  },
  {
    name: 'encounter_read', title: '战斗：读项目文件', writes: 'none',
    description: '读取战斗项目内一个源文件（超过 256KB 截断）；不给 path 时列出全部文件与修订数。不能越出项目，也不直接读 out/ 与 .studio-agent/ 下的产物（用 encounter_replay / encounter_query）。',
    inputSchema: { type: 'object', additionalProperties: false, required: ['project'], properties: { project: PROJECT, path: { type: 'string' } } },
    handler: guard(readTool),
  },
  {
    name: 'encounter_write', title: '战斗：写入修订', writes: 'project',
    description: '写战斗项目里的 .json/.md/.txt 源文件，以及受控的 .bbmodel 模型（严格 JSON、≤4MiB、贴图只认内嵌 PNG、不带外部路径；不合格拒写，不执行任何内容）：content 整体写入（已登记的 combat 定义先校验整份工程，其余 JSON 可写草稿），或 ops=[{op:set|remove|append, pointer, value}] 原子修改（pointer 支持 @<id> 段，任一 op 失败文件不变）。每次实际改动记一条修订（序号、前后哈希、全部源文件哈希）。不能写 out/ 与 .studio-agent/。',
    inputSchema: {
      type: 'object', additionalProperties: false, required: ['project', 'path'],
      properties: { project: PROJECT, path: { type: 'string' }, content: { type: 'string' }, note: { type: 'string' }, ops: { type: 'array', minItems: 1, items: { type: 'object', additionalProperties: false, required: ['op', 'pointer'], properties: { op: { enum: ['set', 'remove', 'append'] }, pointer: { type: 'string' }, value: {} } } } },
    },
    handler: guard(writeTool),
  },
  {
    name: 'encounter_validate', title: '战斗：物化并校验', writes: 'outputs',
    description: '把 遭遇 + 外挂 inputs + 变体 set 物化成一份文件，交给 combat/core validate（一次列出全部错误）；外部策略另做档案 actor 检查与 combat-ai validate；studio-ai 策略核对配置依赖都在项目内、encounter 与清单一致，再经 StudioAi validate。诊断带 源文件:行:列、后端 path、tick、actor、hint。variants/policies 可为 "*"。describe:true 附 core describe 概览。',
    inputSchema: { type: 'object', additionalProperties: false, required: ['project'], properties: { project: PROJECT, encounter: ENCOUNTER, variants: { oneOf: [{ type: 'string' }, { type: 'array', items: { type: 'string' } }] }, policies: { oneOf: [{ type: 'string' }, { type: 'array', items: { type: 'string' } }] }, describe: { type: 'boolean' } } },
    handler: guard(validateTool),
  },
  {
    name: 'encounter_simulate', title: '战斗：单局模拟', writes: 'outputs',
    description: '跑一局真实战斗：policy 为 builtin 时走 combat/core simulate，为 utility 时走 bridge-core BridgeMain run（combat-ai 档案作为外部 DecisionPolicy），为 studio-ai 时走 StudioAi run（与 Paper 插件同一份 runtime 配置驱动小队/Boss 阶段/召唤物，core 结算，另出决策账本；可选 set）。输出标准 studio.replay，结果只返回胜负、digest、统计、性能、版本哈希、可重现命令与回放索引摘要。按（物化遭遇、种子、策略文件哈希、后端 jar 哈希）缓存，改规则或档案必然重算。',
    inputSchema: { type: 'object', additionalProperties: false, required: ['project'], properties: { project: PROJECT, encounter: ENCOUNTER, variant: { type: 'string' }, policy: { type: 'string' }, seed: { type: 'integer', minimum: 0 }, checkpointEvery: { type: 'integer', minimum: 1, maximum: 10000 }, noExplain: { type: 'boolean' }, set: SAI_SET } },
    handler: guard(simulateTool),
  },
  {
    name: 'encounter_sweep', title: '战斗：批测', writes: 'outputs',
    description: '多种子批测。builtin：core sweep（轻量、并行，线程数有上限，不录轨迹），返回胜率、结束原因、阶段、时长分位、单局成本、失败种子与 aggregateDigest。utility：逐局串行调用 BridgeMain（单次最多 16 局），每局进单局缓存。studio-ai：StudioAi 原生 sweep（并行、轻量），另带 AI 拒绝码/打断/陈旧感知统计与同种子 core 对照（baseline:"none" 关闭）。seeds 写 7、"1..50" 或 "1,5,9"；expect 指定应获胜的队伍。',
    inputSchema: { type: 'object', additionalProperties: false, required: ['project'], properties: { project: PROJECT, encounter: ENCOUNTER, variant: { type: 'string' }, policy: { type: 'string' }, seeds: { oneOf: [{ type: 'string' }, { type: 'integer' }, { type: 'array', items: { type: 'integer', minimum: 0 } }] }, expect: { type: 'string' }, threads: { type: 'integer', minimum: 1, maximum: 64 }, set: SAI_SET, baseline: { enum: ['core', 'none'], description: '只用于 studio-ai：同种子 core 内置策略对照，默认 core' } } },
    handler: guard(sweepTool),
  },
  {
    name: 'encounter_replay', title: '战斗：取回回放', writes: 'outputs',
    description: '无 run/sweep 时列出已有 run 与批测。给 run 返回该局的回放索引（路径、哈希、帧数、事件分类计数、按角色计数、原因计数、检查点、决策摘要）。给 sweep + seed 时按需重跑该种子并录制回放，核对与批测轻量运行的 digest 一致（不一致报 digest_mismatch）。回放全文不放进结果。',
    inputSchema: { type: 'object', additionalProperties: false, required: ['project'], properties: { project: PROJECT, encounter: ENCOUNTER, run: { type: 'string' }, sweep: { type: 'string' }, seed: { type: 'integer', minimum: 0 }, limit: { type: 'integer', minimum: 1 }, offset: { type: 'integer', minimum: 0 } } },
    handler: guard(replayTool),
  },
  {
    name: 'encounter_query', title: '战斗：按角色/时间/原因查询', writes: 'outputs',
    description: 'source=events（默认）/frames/decisions。按 actor、from/to tick、types、reason 过滤，分页（limit≤200、offset），结果受字节上限约束并给 nextOffset。只读取相关 tick 段的索引字节。decisions：utility 局是 BridgeMain 决策追踪，studio-ai 局是真实账本（计划/提交/core 判定/执行/效果/结局分开；types 按结局过滤，reason 匹配拒绝码如 invalid_target、诊断如 stale_perception、打断原因等）；explain:true 时附解释（utility：combat-ai explain；studio-ai：StudioAi explain --ledger 读该局账本并核对指纹，最多 5 条）。',
    inputSchema: {
      type: 'object', additionalProperties: false, required: ['project', 'run'],
      properties: { project: PROJECT, encounter: ENCOUNTER, run: { type: 'string' }, source: { enum: ['events', 'frames', 'decisions'] }, actor: { type: 'string' }, from: { type: 'integer', minimum: 0 }, to: { type: 'integer', minimum: 0 }, types: { type: 'array', items: { type: 'string' } }, reason: { type: 'string' }, limit: { type: 'integer', minimum: 1 }, offset: { type: 'integer', minimum: 0 }, stride: { type: 'integer', minimum: 1 }, explain: { type: 'boolean' }, full: { type: 'boolean' } },
    },
    handler: guard(queryTool),
  },
  {
    name: 'encounter_diff', title: '战斗：两局对比', writes: 'outputs',
    description: '对比两局（a、b 为 {run} 或 {variant, policy, seed}，b 缺省字段继承 a，必要时按缓存运行）：core diff 给出首次分歧 tick、主体、字段差、只出现在一侧的事件、最后一个相同检查点；另列出两份物化遭遇的字段差，便于确认只改了哪一处。两边都是 studio-ai 且同种子时另附 whatif（StudioAi whatif：两份配置 core 逐 tick 同步结算，给出首个决策分歧、首个结算分歧及原因，核对 digest 与两局一致；b 同策略同变体时用 b.set，否则 --against b 的配置）；whatif:false 关闭，{mode:"observation",actor,tick} 冻结观察只比打分。',
    inputSchema: {
      type: 'object', additionalProperties: false, required: ['project', 'a', 'b'],
      properties: {
        project: PROJECT, encounter: ENCOUNTER, a: RUN_SEL, b: RUN_SEL,
        whatif: { oneOf: [{ type: 'boolean' }, { type: 'object', additionalProperties: false, properties: { mode: { enum: ['rerun', 'observation'] }, actor: { type: 'string' }, tick: { type: 'integer', minimum: 0 }, max: { type: 'integer', minimum: 1, maximum: 20 } } }], description: '只用于 studio-ai 局' },
      },
    },
    handler: guard(diffTool),
  },
  {
    name: 'encounter_direct', title: '战斗：交给导演（分镜 / 单帧 / 出片）', writes: 'outputs',
    description: '把某一局的同一份 studio.replay 交给 combat/director，只读回放、不重算战斗。mode=validate（规范化 + 诊断）、plan（分镜表，默认）、still（单帧 PNG，需 tick）、render（真出片：MP4 + 封面 + 关键帧 + 报告，并生成 web 作品目录 report.json/preview.mp4/cover.png/单行 filmstrip.png/replay.json）。以清单镜头为底，可覆盖 focus（某 tick 前后，默认 -40/+48）或 range、camera 或 cameras（多机位，各自一个 take、各自缓存）、slowmo、autoSlowmo、particles、hud、output、segments、keyframes、cover。dryRun:true 只计划（director plan 给出帧数/片长，不调 GPU）。outDir 把作品目录发布到工作区内的新目录（不覆盖）。出片前静态核对 visuals 引用的模型/编排资产与 archetype=model 演员绑定的 model/sidecar（存在、在项目内、大小写、隐藏路径、贴图内嵌、格式），有错拒绝出片；还用 director 诊断确认模型演员真的载入（无回退）。缓存键 = 实际回放字节哈希 + visuals/stage + 每个资产哈希 + 合成后的镜头请求 + director 二进制哈希 + 平台。sound（仅 render，可选）：用 studio-combat-sound 原创合成音配音，只换声音不重画；缺省无声与旧版一致。',
    inputSchema: {
      type: 'object', additionalProperties: false, required: ['project', 'run'],
      properties: {
        project: PROJECT, encounter: ENCOUNTER, run: { type: 'string' }, shot: { type: 'string', description: '清单 director.shots 里的镜头名（出片请求的底）' },
        mode: { enum: ['validate', 'plan', 'still', 'render'] },
        dryRun: { type: 'boolean', description: 'still/render 只计划：核对依赖、合成请求、director plan 估帧数，不调 GPU' },
        outDir: { type: 'string', description: 'render：全部 take 成功后，把每个 take 的 web 作品目录复制到这个新目录（工作区内、必须不存在或为空；在项目内时只能在 out/encounter/gallery/ 下）' },
        tick: { type: 'number', minimum: 0, description: 'still 的回放 tick' },
        focus: { type: 'object', additionalProperties: false, required: ['tick'], properties: { tick: { type: 'number', minimum: 0 }, lead: { type: 'number', minimum: 0, maximum: 600 }, hold: { type: 'number', minimum: 0, maximum: 600 } }, description: '围绕某 tick 出片段：range=[tick-lead, tick+hold]，并把它设为关键帧与封面' },
        range: { type: 'object', additionalProperties: false, required: ['fromTick', 'toTick'], properties: { fromTick: { type: 'number' }, toTick: { type: 'number' } } },
        camera: CAMERA_ARG,
        cameras: { type: 'array', minItems: 1, maxItems: DIRECT_LIMITS.maxTakes, items: CAMERA_ARG, description: '多机位：每个相机一个 take（render 时共用一个渲染器，一次调用）' },
        slowmo: { type: 'array', maxItems: 8, items: { type: 'object', additionalProperties: false, required: ['fromTick', 'toTick', 'rate'], properties: { fromTick: { type: 'number' }, toTick: { type: 'number' }, rate: { type: 'number' } } }, description: '手动慢放段（替换镜头文件里的 speed），rate 0.25 = 四分之一速' },
        autoSlowmo: { type: 'boolean' }, particles: { type: 'boolean', description: 'false 关闭粒子' }, hud: { type: 'boolean' },
        output: { type: 'object', additionalProperties: false, properties: { width: { type: 'integer' }, height: { type: 'integer' }, fps: { type: 'integer' } } },
        segments: { type: 'array', maxItems: 16, items: { type: 'object', additionalProperties: false, required: ['fromTick', 'toTick', 'camera'], properties: { fromTick: { type: 'number' }, toTick: { type: 'number' }, camera: CAMERA_ARG } } },
        keyframes: { type: 'array', maxItems: 16, items: { type: 'number' } },
        cover: { type: 'number' },
        sound: {
          description: 'render 可选配音：true 用仓库原创映射；或 {map:"<项目内 .json 声音映射>", listener:"auto"|"centered"}。缺省 / false 无声（与旧版一致）',
          oneOf: [{ type: 'boolean' }, { type: 'object', additionalProperties: false, properties: { map: { type: 'string' }, listener: { enum: ['auto', 'centered'] } } }],
        },
      },
    },
    handler: guard(directTool),
  },
];
