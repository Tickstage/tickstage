/**
 * 自主迭代：目标 + 受约束参数表 → 出真实帧 → 量化评价 → 定向修改 → 复评 → 保留最佳、可回退 → 交给 render/select/export。
 *
 * - 候选只在内存里覆盖参数后合成场景，不改源文件；只有 apply 才把选中候选写回参数所在的源文件（最小文本替换），回退基线时逐字节还原。
 * - 运行目录 out/iterations/<runId>/：events.jsonl（追加，权威）、run.json（快照）、control.json（暂停/取消请求）、lock、c<NNN>/（联系表与明细）。
 * - 事件与快照只写项目内相对路径；不记录模型推理（只收调用方给出的简短公开理由）、凭据或本机绝对路径。
 * - handler 是同步的：一次调用内不会响应别的请求。auto 每步之间读 control.json，暂停/取消由另一个进程（或下一次调用）写入。
 */
import { appendFileSync, closeSync, copyFileSync, existsSync, openSync, readFileSync, readdirSync, renameSync, rmSync, truncateSync, unlinkSync, writeSync } from 'node:fs';
import path from 'node:path';
import * as be from './backend.ts';
import type { Diagnostic } from './diagnose.ts';
import * as eng from './engine.ts';
import { combineVariants, contactSheet, evaluate as score, maskImage, measureTick, penaltyOf, PRESETS, METRICS } from './iterate-metrics.ts';
import type { Objective, TickMetrics, Violation } from './iterate-metrics.ts';
import { parseWithPositions, splitPointer } from './jsonpos.ts';
import { readPng, writePng } from './png.ts';
import { MANIFEST, Project, compileData, resolveIdPointer, serializeScene, shotCamera } from './project.ts';
import { EXIT, ToolError, ensureDir, fileSha256, fmtTick, isDir, isFile, keyOf, sha256, stableStringify, tryReadJson, writeAtomic, writeJson } from './util.ts';

export const EVENT_SCHEMA = 'studio-agent.iteration.event';
export const RUN_SCHEMA = 'studio-agent.iteration.run';
export const SCHEMA_VERSION = 1;
export const DEFAULT_TICKS = ['15%', '35%', '55%', '75%', '92%'];
const REASON_MAX = 400;

export interface ParamDef { name: string; pointer: string; min: number; max: number; step?: number; minStep?: number; integer?: boolean; note?: string }
export interface GoalInput {
  description?: string;
  variant?: string;
  /** 多变体采样：每个候选在这些变体 × ticks 上都出帧度量（第一个或 variant 为主变体：写回与仿真摘要以它为准） */
  variants?: string[];
  shot?: string;
  output?: string;
  ticks?: (string | number)[];
  preset?: string;
  objectives?: Objective[];
  params: ParamDef[];
  budget?: { maxEvaluations?: number; patience?: number; minImprovement?: number };
}

export interface ParamInfo extends Required<Pick<ParamDef, 'name' | 'pointer' | 'min' | 'max' | 'step' | 'minStep'>> {
  integer: boolean;
  note?: string;
  initial: number;
  source: { file: string; pointer: string; line?: number };
}

export interface Goal {
  description: string;
  variant: string;
  /** 采样变体（含主变体 variant，排第一）；旧运行没有此字段，等同 [variant] */
  variants?: string[];
  shot: string;
  output: string;
  ticks: (string | number)[];
  objectives: Objective[];
  objectivesSource: string;
  params: ParamInfo[];
  budget: { maxEvaluations: number; patience: number; minImprovement: number };
}

export type Actor = 'baseline' | 'optimizer' | 'external-model' | 'human';

export interface Candidate {
  id: string;
  step: number;
  epoch: number;
  parent?: string;
  actor: Actor;
  kind: 'baseline' | 'probe' | 'move' | 'manual' | 'rebase' | 'resample';
  params: Record<string, number>;
  /** 得分所属的采样集 id：不同采样集的得分不可比较 */
  sampling?: string;
  status: 'evaluated' | 'failed';
  decision: 'baseline' | 'accepted' | 'rejected' | 'rebased';
  decisionReason: string;
  reason?: string;
  score?: number;
  metrics?: Record<string, number>;
  violations?: Violation[];
  sheet?: string;
  error?: { code: string; message: string };
}

export type RunStatus = 'ready' | 'paused' | 'cancelled' | 'conflict' | 'finished';

export interface RunState {
  schema: string;
  schemaVersion: number;
  runId: string;
  createdAt: string;
  project: { id: string };
  status: RunStatus;
  terminal?: { reason: string; seq: number; detail: string };
  goal: Goal;
  seq: number;
  step: number;
  evaluations: number;
  epoch: number;
  baseline: string;
  best: string;
  sources: Record<string, string>;
  originals: Record<string, { sha256: string; stored: string }>;
  written: Record<string, string>;
  applied?: { candidate: string; versionId?: string; seq: number };
  opt: { step: Record<string, number>; sens: Record<string, Record<string, number>>; tried: string[]; noImprove: number };
  inFlight?: { step: number; candidate: string };
  candidates: Candidate[];
  /** 当前采样集（候选得分只在同一采样集内比较）；history 是之前用过的采样集 */
  sampling?: Sampling;
  samplingHistory?: (Sampling & { until: number })[];
  /** 逐 tick 复核记录摘要（明细在 reviews/<id>/review.json） */
  reviews?: ReviewSummary[];
  /** 已结束的运行被暂停：resume 回到 finished（不是 ready） */
  pausedFrom?: 'finished';
}

export interface Sampling { id: string; variants: string[]; ticks: (string | number)[]; epoch: number }

export interface ReviewSummary {
  id: string;
  candidate: string;
  epoch: number;
  verdict: 'running' | 'passed' | 'failed' | 'incomplete';
  stoppedBy?: string;
  variants: string[];
  range: { from: number; to: number | 'end'; every: number };
  frames: { done: number; total: number };
  seq: number;
  /** 复核绑定的场景指纹（见 candidateSceneKey）；之后影响画面的内容变了，结论失效 */
  sources?: { key: string; variants: string[] };
  /** 每个变体的结论：failed（任一目标在该变体失败）/ passed（整段每个整数 tick 全部满足）/ incomplete */
  variantVerdicts?: Record<string, 'passed' | 'failed' | 'incomplete'>;
}

export interface Ctx { p: Project; run: eng.Run; dir: string; state: RunState }

const r6 = (x: number) => Math.round(x * 1e6) / 1e6;
const now = () => new Date().toISOString();

// ---------------- 脱敏 ----------------

const ABS = /(?:[A-Za-z]:\\|\/)(?:Users|private|home|tmp|var|opt|Volumes|root|mnt|srv|usr|Applications|Library|System|etc|nix|Network)[\\/][^\s"'`，。；：）)\]]*/g;

/** 去掉本机路径：项目根换成相对路径，其余绝对路径换成 <abs>；字符串限长。 */
export function scrub<T>(v: T, roots: string[], max = 2000): T {
  const fix = (s: string) => {
    let out = s;
    for (const r of roots) if (r) out = out.split(r + path.sep).join('').split(r).join('.');
    out = out.replace(ABS, '<abs>');
    return out.length > max ? out.slice(0, max - 1) + '…' : out;
  };
  const walk = (x: any): any => {
    if (typeof x === 'string') return fix(x);
    if (Array.isArray(x)) return x.map(walk);
    if (x && typeof x === 'object') return Object.fromEntries(Object.entries(x).map(([k, val]) => [k, walk(val)]));
    return x;
  };
  return walk(v);
}

function scrubRoots(p: Project): string[] {
  return [p.root, be.STUDIO_ROOT].sort((a, b) => b.length - a.length);
}

// ---------------- 运行目录、锁、事件 ----------------

export function runsDir(p: Project): string {
  return p.outDir('iterations');
}

export function checkRunId(id: string): void {
  if (!/^[a-z0-9][a-z0-9-]{2,63}$/.test(id)) throw new ToolError('usage', `runId "${id}" 不合法：3..64 位小写字母、数字、-`);
}

export function runDir(p: Project, runId: string): string {
  checkRunId(runId);
  return path.join(runsDir(p), runId);
}

export function loadState(p: Project, runId: string): { dir: string; state: RunState } {
  const dir = runDir(p, runId);
  const state = tryReadJson<RunState>(path.join(dir, 'run.json'));
  if (!state) throw new ToolError('unknown_run', `没有迭代运行 "${runId}"（iterate_status 不带 runId 列出全部）`, EXIT.USAGE, { runs: listRuns(p).map((r) => r.runId) });
  // 旧运行没有采样集记录：它们从未换过采样集，全部候选属于同一个
  if (!state.sampling) state.sampling = samplingOf(state.goal, 0);
  for (const c of state.candidates) c.sampling ??= state.sampling.id;
  return { dir, state };
}

// ---------------- 采样集 ----------------

export function goalVariants(g: Goal): string[] {
  return g.variants?.length ? g.variants : [g.variant];
}

/** 采样集 = 变体 × 采样时刻。得分、违反项、改善判断只在同一采样集内有意义。 */
export function samplingOf(g: Goal, epoch: number): Sampling {
  const variants = goalVariants(g);
  return { id: sha256(stableStringify({ variants, ticks: g.ticks })).slice(0, 12), variants, ticks: [...g.ticks], epoch };
}

export function currentSampling(st: RunState): Sampling {
  return st.sampling ?? samplingOf(st.goal, 0);
}

/** 普通结果的覆盖范围声明：得分只覆盖采样帧，没有逐 tick 复核时不说整段通过。 */
export function samplingScope(st: RunState, c?: Candidate) {
  const cur = currentSampling(st);
  const sameSampling = !c || (c.sampling ?? cur.id) === cur.id;
  const comparable = !c || (sameSampling && c.epoch === st.epoch);
  return {
    kind: 'sampled' as const,
    sampling: c?.sampling ?? cur.id,
    current: sameSampling,
    comparable,
    variants: sameSampling ? cur.variants : undefined,
    ticks: sameSampling ? cur.ticks : undefined,
    frames: sameSampling ? cur.variants.length * new Set(cur.ticks.map(String)).size : undefined,
    note: !comparable && sameSampling
      ? '这个候选属于之前的基线代（adopt_sources 之前），得分不与当前最佳比较'
      : sameSampling
      ? `得分与是否满足目标只针对这 ${cur.variants.length} 个变体 × ${new Set(cur.ticks.map(String)).size} 个采样时刻；采样之间的 tick 没有出帧，逐 tick 结论要用 iterate_control {"action":"review"}`
      : '这个候选的得分属于之前的采样集，不与当前采样集的得分比较',
  };
}

export function listRuns(p: Project): { runId: string; status: string; best?: string; score?: number; baselineScore?: number; evaluations: number; createdAt: string }[] {
  const d = runsDir(p);
  if (!isDir(d)) return [];
  return readdirSync(d).sort().map((n) => tryReadJson<RunState>(path.join(d, n, 'run.json'))).filter((s): s is RunState => !!s).map((s) => ({
    runId: s.runId, status: s.status, best: s.best, score: cand(s, s.best)?.score, baselineScore: cand(s, s.baseline)?.score, evaluations: s.evaluations, createdAt: s.createdAt,
  }));
}

export function cand(state: RunState, id: string): Candidate | undefined {
  return state.candidates.find((c) => c.id === id);
}

export function latestReview(state: RunState, candidate: string): ReviewSummary | undefined {
  return [...(state.reviews ?? [])].reverse().find((r) => r.candidate === candidate);
}

/**
 * 复核绑定的指纹：各变体合成内容覆盖候选参数值后、带机位序列化的场景哈希，加评估输出设置。
 * 写回同一组值不改变它；运行之外改了别的内容（含复核变体的 set）就会变，复核结论随之失效。
 */
export function candidateSceneKey(p: Project, g: Goal, params: Record<string, number>, variants: string[]): string {
  const parts = variants.map((v) => {
    const c = compileData(p, v);
    const scene = structuredClone(c.scene);
    for (const prm of g.params) {
      const ptr = resolveIdPointer(scene, prm.pointer);
      if (typeof ptr !== 'string') return `${v}:unresolved`;
      setAt(scene, ptr, params[prm.name]);
    }
    return `${v}:${sha256(serializeScene(scene, shotCamera(p, g.shot, c).camera))}`;
  });
  return sha256(stableStringify({ parts, output: p.manifest.outputs[g.output] })).slice(0, 16);
}

/**
 * 代表这个候选的复核结论：只看仍有效（复核后影响画面的内容没变）的复核；有失败就取失败（后来范围更窄的复核不能盖掉它），
 * 否则取通过，再否则取最近一条。variants 汇总各变体在有效复核里的最差结论。
 */
export function currentReview(p: Project | undefined, state: RunState, candidate: string): (ReviewSummary & { stale: boolean; byVariant: Record<string, string> }) | undefined {
  const list = (state.reviews ?? []).filter((r) => r.candidate === candidate);
  if (!list.length) return undefined;
  const c = cand(state, candidate);
  const fresh = p ? Project.open(p.root, p.ws) : undefined;
  const marked = list.map((r) => {
    let stale = false;
    if (fresh && r.sources && c) {
      try {
        stale = candidateSceneKey(fresh, state.goal, c.params, r.sources.variants) !== r.sources.key;
      } catch {
        stale = true;
      }
    }
    return { ...r, stale };
  });
  const valid = marked.filter((r) => !r.stale).reverse();
  const pick = valid.find((r) => r.verdict === 'failed') ?? valid.find((r) => r.verdict === 'passed') ?? marked.at(-1)!;
  const rank = { failed: 3, passed: 2, incomplete: 1 } as const;
  const byVariant: Record<string, string> = Object.fromEntries(goalVariants(state.goal).map((v) => [v, 'unreviewed']));
  for (const r of valid) {
    for (const [v, vd] of Object.entries(r.variantVerdicts ?? Object.fromEntries(r.variants.map((x) => [x, r.verdict === 'running' ? 'incomplete' : r.verdict])))) {
      const cur = byVariant[v];
      if (!cur || cur === 'unreviewed' || rank[vd] > rank[cur as keyof typeof rank]) byVariant[v] = vd;
    }
  }
  return { ...pick, byVariant };
}

/** 有效复核已整段通过，且目标的每个变体都在其中通过（只复核了部分变体不算）。 */
export function reviewPassedAll(r: ReturnType<typeof currentReview>): boolean {
  return !!r && !r.stale && r.verdict === 'passed' && Object.values(r.byVariant).every((x) => x === 'passed');
}

function pidAlive(pid: number): boolean {
  try {
    process.kill(pid, 0);
    return true;
  } catch (e) {
    return (e as NodeJS.ErrnoException).code === 'EPERM';
  }
}

export function lockInfo(dir: string): { pid: number; tool: string; since: string; alive: boolean } | undefined {
  const l = tryReadJson<{ pid: number; tool: string; since: string }>(path.join(dir, 'lock'));
  if (!l) return undefined;
  return { ...l, alive: l.pid !== process.pid && pidAlive(l.pid) };
}

/** 互斥推进同一个运行；锁的持有者已退出时接管，并把中断的那一步记为失败。 */
export function withLock<T>(p: Project, runId: string, tool: string, fn: (ctx: Ctx) => T, projectArg = '.'): T {
  const dir = loadState(p, runId).dir;
  const lock = path.join(dir, 'lock');
  const body = JSON.stringify({ pid: process.pid, tool, since: now() });
  let fd: number;
  try {
    fd = openSync(lock, 'wx');
  } catch (e) {
    if ((e as NodeJS.ErrnoException).code !== 'EEXIST') throw e;
    const held = lockInfo(dir);
    if (held?.alive) throw new ToolError('run_busy', `运行 ${runId} 正被另一个进程推进（${held.tool}，自 ${held.since}）。可用 iterate_control 请求暂停/取消，它会在当前一步结束后生效`, EXIT.USAGE, { heldBy: { tool: held.tool, since: held.since } });
    const tmp = `${lock}.${process.pid}`;
    writeAtomic(tmp, body);
    renameSync(tmp, lock);
    fd = -1;
  }
  if (fd >= 0) {
    writeSync(fd, body);
    closeSync(fd);
  }
  try {
    const { state } = loadState(p, runId);
    const ctx: Ctx = { p, run: new eng.Run(p, projectArg), dir, state };
    reconcile(ctx);
    return fn(ctx);
  } finally {
    try {
      unlinkSync(lock);
    } catch {
      /* 已被接管 */
    }
  }
}

function eventLines(dir: string): any[] {
  const f = path.join(dir, 'events.jsonl');
  if (!isFile(f)) return [];
  const out: any[] = [];
  for (const line of readFileSync(f, 'utf8').split('\n')) {
    if (!line.trim()) continue;
    try {
      out.push(JSON.parse(line));
    } catch {
      /* 写到一半的尾行 */
    }
  }
  return out;
}

export function readEvents(dir: string, since = 0, limit = 500): any[] {
  return eventLines(dir).filter((e) => e.seq > since).slice(0, limit);
}

/** 快照落后于事件流（进程在两次写之间退出），或有开始了没结束的一步：以事件流为准补齐。 */
/** 事件流里开始了却没有完成/失败事件的步骤。 */
export function unclosedSteps(dir: string): { step: number; candidate: string }[] {
  const open = new Map<string, any>();
  for (const e of eventLines(dir)) {
    if (e.type === 'step_started') open.set(e.candidate, e);
    else if (e.type === 'step_completed' || e.type === 'step_failed') open.delete(e.candidate);
  }
  return [...open.values()].map((e) => ({ step: e.step, candidate: e.candidate }));
}

function reconcile(ctx: Ctx): void {
  const st = ctx.state;
  const file = path.join(ctx.dir, 'events.jsonl');
  if (isFile(file)) {
    const raw = readFileSync(file, 'utf8');
    // 尾行残缺（写到一半进程退出）：截掉这半行，它没有完整的 seq，不丢任何事件
    if (raw.length && !raw.endsWith('\n')) truncateSync(file, Buffer.byteLength(raw.slice(0, raw.lastIndexOf('\n') + 1)));
  }
  const evs = eventLines(ctx.dir);
  const last = evs.at(-1)?.seq ?? 0;
  if (last > st.seq) st.seq = last;
  const open = new Map<string, any>();
  for (const e of evs) {
    if (e.type === 'step_started') open.set(e.candidate, e);
    else if (e.type === 'step_completed' || e.type === 'step_failed') open.delete(e.candidate);
  }
  if (st.inFlight && !open.has(st.inFlight.candidate) && !evs.some((e) => (e.type === 'step_completed' || e.type === 'step_failed') && e.candidate === st.inFlight!.candidate)) {
    open.set(st.inFlight.candidate, { step: st.inFlight.step, candidate: st.inFlight.candidate });
  }
  // 快照落后：事件里已完成的候选在快照里仍是未完成，按事件补回
  for (const e of evs) {
    if (e.type !== 'step_completed') continue;
    const c = cand(st, e.candidate);
    if (!c || c.status === 'evaluated') continue;
    Object.assign(c, { status: 'evaluated', score: e.score, metrics: e.metrics, violations: e.violations, sheet: e.preview?.after, decision: e.decision, decisionReason: e.decisionReason, error: undefined });
    if (e.best) st.best = e.best;
    st.step = Math.max(st.step, e.step + 1);
    st.evaluations += 1;
  }
  st.inFlight = undefined;
  for (const ev of open.values()) {
    let c = cand(st, ev.candidate);
    if (!c) {
      c = { id: ev.candidate, step: ev.step, epoch: st.epoch, parent: ev.parent, actor: ev.actor ?? 'optimizer', kind: ev.kind ?? 'probe', params: {}, status: 'failed', decision: 'rejected', decisionReason: '' };
      st.candidates.push(c);
    }
    c.status = 'failed';
    c.decision = 'rejected';
    c.error = { code: 'interrupted', message: '上一个进程在这一步中途退出' };
    c.decisionReason = `第 ${ev.step} 步被中断（进程退出），候选作废；最佳仍为 ${st.best}`;
    st.step = Math.max(st.step, ev.step + 1);
    emit(ctx, 'step_failed', { step: ev.step, candidate: ev.candidate, error: c.error, decision: 'rejected', decisionReason: `中断后接管：候选 ${ev.candidate} 作废，最佳仍为 ${st.best}`, best: st.best });
  }
  // 复核中途退出：复核不产生候选、不动最佳，只把它闭合为未完成；已扫的帧在 reviews/<id>/review.json，可续扫
  const openReviews = new Map<string, any>();
  for (const e of evs) {
    if (e.type === 'review_started') openReviews.set(e.review, e);
    else if (e.type === 'review_completed') openReviews.delete(e.review);
  }
  for (const ev of openReviews.values()) {
    const r = st.reviews?.find((x) => x.id === ev.review);
    if (r) Object.assign(r, { verdict: 'incomplete', stoppedBy: 'interrupted', variantVerdicts: undefined });
    emit(ctx, 'review_completed', { review: ev.review, candidate: ev.candidate, verdict: 'incomplete', stoppedBy: 'interrupted', detail: '上一个进程在复核中途退出：没有结论；已扫的帧保留，可用同一 review 续扫', best: st.best });
  }
}

export function emit(ctx: Ctx, type: string, payload: Record<string, unknown>): any {
  const st = ctx.state;
  st.seq += 1;
  const ev = scrub({ schema: EVENT_SCHEMA, schemaVersion: SCHEMA_VERSION, runId: st.runId, seq: st.seq, ts: now(), type, ...payload }, scrubRoots(ctx.p));
  appendFileSync(path.join(ctx.dir, 'events.jsonl'), JSON.stringify(ev) + '\n');
  saveState(ctx);
  return ev;
}

export function saveState(ctx: Ctx): void {
  writeJson(path.join(ctx.dir, 'run.json'), scrub(ctx.state, scrubRoots(ctx.p)));
}

export function readControl(dir: string): { request?: 'pause' | 'cancel'; by?: string; at?: string } {
  return tryReadJson(path.join(dir, 'control.json')) ?? {};
}

export function writeControl(dir: string, c: { request?: 'pause' | 'cancel'; by?: string; at?: string }): void {
  writeJson(path.join(dir, 'control.json'), c);
}

// ---------------- 目标与参数表 ----------------

/**
 * 影响本次评估画面的源：参与合成的文件、机位文件，以及清单里与画面有关的部分（id、source、所用变体/机位/输出）。
 * 清单的 targets、title、description 等改动不算冲突（例如人补写 targets.vanillaFx.accept）。
 */
export function sourceShas(p: Project, variants: string | string[], shot: string, output: string): Record<string, string> {
  const m = p.manifest;
  const vs = Array.isArray(variants) ? variants : [variants];
  const render = vs.length === 1
    ? { id: m.id, source: m.source, variant: m.variants[vs[0]], shot: m.shots[shot], output: m.outputs[output] }
    : { id: m.id, source: m.source, variants: Object.fromEntries(vs.map((v) => [v, m.variants[v]])), shot: m.shots[shot], output: m.outputs[output] };
  const out: Record<string, string> = { [`${MANIFEST}#render`]: sha256(stableStringify(render)) };
  for (const v of vs) {
    const content = compileData(p, v);
    for (const i of content.inputs) if (i.file !== MANIFEST) out[i.file] = i.sha256;
    const cam = shotCamera(p, shot, content);
    if (cam.input) out[cam.input.file] = cam.input.sha256;
  }
  return out;
}

/**
 * 参数在另一个变体里的来源必须与主变体相同：写回只改一处，若某变体用 set 覆盖了这个字段，
 * 改动到不了它，那个变体上的评估/复核就不代表写回后的结果。返回不一致的参数（空 = 一致）。
 */
export function variantParamIssues(run: eng.Run, variant: string, params: ParamInfo[]): { param: string; variant: string; problem: string }[] {
  const c = eng.content(run, variant);
  if (!c.ok || !c.scene || !c.map) return [{ param: '*', variant, problem: `变体 ${variant} 当前合成失败` }];
  const out: { param: string; variant: string; problem: string }[] = [];
  for (const prm of params) {
    const r = resolveIdPointer(c.scene, prm.pointer);
    if (typeof r !== 'string') {
      out.push({ param: prm.name, variant, problem: `找不到 ${prm.pointer}：${r.error}` });
      continue;
    }
    if (typeof getAt(c.scene, r) !== 'number') {
      out.push({ param: prm.name, variant, problem: `${prm.pointer} 在这个变体里不是数字` });
      continue;
    }
    const ref = c.map.map(r);
    if (!ref || ref.file !== prm.source.file || ref.pointer !== prm.source.pointer) {
      out.push({ param: prm.name, variant, problem: `来源是 ${ref ? `${ref.file}#${ref.pointer}` : '未知'}，与主变体的 ${prm.source.file}#${prm.source.pointer} 不同（写回改不到这个变体）` });
    }
  }
  return out;
}

export function requireVariantParams(run: eng.Run, variants: string[], params: ParamInfo[], what: string): void {
  const issues = variants.flatMap((v) => variantParamIssues(run, v, params));
  if (issues.length) throw new ToolError('param_variant_divergent', `${what}：参数在变体 ${[...new Set(issues.map((i) => i.variant))].join(', ')} 里的来源与主变体不同或无法解析，无法代表写回后的结果`, EXIT.USAGE, { issues });
}

function getAt(doc: any, ptr: string): unknown {
  return splitPointer(ptr).reduce((a: any, s) => (a == null ? a : a[s]), doc);
}

function setAt(doc: any, ptr: string, v: unknown): void {
  const segs = splitPointer(ptr);
  const parent = segs.slice(0, -1).reduce((a: any, s) => (a == null ? a : a[s]), doc);
  if (parent == null || typeof parent !== 'object') throw new ToolError('param_unresolved', `${ptr} 的父节点不存在`, EXIT.INVALID);
  parent[segs.at(-1)!] = v;
}

export function normalizeGoal(p: Project, run: eng.Run, input: GoalInput): Goal {
  const m = p.manifest;
  if (m.source.kind !== 'data') throw new ToolError('unsupported_project', '迭代目前只支持数据项目（source.kind=data）：参数要能映射回 JSON 源文件', EXIT.USAGE);
  const variant = p.pick('variant', input.variant ?? input.variants?.[0])[0];
  const variants = [...new Set([variant, ...p.pick('variant', input.variants?.length ? input.variants : [variant])])];
  const shot = p.pick('shot', input.shot)[0];
  const output = p.pick('output', input.output)[0];
  const objectives = input.objectives?.length ? input.objectives : PRESETS[input.preset ?? 'readable'];
  if (!objectives) throw new ToolError('usage', `没有预设 "${input.preset}"，可选：${Object.keys(PRESETS).join(', ')}`);
  for (const o of objectives) {
    if (!(o.metric in METRICS)) throw new ToolError('usage', `未知度量 "${o.metric}"，可选：${Object.keys(METRICS).join(', ')}`);
    if (o.min === undefined && o.max === undefined) throw new ToolError('usage', `目标 ${o.metric} 至少要有 min 或 max`);
    if (o.min !== undefined && o.max !== undefined && o.min > o.max) throw new ToolError('usage', `目标 ${o.metric} 的 min > max`);
  }
  const c = eng.content(run, variant);
  if (!c.ok || !c.scene || !c.map) throw new ToolError('content_invalid', `变体 ${variant} 当前就合成失败：先 validate 修好再迭代`, EXIT.INVALID, { diagnostics: c.diagnostics.slice(0, 10) });
  const names = new Set<string>();
  const params: ParamInfo[] = input.params.map((d) => {
    if (names.has(d.name)) throw new ToolError('usage', `参数名 ${d.name} 重复`);
    names.add(d.name);
    if (!(d.min < d.max)) throw new ToolError('usage', `参数 ${d.name}：需要 min < max`);
    const resolved = resolveIdPointer(c.scene, d.pointer);
    if (typeof resolved !== 'string') throw new ToolError('param_unresolved', `参数 ${d.name} 的 pointer ${d.pointer} 在合成场景里找不到：${resolved.error}`, EXIT.USAGE, { suggestedParams: suggestParams(c.scene!) });
    const head = splitPointer(resolved)[0];
    if (['camera', 'id', 'version'].includes(head)) throw new ToolError('param_forbidden', `参数 ${d.name} 指向 /${head}：迭代只改内容字段（机位与导出设置不在可改范围）`, EXIT.USAGE);
    const cur = getAt(c.scene, resolved);
    if (typeof cur !== 'number') throw new ToolError('param_not_number', `参数 ${d.name}（${d.pointer}）当前值不是数字：${JSON.stringify(cur)?.slice(0, 60)}`, EXIT.USAGE);
    const ref = c.map!.map(resolved);
    if (!ref || !ref.file.endsWith('.json')) throw new ToolError('param_unmapped', `参数 ${d.name} 无法映射回 JSON 源文件`, EXIT.USAGE);
    const where = p.where(ref.file, ref.pointer);
    const span = d.max - d.min;
    const step = d.step ?? span / 4;
    const integer = !!d.integer;
    return {
      name: d.name, pointer: d.pointer, min: d.min, max: d.max, integer, note: d.note,
      step: integer ? Math.max(1, Math.round(step)) : step,
      minStep: d.minStep ?? (integer ? 1 : step / 8),
      initial: cur,
      source: { file: ref.file, pointer: ref.pointer, line: where.line },
    };
  });
  if (variants.length > 1) requireVariantParams(run, variants.slice(1), params, '多变体采样');
  const ticks = input.ticks?.length ? input.ticks : DEFAULT_TICKS;
  checkSamplingSize(variants, ticks);
  const b = input.budget ?? {};
  return {
    description: (input.description ?? '').slice(0, 2000),
    variant, shot, output,
    ...(variants.length > 1 ? { variants } : {}),
    ticks,
    objectives: objectives.map((o) => ({ ...o })),
    objectivesSource: input.objectives?.length ? 'explicit' : `preset:${input.preset ?? 'readable'}`,
    params,
    budget: { maxEvaluations: b.maxEvaluations ?? 24, patience: b.patience ?? 8, minImprovement: b.minImprovement ?? 0.001 },
  };
}

export const MAX_SAMPLE_TICKS = 24;
export const MAX_SAMPLE_FRAMES = 48;

export function checkSamplingSize(variants: string[], ticks: (string | number)[]): void {
  const n = new Set(ticks.map(String)).size;
  if (n > MAX_SAMPLE_TICKS) throw new ToolError('usage', `采样时刻 ${n} 个，超过 ${MAX_SAMPLE_TICKS}：逐 tick 检查请用 iterate_control {"action":"review"}`);
  if (variants.length * n > MAX_SAMPLE_FRAMES) throw new ToolError('usage', `采样集 ${variants.length} 个变体 × ${n} 个时刻 = ${variants.length * n} 帧，超过每个候选 ${MAX_SAMPLE_FRAMES} 帧：减少时刻，逐 tick 检查请用 iterate_control {"action":"review"}`);
}

/** 参数表缺失或写错时给出可粘贴的候选：每个发射器的常用数值字段，上下限为当前值的 0.25..2 倍。 */
export function suggestParams(scene: Record<string, any>): ParamDef[] {
  const out: ParamDef[] = [];
  for (const [i, e] of (scene.emitters ?? []).entries()) {
    const ref = e.id ? `@${e.id}` : String(i);
    for (const k of ['count', 'size', 'speed', 'radius', 'lifetime']) {
      const v = e[k];
      if (typeof v !== 'number' || v <= 0) continue;
      out.push({ name: `${e.id ?? `emitter${i}`}.${k}`, pointer: `/emitters/${ref}/${k}`, min: k === 'lifetime' ? Math.max(1, Math.round(v / 4)) : r6(v / 4), max: k === 'lifetime' ? Math.round(v * 2) : r6(v * 2), integer: k === 'lifetime' || undefined });
    }
  }
  return out.slice(0, 16);
}

export function clampParam(prm: ParamInfo, v: number): number {
  let x = Math.min(prm.max, Math.max(prm.min, v));
  x = prm.integer ? Math.round(x) : Number(x.toFixed(4));
  return x;
}

export function checkValues(goal: Goal, values: Record<string, number>): void {
  for (const [k, v] of Object.entries(values)) {
    const prm = goal.params.find((x) => x.name === k);
    if (!prm) throw new ToolError('param_unknown', `参数 "${k}" 不在本次运行的参数表里（只允许改：${goal.params.map((x) => x.name).join(', ')}）`, EXIT.USAGE);
    if (typeof v !== 'number' || !Number.isFinite(v)) throw new ToolError('usage', `参数 ${k} 需要数字`);
    if (v < prm.min || v > prm.max) throw new ToolError('param_out_of_bounds', `参数 ${k}=${v} 超出允许范围 [${prm.min}, ${prm.max}]（不会自动截断）`, EXIT.USAGE, { param: k, min: prm.min, max: prm.max });
    if (prm.integer && !Number.isInteger(v)) throw new ToolError('usage', `参数 ${k} 要求整数`);
  }
}

// ---------------- 评估一个候选 ----------------

export interface EvalResult {
  ok: boolean;
  error?: { code: string; message: string };
  diagnostics: Diagnostic[];
  metrics?: Record<string, number>;
  ticks?: TickMetrics[];
  score?: number;
  violations?: Violation[];
  satisfied?: string[];
  sheet?: string;
  frames?: string[];
  sceneSha?: string;
  sceneShas?: Record<string, string>;
  perVariant?: Record<string, Record<string, number>>;
  simulation?: Record<string, unknown>;
}

/** 参考帧（去掉发射器 / 只剩环境）：直接用 studio png，按参考场景内容寻址缓存在 .studio-agent/iterate/ref。 */
function refFrames(ctx: Ctx, scene: Record<string, any>, ticks: number[], st: eng.Settings): string[] {
  const { p, run } = ctx;
  const body = JSON.stringify(scene);
  const sceneSha = sha256(body);
  const sceneFile = p.stateDir('scenes', `${sceneSha.slice(0, 16)}.json`);
  if (!isFile(sceneFile)) writeAtomic(sceneFile, body);
  const studio = be.requireBackend('studio');
  const key = keyOf({ stage: 'iterate-ref', scene: sceneSha, w: st.width, h: st.height, msaa: st.msaa, studio: studio.sha256 });
  const dir = p.stateDir('iterate', 'ref', key.slice(0, 16));
  const want = ticks.map((t) => ({ t, file: path.join(dir, `t${fmtTick(t).replace('.', '_')}.png`) }));
  const missing = want.filter((w) => !isFile(w.file));
  if (missing.length) {
    const tmp = p.stateDir('tmp', `iref-${process.pid}-${Date.now()}`);
    ensureDir(tmp);
    ensureDir(dir);
    const r = be.studio(['png', run.rel(sceneFile), '--at', missing.map((m) => fmtTick(m.t)).join(','), '--out', run.rel(tmp), '--size', `${st.width}x${st.height}`, '--fps', String(st.fps), '--msaa', String(st.msaa), '--no-particles'], { cwd: p.root });
    if (!r.ok) throw new ToolError('render_failed', `参考帧渲染失败：${be.backendErrors(r, 'frames').map((e: any) => e.message).join('；').slice(0, 300)}`, EXIT.RUNTIME);
    for (const f of r.json.files ?? []) {
      const t = fmtTick(Number(f.tick));
      renameSync(path.resolve(p.root, f.path), path.join(dir, `t${t.replace('.', '_')}.png`));
    }
    rmSync(tmp, { recursive: true, force: true });
  }
  return want.map((w) => w.file);
}

export interface Prepared { variant: string; s: eng.SceneResult; v: eng.ValidateResult; cc: eng.ContentResult; dur: number }

/** 在某个变体的合成内容上覆盖参数值 → 合成机位 → core 校验。失败可归咎于候选。 */
export function prepareCandidate(ctx: Ctx, values: Record<string, number>, variant: string): { ok: true; prep: Prepared } | { ok: false; error: { code: string; message: string }; diagnostics: Diagnostic[]; sceneSha?: string } {
  const { run, state } = ctx;
  const g = state.goal;
  const c = eng.content(run, variant);
  if (!c.ok || !c.scene) return { ok: false, error: { code: 'content_invalid', message: `变体 ${variant} 合成失败` }, diagnostics: c.diagnostics };
  const scene = structuredClone(c.scene);
  for (const prm of g.params) {
    const ptr = resolveIdPointer(scene, prm.pointer);
    if (typeof ptr !== 'string') return { ok: false, error: { code: 'param_unresolved', message: `${prm.name}: ${ptr.error}` }, diagnostics: [] };
    setAt(scene, ptr, values[prm.name]);
  }
  const contentSha = sha256(serializeScene(scene, undefined));
  const cc: eng.ContentResult = { ...c, scene, contentSha, key: keyOf({ stage: 'iterate-content', base: c.key, values }) };
  const s = eng.composeScene(run, cc, g.shot);
  if (!s.ok) return { ok: false, error: { code: 'compose_failed', message: '合成机位失败' }, diagnostics: s.diagnostics };
  const v = eng.validate(run, s);
  if (!v.ok) {
    const first = v.diagnostics.find((d) => d.severity === 'error');
    return { ok: false, error: { code: 'candidate_invalid', message: `候选未通过 core 校验：${first?.code ?? ''} ${first?.message ?? ''}`.trim() }, diagnostics: v.diagnostics, sceneSha: s.sceneSha };
  }
  return { ok: true, prep: { variant, s, v, cc, dur: Number(s.scene!.durationTicks) } };
}

type Img = ReturnType<typeof readPng>;

/** 对已通过校验的候选出帧（成片 + 去粒子 + 纯环境）并逐帧度量。ticks 需已去重排序。出帧失败是基础设施问题，直接抛。 */
export function measureTicks(ctx: Ctx, prep: Prepared, ticks: number[], keepImages: boolean): { per: TickMetrics[]; frames: string[]; refs: { bg: string[]; env: string[] }; cols?: { full: Img; mask: Img }[] } {
  const { p, run, state } = ctx;
  const output = state.goal.output;
  const f = eng.frames(run, prep.s, prep.v, output, ticks);
  if (!f.ok) throw new ToolError('render_failed', `候选已通过校验但出帧失败（后端问题，不算候选失败）：${f.diagnostics.map((d) => d.message).join('；').slice(0, 300)}`, EXIT.RUNTIME);
  const st = eng.settings(p.manifest.outputs[output]);
  const bgScene = { ...prep.s.scene, emitters: [] };
  const envScene = { ...prep.s.scene, emitters: [], blocks: [], displays: [], 'x-layers': [] };
  const bgFiles = refFrames(ctx, bgScene, ticks, st);
  const envFiles = refFrames(ctx, envScene, ticks, st);
  const per: TickMetrics[] = [];
  const cols: { full: Img; mask: Img }[] = [];
  for (let i = 0; i < ticks.length; i++) {
    const full = readPng(path.join(p.root, f.frames[i].file));
    const bg = readPng(bgFiles[i]);
    const env = readPng(envFiles[i]);
    per.push({ ...measureTick(ticks[i], full, bg, env, f.frames[i].particles), variant: prep.variant });
    if (keepImages) cols.push({ full, mask: maskImage(full, bg, env) });
  }
  return { per, frames: f.frames.map((x) => x.file), refs: { bg: bgFiles, env: envFiles }, cols: keepImages ? cols : undefined };
}

export function resolveTicks(specs: (string | number)[], dur: number): number[] {
  return [...new Set(specs.map((t) => eng.resolveTick(t, dur)))].sort((a, b) => a - b);
}

/** 在当前采样集（变体 × 采样时刻）上评估一组参数值。 */
export function evaluateValues(ctx: Ctx, values: Record<string, number>, cid: string): EvalResult {
  const { run, state } = ctx;
  const g = state.goal;
  const variants = goalVariants(g);
  const per: TickMetrics[] = [];
  const cols: { full: Img; mask: Img }[] = [];
  const frames: string[] = [];
  const diagnostics: Diagnostic[] = [];
  const sceneShas: Record<string, string> = {};
  let primary: Prepared | undefined;
  for (const variant of variants) {
    const pr = prepareCandidate(ctx, values, variant);
    if (!pr.ok) return { ok: false, error: variants.length > 1 ? { ...pr.error, message: `[${variant}] ${pr.error.message}` } : pr.error, diagnostics: pr.diagnostics, sceneSha: pr.sceneSha };
    let ticks: number[];
    try {
      ticks = resolveTicks(g.ticks, pr.prep.dur);
    } catch (e) {
      return { ok: false, error: { code: 'ticks_invalid', message: (e as Error).message }, diagnostics: [] };
    }
    const m = measureTicks(ctx, pr.prep, ticks, true);
    per.push(...m.per);
    cols.push(...m.cols!);
    frames.push(...m.frames);
    diagnostics.push(...pr.prep.v.diagnostics.filter((d) => d.severity !== 'error'));
    sceneShas[variant] = pr.prep.s.sceneSha!.slice(0, 16);
    primary ??= pr.prep;
  }
  const byVariant: Record<string, TickMetrics[]> = {};
  for (const t of per) (byVariant[t.variant!] ??= []).push(t);
  const comb = combineVariants(g.objectives, byVariant);
  const metrics = comb.metrics;
  const ev = score(g.objectives, metrics);
  if (variants.length > 1) for (const v of ev.violations) v.variant = comb.from[v.metric];
  const cdir = path.join(ctx.dir, cid);
  ensureDir(cdir);
  const sheetAbs = path.join(cdir, 'sheet.png');
  writePng(sheetAbs, contactSheet(cols));
  const sim = eng.stats(run, primary!.cc, primary!.s, primary!.v.inputsSha256);
  return {
    ok: true, diagnostics: [...diagnostics, ...sim.diagnostics], metrics, ticks: per, score: ev.score, violations: ev.violations, satisfied: ev.satisfied,
    sheet: run.rel(sheetAbs), frames, sceneSha: primary!.s.sceneSha, sceneShas: variants.length > 1 ? sceneShas : undefined, perVariant: variants.length > 1 ? comb.perVariant : undefined,
    simulation: { peak: sim.peak, firstActive: sim.samples?.firstActive, lastActive: sim.samples?.lastActive },
  };
}

// ---------------- 一步：评估、比较、接受或回退 ----------------

function paramDiff(goal: Goal, from: Record<string, number>, to: Record<string, number>) {
  return goal.params.filter((x) => from[x.name] !== to[x.name]).map((x) => ({ param: x.name, pointer: x.pointer, from: from[x.name], to: to[x.name] }));
}

function metricDelta(goal: Goal, a?: Record<string, number>, b?: Record<string, number>) {
  const out: Record<string, { before?: number; after?: number; delta?: number }> = {};
  for (const o of goal.objectives) {
    const x = a?.[o.metric];
    const y = b?.[o.metric];
    out[o.metric] = { before: x, after: y, delta: x !== undefined && y !== undefined ? r6(y - x) : undefined };
  }
  return out;
}

function fmtV(v: Violation): string {
  return `${v.metric}=${v.value} ${v.bound === 'max' ? '超上限' : '低于下限'} ${v.limit}`;
}

export function nextCandidateId(state: RunState): string {
  return `c${String(state.candidates.length).padStart(3, '0')}`;
}

/** 当前源文件与运行记录的不一致：有人在运行之外改了源文件。 */
export function conflictFiles(ctx: Ctx): { file: string; expected?: string; actual?: string }[] {
  const fresh = Project.open(ctx.p.root, ctx.p.ws);
  const cur = sourceShas(fresh, goalVariants(ctx.state.goal), ctx.state.goal.shot, ctx.state.goal.output);
  const out: { file: string; expected?: string; actual?: string }[] = [];
  for (const f of new Set([...Object.keys(cur), ...Object.keys(ctx.state.sources)])) {
    if (cur[f] !== ctx.state.sources[f]) out.push({ file: f, expected: ctx.state.sources[f]?.slice(0, 12), actual: cur[f]?.slice(0, 12) });
  }
  return out;
}

export function guardConflict(ctx: Ctx): void {
  const files = conflictFiles(ctx);
  if (!files.length) return;
  if (ctx.state.status !== 'conflict') {
    ctx.state.status = 'conflict';
    emit(ctx, 'conflict', { files, detail: '源文件在运行之外被修改：之前的度量不再可比。用 iterate_control adopt_sources 以当前源文件为新基线，或 cancel', best: ctx.state.best });
  }
  throw new ToolError('source_conflict', `源文件在本次迭代之外被修改（${files.map((f) => f.file).join(', ')}）：不会覆盖。用 iterate_control {"action":"adopt_sources"} 以当前内容为新基线继续，或 cancel`, EXIT.USAGE, { files });
}

/** 基础设施失败（后端缺失、出帧失败、内部错误）：不是候选的错，不计入评估、耐心与敏感度，直接上抛。 */
export function infraError(e: unknown): { code: string; message: string } {
  if (e instanceof be.BackendUnavailable) return { code: 'unavailable', message: (e as Error).message };
  if (e instanceof ToolError) return { code: e.code, message: e.message };
  return { code: 'internal_error', message: String((e as Error)?.message ?? e).slice(0, 500) };
}

function closeInfra(ctx: Ctx, c: Candidate, e: unknown): void {
  const st = ctx.state;
  st.inFlight = undefined;
  st.step += 1;
  c.status = 'failed';
  c.decision = 'rejected';
  c.error = infraError(e);
  c.decisionReason = `基础设施失败（${c.error.code}），不评价这个候选；最佳仍为 ${st.best}`;
  emit(ctx, 'step_failed', { step: c.step, candidate: c.id, error: c.error, infrastructure: true, decision: 'rejected', decisionReason: c.decisionReason, best: st.best });
}

export interface StepInput { values: Record<string, number>; actor: Actor; kind: Candidate['kind']; reason: string; parent?: string }

export function runStep(ctx: Ctx, input: StepInput): { candidate: Candidate; result: EvalResult; improved: boolean } {
  const st = ctx.state;
  const g = st.goal;
  const parent = cand(st, input.parent ?? st.best)!;
  const best = cand(st, st.best)!;
  const sampling = currentSampling(st).id;
  // 只在同一采样集内比较得分；父候选可以来自旧采样集（只取它的参数值）
  if ((best.sampling ?? sampling) !== sampling) throw new ToolError('sampling_mismatch', `最佳 ${best.id} 的得分属于另一个采样集（${best.sampling}），不能与当前采样集（${sampling}）的得分比较`, EXIT.RUNTIME);
  const cid = nextCandidateId(st);
  const step = st.step;
  const values = { ...parent.params, ...input.values };
  const diff = paramDiff(g, best.params, values);
  const c: Candidate = { id: cid, step, epoch: st.epoch, parent: parent.id, actor: input.actor, kind: input.kind, params: values, status: 'failed', decision: 'rejected', decisionReason: '', reason: input.reason.slice(0, REASON_MAX), sampling };
  st.candidates.push(c);
  st.inFlight = { step, candidate: cid };
  emit(ctx, 'step_started', { step, candidate: cid, parent: parent.id, best: best.id, actor: input.actor, kind: input.kind, paramDiff: diff, reason: c.reason, preview: { before: best.sheet } });
  let r: EvalResult;
  try {
    r = evaluateValues(ctx, values, cid);
  } catch (e) {
    closeInfra(ctx, c, e);
    throw e;
  }
  st.evaluations += 1;
  st.step += 1;
  st.inFlight = undefined;
  let improved = false;
  if (!r.ok) {
    c.status = 'failed';
    c.decision = 'rejected';
    c.error = r.error;
    c.decisionReason = `候选失败（${r.error?.code}：${r.error?.message}），不采用；最佳仍为 ${best.id}`;
    writeJson(path.join(ctx.dir, cid, 'candidate.json'), scrub({ ...c, diagnostics: r.diagnostics.slice(0, 20) }, scrubRoots(ctx.p)));
    emit(ctx, 'step_failed', { step, candidate: cid, parent: parent.id, paramDiff: diff, error: r.error, diagnostics: r.diagnostics.filter((d) => d.severity === 'error').slice(0, 5).map((d) => ({ code: d.code, message: d.message, source: d.source })), decision: 'rejected', decisionReason: c.decisionReason, best: best.id });
    return { candidate: c, result: r, improved };
  }
  c.status = 'evaluated';
  c.score = r.score;
  c.metrics = r.metrics;
  c.violations = r.violations;
  c.sheet = r.sheet;
  const margin = g.budget.minImprovement;
  improved = r.score! < best.score! - margin;
  const changed = Object.entries(metricDelta(g, best.metrics, r.metrics)).filter(([, d]) => d.delta).map(([k, d]) => `${k} ${d.before}→${d.after}`);
  if (improved) {
    c.decision = 'accepted';
    c.decisionReason = `得分 ${best.score} → ${r.score}（降 ${r6(best.score! - r.score!)}）：${changed.slice(0, 4).join('、') || '度量不变'}；保留为最佳，替代 ${best.id}`;
    st.best = cid;
  } else {
    c.decision = 'rejected';
    const worse = r.violations!.filter((v) => !best.violations?.some((b) => b.metric === v.metric && b.penalty >= v.penalty)).map(fmtV);
    c.decisionReason = `得分 ${best.score} → ${r.score}，没有降低至少 ${margin}${worse.length ? `（${worse.slice(0, 3).join('、')}）` : ''}；回退到最佳 ${best.id}`;
  }
  learn(st, best, c);
  writeJson(path.join(ctx.dir, cid, 'candidate.json'), scrub({ ...c, ticks: r.ticks, frames: r.frames, perVariant: r.perVariant, sceneShas: r.sceneShas, simulation: r.simulation, diagnostics: r.diagnostics.slice(0, 20), sceneSha: r.sceneSha?.slice(0, 16) }, scrubRoots(ctx.p)));
  emit(ctx, 'step_completed', {
    step, candidate: cid, parent: parent.id, actor: input.actor, kind: input.kind, paramDiff: diff,
    metrics: r.metrics, score: r.score, violations: r.violations, metricDelta: metricDelta(g, best.metrics, r.metrics),
    preview: { before: best.sheet, after: r.sheet, frames: r.frames },
    decision: c.decision, decisionReason: c.decisionReason, best: st.best, sampling,
  });
  if (improved) emit(ctx, 'best_changed', { from: best.id, to: cid, score: r.score, previous: best.score });
  return { candidate: c, result: r, improved };
}

// ---------------- 有界优化器（确定性；不是语言模型） ----------------

/** 单参数变化时更新实测敏感度（每个度量对该参数的斜率）。 */
function learn(st: RunState, from: Candidate, to: Candidate): void {
  if (!from.metrics || !to.metrics) return;
  const diff = st.goal.params.filter((x) => from.params[x.name] !== to.params[x.name]);
  if (diff.length !== 1) return;
  const prm = diff[0];
  const dx = to.params[prm.name] - from.params[prm.name];
  const slopes: Record<string, number> = {};
  for (const k of Object.keys(METRICS)) slopes[k] = r6(((to.metrics[k] ?? 0) - (from.metrics[k] ?? 0)) / dx);
  st.opt.sens[prm.name] = slopes;
}

export interface Move { param: string; dir: 1 | -1; from: number; to: number; predicted?: number; why: string }

function predict(st: RunState, best: Candidate, prm: ParamInfo, to: number): number | undefined {
  const sens = st.opt.sens[prm.name];
  if (!sens || !best.metrics) return undefined;
  const dx = to - best.params[prm.name];
  let delta = 0;
  for (const o of st.goal.objectives) {
    const v = best.metrics[o.metric] ?? 0;
    delta += penaltyOf(o, v + (sens[o.metric] ?? 0) * dx) - penaltyOf(o, v);
  }
  return r6(delta);
}

/** 选下一步：已知敏感度且预测能降惩罚的走法优先；否则按参数表顺序探测（先减后增）；都试过就缩小步长；步长到底即收敛。 */
export function chooseMove(st: RunState): Move | { converged: true; why: string } {
  const best = cand(st, st.best)!;
  const g = st.goal;
  const top = best.violations?.[0];
  for (let round = 0; round < 6; round++) {
    const known: Move[] = [];
    const unknown: Move[] = [];
    for (const prm of g.params) {
      for (const dir of [-1, 1] as const) {
        if (st.opt.tried.includes(`${prm.name}:${dir}`)) continue;
        const from = best.params[prm.name];
        const to = clampParam(prm, from + dir * st.opt.step[prm.name]);
        if (to === from) continue;
        const pr = predict(st, best, prm, to);
        if (pr === undefined) unknown.push({ param: prm.name, dir, from, to, why: '' });
        else if (pr < -1e-9) known.push({ param: prm.name, dir, from, to, predicted: pr, why: '' });
      }
    }
    known.sort((a, b) => a.predicted! - b.predicted!);
    const pickKnown = known[0];
    if (pickKnown) {
      const s = st.opt.sens[pickKnown.param];
      const lead = top ? `最突出的问题：${fmtV(top)}（惩罚 ${top.penalty}）。` : '';
      const slope = top ? `实测 d(${top.metric})/d(${pickKnown.param}) = ${s[top.metric]}` : `实测敏感度已知`;
      return { ...pickKnown, why: `${lead}${slope}，线性预测 ${pickKnown.param} ${pickKnown.from}→${pickKnown.to} 使总惩罚变化 ${pickKnown.predicted}` };
    }
    const probe = unknown[0];
    if (probe) {
      const lead = top ? `最突出的问题：${fmtV(top)}（惩罚 ${top.penalty}）。` : '';
      return { ...probe, why: `${lead}尚无 ${probe.param} 的实测敏感度：按步长 ${st.opt.step[probe.param]} ${probe.dir < 0 ? '减小' : '增大'}探测（参数表顺序，先减后增）` };
    }
    const shrinkable = g.params.filter((x) => st.opt.step[x.name] / 2 >= x.minStep);
    if (!shrinkable.length) break;
    for (const x of shrinkable) st.opt.step[x.name] = x.integer ? Math.max(1, Math.round(st.opt.step[x.name] / 2)) : r6(st.opt.step[x.name] / 2);
    st.opt.tried = [];
  }
  return { converged: true, why: '所有参数在最小步长下的两个方向都已试过或被预测无益' };
}

export function terminalReason(st: RunState): { reason: string; detail: string } | undefined {
  const best = cand(st, st.best)!;
  if (best.score === 0) {
    const sc = samplingScope(st, best);
    return { reason: 'goal_met', detail: `最佳 ${best.id} 在采样集（${sc.variants!.join('+')} × ${sc.ticks!.length} 个时刻，共 ${sc.frames} 帧）上满足全部目标；采样之外的 tick 未验证` };
  }
  if (st.evaluations >= st.goal.budget.maxEvaluations) return { reason: 'budget_exhausted', detail: `已评估 ${st.evaluations} 个候选，达到上限 ${st.goal.budget.maxEvaluations}` };
  if (st.opt.noImprove >= st.goal.budget.patience) return { reason: 'no_improvement', detail: `连续 ${st.opt.noImprove} 个候选没有改善（耐心 ${st.goal.budget.patience}）` };
  return undefined;
}

export function terminate(ctx: Ctx, reason: string, detail: string): void {
  const st = ctx.state;
  const best = cand(st, st.best)!;
  const base = cand(st, st.baseline)!;
  st.status = reason === 'cancelled' ? 'cancelled' : 'finished';
  st.pausedFrom = undefined;
  st.terminal = { reason, seq: st.seq + 1, detail };
  const improved = best.id !== base.id;
  const rv = currentReview(ctx.p, st, best.id);
  const passed = reviewPassedAll(rv);
  emit(ctx, 'terminated', {
    reason, detail, best: best.id, baseline: base.id, bestScore: best.score, baselineScore: base.score, improved,
    scope: samplingScope(st, best),
    recommendation: improved
      ? `${passed ? '' : `先 iterate_control {"action":"review"} 逐 tick 复核 ${best.id}（得分只覆盖采样帧）；`}iterate_apply 把 ${best.id} 写回源文件并出版本，然后 export / verify_package`
      : '没有优于基线的候选：保持源文件不变（无需 apply）',
  });
}

/** 优化器走一步后记账（接受则放大该参数步长并清空已试列表）。 */
export function afterOptimizerStep(st: RunState, mv: Move, improved: boolean): void {
  if (improved) {
    const prm = st.goal.params.find((x) => x.name === mv.param)!;
    const grown = st.opt.step[mv.param] * 1.5;
    st.opt.step[mv.param] = prm.integer ? Math.max(1, Math.round(Math.min(grown, (prm.max - prm.min) / 2))) : r6(Math.min(grown, (prm.max - prm.min) / 2));
    st.opt.tried = [];
    st.opt.noImprove = 0;
  } else {
    st.opt.tried.push(`${mv.param}:${mv.dir}`);
    st.opt.noImprove += 1;
  }
}

// ---------------- 写回源文件（apply）与回退 ----------------

const NUM = /^-?\d+(?:\.\d+)?(?:[eE][+-]?\d+)?/;

export function fmtNum(v: number): string {
  if (Number.isInteger(v)) return String(v);
  const s = String(Number(v.toPrecision(8)));
  return /e/i.test(s) ? v.toFixed(8).replace(/0+$/, '') : s;
}

/** 在原文本里只替换数字本身，保留格式；找不到位置时退回整文件重写。 */
export function editNumbers(text: string, edits: { pointer: string; value: number }[]): string {
  const parsed = parseWithPositions(text);
  const lineStarts = [0];
  for (let i = 0; i < text.length; i++) if (text[i] === '\n') lineStarts.push(i + 1);
  const spans: { at: number; len: number; value: number }[] = [];
  for (const e of edits) {
    const pos = parsed.positions.get(e.pointer);
    if (!pos) return rewrite(parsed.value, edits);
    let i = lineStarts[pos.line - 1] + pos.column - 1;
    if (text[i] === '"') {
      i++;
      while (i < text.length && text[i] !== '"') i += text[i] === '\\' ? 2 : 1;
      i++;
      while (/\s/.test(text[i])) i++;
      if (text[i] !== ':') return rewrite(parsed.value, edits);
      i++;
      while (/\s/.test(text[i])) i++;
    }
    const m = NUM.exec(text.slice(i, i + 64));
    if (!m) return rewrite(parsed.value, edits);
    spans.push({ at: i, len: m[0].length, value: e.value });
  }
  let out = text;
  for (const s of spans.sort((a, b) => b.at - a.at)) out = out.slice(0, s.at) + fmtNum(s.value) + out.slice(s.at + s.len);
  return out;
}

function rewrite(doc: unknown, edits: { pointer: string; value: number }[]): string {
  const d = structuredClone(doc);
  for (const e of edits) setAt(d, e.pointer, e.value);
  return JSON.stringify(d, null, 2) + '\n';
}

export interface ApplyResult { files: { file: string; before: string; after: string; mode: 'restored' | 'edited' | 'unchanged' }[]; diff: ReturnType<typeof paramDiff>; verified: boolean }

export function writeCandidate(ctx: Ctx, c: Candidate): ApplyResult {
  const { state: st } = ctx;
  const g = st.goal;
  const fresh = Project.open(ctx.p.root, ctx.p.ws);
  const run = new eng.Run(fresh, '.');
  const content = eng.content(run, g.variant);
  if (!content.ok || !content.scene || !content.map) throw new ToolError('content_invalid', '当前内容合成失败，不写回', EXIT.INVALID);
  const current: Record<string, number> = {};
  const byFile = new Map<string, { pointer: string; value: number }[]>();
  for (const prm of g.params) {
    const ptr = resolveIdPointer(content.scene, prm.pointer);
    if (typeof ptr !== 'string') throw new ToolError('param_unresolved', `${prm.name}: ${ptr.error}`, EXIT.INVALID);
    current[prm.name] = getAt(content.scene, ptr) as number;
    const ref = content.map.map(ptr);
    if (!ref || !ref.file.endsWith('.json')) throw new ToolError('param_unmapped', `参数 ${prm.name} 无法映射回 JSON 源文件`, EXIT.INVALID);
    if (current[prm.name] === c.params[prm.name]) continue;
    if (!byFile.has(ref.file)) byFile.set(ref.file, []);
    byFile.get(ref.file)!.push({ pointer: ref.pointer, value: c.params[prm.name] });
  }
  const diff = paramDiff(g, current, c.params);
  const restoreAll = c.id === st.baseline;
  const touched = new Set<string>([...byFile.keys(), ...(restoreAll ? Object.keys(st.originals) : [])]);
  const files: ApplyResult['files'] = [];
  ensureDir(path.join(ctx.dir, 'originals'));
  for (const file of [...touched].sort()) {
    const abs = fresh.resolve(file, true);
    const before = fileSha256(abs);
    if (!st.originals[file]) {
      const stored = `originals/${String(Object.keys(st.originals).length).padStart(2, '0')}.bin`;
      copyFileSync(abs, path.join(ctx.dir, stored));
      st.originals[file] = { sha256: before, stored };
    }
    const orig = st.originals[file];
    let mode: 'restored' | 'edited' | 'unchanged';
    if (restoreAll && st.written[file] === before) {
      writeAtomic(abs, readFileSync(path.join(ctx.dir, orig.stored)));
      mode = 'restored';
    } else if (byFile.has(file)) {
      writeAtomic(abs, editNumbers(readFileSync(abs, 'utf8'), byFile.get(file)!));
      mode = 'edited';
    } else mode = 'unchanged';
    const after = fileSha256(abs);
    st.written[file] = after;
    files.push({ file, before: before.slice(0, 12), after: after.slice(0, 12), mode });
  }
  // 写回后核对：重新合成，参数值必须与候选一致
  const check = new eng.Run(Project.open(ctx.p.root, ctx.p.ws), '.');
  const c2 = eng.content(check, g.variant);
  const verified = !!c2.ok && g.params.every((prm) => {
    const ptr = resolveIdPointer(c2.scene, prm.pointer);
    return typeof ptr === 'string' && getAt(c2.scene, ptr) === c.params[prm.name];
  });
  st.sources = sourceShas(Project.open(ctx.p.root, ctx.p.ws), goalVariants(g), g.shot, g.output);
  return { files, diff, verified };
}

/** 新运行：解析目标 → 建目录 → 评估基线。 */
export function createRun(p: Project, goal: Goal, runId: string): string {
  const dir = runDir(p, runId);
  if (existsSync(dir)) throw new ToolError('run_exists', `运行 ${runId} 已存在：换一个 runId，或用 iterate_status / iterate_auto 继续它`, EXIT.USAGE);
  ensureDir(dir);
  const state: RunState = {
    schema: RUN_SCHEMA, schemaVersion: SCHEMA_VERSION, runId, createdAt: now(), project: { id: p.manifest.id },
    status: 'ready', goal, seq: 0, step: 0, evaluations: 0, epoch: 0, baseline: 'c000', best: 'c000',
    sources: sourceShas(p, goalVariants(goal), goal.shot, goal.output), originals: {}, written: {},
    sampling: samplingOf(goal, 0), samplingHistory: [], reviews: [],
    opt: { step: Object.fromEntries(goal.params.map((x) => [x.name, x.step])), sens: {}, tried: [], noImprove: 0 },
    candidates: [],
  };
  writeJson(path.join(dir, 'run.json'), scrub(state, scrubRoots(p)));
  return dir;
}

export function evaluateBaseline(ctx: Ctx, kind: 'baseline' | 'rebase' | 'resample', actor: Actor, reason: string, given?: Record<string, number>): { candidate: Candidate; result: EvalResult } {
  const st = ctx.state;
  const g = st.goal;
  const cid = nextCandidateId(st);
  const values = given ?? Object.fromEntries(g.params.map((x) => [x.name, kind === 'baseline' ? x.initial : currentValues(ctx)[x.name]]));
  const c: Candidate = { id: cid, step: st.step, epoch: st.epoch, actor, kind, params: values, status: 'failed', decision: kind === 'baseline' ? 'baseline' : 'rebased', decisionReason: '', reason, sampling: currentSampling(st).id };
  st.candidates.push(c);
  st.inFlight = { step: st.step, candidate: cid };
  emit(ctx, 'step_started', { step: st.step, candidate: cid, actor, kind, paramDiff: [], reason });
  let r: EvalResult;
  try {
    r = evaluateValues(ctx, values, cid);
  } catch (e) {
    closeInfra(ctx, c, e);
    if (kind === 'baseline') {
      st.status = 'finished';
      st.terminal = { reason: 'baseline_failed', seq: st.seq + 1, detail: c.decisionReason };
      emit(ctx, 'terminated', { reason: 'baseline_failed', detail: c.decisionReason, best: cid, improved: false });
    }
    throw e;
  }
  st.inFlight = undefined;
  st.evaluations += 1;
  st.step += 1;
  if (!r.ok) {
    c.error = r.error;
    c.decisionReason = `${kind === 'baseline' ? '基线' : '新基线'}评估失败：${r.error?.message}`;
    emit(ctx, 'step_failed', { step: c.step, candidate: cid, error: r.error, decision: c.decision, decisionReason: c.decisionReason });
    return { candidate: c, result: r };
  }
  Object.assign(c, { status: 'evaluated', score: r.score, metrics: r.metrics, violations: r.violations, sheet: r.sheet });
  c.decisionReason = kind === 'baseline' ? `基线：得分 ${r.score}（0 = 全部目标满足）`
    : kind === 'resample' ? `新采样集 ${currentSampling(st).id}（第 ${st.epoch} 代）上重评基线参数：得分 ${r.score}；旧采样集上的得分不再与之比较`
    : `采纳当前源文件为新基线（第 ${st.epoch} 代）：得分 ${r.score}；之前候选的度量不再与之比较`;
  st.best = cid;
  st.baseline = cid;
  writeJson(path.join(ctx.dir, cid, 'candidate.json'), scrub({ ...c, ticks: r.ticks, frames: r.frames, perVariant: r.perVariant, sceneShas: r.sceneShas, simulation: r.simulation, diagnostics: r.diagnostics.slice(0, 20), sceneSha: r.sceneSha?.slice(0, 16) }, scrubRoots(ctx.p)));
  emit(ctx, 'step_completed', { step: c.step, candidate: cid, actor, kind, metrics: r.metrics, score: r.score, violations: r.violations, preview: { after: r.sheet, frames: r.frames }, decision: c.decision, decisionReason: c.decisionReason, best: st.best, sampling: c.sampling });
  return { candidate: c, result: r };
}

export function currentValues(ctx: Ctx): Record<string, number> {
  const fresh = Project.open(ctx.p.root, ctx.p.ws);
  const c = eng.content(new eng.Run(fresh, '.'), ctx.state.goal.variant);
  if (!c.ok || !c.scene) throw new ToolError('content_invalid', '当前内容合成失败', EXIT.INVALID, { diagnostics: c.diagnostics.slice(0, 10) });
  const out: Record<string, number> = {};
  for (const prm of ctx.state.goal.params) {
    const ptr = resolveIdPointer(c.scene, prm.pointer);
    const v = typeof ptr === 'string' ? getAt(c.scene, ptr) : undefined;
    if (typeof v !== 'number') throw new ToolError('param_unresolved', `参数 ${prm.name}（${prm.pointer}）在当前内容里已不是数字`, EXIT.INVALID);
    out[prm.name] = v;
  }
  return out;
}

export function adoptSources(ctx: Ctx, by: string): { candidate: Candidate; result: EvalResult } {
  const st = ctx.state;
  const files = conflictFiles(ctx);
  const values = currentValues(ctx);
  for (const prm of st.goal.params) {
    if (values[prm.name] < prm.min || values[prm.name] > prm.max) throw new ToolError('param_out_of_bounds', `当前源文件里 ${prm.name}=${values[prm.name]} 超出本次运行允许的范围 [${prm.min}, ${prm.max}]：不能采纳为基线（改回范围内，或 cancel 后用新参数表重开）`, EXIT.USAGE, { param: prm.name });
  }
  const prev = structuredClone({ sources: st.sources, epoch: st.epoch, originals: st.originals, written: st.written, applied: st.applied, terminal: st.terminal, opt: st.opt, status: st.status, baseline: st.baseline, best: st.best, pausedFrom: st.pausedFrom });
  const fresh = Project.open(ctx.p.root, ctx.p.ws);
  st.sources = sourceShas(fresh, goalVariants(st.goal), st.goal.shot, st.goal.output);
  st.epoch += 1;
  // 新基线就是人改过的当前文件：回退以它为准，不再还原首次写回前的字节
  st.originals = {};
  st.written = {};
  st.applied = undefined;
  st.terminal = undefined;
  st.opt.tried = [];
  st.opt.noImprove = 0;
  st.opt.sens = {};
  st.status = 'ready';
  st.pausedFrom = undefined;
  const restore = () => {
    Object.assign(st, structuredClone(prev));
    saveState(ctx);
  };
  let out: { candidate: Candidate; result: EvalResult };
  try {
    out = evaluateBaseline(ctx, 'rebase', by === 'human' ? 'human' : 'external-model', `采纳运行之外的修改（${files.map((f) => f.file).join(', ') || '无差异'}）`);
  } catch (e) {
    restore();
    throw e;
  }
  if (out.candidate.status !== 'evaluated') {
    restore();
    return out;
  }
  emit(ctx, 'rebased', { epoch: st.epoch, files, by, baseline: st.baseline, detail: '以当前源文件为新基线；敏感度与已试列表清空，之后回退以它为准' });
  return out;
}

/** 消费待处理的控制请求（step/auto 进锁后先调）：cancel → 终止；pause → 暂停。返回生效的请求。 */
export function consumeControl(ctx: Ctx): 'pause' | 'cancel' | undefined {
  const st = ctx.state;
  const ctl = readControl(ctx.dir);
  if (!ctl.request) return undefined;
  writeControl(ctx.dir, {});
  if (ctl.request === 'cancel' && st.status !== 'cancelled') {
    terminate(ctx, 'cancelled', `由 ${ctl.by ?? 'client'} 取消`);
    return 'cancel';
  }
  if (ctl.request === 'pause' && (st.status === 'ready' || st.status === 'finished')) {
    // 已结束的运行也能暂停（挡住之后的复核/换采样集）；resume 回到 finished
    if (st.status === 'finished') st.pausedFrom = 'finished';
    st.status = 'paused';
    emit(ctx, 'paused', { by: ctl.by ?? 'client', requestedAt: ctl.at, best: st.best, from: st.pausedFrom });
    return 'pause';
  }
  return undefined;
}
