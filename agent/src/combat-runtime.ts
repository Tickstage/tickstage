/**
 * studio-ai 运行时适配（policy kind "studio-ai"）：combat-ai 档案挂在 combat/core 的 Simulation 上，core 是唯一结算源。
 * 与 Paper 插件 `ai:<名>` 用同一种 studio.combat.ai.runtime v1 配置；后端是含 StudioAi 的 classpath（身份见 combat-backend.ts aiRuntime）。
 *
 * - 配置与它引用的 encounter / 档案 / 协调器只从项目内读；按字节复制进内容寻址的暂存目录（.studio-agent/encounter/runtime/<键>/，
 *   保持项目内相对布局），后端只读这份副本，所以缓存键里的哈希就是后端实际读到的字节。
 * - 变体的 set / 外挂 inputs 作用于清单 encounter：有变化时暂存目录里的 encounter 换成物化后的那份（指纹随之变化并如实报告）。
 * - 单局 run --record full 写出 studio.replay（导演与查询共用）与 studio.combat.ai.ledger 账本；批测走原生 sweep；
 *   解释走 explain --ledger（读该局账本，核对指纹），差异走 whatif（core 逐 tick 同步结算，不用 ArenaSim）。
 */
import { readFileSync, renameSync } from 'node:fs';
import path from 'node:path';
import { STUDIO_ROOT } from './backend.ts';
import * as cb from './combat-backend.ts';
import { COMBAT_MANIFEST, corePathToPointer, readJsonSafe } from './combat-project.ts';
import type { CombatProject, Diag, Materialized, Policy } from './combat-project.ts';
import { RUNTIME_FORMAT, resolveRuntimeRef, runtimeRefs } from './combat-runtime-config.ts';
import type { RuntimeRef } from './combat-runtime-config.ts';
import { BUCKET, buildIndex, elements, topLevel } from './combat-replay.ts';
import type { ArrayIndex, ReplayIndex } from './combat-replay.ts';
import type { RunRecord } from './combat-tools.ts';
import { joinPointer, locate } from './jsonpos.ts';
import { ToolError, ensureDir, isFile, keyOf, rel, sha256, writeAtomic, writeJson } from './util.ts';

/** 进入 studio-ai 相关缓存键；改适配逻辑时递增。 */
export const RUNTIME_ADAPTER_VERSION = 'studio-ai-adapter-1';
export const LEDGER_FORMAT = 'studio.combat.ai.ledger';

type SaiPolicy = Extract<Policy, { kind: 'studio-ai' }>;

const SET_RE = /^(team:[^.=\s]+|[^.=\s@]+(@[^.=\s]+)?|projection)\.[^=\s]+=.+$/s;

export interface RuntimeCheck {
  status: 'ok' | 'invalid' | 'unavailable';
  diagnostics: Diag[];
  config?: string;
  value?: any;
  refs?: RuntimeRef[];
}

export interface Bundle {
  key: string;
  dir: string;
  configRel: string;
  configAbs: string;
  /** 项目内相对路径 → 暂存字节的 sha256。 */
  files: Record<string, string>;
  encounterRel: string;
  substituted: boolean;
}

interface RunOut { record?: RunRecord; cache: 'hit' | 'miss' | 'damaged-rerun'; diagnostics: Diag[]; status: string; dir?: string }

function manifestAt(p: CombatProject, ptr: string): Diag['source'] {
  const loc = locate(p.loadJson(COMBAT_MANIFEST).positions!, ptr);
  return { file: COMBAT_MANIFEST, pointer: loc.pointer, line: loc.pos?.line, column: loc.pos?.column };
}

function configAt(p: CombatProject, configRel: string, ptr: string): Diag['source'] {
  try {
    const loc = locate(p.loadJson(configRel).positions!, ptr);
    return { file: configRel, pointer: loc.pointer, line: loc.pos?.line, column: loc.pos?.column, via: loc.missing ? 'nearest' : undefined };
  } catch {
    return { file: configRel, pointer: ptr };
  }
}

/** 后端输出里的本机绝对路径换成项目内/仓库内相对路径（暂存目录 → 项目内原路径）。 */
export function scrub<T>(v: T, p: CombatProject, stageDir?: string): T {
  const pairs: [string, string][] = [];
  if (stageDir) pairs.push([`${stageDir}/`, ''], [stageDir, '.']);
  pairs.push([`${p.root}/`, ''], [`${STUDIO_ROOT}/`, '']);
  const rt = cb.combatPaths().aiRuntime;
  if (rt) pairs.push([path.resolve(STUDIO_ROOT, rt), '<STUDIO_COMBAT_AI_RUNTIME>']);
  const fix = (s: string) => pairs.reduce((acc, [a, b]) => acc.split(a).join(b), s);
  const walk = (x: any): any => (typeof x === 'string' ? fix(x) : Array.isArray(x) ? x.map(walk) : x && typeof x === 'object' ? Object.fromEntries(Object.entries(x).map(([k, y]) => [k, walk(y)])) : x);
  return walk(v);
}

function runtimeUnavailable(p: CombatProject, name: string): Diag {
  const probe = cb.probeStudioAi();
  return { code: 'runtime_unavailable', severity: 'error', stage: 'policy', message: `studio-ai 后端不可用：${probe.reason}`, hint: String(probe.hint ?? ''), detail: probe, source: manifestAt(p, joinPointer(['preview', 'policies', name, 'kind'])) };
}

// ---------------- 静态检查（不调后端） ----------------

export function checkRuntimeStatic(p: CombatProject, name: string, pol: SaiPolicy): RuntimeCheck {
  const ds: Diag[] = [];
  if (!pol.config) {
    ds.push({
      code: 'policy_unavailable', severity: 'error', stage: 'policy',
      message: `策略 ${name} 没有 config：studio-ai 需要 config 指向项目内的 studio.combat.ai.runtime 配置（不带 config 的旧占位写法不可运行）`,
      hint: '例：{"kind":"studio-ai","config":"ai/party-warden-first/party-warden-first.runtime.json"}；范例 encounter_create {"example":"paper-party-ai"}',
      detail: cb.probeStudioAi(), source: manifestAt(p, joinPointer(['preview', 'policies', name])),
    });
    return { status: 'unavailable', diagnostics: ds };
  }
  const configRel = pol.config;
  let value: any;
  try {
    value = p.loadJson(configRel).value;
  } catch (e) {
    if (!(e instanceof ToolError)) throw e;
    const own = (e.details.diagnostics as Diag[] | undefined) ?? [];
    ds.push(...(own.length ? own : [{ code: e.code === 'file_missing' ? 'missing_file' : e.code, severity: 'error' as const, stage: 'policy', message: e.message, source: manifestAt(p, joinPointer(['preview', 'policies', name, 'config'])) }]));
    return { status: 'invalid', diagnostics: ds, config: configRel };
  }
  if (!value || typeof value !== 'object' || value.format !== RUNTIME_FORMAT || value.version !== 1) {
    ds.push({ code: 'runtime_format', severity: 'error', stage: 'policy', message: `${configRel} 不是 ${RUNTIME_FORMAT} v1（format=${JSON.stringify(value?.format)}, version=${JSON.stringify(value?.version)}）`, source: configAt(p, configRel, value && typeof value === 'object' && 'format' in value ? '/format' : '') });
    return { status: 'invalid', diagnostics: ds, config: configRel, value };
  }
  const refs = runtimeRefs(value, configRel);
  for (const r of refs) {
    if (r.error) {
      ds.push({ code: r.error.code, severity: 'error', stage: 'policy', message: r.error.message, source: configAt(p, configRel, r.pointer) });
      continue;
    }
    const top = r.rel!.split('/')[0];
    if (top === 'out' || top === '.studio-agent') {
      ds.push({ code: 'path_reserved', severity: 'error', stage: 'policy', message: `${r.raw} 指向工具产物目录（${r.rel}）；runtime 依赖只能是项目源文件`, source: configAt(p, configRel, r.pointer) });
      continue;
    }
    let ok = false;
    try {
      ok = isFile(p.resolve(r.rel!));
    } catch (e) {
      if (!(e instanceof ToolError)) throw e;
      ds.push({ code: 'path_outside_project', severity: 'error', stage: 'policy', message: `${r.raw}：${e.message}`, source: configAt(p, configRel, r.pointer) });
      continue;
    }
    if (!ok) ds.push({ code: 'missing_file', severity: 'error', stage: 'policy', message: `${r.role === 'encounter' ? 'encounter' : r.role === 'coordinator' ? '队伍协调器' : '档案'}不存在：${r.raw}（解析为项目内 ${r.rel}）`, source: configAt(p, configRel, r.pointer) });
  }
  const enc = refs.find((r) => r.role === 'encounter');
  if (!enc) {
    ds.push({ code: 'missing_encounter', severity: 'error', stage: 'policy', message: `${configRel} 没有 encounter`, source: configAt(p, configRel, '') });
  } else if (enc.rel && !ds.some((d) => d.source?.pointer === enc.pointer) && enc.rel !== p.manifest.encounter) {
    const same = p.read(enc.rel).sha256 === p.read(p.manifest.encounter).sha256;
    if (!same) {
      ds.push({
        code: 'runtime_encounter_mismatch', severity: 'error', stage: 'policy',
        message: `配置的 encounter（${enc.rel}）与清单 encounter（${p.manifest.encounter}）内容不同；变体 set 与外挂 inputs 只作用于清单 encounter，两者必须是同一份`,
        hint: `把清单 encounter 改成 "${enc.rel}"，或让配置引用清单那份`, source: configAt(p, configRel, enc.pointer),
      });
    }
  }
  return { status: ds.some((d) => d.severity === 'error') ? 'invalid' : 'ok', diagnostics: ds, config: configRel, value, refs };
}

// ---------------- 暂存（内容寻址，后端只读这份） ----------------

export function stageBundle(p: CombatProject, chk: RuntimeCheck, mat: Materialized): Bundle {
  const configRel = chk.config!;
  const enc = chk.refs!.find((r) => r.role === 'encounter')!.rel!;
  const substituted = mat.sets.length > 0 || mat.inputRanges.length > 0;
  const list = [...new Set([configRel, ...chk.refs!.map((r) => r.rel!)])].sort();
  const bytes = new Map<string, Buffer>();
  const files: Record<string, string> = {};
  for (const f of list) {
    let b: Buffer;
    if (f === enc && substituted) {
      b = readFileSync(mat.file);
      if (sha256(b) !== mat.sha256) throw new ToolError('runtime_changed_during_load', `物化 encounter ${rel(p.root, mat.file)} 与本次物化结果不一致（被并发改写？）`);
    } else {
      b = readFileSync(p.resolve(f));
      if (sha256(b) !== p.read(f).sha256) throw new ToolError('runtime_changed_during_load', `${f} 在本次调用中被改动；重新调用即可`);
    }
    bytes.set(f, b);
    files[f] = sha256(b);
  }
  const key = keyOf({ stage: 'runtime-bundle', runtime: RUNTIME_ADAPTER_VERSION, config: configRel, files });
  const dir = p.stateDir('runtime', key.slice(0, 16));
  for (const [f, b] of bytes) {
    const target = path.join(dir, f);
    let cur: Buffer | undefined;
    try {
      cur = readFileSync(target);
    } catch {
      cur = undefined;
    }
    if (!cur || sha256(cur) !== files[f]) writeAtomic(target, b);
  }
  return { key, dir, configRel, configAbs: path.join(dir, configRel), files, encounterRel: enc, substituted };
}

/** 暂存副本是否仍与记录一致（解释/whatif 复用它之前核对）。 */
function stagedIntact(p: CombatProject, rec: RunRecord): string | undefined {
  const r = rec.runtime;
  if (!r?.staged) return undefined;
  const dir = path.join(p.root, r.staged);
  for (const [f, h] of Object.entries<string>(r.files ?? {})) {
    try {
      if (sha256(readFileSync(path.join(dir, f))) !== h) return undefined;
    } catch {
      return undefined;
    }
  }
  return dir;
}

// ---------------- 后端诊断 ----------------

function backendDiag(p: CombatProject, configRel: string, stageDir: string, e: any, stage: string): Diag {
  const pth = typeof e.path === 'string' ? e.path : undefined;
  let source: Diag['source'];
  if (pth?.startsWith('$')) {
    try {
      source = configAt(p, configRel, corePathToPointer(pth));
    } catch {
      source = undefined;
    }
  }
  // 档案/协调器内部的错误：消息形如 "warden-first/mender.json: $.options[0]: …"，定位到那个文件
  const inner = /^([^\s:]+\.json): (\$[^:\s]*):/.exec(String(e.message ?? ''));
  if (inner) {
    const r = resolveRuntimeRef(configRel, inner[1]);
    if (r.rel && isFile(path.join(p.root, r.rel))) {
      try {
        const via = source ? `${configRel}#${source.pointer}` : undefined;
        source = { ...configAt(p, r.rel, corePathToPointer(inner[2])), via };
      } catch {
        /* 保留配置里的位置 */
      }
    }
  }
  return scrub({
    code: String(e.code ?? 'backend_error'),
    severity: e.severity === 'warning' ? 'warning' : e.severity === 'info' ? 'info' : 'error',
    stage, message: String(e.message ?? ''), hint: e.hint ?? undefined, path: pth,
    ...(pth && !pth.startsWith('$') && SET_RE.test(pth) ? { set: pth } : {}),
    source, tick: e.tick ?? null, actor: e.actor ?? null,
  }, p, stageDir) as Diag;
}

function setArgs(set: string[] | undefined): string[] {
  return (set ?? []).flatMap((s) => ['--set', s]);
}

function checkSet(set: string[] | undefined): Diag[] {
  return (set ?? []).filter((s) => typeof s !== 'string' || !SET_RE.test(s)).map((s) => ({
    code: 'bad_set', severity: 'error' as const, stage: 'policy', message: `set 写法不对：${JSON.stringify(s)}`,
    hint: '<actor|template>[@phase].<path>=<json>、team:<team>.<path>=<json> 或 projection.<开关>=<bool>；列表元素可按 id 取，如 mender.options.mend.weight=1.0',
  }));
}

/** StudioAi validate（按暂存内容 + set + 后端哈希缓存），并核对后端指纹里的依赖都在枚举范围内。 */
function backendValidate(p: CombatProject, b: Bundle, set: string[] | undefined, fp: cb.AiRuntimeFp, refs: RuntimeRef[]): { ok: boolean; diagnostics: Diag[]; fingerprint?: any; bindings?: any; cache: 'hit' | 'miss' } {
  const java = cb.combatToolchain().java;
  const key = keyOf({ stage: 'runtime-validate', runtime: RUNTIME_ADAPTER_VERSION, bundle: b.key, set: set ?? [], backend: fp.sha256, java: java.sha256 });
  const file = p.stateDir('validate', `runtime-${key.slice(0, 20)}.json`);
  const hit = readJsonSafe(file);
  if (hit) return { ...hit, cache: 'hit' };
  const r = cb.studioAi('validate', [b.configAbs, ...setArgs(set)], { cwd: b.dir, fp });
  if (!r.json) throw new ToolError('backend_error', `StudioAi validate 没有输出 JSON（退出码 ${r.exitCode}）：${scrub(r.stderr, p, b.dir).slice(-600)}`, 3);
  const diagnostics = [...(r.json.errors ?? []), ...(r.json.warnings ?? [])].map((e: any) => backendDiag(p, b.configRel, b.dir, e, 'runtime-validate'));
  if (r.json.ok && r.json.fingerprint?.profiles) {
    const known = new Set(refs.map((x) => path.posix.normalize(x.raw)));
    for (const k of Object.keys(r.json.fingerprint.profiles)) {
      const f = path.posix.normalize(k.replace(/^team:/, '').replace(/\+set$/, ''));
      if (!known.has(f)) diagnostics.push({ code: 'runtime_unenumerated_dep', severity: 'warning', stage: 'runtime-validate', message: `后端指纹里有本工具没有枚举到的依赖 ${k}；它不在暂存副本与缓存键里，请报告适配器`, source: configAt(p, b.configRel, '') });
    }
  }
  const res = { ok: !!r.json.ok, diagnostics, fingerprint: r.json.fingerprint, bindings: r.json.bindings };
  writeJson(file, res);
  return { ...res, cache: 'miss' };
}

/**
 * 策略检查（encounter_validate 与 sweep 共用）：静态检查 + 后端可用时的 StudioAi validate。
 * 后端不可用时降级为警告（与外部档案缺 bridge jar 时一致）；省略 config 的占位写法仍是 policy_unavailable 错误。
 */
export function checkRuntimePolicy(p: CombatProject, name: string, pol: SaiPolicy, mat: Materialized, o: { backend?: boolean; set?: string[] } = {}): RuntimeCheck & { bundle?: Bundle; fingerprint?: any; bindings?: any; fp?: cb.AiRuntimeFp } {
  const chk = checkRuntimeStatic(p, name, pol);
  const setDs = checkSet(o.set);
  if (setDs.length) return { ...chk, status: 'invalid', diagnostics: [...chk.diagnostics, ...setDs] };
  if (chk.status !== 'ok' || !o.backend || mat.diagnostics.length) return chk;
  const fp = cb.aiRuntime();
  if (!fp.available) {
    const d = runtimeUnavailable(p, name);
    return { ...chk, diagnostics: [...chk.diagnostics, { ...d, severity: 'warning', message: `${d.message}；配置只做了静态检查，未经 StudioAi validate` }], fp };
  }
  const bundle = stageBundle(p, chk, mat);
  const v = backendValidate(p, bundle, o.set, fp, chk.refs!);
  const diagnostics = [...chk.diagnostics, ...v.diagnostics];
  return { ...chk, status: diagnostics.some((d) => d.severity === 'error') ? 'invalid' : 'ok', diagnostics, bundle, fingerprint: v.fingerprint, bindings: v.bindings, fp };
}

/** 缓存键 / sweep 键里的策略描述：配置与全部依赖的内容哈希。 */
export function policyDescriptor(p: CombatProject, pol: SaiPolicy): Record<string, unknown> {
  if (!pol.config) return { kind: 'studio-ai', config: null };
  const files = p.runtimeFiles(pol.config);
  return { kind: 'studio-ai', config: pol.config, files: Object.fromEntries(files.map((f) => {
    try {
      return [f, p.read(f).sha256];
    } catch {
      return [f, null];
    }
  })) };
}

// ---------------- 账本索引 ----------------

export interface LedgerIndex {
  format: 'studio-agent.ledger-index';
  version: 1;
  file: string;
  sha256: string;
  bytes: number;
  ledgerFormat: string;
  level?: string;
  fingerprint?: unknown;
  count: number;
  /** 记录按 seq 排序；tick 不减时可按 tick 分桶跳读，否则整段扫描。 */
  monotonic: boolean;
  array: ArrayIndex;
  byActor: Record<string, number>;
  outcomes: Record<string, number>;
  rejectReasons: Record<string, number>;
  interrupts: Record<string, number>;
  diagnoses: Record<string, number>;
  constraints: Record<string, number>;
  chosen: Record<string, number>;
}

const inc = (o: Record<string, number>, k: string | undefined) => {
  if (k !== undefined) o[k] = (o[k] ?? 0) + 1;
};

export function indexLedger(dir: string, file = 'decisions.json'): LedgerIndex {
  const b = readFileSync(path.join(dir, file));
  const top = topLevel(b);
  const small = (k: string) => {
    const r = top.get(k);
    return r ? JSON.parse(b.toString('utf8', r[0], r[1])) : undefined;
  };
  const fmt = small('format');
  if (fmt !== LEDGER_FORMAT) throw new ToolError('ledger_format', `${file} 不是 ${LEDGER_FORMAT}（format=${JSON.stringify(fmt)}）`);
  const range = top.get('records');
  const li: LedgerIndex = {
    format: 'studio-agent.ledger-index', version: 1, file, sha256: sha256(b), bytes: b.length, ledgerFormat: `${fmt} v${small('version')}`, level: small('level'), fingerprint: small('fingerprint'),
    count: 0, monotonic: true, array: { file, start: 0, end: 0, count: 0, buckets: [] },
    byActor: {}, outcomes: {}, rejectReasons: {}, interrupts: {}, diagnoses: {}, constraints: {}, chosen: {},
  };
  if (!range) return li;
  const buckets: [number, number, number][] = [];
  let last = -1;
  let lastTick = -Infinity;
  let first = -1;
  for (const [a, z] of elements(b, range[0] + 1, range[1])) {
    const x = JSON.parse(b.toString('utf8', a, z));
    if (first < 0) first = a;
    const tick = Number(x.tick ?? 0);
    if (tick < lastTick) li.monotonic = false;
    lastTick = tick;
    const bk = Math.floor(tick / BUCKET);
    if (bk !== last) {
      buckets.push([bk * BUCKET, a, li.count]);
      last = bk;
    }
    inc(li.byActor, x.actor);
    inc(li.outcomes, x.outcome);
    if (x.verdict?.status === 'rejected') inc(li.rejectReasons, x.verdict.code ?? 'rejected');
    if (x.execution?.interrupt) inc(li.interrupts, x.execution.interrupt.reason ?? 'interrupt');
    if (x.diagnosis?.kind) inc(li.diagnoses, x.diagnosis.kind);
    if (x.constraint?.applied) inc(li.constraints, x.constraint.applied);
    if (x.plan?.option) inc(li.chosen, `${x.actor}:${x.plan.option}`);
    li.count++;
  }
  li.array = { file, start: range[0] + 1, end: range[1] - 1, count: li.count, buckets: li.monotonic ? buckets : first >= 0 ? [[0, first, 0]] : [] };
  writeJson(path.join(dir, 'ledger-index.json'), li);
  return li;
}

export function ledgerIndex(dir: string): LedgerIndex {
  const li = readJsonSafe(path.join(dir, 'ledger-index.json')) as LedgerIndex | undefined;
  if (li?.format === 'studio-agent.ledger-index' && li.version === 1) {
    try {
      if (sha256(readFileSync(path.join(dir, li.file))) === li.sha256) return li;
    } catch {
      /* 重建 */
    }
  }
  return indexLedger(dir);
}

/** reason 过滤：core 的拒绝码、结局、诊断、打断原因、宿主改写、计划选项/标签/技能。 */
export function ledgerMatches(x: any, reason: string): boolean {
  const vals = [x.verdict?.code, x.verdict?.status, x.outcome, x.diagnosis?.kind, x.diagnosis?.targetGone, x.execution?.interrupt?.reason, x.constraint?.kind, x.constraint?.applied, x.plan?.option, x.plan?.label, x.submitted?.ability, x.claimsReleased?.reason, x.forcedFocus ? 'forced_focus' : undefined];
  return vals.some((v) => typeof v === 'string' && (v === reason || v.split(':').includes(reason)));
}

/** 紧凑形状：计划与执行分开，结局取后端原值（不把计划当成功）。full:true 返回原记录。 */
export function compactLedger(x: any): Record<string, unknown> {
  const r = (n: unknown) => (typeof n === 'number' ? Math.round(n * 1000) / 1000 : n);
  const e = x.effects;
  return {
    id: x.id, tick: x.tick, actor: x.actor, perceivedTick: x.perceivedTick, duty: x.duty, phase: x.phase, policy: x.policy,
    plan: x.plan ? { label: x.plan.label, intent: x.plan.intent, score: r(x.plan.score), claims: x.plan.claims, perceivedTarget: x.plan.perceivedTarget ? { id: x.plan.perceivedTarget.id, alive: x.plan.perceivedTarget.alive, hpRatio: x.plan.perceivedTarget.hpRatio, seenTick: x.plan.perceivedTarget.seenTick } : undefined } : undefined,
    forcedFocus: x.forcedFocus, constraint: x.constraint, submitted: x.submitted,
    verdict: x.verdict, execution: x.execution,
    effects: e && (e.hits || e.heals || e.shields || e.statuses || e.summons || e.cancelled) ? { hits: e.hits, damage: r(e.damage), heals: e.heals, healing: r(e.healing), shields: e.shields, statuses: e.statuses, summons: e.summons, late: e.late, cancelled: e.cancelled, links: e.links } : undefined,
    claimsReleased: x.claimsReleased, diagnosis: x.diagnosis, outcome: x.outcome,
  };
}

export function ledgerAvailable(li: LedgerIndex): Record<string, unknown> {
  return { outcomes: li.outcomes, rejectReasons: li.rejectReasons, interrupts: li.interrupts, diagnoses: li.diagnoses, constraints: li.constraints, ledger: li.ledgerFormat, level: li.level };
}

/** explain --ledger：后端读该局账本原文（给出 config 时核对指纹），只保留与本页结果同 id 的记录。 */
export function explainLedger(p: CombatProject, rec: RunRecord, dir: string, items: any[], maxItems: number): Record<string, unknown> {
  const n = Math.min(items.length, maxItems);
  if (!n) return { records: [], note: '本页没有决策' };
  const fp = cb.aiRuntime();
  if (!fp.available) return { available: false, reason: fp.reason, hint: fp.hint, note: '账本仍可按上面的 items 阅读；解释需要 studio-ai 后端' };
  const page = items.slice(0, n);
  const ticks = page.map((x) => Number(x.tick));
  const actors = [...new Set(page.map((x) => String(x.actor)))];
  const staged = stagedIntact(p, rec);
  const args = ['--ledger', path.join(dir, 'decisions.json'), ...(staged ? ['--config', path.join(staged, rec.runtime!.config)] : []), '--actor', actors.join(','), '--from', String(Math.min(...ticks)), '--to', String(Math.max(...ticks)), '--limit', '500'];
  const r = cb.studioAi('explain', args, { cwd: staged ?? dir, fp });
  if (!r.json?.ok) return scrub({ ok: false, exitCode: r.exitCode, errors: r.json?.errors ?? [{ code: 'backend_error', message: r.stderr.slice(-800) }] }, p, staged);
  const ids = new Set(page.map((x) => x.id));
  const records = (r.json.records ?? []).filter((x: any) => ids.has(x.id)).map((x: any) => {
    const { traces: _t, ...rest } = x;
    return rest;
  });
  return scrub({
    ok: true, backend: 'StudioAi explain --ledger（读该局 decisions.json 原文，不重跑）', fingerprintChecked: !!staged,
    fingerprintNote: staged ? '给了暂存配置，后端核对了账本指纹' : '暂存配置缺失或已变，未核对指纹（账本本身未变）',
    fingerprint: r.json.fingerprint?.combined, legend: r.json.legend, records, returned: records.length,
  }, p, staged);
}

// ---------------- 单局 ----------------

function verify(dir: string, rec: RunRecord): boolean {
  for (const a of Object.values<any>(rec.artifacts)) {
    if (!a?.file || !a.sha256) continue;
    try {
      if (sha256(readFileSync(path.join(dir, a.file))) !== a.sha256) return false;
    } catch {
      return false;
    }
  }
  return true;
}

function runtimeArgvView(fp: cb.AiRuntimeFp): string[] {
  const cp = fp.source === 'env' ? '<STUDIO_COMBAT_AI_RUNTIME>' : rel(STUDIO_ROOT, fp.path);
  return ['java', '-cp', cp, cb.STUDIO_AI_MAIN];
}

export function runStudioAi(p: CombatProject, variant: string, policyName: string, pol: SaiPolicy, seed: number, set: string[] | undefined, mat: Materialized, runsDir: string): RunOut {
  const chk = checkRuntimeStatic(p, policyName, pol);
  if (chk.status === 'unavailable') return { cache: 'miss', diagnostics: chk.diagnostics, status: 'unavailable' };
  const setDs = checkSet(set);
  if (chk.status === 'invalid' || setDs.length) return { cache: 'miss', diagnostics: [...chk.diagnostics, ...setDs], status: 'invalid' };
  const fp = cb.aiRuntime();
  if (!fp.available) return { cache: 'miss', diagnostics: [runtimeUnavailable(p, policyName)], status: 'unavailable' };
  const tc = cb.combatToolchain();
  const bundle = stageBundle(p, chk, mat);
  const v = backendValidate(p, bundle, set, fp, chk.refs!);
  if (!v.ok) return { cache: 'miss', diagnostics: v.diagnostics, status: 'invalid' };
  const key = keyOf({
    stage: 'encounter-run', adapter: cb.COMBAT_ADAPTER_VERSION, runtime: RUNTIME_ADAPTER_VERSION, config: bundle.configRel, files: bundle.files,
    seed, set: set ?? [], record: 'full', backend: fp.sha256, java: tc.java.sha256,
  });
  const runId = `${variant}.${policyName}.s${seed}@${key.slice(0, 10)}`;
  const finalDir = path.join(runsDir, runId);
  let cache: RunOut['cache'] = 'miss';
  const existing = readJsonSafe(path.join(finalDir, 'run.json')) as RunRecord | undefined;
  if (existing) {
    if (verify(finalDir, existing)) return { record: existing, cache: 'hit', diagnostics: [], status: 'simulated', dir: finalDir };
    renameSync(finalDir, `${finalDir}.damaged-${Date.now()}`);
    cache = 'damaged-rerun';
  }
  const tmp = `${finalDir}.tmp-${process.pid}-${Date.now()}`;
  ensureDir(tmp);
  const argv = ['run', bundle.configAbs, '--seed', String(seed), '--record', 'full', '--out', tmp, ...setArgs(set)];
  const r = cb.studioAi(argv[0], argv.slice(1), { cwd: bundle.dir, fp });
  const replay = path.join(tmp, 'replay.json');
  const ledger = path.join(tmp, 'decisions.json');
  if (!r.ok || !isFile(replay) || !isFile(ledger)) {
    const failedDir = `${finalDir}.failed-${Date.now()}`;
    renameSync(tmp, failedDir);
    const ds: Diag[] = r.json?.errors?.length
      ? r.json.errors.map((e: any) => backendDiag(p, bundle.configRel, bundle.dir, e, 'simulate'))
      : [{ code: 'backend_error', severity: 'error', stage: 'simulate', message: `StudioAi run 退出码 ${r.exitCode}${!isFile(replay) && r.ok ? '（没有写出 replay.json）' : ''}`, stderr: scrub(r.stderr, p, bundle.dir).slice(-2000), evidenceDir: rel(p.root, failedDir) }];
    return { cache, diagnostics: ds, status: r.json?.errors?.length && r.exitCode === 1 ? 'invalid' : 'error' };
  }
  const idx = buildIndex(tmp, replay) as ReplayIndex & { decisions?: any };
  const li = indexLedger(tmp);
  idx.decisions = {
    file: li.file, sha256: li.sha256, bytes: li.bytes, count: li.count, byActor: li.byActor, chosen: li.chosen, rejectReasons: li.rejectReasons,
    failures: { ...Object.fromEntries(Object.entries(li.outcomes).filter(([k]) => !['landed', 'moved', 'held', 'accepted'].includes(k)).map(([k, n]) => [`outcome:${k}`, n])), ...Object.fromEntries(Object.entries(li.diagnoses).map(([k, n]) => [`diagnosis:${k}`, n])) },
    format: li.ledgerFormat, outcomes: li.outcomes, interrupts: li.interrupts, diagnoses: li.diagnoses, constraints: li.constraints,
  };
  writeJson(path.join(tmp, 'index.json'), idx);
  const o = r.json.outcome ?? {};
  const warnings: Diag[] = (r.json.warnings ?? []).map((e: any) => backendDiag(p, bundle.configRel, bundle.dir, e, 'simulate'));
  const replayDigest = (idx.summary as any)?.digest;
  if (replayDigest !== undefined && replayDigest !== o.digest) warnings.push({ code: 'digest_mismatch', severity: 'error', stage: 'simulate', message: `StudioAi 报告的 digest ${o.digest} 与 replay.json 的 ${replayDigest} 不一致` });
  if (li.fingerprint && (li.fingerprint as any).combined !== r.json.fingerprint?.combined) warnings.push({ code: 'fingerprint_mismatch', severity: 'error', stage: 'simulate', message: '账本指纹与本次运行指纹不一致' });
  const summaryFile = path.join(tmp, 'summary.json');
  const record: RunRecord = {
    runId, key, variant, policy: policyName, policyKind: 'studio-ai', seed,
    createdAt: new Date().toISOString(),
    materialized: { file: rel(p.root, mat.file), sha256: mat.sha256 },
    sources: p.sourcesSha(),
    revision: p.revisionCount(),
    versions: { adapter: cb.COMBAT_ADAPTER_VERSION, runtimeAdapter: RUNTIME_ADAPTER_VERSION, java: tc.java.version, aiRuntime: fp.sha256?.slice(0, 16), aiRuntimeSource: fp.source, fingerprint: r.json.fingerprint?.combined },
    outcome: { winner: o.winner, reason: o.reason, durationTicks: o.durationTicks, durationSeconds: o.durationSeconds, seed: o.seed ?? seed, digest: o.digest, phases: o.phases, stats: o.stats, rejectionCount: o.rejectionCount, rejectionSample: (o.rejections ?? []).slice(0, 10), ai: r.json.ai?.total },
    perf: { wallMs: r.ms, backendMs: r.json.ms, ticksPerSecondWall: o.durationTicks && r.ms ? Math.round((o.durationTicks / r.ms) * 1000) : undefined, replayBytes: idx.replay.bytes, ledgerBytes: li.bytes, note: '墙钟时间包含 JVM 启动，只作参考，不进入 digest 与缓存键' },
    reproduce: {
      cwd: `<project>/${rel(p.root, bundle.dir)}`,
      argv: [...runtimeArgvView(fp), 'run', bundle.configRel, '--seed', String(seed), '--record', 'full', '--out', '<runDir>', ...setArgs(set)],
      runtime: { source: fp.source, sha256: fp.sha256 },
      equivalentFromSources: bundle.substituted ? undefined : [...runtimeArgvView(fp), 'run', `<project>/${bundle.configRel}`, '--seed', String(seed), '--record', 'none', ...setArgs(set)],
      paper: bundle.substituted || set?.length ? undefined : `与 Paper 插件 ai:<名> 同一份配置字节：插件导出 <局>.<场景>.s${seed}.ai/ 后，java -cp <插件 jar> ${cb.STUDIO_AI_MAIN} run <局>.<场景>.s${seed}.ai/${path.posix.basename(bundle.configRel)} --seed ${seed} --record none 的 outcome.digest 应为 ${o.digest}`,
      note: '暂存目录是配置与依赖的逐字节副本（按内容哈希命名），后端只读这份；变体改动 encounter 时其中的 encounter 换成物化后的那份',
    },
    artifacts: {
      replay: { file: 'replay.json', sha256: idx.replay.sha256, bytes: idx.replay.bytes, format: `${idx.replay.format} v${idx.replay.version}` },
      ledger: { file: 'decisions.json', sha256: li.sha256, bytes: li.bytes, format: li.ledgerFormat, level: li.level },
      summary: isFile(summaryFile) ? { file: 'summary.json', sha256: sha256(readFileSync(summaryFile)) } : undefined,
      index: { file: 'index.json' },
      ledgerIndex: { file: 'ledger-index.json' },
    },
    warnings,
    runtime: scrub({
      config: bundle.configRel, staged: rel(p.root, bundle.dir), bundle: bundle.key.slice(0, 16), files: bundle.files,
      encounter: { file: bundle.encounterRel, substituted: bundle.substituted, note: bundle.substituted ? `变体 ${variant} 改了 encounter（set/inputs），暂存目录里的 encounter 换成了物化后的那份，所以指纹与 Paper 用的原配置不同` : '暂存 encounter 与项目文件逐字节相同' },
      set: set ?? [], fingerprint: r.json.fingerprint, bindings: compactBindings(r.json.bindings),
      backend: { source: fp.source, kind: fp.kind, sha256: fp.sha256, stale: fp.stale, commands: fp.commands },
      ai: r.json.ai?.total, notable: (r.json.notable ?? []).slice(0, 10),
    }, p, bundle.dir),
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

function compactBindings(b: any): Record<string, unknown> | undefined {
  if (!b) return undefined;
  const one = (x: any) => {
    const ph = x?.phases ?? {};
    const keys = Object.keys(ph);
    return keys.length === 1 && keys[0] === '*' ? ph['*'] : ph;
  };
  return {
    actors: Object.fromEntries(Object.entries<any>(b.actors ?? {}).map(([k, x]) => [k, one(x)])),
    templates: Object.fromEntries(Object.entries<any>(b.templates ?? {}).map(([k, x]) => [k, one(x)])),
    teams: b.teams, defaultPolicy: b.defaultPolicy, projection: b.projection?.preset ?? b.projection,
  };
}

/** run 结果里的 runtime 段（encounter_simulate / encounter_replay 共用）。 */
export function runtimeView(rec: RunRecord): Record<string, unknown> | undefined {
  const r = rec.runtime;
  if (!r) return undefined;
  return {
    config: r.config, set: r.set?.length ? r.set : undefined, fingerprint: r.fingerprint?.combined, fingerprintFiles: r.fingerprint?.profiles,
    encounter: r.encounter, bindings: r.bindings, ai: r.ai, notable: (r.notable ?? []).slice(0, 5),
    backend: { source: r.backend?.source, kind: r.backend?.kind, sha256: r.backend?.sha256?.slice(0, 16), stale: r.backend?.stale },
    ledger: rec.artifacts.ledger ? { file: rec.artifacts.ledger.file, format: rec.artifacts.ledger.format, bytes: rec.artifacts.ledger.bytes } : undefined,
    staged: r.staged,
    settlement: 'core Simulation 唯一结算（StudioAi run）；不使用 ArenaSim',
  };
}

// ---------------- 批测 ----------------

export function sweepStudioAi(
  p: CombatProject, variant: string, policyName: string, pol: SaiPolicy, seeds: number[],
  o: { expect?: string; threads: number; set?: string[]; baseline?: 'core' | 'none' }, mat: Materialized, outDir: string,
): { rec?: any; cache?: 'hit' | 'miss'; diagnostics?: Diag[]; status?: string } {
  const chk = checkRuntimeStatic(p, policyName, pol);
  if (chk.status === 'unavailable') return { diagnostics: chk.diagnostics, status: 'unavailable' };
  const setDs = checkSet(o.set);
  if (chk.status === 'invalid' || setDs.length) return { diagnostics: [...chk.diagnostics, ...setDs], status: 'invalid' };
  const fp = cb.aiRuntime();
  if (!fp.available) return { diagnostics: [runtimeUnavailable(p, policyName)], status: 'unavailable' };
  const tc = cb.combatToolchain();
  const bundle = stageBundle(p, chk, mat);
  const v = backendValidate(p, bundle, o.set, fp, chk.refs!);
  if (!v.ok) return { diagnostics: v.diagnostics, status: 'invalid' };
  const baseline = o.baseline ?? 'core';
  const key = keyOf({ stage: 'encounter-sweep', runtime: RUNTIME_ADAPTER_VERSION, config: bundle.configRel, files: bundle.files, seeds, expect: o.expect ?? null, set: o.set ?? [], baseline, backend: fp.sha256, java: tc.java.sha256 });
  const sweepId = `${variant}.${policyName}@${key.slice(0, 10)}`;
  const file = path.join(outDir, sweepId, 'sweep.json');
  const hit = readJsonSafe(file);
  if (hit) return { rec: hit, cache: 'hit' };
  const argv = ['sweep', bundle.configAbs, '--seeds', seeds.join(','), '--threads', String(o.threads), '--per-seed', '--baseline', baseline, ...(o.expect ? ['--expect', o.expect] : []), ...setArgs(o.set)];
  const r = cb.studioAi(argv[0], argv.slice(1), { cwd: bundle.dir, fp, timeoutMs: 30 * 60 * 1000 });
  if (!r.json?.ok || !Array.isArray(r.json.perSeed)) {
    const ds: Diag[] = r.json?.errors?.length ? r.json.errors.map((e: any) => backendDiag(p, bundle.configRel, bundle.dir, e, 'sweep')) : [{ code: 'backend_error', severity: 'error', stage: 'sweep', message: `StudioAi sweep 退出码 ${r.exitCode}`, stderr: scrub(r.stderr, p, bundle.dir).slice(-1500) }];
    return { diagnostics: ds, status: r.exitCode === 1 ? 'invalid' : 'error' };
  }
  const j = r.json;
  const per = j.perSeed.map((x: any) => ({ seed: x.seed, winner: x.winner, reason: x.reason, durationTicks: x.durationTicks, digest: x.digest, failed: !!x.failed, decisions: x.decisions, rejected: x.rejected, staleTargetRejections: x.staleTargetRejections, core: x.core }));
  const rec = {
    sweepId, key, variant, policy: policyName, policyKind: 'studio-ai', seeds, threads: j.threads ?? o.threads, set: o.set ?? [],
    createdAt: new Date().toISOString(), materialized: { file: rel(p.root, mat.file), sha256: mat.sha256 },
    versions: { adapter: cb.COMBAT_ADAPTER_VERSION, runtimeAdapter: RUNTIME_ADAPTER_VERSION, java: tc.java.version, aiRuntime: fp.sha256?.slice(0, 16), aiRuntimeSource: fp.source, fingerprint: j.fingerprint?.combined },
    sources: p.sourcesSha().sha256, revision: p.revisionCount(), wallMs: r.ms,
    reproduce: { cwd: `<project>/${rel(p.root, bundle.dir)}`, argv: [...runtimeArgvView(fp), 'sweep', bundle.configRel, ...argv.slice(2)] },
    result: {
      runs: j.runs ?? per.length, winners: j.ai?.winners, winRate: j.ai?.winRate, reasons: j.ai?.reasons, durationTicks: j.ai?.durationTicks,
      cost: { ...j.cost, note: 'StudioAi 原生批测：每个种子全新运行时、记录级别 none；耗时与内存不进 aggregateDigest' },
      expect: j.expect ?? o.expect ?? null, failures: j.failures, failedSeeds: per.filter((x: any) => x.failed).map((x: any) => x.seed),
      aggregateDigest: j.ai?.aggregateDigest, aggregateNote: 'aggregateDigest 是 StudioAi sweep 的链式哈希（与线程数无关）',
      perSeed: per,
    },
    runtime: scrub({
      config: bundle.configRel, set: o.set ?? [], fingerprint: j.fingerprint?.combined, substituted: bundle.substituted,
      ai: { decisions: j.ai?.decisions, decisionOutcomes: j.ai?.decisionOutcomes, rejectedByCode: j.ai?.rejectedByCode, interruptedByReason: j.ai?.interruptedByReason, staleTargetRejections: j.ai?.staleTargetRejections, forcedTargetConstraints: j.ai?.forcedTargetConstraints, claimsReleased: j.ai?.claimsReleased, lateEffects: j.ai?.lateEffects, frameFallbacks: j.ai?.frameFallbacks },
      baseline: baseline === 'core' ? { ...j.core, note: '同种子全部 core 内置策略的对照（StudioAi --baseline core）' } : null,
      paired: j.paired,
      backend: { source: fp.source, sha256: fp.sha256?.slice(0, 16), stale: fp.stale },
    }, p, bundle.dir),
    warnings: (j.warnings ?? []).map((e: any) => backendDiag(p, bundle.configRel, bundle.dir, e, 'sweep')),
  };
  writeJson(file, rec);
  return { rec, cache: 'miss' };
}

// ---------------- whatif（差异的 AI 层解释） ----------------

export interface WhatifOpts { mode?: 'rerun' | 'observation'; actor?: string; tick?: number; max?: number }

/**
 * 两局都是 studio-ai、同种子时，用 StudioAi whatif 回答「从哪开始不一样、为什么」：a 为基线，
 * b 与 a 同策略同变体时用 b 的 set（--set），否则用 b 的暂存配置（--against）。两边都由 core 逐 tick 结算。
 * 结果里的分歧、原因与 notes 原样保留；rerun 模式另核对两边 digest 与这两局一致。
 */
export function whatifFor(p: CombatProject, A: RunRecord, B: RunRecord, o: WhatifOpts = {}): Record<string, unknown> {
  const skip = (reason: string) => ({ ran: false, reason });
  if (A.policyKind !== 'studio-ai' || B.policyKind !== 'studio-ai') return skip('whatif 只用于两边都是 studio-ai 策略的局');
  if (A.seed !== B.seed) return skip(`两局种子不同（${A.seed} / ${B.seed}）；whatif 比较同一种子`);
  if (A.runtime?.set?.length) return skip('whatif 以 a 为基线：a 不能带 set（把不带 set 的那一局放在 a）');
  const sameCfg = A.policy === B.policy && A.variant === B.variant;
  if (sameCfg && !B.runtime?.set?.length) return skip('两边配置与 set 都相同');
  if (!sameCfg && B.runtime?.set?.length) return skip('b 换了策略或变体又带 set：StudioAi whatif 的 --against 与 --set 不能同时用');
  const aDir = stagedIntact(p, A);
  const bDir = sameCfg ? aDir : stagedIntact(p, B);
  if (!aDir || !bDir) return skip('暂存配置缺失或已被改动；重新 encounter_simulate 这两局后再比');
  const fp = cb.aiRuntime();
  if (!fp.available) return { ran: false, reason: fp.reason, hint: fp.hint };
  const mode = o.mode ?? 'rerun';
  if (mode === 'observation' && (!o.actor || o.tick === undefined)) return skip('observation 模式需要 actor 与 tick');
  const max = Math.max(1, Math.min(o.max ?? 6, 20));
  const ab = sameCfg ? setArgs(B.runtime!.set) : ['--against', path.join(bDir, B.runtime!.config)];
  const extra = mode === 'observation' ? ['--mode', 'observation', '--actor', o.actor!, '--tick', String(o.tick)] : ['--mode', 'rerun'];
  const key = keyOf({ stage: 'encounter-whatif', runtime: RUNTIME_ADAPTER_VERSION, a: A.key, b: B.key, mode, actor: o.actor ?? null, tick: o.tick ?? null, max, backend: fp.sha256 });
  const file = p.outDir('whatif', `${key.slice(0, 16)}.json`);
  let j = readJsonSafe(file);
  const cache = j ? 'hit' : 'miss';
  let ms = 0;
  if (!j) {
    const r = cb.studioAi('whatif', [path.join(aDir, A.runtime!.config), '--seed', String(A.seed), ...ab, ...extra, '--max', String(max)], { cwd: aDir, fp });
    ms = r.ms;
    if (!r.json) return scrub({ ran: true, ok: false, errors: [{ code: 'backend_error', message: `StudioAi whatif 退出码 ${r.exitCode}`, stderr: r.stderr.slice(-1200) }] }, p, aDir);
    j = scrub(r.json, p, aDir);
    if (bDir !== aDir) j = scrub(j, p, bDir);
    writeJson(file, j);
  }
  if (!j.ok) return { ran: true, ok: false, cache, errors: j.errors, warnings: j.warnings };
  const consistent = mode === 'rerun' ? { a: j.outcomeA?.digest === A.outcome.digest, b: j.outcomeB?.digest === B.outcome.digest, note: 'whatif 里两边的 digest 与这两局记录的 digest 一致，说明解释的是同一场结算' } : undefined;
  const trimEvents = (fe: any) => fe && { ...fe, eventsOnlyInA: (fe.eventsOnlyInA ?? []).slice(0, max), eventsOnlyInB: (fe.eventsOnlyInB ?? []).slice(0, max), causes: (fe.causes ?? []).slice(0, max) };
  return {
    ran: true, ok: true, cache, mode: j.mode, backend: 'StudioAi whatif（两份配置同种子，core 逐 tick 同步结算；不用 ArenaSim）',
    against: sameCfg ? { set: B.runtime!.set } : { config: B.runtime!.config, policy: B.policy, variant: B.variant },
    identical: j.identical, outcomeA: j.outcomeA, outcomeB: j.outcomeB, consistentWithRuns: consistent,
    firstDecisionDivergence: j.firstDecisionDivergence, firstEventDivergence: trimEvents(j.firstEventDivergence), firstStateDivergenceTick: j.firstStateDivergenceTick,
    decision: j.decision, tick: j.tick, perceivedTick: j.perceivedTick, phase: j.phase, baseline: j.baseline, variant: j.variant, changed: j.changed, notes: j.notes,
    variantFingerprint: j.variantConfig?.fingerprint?.combined, modes: j.modes,
    file: rel(p.root, file), perf: { ms },
  };
}

// ---------------- 自描述 ----------------

export const RUNTIME_UNSUPPORTED = [
  { feature: 'studio-ai 策略的 checkpointEvery / noExplain', reason: 'StudioAi run 没有这两个选项（检查点与决策账本由它自己决定）' },
  { feature: 'studio-ai 的 Paper 外部玩家输入 / 截断局', reason: 'StudioAi run 没有外部输入通道与截断模式；这类 Paper 局只能用插件 jar 的 Rerun 离线复演（docs/paper-ai.md）' },
  { feature: 'studio-ai whatif 的 a 带 set、或 b 同时换配置又带 set', reason: 'StudioAi whatif 以 a 的配置为基线，--against 与 --set 互斥；encounter_diff 如实报 whatif.ran=false 与原因' },
];

export function policyCapability(): Record<string, unknown> {
  const probe = cb.probeStudioAi();
  return {
    available: probe.available, reason: probe.available ? undefined : probe.reason, hint: probe.available ? undefined : probe.hint,
    backend: 'StudioAi validate / run / sweep / explain --ledger / whatif（java -cp <含 StudioAi 的 jar 或 classes> 固定 argv；不执行 studio-ai 启动脚本、不构建）',
    identity: { source: probe.source, kind: probe.kind, path: probe.path, sha256: probe.sha256, stale: probe.stale, commands: probe.commands },
    config: 'policies.<名>.config → 项目内 studio.combat.ai.runtime v1（与 Paper 插件 ai:<名> 同一种文件，可原样互换）',
    drives: '按配置绑定任意角色、Boss 各阶段（phases）与召唤模板（templates，召唤物生成当 tick 起由档案决策）；未绑定的交给 core（defaultPolicy:"core"）',
    tools: {
      encounter_validate: '静态依赖检查（项目内、无绝对路径、encounter 与清单一致）+ StudioAi validate，错误定位到 配置文件:行:列',
      encounter_simulate: 'run --record full：studio.replay（导演/查询共用）+ studio.combat.ai.ledger 账本；可选 set',
      encounter_sweep: '原生 sweep --per-seed（并行、轻量），带同种子 core 对照与配对统计；失败种子可经 encounter_replay 取回',
      encounter_query: 'source=decisions 读真实账本（计划/提交/core 判定/执行/效果/结局分开）；reason 过滤拒绝码等；explain:true 走 explain --ledger',
      encounter_diff: 'core diff 两份回放 + whatif（同种子、AI 层首个决策分歧与结算分歧的原因）',
      encounter_direct: '同一份 studio.replay 交给导演；换镜头不重算战斗',
    },
    caching: '配置与全部依赖逐字节暂存（内容寻址）；run/sweep/validate/whatif 的键 = 暂存文件哈希 + 种子/种子集 + set + 后端实际 sha256 + java 版本 + 适配器版本',
  };
}

export function runtimeTopic(): Record<string, unknown> {
  return {
    policy: { kind: 'studio-ai', config: '<项目内 *.runtime.json>', note: '可选' },
    configFormat: `${RUNTIME_FORMAT} v1（权威说明 docs/ai-runtime.md「运行时配置」，Paper 用法 docs/paper-ai.md）`,
    configKeys: {
      encounter: '{path,id} 或路径；必须与清单 encounter 是同一份（变体 set/inputs 作用于它，暂存时替换）',
      seed: '默认种子（encounter_simulate 的 seed 优先）',
      defaultPolicy: '"core" 或省略；省略时每个能决策的角色/模板都必须绑定',
      teams: '<team>.coordinator（路径或内联对象）、infoDelayTicks 0..200',
      actors: '<actor>.profile | .policy:"ai"|"core" | .phases{<阶段>|"*": 档案|"core"} | .forcedTarget obey|ignore | .allowRoleMismatch',
      templates: '<召唤模板> 同 actors（core 生成的实例 id 为 owner.template.N）',
      projection: '"legacy"（缺省）| "core-v2" | {preset, bodyRadius, summonOwner, statuses, skillShape}',
    },
    paths: '配置里的路径相对配置所在目录；绝对路径（absolute_path）、越出项目（path_outside_project）、指向 out/ 或 .studio-agent/（path_reserved）都在调用后端前拒绝',
    set: '<actor|template>[@phase].<path>=<json>、team:<team>.<path>=<json>、projection.<开关>=<bool>；列表元素可按 id（mender.options.mend.weight=1.0）或下标取。encounter_simulate / encounter_sweep 的 set、encounter_diff 的 a/b.set',
    ledger: {
      format: `${LEDGER_FORMAT} v1（每局 decisions.json，按 seq 排序）`,
      fields: 'id(actor@tick#n) perceivedTick plan{option,target,label,intent,score,claims,perceivedTarget} forcedFocus constraint submitted verdict{status,code,message} execution{castTick,releaseTick,interrupt} effects claimsReleased diagnosis outcome',
      outcomes: 'rejected | interrupted | landed | released_no_effect | released_cancelled | in_progress | unfinished | moved | held | accepted | pending',
      query: 'encounter_query source=decisions：actor、from/to、types=结局数组（如 ["rejected","interrupted"]）、reason 匹配 core 拒绝码（invalid_target、out_of_range…）、结局、diagnosis（stale_perception…）、打断原因、constraint.applied、plan.option/label、技能 id',
    },
    whatif: 'encounter_diff：a、b 都是 studio-ai 且同种子时自动跑（whatif:false 关闭；{mode:"observation",actor,tick} 冻结观察只比打分）。a 为基线；b 同策略同变体时用 b.set，否则 --against b 的暂存配置',
    errors: {
      policy_unavailable: '没有 config 的占位写法', runtime_unavailable: '后端缺失、不含 StudioAi 或命令不全（detail 是探测结果）', runtime_format: '不是 runtime v1',
      missing_file: '配置引用的文件不存在', absolute_path: '配置里写了绝对路径', path_outside_project: '依赖越出项目', path_reserved: '依赖指向工具产物目录',
      runtime_encounter_mismatch: '配置 encounter 与清单 encounter 不是同一份', bad_set: 'set 写法不对', runtime_changed_during_load: '读取期间文件被改',
      backend: 'StudioAi validate/run 的错误码原样保留（unknown_actor、unbound_phase、profile_schema、bad_override…），$.路径映射到配置文件行列',
    },
    unsupported: RUNTIME_UNSUPPORTED,
  };
}

