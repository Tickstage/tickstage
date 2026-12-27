import { COMBAT_TAPE } from "./combat-tape.ts";
import { readFileSync, readdirSync, renameSync } from 'node:fs';
import { availableParallelism } from 'node:os';
import path from 'node:path';
import { STUDIO_ROOT } from './backend.ts';
import * as cb from './combat-backend.ts';
import { CombatProject, FORBIDDEN_KEYS, coreDiag, materialize, readJsonSafe } from './combat-project.ts';
import type { Diag, Materialized, Policy } from './combat-project.ts';
import { CAMERA_MODES, DIRECT_LIMITS, DIRECT_VERSION, actorView, composeTakes, depsView, directorDeps, renderOrStill, replaySource } from './combat-direct.ts';
import { lookSources, replayActors, verifyActors } from './combat-direct-actors.ts';
import type { DirectArgs } from './combat-direct.ts';
import * as rt from './combat-runtime.ts';
import { buildIndex, eventMatches, scan } from './combat-replay.ts';
import type { ReplayIndex } from './combat-replay.ts';
import { splitPointer } from './jsonpos.ts';
import { resolveIdPointer } from './project.ts';
import type { ToolDef, ToolEnv, ToolOutput } from './tools.ts';
import { EXIT, ToolError, ensureDir, isDir, isFile, keyOf, nearest, rel, sha256, stableStringify, writeAtomic, writeJson } from './util.ts';

export const COMBAT_LIMITS = {
  coreSweepMaxSeeds: 1000,
  maxThreads: Math.max(1, Math.min(4, availableParallelism() - 1)),
  queryMaxLimit: 200,
  queryDefaultLimit: 50,
  resultMaxBytes: 24 * 1024,
  explainMaxDecisions: 5,
};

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

function capItems<T>(items: T[], maxBytes = COMBAT_LIMITS.resultMaxBytes): { items: T[]; truncated: boolean } {
  let size = 2;
  const out: T[] = [];
  for (const it of items) {
    const t = JSON.stringify(it, null, 2);
    const s = Buffer.byteLength(t) + 4 * t.split('\n').length + 2;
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

export interface RunRecord {
  runId: string;
  predictionScope: ReturnType<CombatProject['predictionScope']>;
  key: string;
  variant: string;
  policy: string;
  policyKind: Policy['kind'];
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
  runtime?: Record<string, any>;
}

interface RunResult { record?: RunRecord; cache: 'hit' | 'miss' | 'damaged-rerun'; diagnostics: Diag[]; status: string; dir?: string }

function checkPolicy(p: CombatProject, name: string, pol: Policy, mat: Materialized): Diag[] {
  return pol.kind === 'studio-ai' ? rt.checkRuntimePolicy(p, name, pol, mat) : [];
}

function runsDir(p: CombatProject): string {
  return p.outDir('runs');
}

function loadRun(p: CombatProject, runId: string): { rec: RunRecord; dir: string } {
  if (!/^[a-z0-9][a-z0-9._@-]*$/i.test(runId)) throw new ToolError('unknown_run', `run id 不合法：${runId}`);
  const dir = path.join(runsDir(p), runId);
  const rec = readJsonSafe(path.join(dir, 'run.json')) as RunRecord | undefined;
  if (!rec) throw new ToolError('unknown_run', `没有 run ${runId}（检查工程 out/encounter/runs 目录）`);
  replaySource(rec);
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

export interface SimOpts { checkpointEvery?: number; noExplain?: boolean; set?: string[] }

export function runSimulation(p: CombatProject, variant: string, policyName: string, seed: number, opts: SimOpts = {}): RunResult {
  const mat = materialize(p, variant);
  if (mat.diagnostics.length) return { cache: 'miss', diagnostics: mat.diagnostics, status: 'invalid' };
  const pol = p.manifest.policies[policyName];
  if (pol.kind === 'studio-ai') {
    if (opts.checkpointEvery !== undefined || opts.noExplain) throw new Unsupported('studio-ai（StudioAi run）没有 checkpointEvery / noExplain 选项', { policy: policyName });
    return rt.runStudioAi(p, variant, policyName, pol, seed, opts.set, mat, runsDir(p));
  }
  if (opts.set?.length) throw new Unsupported('set 只用于 studio-ai 策略（StudioAi --set）', { policy: policyName, policyKind: pol.kind, hint: 'builtin 的改动写进变体 set' });
  const tc = cb.combatToolchain();
  cb.requireCombat('core');
  const key = keyOf({
    stage: 'encounter-run', scope: p.predictionScope(), adapter: cb.COMBAT_ADAPTER_VERSION, materialized: mat.sha256, seed, policy: pol.kind,
    backend: tc.core.sha256, java: tc.java.sha256, opts: { checkpointEvery: opts.checkpointEvery ?? 100, noExplain: !!opts.noExplain },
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
  const argv = ['simulate', mat.file, '--seed', String(seed), '--out', replay];
  if (opts.checkpointEvery !== undefined) argv.push('--checkpoint-every', String(opts.checkpointEvery));
  if (opts.noExplain) argv.push('--no-explain');
  const r = cb.core(argv);
  if (!r.ok || !isFile(replay)) {
    const failedDir = `${finalDir}.failed-${Date.now()}`;
    renameSync(tmp, failedDir);
    const ds: Diag[] = r.json?.errors?.length
      ? r.json.errors.map((e: any) => coreDiag(p, mat, e, 'simulate'))
      : [{ code: 'backend_error', severity: 'error', stage: 'simulate', message: `core 退出码 ${r.exitCode}`, stderr: r.stderr.slice(-2000), argv: r.argv.map((a) => (a.startsWith('/') ? relS(a) : a)), evidenceDir: rel(p.root, failedDir) }];
    return { cache, diagnostics: ds, status: r.json?.errors?.length ? 'invalid' : 'error' };
  }
  const idx = buildIndex(tmp, replay);
  const outcome = { ...r.json.outcome, rejections: undefined, rejectionSample: (r.json.outcome?.rejections ?? []).slice(0, 10) };
  const warnings: Diag[] = (r.json?.warnings ?? []).map((e: any) => coreDiag(p, mat, e, 'simulate'));
  const record: RunRecord = {
    runId, key, predictionScope: p.predictionScope(), variant, policy: policyName, policyKind: pol.kind, seed,
    createdAt: new Date().toISOString(),
    materialized: { file: rel(p.root, mat.file), sha256: mat.sha256 },
    sources: p.sourcesSha(),
    revision: p.revisionCount(),
    versions: cb.versionStamp(tc, ['core']),
    outcome,
    perf: {
      wallMs: r.ms,
      backendTiming: r.json?.timing,
      ticksPerSecondWall: outcome.durationTicks && r.ms ? Math.round((outcome.durationTicks / r.ms) * 1000) : undefined,
      replayBytes: idx.replay.bytes,
      note: '墙钟时间包含 JVM 启动，只作参考，不进入 digest 与缓存键',
    },
    reproduce: {
      cwd: '<STUDIO_ROOT>',
      argv: [tc.java.path, '-jar', relS(tc.core.path), ...argv.map(x => x.startsWith(tmp) ? `<runDir>${x.slice(tmp.length)}` : path.isAbsolute(x) ? relS(x) : x)],
      jvmOpts: '工具实际调用还带 -Xmx768m -XX:+UseSerialGC -Xss4m（不影响结果）',
      materializedEncounter: rel(p.root, mat.file),
      equivalentFromSources: ['tickstage-project', 'materialize', '<project>', '--encounter', p.manifest.encounterId,
        ...(p.manifest.variants?.[variant] ? ['--variant', variant] : []), '--out', `<project>/${rel(p.root, mat.file)}`],
      note: '物化文件 = 遭遇 + 外挂 inputs（按清单顺序追加）+ 变体 set（与 core --set 同语义）；按内容哈希命名，可直接交给后端重跑',
    },
    artifacts: {
      replay: { file: 'replay.json', sha256: idx.replay.sha256, bytes: idx.replay.bytes, format: `${idx.replay.format} v${idx.replay.version}` },
      index: { file: 'index.json' },
    },
    warnings,
  };
  writeJson(path.join(tmp, 'run.json'), record);
  try {
    renameSync(tmp, finalDir);
  } catch {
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
    if (!segs.length) return { error: '不能替换整个文件', index: i };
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

export function validateTool(args: { project: string; encounter?: string; variants?: string | string[]; policies?: string | string[] }, env: ToolEnv): ToolOutput {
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
  const c = counts(diagnostics);
  const status = c.errors ? 'invalid' : 'valid';
  const policyStatus = Object.fromEntries(policies.map(name => {
    const ds = diagnostics.filter(d => d.policy === name);
    return [name, ds.some(d => d.severity === 'error') ? 'invalid' : ds.some(d => d.code === 'runtime_unavailable') ? 'unavailable' : 'valid'];
  }));
  return {
    exitCode: c.errors ? EXIT.INVALID : EXIT.OK,
    data: {
      ok: !c.errors, status, targets, policies: policyStatus, diagnostics: diagnostics.slice(0, 100), counts: c,
    },
  };
}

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
    data: { ok: true, status: 'simulated', ...v, next: [`encounter_query {"project":"${args.project}","run":"${rr.record.runId}","types":["telegraph","interrupt","death"]}`] },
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

function sweepView(project: string, rec: any, cache: string): ToolOutput {
  const r = rec.result;
  const per = (r.perSeed ?? []) as any[];
  return {
    exitCode: EXIT.OK,
    data: {
      ok: true, status: 'swept', predictionScope: rec.predictionScope, sweepId: rec.sweepId, cache, variant: rec.variant, policy: rec.policy, policyKind: rec.policyKind,
      runs: r.runs, winners: r.winners, winRate: r.winRate, reasons: r.reasons, finalPhaseReached: r.finalPhaseReached, durationTicks: r.durationTicks, cost: r.cost,
      expect: r.expect, failures: r.failures, failedSeeds: (r.failedSeeds ?? []).slice(0, 50), aggregateDigest: r.aggregateDigest,
      perSeedSample: per.slice(0, 10).map((x) => ({ seed: x.seed, winner: x.winner, reason: x.reason, durationTicks: x.durationTicks, digest: x.digest, failed: x.failed })),
      perSeedFile: `out/encounter/sweeps/${rec.sweepId}/sweep.json`,
      versions: { ...rec.versions, sources: String(rec.sources).slice(0, 16), revision: rec.revision, materialized: rec.materialized?.sha256?.slice(0, 16) },
      perf: { wallMs: rec.wallMs, threads: rec.threads },
      reproduce: rec.reproduce,
      next: (r.failedSeeds ?? []).length ? [`encounter_replay {"project":"${project}","sweep":"${rec.sweepId}","seed":${r.failedSeeds[0]}}`] : [],
    },
  };
}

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
  if (!idx || idx.version !== 2) idx = buildIndex(dir, path.join(dir, 'replay.json'));
  const source = args.source ?? 'events';
  const from = Math.max(0, args.from ?? 0);
  const to = Math.min(args.to ?? idx.durationTicks, idx.durationTicks + 1);
  const limit = Math.min(args.limit ?? COMBAT_LIMITS.queryDefaultLimit, COMBAT_LIMITS.queryMaxLimit);
  const offset = args.offset ?? 0;
  if (args.actor && !idx.actors.some((a: any) => a.id === args.actor) && !(idx.decisions?.byActor ?? {})[args.actor]) {
    const ids = idx.actors.map((a: any) => a.id as string);
    const near = nearest(args.actor, ids);
    throw new ToolError('unknown_actor', `回放里没有角色 "${args.actor}"${near ? `（是不是 "${near}"？）` : ''}`, EXIT.USAGE, { actors: ids });
  }
  const types = args.types?.length ? new Set(args.types) : undefined;
  let matched = 0;
  const items: any[] = [];
  let more = false;
  const ledger = source === 'decisions' && rec.policyKind === 'studio-ai' ? rt.ledgerIndex(dir) : undefined;
  if (ledger) {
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
    throw new Unsupported('builtin 的决策记录在回放事件中', { hint: '使用 source=events, types=["decision"] 查询选择变化' });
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
    if (ledger) explain = rt.explainLedger(p, rec, dir, capped.items, COMBAT_LIMITS.explainMaxDecisions);
  }
  return {
    exitCode: EXIT.OK,
    data: {
      ok: true, status: 'queried', run: rec.runId, source, filter: { actor: args.actor, from, to, types: args.types, reason: args.reason, stride: source === 'frames' ? Math.max(1, args.stride ?? 20) : undefined },
      returned, offset, truncated: capped.truncated, nextOffset: more || capped.truncated ? offset + returned : undefined,
      items: capped.items, explain,
      available: source === 'events' ? { eventTypes: idx.eventTypes, reasons: idx.reasons } : ledger ? rt.ledgerAvailable(ledger) : { frames: idx.frames },
    },
  };
}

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

function directTool(args: DirectArgs, env: ToolEnv): ToolOutput {
  const p = openP(args, env);
  const mode = args.mode ?? 'plan';
  const probe = cb.probeDirector();
  if (!probe.available) return { exitCode: EXIT.RUNTIME, data: { ok: false, status: 'unavailable', errors: [{ code: 'unavailable', backend: 'director', message: String(probe.reason ?? 'director 不可用'), hint: probe.hint }] } };
  const d = p.manifest.director;
  if (!d) throw new Unsupported('项目清单没有 director 配置（visuals/stage/shots）', { hint: '在 tickstage.project.json 加 preview.director 段；范例见 examples/projects/prism-choir' });
  const { rec, dir } = loadRun(p, args.run);
  let idx = readJsonSafe(path.join(dir, 'index.json')) as ReplayIndex | undefined;
  if (!idx || idx.version !== 2) idx = buildIndex(dir, path.join(dir, 'replay.json'));
  if (mode === 'still' || mode === 'render') return renderOrStill(p, env, { runId: rec.runId, dir, rec }, idx, args, mode);
  if (args.dryRun || args.outDir !== undefined || args.tick !== undefined || args.sound !== undefined) throw new ToolError('usage', 'dryRun / outDir / tick 只用于 mode=still|render，sound 只用于 mode=render');
  const deps = directorDeps(p);
  const tc = cb.combatToolchain();
  const visSha = p.read(d.visuals).sha256;
  const stageSha = p.read(d.stage).sha256;
  const assets = deps.files.map((f) => [f.path, f.sha256]);
  const jobs: { name: string; key: string; shotFile?: string; camera?: unknown }[] = [];
  let shotName: string | undefined;
  if (mode === 'plan') {
    const c = composeTakes(p, idx, args, 'plan');
    shotName = c.shotName;
    for (const t of c.takes) {
      const key = keyOf({ direct: DIRECT_VERSION, mode, replay: rec.artifacts.replay.sha256, visuals: visSha, stage: stageSha, assets, shot: t.doc, director: tc.director.sha256 });
      const shotFile = p.stateDir('director-shots', `${t.name}-${key.slice(0, 20)}.json`);
      if (JSON.stringify(readJsonSafe(shotFile)) !== JSON.stringify({ ...t.doc, id: t.name })) writeJson(shotFile, { ...t.doc, id: t.name });
      jobs.push({ name: t.name, key, shotFile, camera: t.camera });
    }
  } else {
    jobs.push({ name: 'validate', key: keyOf({ direct: DIRECT_VERSION, mode, replay: rec.artifacts.replay.sha256, visuals: visSha, stage: stageSha, assets, director: tc.director.sha256 }) });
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
  COMBAT_TAPE,
  {
    name: 'encounter_simulate', title: '战斗：单局模拟', writes: 'outputs',
    description: '跑一局真实战斗：policy 为 builtin 时走 combat/core simulate，为 studio-ai 时走 StudioAi run（与 Paper 插件同一份 runtime 配置驱动小队/Boss 阶段/召唤物，core 结算，另出决策账本；可选 set）。输出标准 studio.replay，结果只返回胜负、digest、统计、性能、版本哈希、可重现命令与回放索引摘要。按（物化遭遇、种子、策略文件哈希、后端 jar 哈希）缓存，改规则或档案必然重算。',
    inputSchema: { type: 'object', additionalProperties: false, required: ['project'], properties: { project: PROJECT, encounter: ENCOUNTER, variant: { type: 'string' }, policy: { type: 'string' }, seed: { type: 'integer', minimum: 0 }, checkpointEvery: { type: 'integer', minimum: 1, maximum: 10000 }, noExplain: { type: 'boolean' }, set: SAI_SET } },
    handler: guard(simulateTool),
  },
  {
    name: 'encounter_sweep', title: '战斗：批测', writes: 'outputs',
    description: '多种子批测。builtin：core sweep（轻量、并行，线程数有上限，不录轨迹），返回胜率、结束原因、阶段、时长分位、单局成本、失败种子与 aggregateDigest。studio-ai：StudioAi 原生 sweep（并行、轻量），另带 AI 拒绝码/打断/陈旧感知统计与同种子 core 对照（baseline:"none" 关闭）。seeds 写 7、"1..50" 或 "1,5,9"；expect 指定应获胜的队伍。',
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
    description: 'source=events（默认）/frames/decisions。按 actor、from/to tick、types、reason 过滤，分页（limit≤200、offset），结果受字节上限约束并给 nextOffset。只读取相关 tick 段的索引字节。decisions：studio-ai 局是真实账本（计划/提交/core 判定/执行/效果/结局分开；types 按结局过滤，reason 匹配拒绝码如 invalid_target、诊断如 stale_perception、打断原因等）；explain:true 时附解释（studio-ai：StudioAi explain --ledger 读该局账本并核对指纹，最多 5 条）。',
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
    description: '把某一局的同一份 studio.replay 交给 combat/director，只读回放、不重算战斗。mode=validate（规范化 + 诊断）、plan（分镜表，默认）、still（单帧 PNG，需 tick）、render（真出片：MP4 + 封面 + 关键帧 + 报告，并生成 web 作品目录 report.json/preview.mp4/cover.png/单行 filmstrip.png/replay.json）。以清单镜头为底，可覆盖 focus（某 tick 前后，默认 -40/+48）或 range、camera 或 cameras（多机位，各自一个 take、各自缓存）、slowmo、autoSlowmo、particles、hud、output、segments、keyframes、cover。dryRun:true 只计划（director plan 给出帧数/片长，不调 GPU）。outDir 把作品目录发布到工作区内的新目录（不覆盖）。出片前静态核对 visuals 引用的模型/编排资产与 archetype=model 演员绑定的 model/sidecar（存在、在项目内、大小写、隐藏路径、贴图内嵌、格式），有错拒绝出片；还用 director 诊断确认模型演员真的载入（无回退）。缓存键 = 实际回放字节哈希 + visuals/stage + 每个资产哈希 + 合成后的镜头请求 + director 二进制哈希 + 平台。sound（仅 render，可选）：用 studio-combat-sound 原创合成音配音，只换声音不重画；缺省无声。',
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
          description: 'render 可选配音：true 用仓库原创映射；或 {map:"<项目内 .json 声音映射>", listener:"auto"|"centered"}。缺省 / false 无声',
          oneOf: [{ type: 'boolean' }, { type: 'object', additionalProperties: false, properties: { map: { type: 'string' }, listener: { enum: ['auto', 'centered'] } } }],
        },
      },
    },
    handler: guard(directTool),
  },
];
