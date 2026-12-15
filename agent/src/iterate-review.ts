/**
 * 逐 tick 复核（iterate_control action:"review"）与换采样集（action:"resample"）。
 *
 * 普通评估只在采样集（变体 × 少量采样时刻）上出帧，得分 0 只说明这些帧满足目标。复核对一个已评估候选
 * 按整数 tick 逐帧出图度量（可选变体、范围、步长），用同一组目标判定：
 *  - passed：所选变体的 0..durationTicks 每个整数 tick 都扫完且全部目标满足；
 *  - failed：任何一帧超出「取各帧最大值」类目标的上限（与未扫的帧无关即可判定），或扫完整段后其他目标不满足，或候选在某变体上无效；
 *  - incomplete：其余情况（预算截断、范围不全、步长 > 1、暂停/取消/冲突/中断），不下整段结论。
 * 复核不产生候选、不动最佳/得分/预算/敏感度，不改源文件、不写回、不导出；结果写在 reviews/<id>/。
 * 失败时给出新采样集（加入各失败项的最差 tick 与失败变体）：resample 在本运行里用它重评基线与原候选
 * （新 epoch，旧采样集上的得分不再比较），或用 next-goal.json 另开一轮。
 */
import path from 'node:path';
import * as be from './backend.ts';
import { METRICS, combineVariants, contactSheet, evaluate as score, penaltyOf, type Objective, type TickMetrics } from './iterate-metrics.ts';
import * as it from './iterate.ts';
import { writePng } from './png.ts';
import { Project } from './project.ts';
import type { ReviewSummary } from './iterate.ts';
import { EXIT, ToolError, ensureDir, sha256, stableStringify, tryReadJson, writeJson } from './util.ts';

export const REVIEW_SCHEMA = 'studio-agent.iteration.review';
export const DEFAULT_REVIEW_FRAMES = 240;
export const MAX_REVIEW_FRAMES = 4000;
const CHUNK = 20;
const EVIDENCE_MAX = 8;

export interface ReviewArgs {
  candidate?: string;
  variants?: string[];
  from?: number;
  to?: number;
  every?: number;
  maxFrames?: number;
  review?: string;
  by: string;
}

type Verdict = 'passed' | 'failed' | 'incomplete';

interface ReviewRecord {
  schema: string;
  schemaVersion: 1;
  runId: string;
  reviewId: string;
  createdAt: string;
  updatedAt: string;
  candidate: string;
  params: Record<string, number>;
  candidateSampling?: string;
  epoch: number;
  objectives: Objective[];
  shot: string;
  output: string;
  variants: string[];
  range: { from: number; to: number | 'end'; every: number };
  durations: Record<string, number>;
  bindings: { sources: string; scenes: Record<string, string> };
  ticks: Record<string, TickMetrics[]>;
  frames: Record<string, Record<string, string>>;
  errors: { variant: string; code: string; message: string }[];
  /** variants:["*"] 时跳过的变体（参数来源与主变体不同，写回改不到，复核不代表写回结果） */
  skipped?: { variant: string; problems: string[] }[];
  calls: number;
  verdict: Verdict | 'running';
  stoppedBy?: string;
  result?: ReturnType<typeof judge>;
}

const r6 = (x: number) => Math.round(x * 1e6) / 1e6;
const now = () => new Date().toISOString();

function reviewDir(ctx: it.Ctx, id: string): string {
  if (!/^r\d{3,}$/.test(id)) throw new ToolError('usage', `review "${id}" 不合法（形如 r001）`);
  return path.join(ctx.dir, 'reviews', id);
}

export function loadReview(ctx: it.Ctx, id: string): ReviewRecord {
  const rec = tryReadJson<ReviewRecord>(path.join(reviewDir(ctx, id), 'review.json'));
  if (!rec) throw new ToolError('unknown_review', `运行 ${ctx.state.runId} 没有复核 ${id}`, EXIT.USAGE, { reviews: (ctx.state.reviews ?? []).map((r) => r.id) });
  return rec;
}

function saveReview(ctx: it.Ctx, rec: ReviewRecord): void {
  rec.updatedAt = now();
  writeJson(path.join(reviewDir(ctx, rec.reviewId), 'review.json'), it.scrub(rec, [ctx.p.root, be.STUDIO_ROOT].sort((a, b) => b.length - a.length)));
}

function resolveCandidate(st: it.RunState, ref: string): it.Candidate {
  const id = ref === 'best' ? st.best : ref === 'baseline' ? st.baseline : ref;
  const c = it.cand(st, id);
  if (!c) throw new ToolError('unknown_candidate', `没有候选 ${ref}`, EXIT.USAGE, { candidates: st.candidates.map((x) => x.id) });
  if (c.status !== 'evaluated') throw new ToolError('candidate_failed', `候选 ${c.id} 没有成功评估，不能复核`, EXIT.USAGE);
  return c;
}

/** 某变体要扫的整数 tick（升序）。 */
function requested(rec: ReviewRecord, variant: string): number[] {
  const dur = rec.durations[variant];
  const to = rec.range.to === 'end' ? dur : Math.min(rec.range.to, dur);
  const out: number[] = [];
  for (let t = rec.range.from; t <= to; t += rec.range.every) out.push(t);
  return out;
}

function fullRange(rec: ReviewRecord, variant: string): boolean {
  const dur = rec.durations[variant];
  return rec.range.from === 0 && rec.range.every === 1 && (rec.range.to === 'end' || rec.range.to >= dur);
}

function pending(rec: ReviewRecord, variant: string): number[] {
  const done = new Set(rec.ticks[variant]?.map((t) => t.tick));
  return requested(rec, variant).filter((t) => !done.has(t));
}

function ranges(ticks: number[], every = 1): [number, number][] {
  const out: [number, number][] = [];
  for (const t of [...ticks].sort((a, b) => a - b)) {
    const last = out.at(-1);
    if (last && t - last[1] <= every) last[1] = t;
    else out.push([t, t]);
  }
  return out;
}

const fmtRanges = (rs: [number, number][]) => rs.map(([a, b]) => (a === b ? `T${a}` : `T${a}-${b}`)).join(',');

function relevant(metric: string, t: TickMetrics): boolean {
  return metric === 'contrast.mean' ? t.coverage > 0 : true;
}

function tickValue(metric: string, t: TickMetrics): number {
  const key = METRICS[metric]?.perTick;
  return key ? Number(t[key] ?? 0) : 0;
}

type Judged = 'pass' | 'fail' | 'undetermined';

/**
 * 按同一组目标判定已扫的帧：每个变体单独判定，任一变体不满足即该目标失败（不把变体混在一起平均）。
 * 导出给单测用：只读 rec 的 variants / errors / ticks / frames / durations / range / objectives。
 */
export function judgeReview(rec: Pick<ReviewRecord, 'variants' | 'errors' | 'ticks' | 'frames' | 'durations' | 'range' | 'objectives'>) {
  const r = rec as ReviewRecord;
  const variants = rec.variants.filter((v) => !rec.errors.some((e) => e.variant === v));
  const completeV = (v: string) => fullRange(r, v) && pending(r, v).length === 0;
  const complete = rec.errors.length === 0 && rec.variants.every(completeV);
  const scanned = variants.filter((v) => rec.ticks[v]?.length);
  const comb = combineVariants(rec.objectives, Object.fromEntries(scanned.map((v) => [v, rec.ticks[v]])));
  const objectives = rec.objectives.map((o) => {
    const meta = METRICS[o.metric];
    const high = o.max !== undefined; // 坏的方向：有上限看最大，只有下限看最小
    const worstOf = (list: TickMetrics[]) => {
      const xs = list.filter((t) => relevant(o.metric, t));
      if (!xs.length) return undefined;
      const w = xs.reduce((a, b) => ((high ? tickValue(o.metric, b) > tickValue(o.metric, a) : tickValue(o.metric, b) < tickValue(o.metric, a)) ? b : a));
      return { variant: w.variant!, tick: w.tick, value: tickValue(o.metric, w), frame: rec.frames[w.variant!]?.[String(w.tick)] };
    };
    const perVariant: Record<string, number> = {};
    const verdicts: Record<string, Judged> = {};
    const worst: Record<string, ReturnType<typeof worstOf>> = {};
    const failing: Record<string, [number, number][]> = {};
    for (const v of variants) {
      const list = rec.ticks[v] ?? [];
      if (!list.length) {
        verdicts[v] = 'undetermined';
        continue;
      }
      const value = comb.perVariant[v][o.metric];
      perVariant[v] = value;
      worst[v] = worstOf(list);
      if (meta.agg === 'max' && o.max !== undefined) {
        const bad = list.filter((t) => tickValue(o.metric, t) > o.max!).map((t) => t.tick);
        if (bad.length) failing[v] = ranges(bad, rec.range.every);
      }
      const done = completeV(v);
      const minOk = o.min === undefined || value >= o.min;
      if (meta.agg === 'max') verdicts[v] = failing[v] ? 'fail' : done ? (minOk ? 'pass' : 'fail') : o.max === undefined && minOk ? 'pass' : 'undetermined';
      else verdicts[v] = done ? (penaltyOf(o, value) > 0 ? 'fail' : 'pass') : 'undetermined';
    }
    const vs = Object.values(verdicts);
    const verdict: Judged = vs.some((x) => x === 'fail') ? 'fail' : vs.length && vs.every((x) => x === 'pass') ? 'pass' : 'undetermined';
    const value = scanned.length ? comb.metrics[o.metric] : undefined;
    const bound = o.max !== undefined && value !== undefined && value > o.max ? 'max' : o.min !== undefined ? 'min' : 'max';
    const limit = bound === 'max' ? o.max : o.min;
    return {
      metric: o.metric, agg: meta.agg, min: o.min, max: o.max, value, perVariant, verdicts, verdict,
      worst, failingTicks: Object.keys(failing).length ? failing : undefined,
      excess: verdict === 'fail' && value !== undefined && limit !== undefined ? r6(Math.abs(value - limit)) : undefined,
      note: verdict === 'undetermined' ? (meta.agg === 'max' ? '已扫的帧没有超出；未扫的帧不能排除' : '平均/比例类目标按变体判定，只有扫完该变体整段（每个整数 tick）才能判定') : undefined,
    };
  });
  const failed = rec.errors.length > 0 || objectives.some((o) => o.verdict === 'fail');
  const verdict: Verdict = failed ? 'failed' : complete && objectives.every((o) => o.verdict === 'pass') ? 'passed' : 'incomplete';
  const verified = Object.fromEntries(rec.variants.map((v) => {
    const req = rec.durations[v] !== undefined ? requested(r, v) : [];
    const done = (rec.ticks[v] ?? []).map((t) => t.tick);
    return [v, { duration: rec.durations[v], requested: { from: rec.range.from, to: rec.range.to === 'end' ? rec.durations[v] : Math.min(rec.range.to, rec.durations[v] ?? rec.range.to), every: rec.range.every, frames: req.length }, done: done.length, ticks: fmtRanges(ranges(done, rec.range.every)), wholeSegment: fullRange(r, v) && done.length === req.length && req.length > 0, error: rec.errors.find((e) => e.variant === v) }];
  }));
  const done = Object.values(verified).reduce((a, x) => a + x.done, 0);
  const total = Object.values(verified).reduce((a, x) => a + (x.error ? 0 : x.requested.frames), 0);
  return { verdict, complete, objectives, verified, frames: { done, total, remaining: total - done }, score: complete && scanned.length ? score(rec.objectives, comb.metrics).score : undefined };
}

const judge = judgeReview;

/** 失败项（按严重程度）：每个失败目标 × 失败变体；value 是该变体上的度量值，tick/frame 是证据帧（最差的一帧）。 */
export function failedFrames(rec: Pick<ReviewRecord, 'objectives'>, j: ReturnType<typeof judge>) {
  const out: { metric: string; variant: string; tick: number; value: number; tickValue: number; bound: 'min' | 'max'; limit: number; severity: number; frame?: string; failingTicks?: string }[] = [];
  for (const o of j.objectives) {
    if (o.verdict !== 'fail') continue;
    const obj = rec.objectives.find((x) => x.metric === o.metric)!;
    for (const [v, vd] of Object.entries(o.verdicts)) {
      const w = o.worst[v];
      if (vd !== 'fail' || !w) continue;
      const value = o.perVariant[v];
      const bound = obj.max !== undefined && value > obj.max ? 'max' : 'min';
      const seg = o.failingTicks?.[v];
      out.push({ metric: o.metric, variant: v, tick: w.tick, value, tickValue: w.value, bound, limit: (bound === 'max' ? obj.max : obj.min)!, severity: r6(penaltyOf(obj, value)), frame: w.frame, failingTicks: seg ? fmtRanges(seg) : undefined });
    }
  }
  return out.sort((a, b) => b.severity - a.severity);
}

/**
 * 反馈给下一轮的采样集：沿用原采样时刻，加入每个失败目标 × 变体的每段失败区间里最差的 tick，并加入失败的变体。
 * 受采样集上限约束（时刻 ≤ 24、变体×时刻 ≤ 48），按严重程度取。
 */
function nextSampling(ctx: it.Ctx, rec: ReviewRecord, j: ReturnType<typeof judge>) {
  const g = ctx.state.goal;
  const fails = j.objectives.filter((o) => o.verdict === 'fail');
  if (!fails.length) return undefined;
  const picks: { tick: number; variant: string; severity: number }[] = [];
  for (const o of fails) {
    const obj = rec.objectives.find((x) => x.metric === o.metric)!;
    for (const v of rec.variants) {
      if (o.verdicts[v] !== 'fail') continue;
      const list = rec.ticks[v] ?? [];
      const segs = o.failingTicks?.[v];
      if (segs) {
        for (const [a, b] of segs) {
          const w = list.filter((t) => t.tick >= a && t.tick <= b).reduce((x, y) => (tickValue(o.metric, y) > tickValue(o.metric, x) ? y : x));
          picks.push({ tick: w.tick, variant: v, severity: penaltyOf(obj, tickValue(o.metric, w)) });
        }
      } else if (o.worst[v]) picks.push({ tick: o.worst[v]!.tick, variant: v, severity: penaltyOf(obj, o.perVariant[v]) });
    }
  }
  picks.sort((a, b) => b.severity - a.severity);
  const variants = [...new Set([...it.goalVariants(g), ...picks.map((p) => p.variant)])];
  const dur = rec.durations[g.variant] ?? Math.min(...Object.values(rec.durations));
  const have = new Set(it.resolveTicks(g.ticks, dur));
  const ticks: (string | number)[] = [...g.ticks];
  const added: number[] = [];
  const dropped: number[] = [];
  for (const p of picks) {
    if (have.has(p.tick)) continue;
    if (have.size + 1 > it.MAX_SAMPLE_TICKS || variants.length * (have.size + 1) > it.MAX_SAMPLE_FRAMES) {
      dropped.push(p.tick);
      continue;
    }
    have.add(p.tick);
    ticks.push(p.tick);
    added.push(p.tick);
  }
  const addedVariants = variants.filter((v) => !it.goalVariants(g).includes(v));
  if (!added.length && !addedVariants.length) return { variants, ticks, added, addedVariants, dropped, note: '失败帧已在采样集里（或采样集已满）：换采样集无助于发现问题，直接按失败帧调参' };
  return { variants, ticks, added, addedVariants, dropped: dropped.length ? [...new Set(dropped)] : undefined, id: sha256(stableStringify({ variants, ticks })).slice(0, 12) };
}

function writeNextGoal(ctx: it.Ctx, rec: ReviewRecord, ns: NonNullable<ReturnType<typeof nextSampling>>): string {
  const g = ctx.state.goal;
  const goal = {
    format: 'studio-agent-iterate-goal', formatVersion: 1,
    description: `${g.description}${g.description ? ' ' : ''}[逐 tick 复核 ${ctx.state.runId}/${rec.reviewId} 的失败帧已加入采样集]`.slice(0, 2000),
    variant: g.variant, ...(ns.variants.length > 1 ? { variants: ns.variants } : {}), shot: g.shot, output: g.output, ticks: ns.ticks,
    objectives: g.objectives,
    params: g.params.map((x) => ({ name: x.name, pointer: x.pointer, min: x.min, max: x.max, step: x.step, minStep: x.minStep, ...(x.integer ? { integer: true } : {}), ...(x.note ? { note: x.note } : {}) })),
    budget: g.budget,
  };
  const file = path.join(reviewDir(ctx, rec.reviewId), 'next-goal.json');
  writeJson(file, goal);
  return ctx.run.rel(file);
}

/** 证据：失败帧（无失败时取各目标最接近上限的帧）的成片与诊断图，联系表 + 单帧诊断图。 */
function writeEvidence(ctx: it.Ctx, rec: ReviewRecord, j: ReturnType<typeof judge>, fails: ReturnType<typeof failedFrames>) {
  const picks: { variant: string; tick: number; why: string }[] = fails.map((f) => ({ variant: f.variant, tick: f.tick, why: `${f.metric}=${f.value} ${f.bound === 'max' ? '>' : '<'} ${f.limit}` }));
  if (!picks.length) {
    for (const o of j.objectives) for (const w of Object.values(o.worst)) if (w && o.max !== undefined) picks.push({ variant: w.variant, tick: w.tick, why: `${o.metric} 最高 ${w.value}（上限 ${o.max}）` });
  }
  const seen = new Set<string>();
  const uniq = picks.filter((p) => !seen.has(`${p.variant}@${p.tick}`) && seen.add(`${p.variant}@${p.tick}`)).slice(0, EVIDENCE_MAX);
  if (!uniq.length) return undefined;
  const dir = reviewDir(ctx, rec.reviewId);
  const cols: { full: any; mask: any }[] = [];
  const frames: { variant: string; tick: number; why: string; frame?: string; mask: string }[] = [];
  const preps = new Map<string, it.Prepared>();
  for (const p of uniq) {
    let prep = preps.get(p.variant);
    if (!prep) {
      const pr = it.prepareCandidate(ctx, rec.params, p.variant);
      if (!pr.ok) continue;
      prep = pr.prep;
      preps.set(p.variant, prep);
    }
    const m = it.measureTicks(ctx, prep, [p.tick], true);
    const name = `${p.variant}-t${p.tick}-mask.png`;
    writePng(path.join(dir, name), m.cols![0].mask);
    cols.push(m.cols![0]);
    frames.push({ ...p, frame: m.frames[0], mask: ctx.run.rel(path.join(dir, name)) });
  }
  if (!cols.length) return undefined;
  writePng(path.join(dir, 'sheet.png'), contactSheet(cols));
  return { sheet: ctx.run.rel(path.join(dir, 'sheet.png')), frames, legend: '上排成片，下排诊断图（橙=粒子，红=粒子盖住主体，品红=过曝，蓝线=3% 边带）；从左到右按严重程度' };
}

function controlStop(ctx: it.Ctx): string | undefined {
  const req = it.readControl(ctx.dir).request;
  if (!req) return undefined;
  it.consumeControl(ctx);
  it.writeControl(ctx.dir, {});
  return req === 'cancel' ? 'cancelled' : 'paused';
}

function bindingKey(ctx: it.Ctx, rec: Pick<ReviewRecord, 'params' | 'variants'>): string {
  return it.candidateSceneKey(Project.open(ctx.p.root, ctx.p.ws), ctx.state.goal, rec.params, rec.variants);
}

export function runReview(ctx: it.Ctx, args: ReviewArgs) {
  const st = ctx.state;
  const g = st.goal;
  if (st.status === 'conflict') throw new ToolError('source_conflict', '源文件与运行记录冲突：先 adopt_sources 或 cancel，再复核', EXIT.USAGE);
  const pre = controlStop(ctx);
  if (pre) return { started: false as const, stoppedBy: pre };
  if (st.status === 'paused' && args.by !== 'human') throw new ToolError('run_paused', '运行已暂停：复核会出帧，暂停期间只接受人工（by:"human"）发起，或先 resume', EXIT.USAGE);
  it.guardConflict(ctx);
  let rec: ReviewRecord;
  let continued = false;
  if (args.review) {
    rec = loadReview(ctx, args.review);
    continued = true;
    if (bindingKey(ctx, rec) !== rec.bindings.sources) throw new ToolError('review_stale', `复核 ${rec.reviewId} 开始后源文件变了：已扫的帧不再代表当前内容，重新发起一次复核（不带 review）`, EXIT.USAGE);
  } else {
    const c = resolveCandidate(st, args.candidate ?? 'best');
    const star = args.variants?.length === 1 && args.variants[0] === '*';
    let variants = args.variants?.length ? (star ? ctx.p.pick('variant', '*') : [...new Set(ctx.p.pick('variant', args.variants))]) : it.goalVariants(g);
    let skipped: ReviewRecord['skipped'];
    if (star) {
      const issues = variants.filter((v) => v !== g.variant).flatMap((v) => it.variantParamIssues(ctx.run, v, g.params));
      const bad = [...new Set(issues.map((i) => i.variant))];
      if (bad.length) skipped = bad.map((v) => ({ variant: v, problems: issues.filter((i) => i.variant === v).map((i) => `${i.param}：${i.problem}`) }));
      variants = variants.filter((v) => !bad.includes(v));
    } else it.requireVariantParams(ctx.run, variants.filter((v) => v !== g.variant), g.params, '复核变体');
    const every = args.every ?? 1;
    const from = args.from ?? 0;
    if (!Number.isInteger(every) || every < 1) throw new ToolError('usage', 'every 需要 ≥ 1 的整数');
    if (!Number.isInteger(from) || from < 0) throw new ToolError('usage', 'from 需要 ≥ 0 的整数 tick');
    if (args.to !== undefined && (!Number.isInteger(args.to) || args.to < from)) throw new ToolError('usage', 'to 需要 ≥ from 的整数 tick');
    const id = `r${String((st.reviews?.length ?? 0) + 1).padStart(3, '0')}`;
    rec = {
      schema: REVIEW_SCHEMA, schemaVersion: 1, runId: st.runId, reviewId: id, createdAt: now(), updatedAt: now(),
      candidate: c.id, params: { ...c.params }, candidateSampling: c.sampling, epoch: st.epoch,
      objectives: g.objectives.map((o) => ({ ...o })), shot: g.shot, output: g.output, variants,
      range: { from, to: args.to ?? 'end', every }, durations: {}, bindings: { sources: bindingKey(ctx, { params: c.params, variants }), scenes: {} },
      ticks: {}, frames: {}, errors: [], skipped, calls: 0, verdict: 'running',
    };
  }
  const budget = Math.min(args.maxFrames ?? DEFAULT_REVIEW_FRAMES, MAX_REVIEW_FRAMES);
  // 每个变体：覆盖参数 → 校验（结果绑定场景哈希；续扫时必须一致）
  const preps = new Map<string, it.Prepared>();
  for (const v of rec.variants) {
    if (rec.errors.some((e) => e.variant === v)) continue;
    const pr = it.prepareCandidate(ctx, rec.params, v);
    if (!pr.ok) {
      rec.errors.push({ variant: v, ...pr.error });
      continue;
    }
    const sha = pr.prep.s.sceneSha!.slice(0, 16);
    if (rec.bindings.scenes[v] && rec.bindings.scenes[v] !== sha) throw new ToolError('review_stale', `复核 ${rec.reviewId} 的 ${v} 场景与当前不一致：重新发起一次复核`, EXIT.USAGE);
    rec.bindings.scenes[v] = sha;
    rec.durations[v] = pr.prep.dur;
    if (rec.range.from > pr.prep.dur) throw new ToolError('out_of_range', `from ${rec.range.from} 超出变体 ${v} 的时长 ${pr.prep.dur}`, EXIT.USAGE);
    preps.set(v, pr.prep);
  }
  const queue = rec.variants.filter((v) => preps.has(v)).flatMap((v) => pending(rec, v).map((t) => ({ v, t })));
  const plan = queue.slice(0, budget);
  rec.calls += 1;
  rec.verdict = 'running';
  rec.stoppedBy = undefined;
  st.reviews ??= [];
  let sum = st.reviews.find((r) => r.id === rec.reviewId);
  if (!sum) {
    sum = { id: rec.reviewId, candidate: rec.candidate, epoch: rec.epoch, verdict: 'running', variants: rec.variants, range: { ...rec.range }, frames: { done: 0, total: 0 }, seq: 0, sources: { key: rec.bindings.sources, variants: rec.variants } };
    st.reviews.push(sum);
  }
  sum.verdict = 'running';
  ensureDir(reviewDir(ctx, rec.reviewId));
  saveReview(ctx, rec);
  it.emit(ctx, 'review_started', {
    review: rec.reviewId, candidate: rec.candidate, continued, params: rec.params, variants: rec.variants, range: rec.range, objectives: rec.objectives,
    budget: { maxFrames: budget, planned: plan.length, pending: queue.length, renders: `每帧 1 张成片 + 2 张参考帧（参考帧按内容缓存）` },
    scope: 'dense', best: st.best,
  });
  let stop: string | undefined;
  let infra: unknown;
  // 按变体、每块 ≤ 20 tick 出帧；块之间读暂停/取消请求并检查源文件
  for (let i = 0; i < plan.length && !stop; ) {
    if (i > 0) {
      stop = controlStop(ctx);
      if (stop) break;
      const files = it.conflictFiles(ctx);
      if (files.length) {
        st.status = 'conflict';
        it.emit(ctx, 'conflict', { files, detail: '源文件在运行之外被修改：复核停止，已扫的帧作废前不再续扫', best: st.best });
        stop = 'conflict';
        break;
      }
      if (bindingKey(ctx, rec) !== rec.bindings.sources) {
        stop = 'sources_changed';
        break;
      }
    }
    const v = plan[i].v;
    const chunk: number[] = [];
    while (i < plan.length && plan[i].v === v && chunk.length < CHUNK) chunk.push(plan[i++].t);
    try {
      const m = it.measureTicks(ctx, preps.get(v)!, chunk, false);
      (rec.ticks[v] ??= []).push(...m.per);
      rec.ticks[v].sort((a, b) => a.tick - b.tick);
      const fm = (rec.frames[v] ??= {});
      chunk.forEach((t, k) => (fm[String(t)] = m.frames[k]));
    } catch (e) {
      infra = e;
      stop = 'infrastructure';
      break;
    }
    saveReview(ctx, rec);
  }
  if (!stop && queue.length > plan.length) stop = 'budget';
  const j = judge(rec);
  const fails = failedFrames(rec, j);
  let evidence: ReturnType<typeof writeEvidence>;
  // 冲突/源文件变了时不补证据图：它会按改动后的内容重新合成，和已测的数对不上
  if (!infra && stop !== 'conflict' && stop !== 'sources_changed') {
    try {
      evidence = writeEvidence(ctx, rec, j, fails);
    } catch (e) {
      infra = e;
      stop = 'infrastructure';
    }
  }
  const ns = j.verdict === 'failed' ? nextSampling(ctx, rec, j) : undefined;
  const nextGoal = ns && 'id' in ns ? writeNextGoal(ctx, rec, ns) : undefined;
  rec.verdict = j.verdict;
  rec.stoppedBy = stop ?? 'complete';
  rec.result = j;
  saveReview(ctx, rec);
  const variantVerdicts = Object.fromEntries(rec.variants.map((v) => {
    if (rec.errors.some((e) => e.variant === v) || j.objectives.some((o) => o.verdicts[v] === 'fail')) return [v, 'failed'];
    return [v, j.verified[v]?.wholeSegment && j.objectives.every((o) => o.verdicts[v] === 'pass') ? 'passed' : 'incomplete'];
  })) as ReviewSummary['variantVerdicts'];
  Object.assign(sum, { verdict: j.verdict, stoppedBy: rec.stoppedBy, frames: { done: j.frames.done, total: j.frames.total }, seq: st.seq + 1, variantVerdicts });
  const claim = claimOf(rec, j, fails);
  const ev = it.emit(ctx, 'review_completed', {
    review: rec.reviewId, candidate: rec.candidate, verdict: j.verdict, stoppedBy: rec.stoppedBy, claim,
    version: { scenes: rec.bindings.scenes, applied: st.applied?.candidate === rec.candidate ? st.applied.versionId : undefined },
    verified: j.verified, frames: j.frames,
    failed: j.objectives.filter((o) => o.verdict === 'fail').map((o) => o.metric),
    passed: j.objectives.filter((o) => o.verdict === 'pass').map((o) => o.metric),
    undetermined: j.objectives.filter((o) => o.verdict === 'undetermined').map((o) => o.metric),
    variantVerdicts, unverifiable: rec.skipped,
    worst: fails.slice(0, 6), errors: rec.errors.length ? rec.errors : undefined,
    error: infra ? it.infraError(infra) : undefined, infrastructure: infra ? true : undefined,
    evidence: evidence ? { sheet: evidence.sheet, frames: evidence.frames.map((f) => ({ variant: f.variant, tick: f.tick, frame: f.frame, mask: f.mask })) } : undefined,
    nextSampling: ns, nextGoal, best: st.best,
  });
  if (infra) throw infra;
  return { started: true as const, rec, judged: j, fails, evidence, nextSampling: ns, nextGoal, claim, stoppedBy: rec.stoppedBy, seq: ev.seq, variantVerdicts };
}

function claimOf(rec: ReviewRecord, j: ReturnType<typeof judge>, fails: ReturnType<typeof failedFrames>): string {
  const where = `候选 ${rec.candidate}，机位 ${rec.shot}，输出 ${rec.output}${rec.skipped?.length ? `；未复核 ${rec.skipped.map((x) => x.variant).join(',')}（参数来源不同，写回改不到）` : ''}`;
  if (j.verdict === 'passed') return `逐 tick 复核通过：${Object.entries(j.verified).map(([v, x]) => `${v} T0-${x.duration} 共 ${x.done} 个整数 tick`).join('；')}，全部目标满足（${where}）`;
  if (j.verdict === 'failed') {
    const f = fails[0];
    const head = f ? `最差 ${f.variant} T${f.tick} ${f.metric}=${f.value} ${f.bound === 'max' ? '超上限' : '低于下限'} ${f.limit}` : rec.errors.map((e) => `${e.variant}：${e.code}`).join('；');
    return `逐 tick 复核未通过：${head}；已扫 ${j.frames.done}/${j.frames.total} 帧（${Object.entries(j.verified).map(([v, x]) => `${v} ${x.ticks || '无'}`).join('；')}，${where}）`;
  }
  return `没有整段结论：只扫了 ${j.frames.done}/${j.frames.total} 帧（${Object.entries(j.verified).map(([v, x]) => `${v} ${x.ticks || '无'}${x.wholeSegment ? '' : ''}`).join('；')}）${j.complete ? '' : '，所选范围/步长/进度不覆盖整段每个整数 tick'}；已扫的帧里没有超出上限的（${where}）`;
}

// ---------------- 换采样集 ----------------

export interface ResampleArgs { review?: string; variants?: string[]; ticks?: (string | number)[]; candidate?: string; by: string; addEvaluations?: number }

/**
 * 在本运行里换采样集：新 epoch；用新采样集重评基线参数（仍是 baseline，回退语义不变）与被带过来的候选，
 * 之后的改善判断只与新采样集上的得分比较。旧候选的得分保留在历史里，不再参与比较。
 */
export function resample(ctx: it.Ctx, args: ResampleArgs) {
  const st = ctx.state;
  const g = st.goal;
  const pre = controlStop(ctx);
  if (pre) return { started: false as const, stoppedBy: pre };
  if (st.status === 'paused') throw new ToolError('run_paused', '运行已暂停：先 resume 再换采样集', EXIT.USAGE);
  if (st.status === 'cancelled') throw new ToolError('run_terminated', '运行已取消：用 next-goal.json 另开一轮（iterate_start）', EXIT.USAGE);
  it.guardConflict(ctx);
  let target: { variants: string[]; ticks: (string | number)[] };
  let carryRef: string;
  let fromReview: string | undefined;
  if (args.review) {
    const rec = loadReview(ctx, args.review);
    const ns = rec.result && rec.verdict === 'failed' ? nextSampling(ctx, rec, rec.result) : undefined;
    if (!ns || !('id' in ns)) throw new ToolError('no_next_sampling', `复核 ${rec.reviewId} 没有给出新采样集（结论 ${rec.verdict}${ns?.note ? `；${ns.note}` : ''}）`, EXIT.USAGE);
    target = { variants: ns.variants, ticks: ns.ticks };
    carryRef = args.candidate ?? rec.candidate;
    fromReview = rec.reviewId;
  } else {
    if (!args.variants?.length && !args.ticks?.length) throw new ToolError('usage', 'resample 需要 review（用复核给出的新采样集），或 variants / ticks');
    target = { variants: args.variants?.length ? ctx.p.pick('variant', args.variants) : it.goalVariants(g), ticks: args.ticks?.length ? args.ticks : g.ticks };
    carryRef = args.candidate ?? 'best';
  }
  const carried = resolveCandidate(st, carryRef);
  const variants = [...new Set([g.variant, ...target.variants])];
  it.checkSamplingSize(variants, target.ticks);
  it.requireVariantParams(ctx.run, variants.filter((v) => v !== g.variant), g.params, '新采样集');
  const prevSampling = it.currentSampling(st);
  const next = it.samplingOf({ ...g, variants, ticks: target.ticks }, st.epoch + 1);
  if (next.id === prevSampling.id) throw new ToolError('sampling_unchanged', '新采样集与当前相同', EXIT.USAGE);
  const oldBase = it.cand(st, st.baseline)!;
  const same = g.params.every((x) => oldBase.params[x.name] === carried.params[x.name]);
  const need = same ? 1 : 2;
  const max = g.budget.maxEvaluations + (args.addEvaluations ?? 0);
  if (st.evaluations + need > max) throw new ToolError('budget_insufficient', `换采样集要重评 ${need} 个候选，评估预算剩 ${max - st.evaluations}：带 addEvaluations`, EXIT.USAGE, { evaluations: st.evaluations, maxEvaluations: max });
  const prev = structuredClone({ goal: st.goal, sampling: st.sampling, samplingHistory: st.samplingHistory, sources: st.sources, epoch: st.epoch, opt: st.opt, status: st.status, terminal: st.terminal, baseline: st.baseline, best: st.best });
  g.budget.maxEvaluations = max;
  const restore = () => {
    Object.assign(st, structuredClone(prev));
    it.saveState(ctx);
  };
  (st.samplingHistory ??= []).push({ ...prevSampling, until: st.seq });
  if (variants.length > 1) g.variants = variants;
  else delete g.variants;
  g.ticks = [...target.ticks];
  st.epoch += 1;
  st.sampling = it.samplingOf(g, st.epoch);
  st.sources = it.sourceShas(Project.open(ctx.p.root, ctx.p.ws), variants, g.shot, g.output);
  st.opt = { step: Object.fromEntries(g.params.map((x) => [x.name, x.step])), sens: {}, tried: [], noImprove: 0 };
  st.status = 'ready';
  st.terminal = undefined;
  const actor: it.Actor = args.by === 'human' ? 'human' : 'external-model';
  let base: ReturnType<typeof it.evaluateBaseline>;
  try {
    base = it.evaluateBaseline(ctx, 'resample', actor, `换采样集${fromReview ? `（来自复核 ${fromReview}）` : ''}：在 ${st.sampling.id} 上重评基线参数`, { ...oldBase.params });
  } catch (e) {
    restore();
    throw e;
  }
  if (base.candidate.status !== 'evaluated') {
    restore();
    return { started: true as const, ok: false, baseline: base.candidate };
  }
  it.emit(ctx, 'resampled', {
    epoch: st.epoch, sampling: st.sampling, previous: prevSampling, fromReview, by: args.by, baseline: base.candidate.id, carry: same ? undefined : carried.id,
    detail: `采样集 ${prevSampling.id} → ${st.sampling.id}：之前的得分不再与之比较；敏感度与已试方向清空，步长恢复初始值`,
  });
  let carry: ReturnType<typeof it.runStep> | undefined;
  if (!same) {
    carry = it.runStep(ctx, { values: { ...carried.params }, actor, kind: 'resample', reason: `在新采样集 ${st.sampling.id} 上重评 ${carried.id}（它的旧得分 ${carried.score} 属于采样集 ${carried.sampling}，不比较）`, parent: base.candidate.id });
  }
  return { started: true as const, ok: true, previous: prevSampling, sampling: st.sampling, baseline: base.candidate, carriedFrom: carried.id, carried: carry?.candidate, improved: carry?.improved, fromReview };
}

/** 运行的覆盖范围声明（摘要用）：采样集 + 最佳候选最近一次复核。 */
export function verificationOf(st: it.RunState, p?: Project) {
  const best = it.cand(st, st.best);
  const scope = it.samplingScope(st, best);
  const r = best ? it.currentReview(p, st, best.id) : undefined;
  return {
    ...scope,
    denseReview: r ? { review: r.id, candidate: r.candidate, verdict: r.verdict, stale: r.stale || undefined, stoppedBy: r.stoppedBy, frames: r.frames, variants: r.variants, byVariant: r.byVariant } : undefined,
    claim: r?.stale
      ? `复核 ${r.id} 之后影响画面的内容变了，它的结论（${r.verdict}）不再成立；${scope.note}`
      : r?.verdict === 'passed'
        ? `最佳 ${r.candidate} 已逐 tick 复核通过（${r.variants.join('+')} 整段每个整数 tick，复核 ${r.id}）${Object.entries(r.byVariant).filter(([, x]) => x !== 'passed').map(([v, x]) => `；${v} ${x === 'unreviewed' ? '未复核' : '未整段通过'}`).join('')}；采样得分本身仍只覆盖采样帧`
        : r?.verdict === 'failed'
          ? `最佳 ${r.candidate} 逐 tick 复核 ${r.id} 未通过：采样得分不代表整段`
          : `只覆盖采样帧：${scope.note}`,
  };
}
