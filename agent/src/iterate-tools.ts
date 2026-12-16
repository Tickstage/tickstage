/**
 * iterate_*：把单次创作贯通成可执行、可观察、能暂停接手的迭代。追加在原有工具之后，原工具名称、顺序与行为不变。
 * 外部模型通过 iterate_step 给出带理由的修改；iterate_auto 是内置的有界确定性搜索（不是语言模型）。
 */
import path from 'node:path';
import { readFileSync } from 'node:fs';
import Ajv from 'ajv';
import * as be from './backend.ts';
import * as eng from './engine.ts';
import * as it from './iterate.ts';
import * as rv from './iterate-review.ts';
import { METRICS, PRESETS } from './iterate-metrics.ts';
import { Project } from './project.ts';
import type { ToolDef, ToolEnv, ToolOutput } from './tools.ts';
import { EXIT, ToolError, isFile, rel, sha256, tryReadJson, writeJson } from './util.ts';

const timeSpec = { oneOf: [{ type: 'number' }, { type: 'string' }] };
const OBJECTIVE = {
  type: 'object', additionalProperties: false, required: ['metric'],
  properties: { metric: { enum: Object.keys(METRICS) }, min: { type: 'number' }, max: { type: 'number' }, weight: { type: 'number', exclusiveMinimum: 0, maximum: 100 }, scale: { type: 'number', exclusiveMinimum: 0 } },
};
const PARAM = {
  type: 'object', additionalProperties: false, required: ['name', 'pointer', 'min', 'max'],
  properties: {
    name: { type: 'string', pattern: '^[A-Za-z0-9_.-]{1,48}$' },
    pointer: { type: 'string', pattern: '^/', description: '合成场景里的 JSON Pointer，可用 @<id> 段，如 /emitters/@bloom/size' },
    min: { type: 'number' }, max: { type: 'number' },
    step: { type: 'number', exclusiveMinimum: 0, description: '优化器初始步长，默认 (max-min)/4' },
    minStep: { type: 'number', exclusiveMinimum: 0, description: '最小步长，默认 step/8（整数参数为 1）' },
    integer: { type: 'boolean' },
    note: { type: 'string', maxLength: 200 },
  },
};
export const GOAL_SCHEMA = {
  type: 'object', additionalProperties: false, required: ['params'],
  properties: {
    format: { const: 'studio-agent-iterate-goal' },
    formatVersion: { const: 1 },
    description: { type: 'string', maxLength: 2000, description: '目标的文字描述（只记录，不解析；可度量的部分写进 objectives）' },
    variant: { type: 'string' }, shot: { type: 'string' }, output: { type: 'string', description: '评估用输出（建议小尺寸），默认清单 defaults.output' },
    variants: { type: 'array', minItems: 1, maxItems: 8, items: { type: 'string' }, description: '多变体采样：每个候选在这些变体 × ticks 上都出帧，度量取全体帧（peak 取最大）；主变体是 variant 或第一个。参数在各变体里的来源必须相同（写回只改一处）' },
    ticks: { type: 'array', minItems: 1, maxItems: 24, items: timeSpec, description: `采样时刻，默认 ${JSON.stringify(it.DEFAULT_TICKS)}。得分只覆盖这些时刻（× variants），整段逐 tick 用 iterate_control action:"review"` },
    preset: { enum: Object.keys(PRESETS), description: '没给 objectives 时用的预设目标' },
    objectives: { type: 'array', minItems: 1, maxItems: 12, items: OBJECTIVE },
    params: { type: 'array', minItems: 1, maxItems: 16, items: PARAM, description: '允许改的数值参数及上下限；表外字段一律不改' },
    budget: { type: 'object', additionalProperties: false, properties: { maxEvaluations: { type: 'integer', minimum: 1, maximum: 200 }, patience: { type: 'integer', minimum: 1, maximum: 100 }, minImprovement: { type: 'number', minimum: 0 } } },
  },
};
const validateGoal = new Ajv({ allErrors: true, strict: false }).compile(GOAL_SCHEMA);

const P = { fx: { type: 'string', description: '多特效工程中的特效 id' }, project: { type: 'string', description: '项目目录（必须在工作区内）' } };
const RUN = { runId: { type: 'string', description: 'iterate_start 返回的运行 id' } };
const IMAGES = { images: { type: 'boolean', description: 'MCP 下附带联系表 PNG（上排成片帧，下排诊断图：橙=粒子，红=粒子盖住主体，品红=过曝，蓝线=3% 边带）' } };

function lockRun<T>(p: Project, runId: string, tool: string, projectArg: string, fn: (ctx: it.Ctx) => T): T {
  return it.withLock(p, runId, tool, fn, projectArg);
}

function openProject(args: { project: string; fx?: string }, env: ToolEnv): Project {
  if (typeof args.project !== 'string' || !args.project) throw new ToolError('usage', '需要 project');
  return Project.open(path.resolve(env.cwd, args.project), env.ws, args.fx);
}

function readCandidate(dir: string, id: string): any {
  return tryReadJson<any>(path.join(dir, id, 'candidate.json')) ?? {};
}

/** 给外部模型的结构化观察：度量、违反的目标（最差 tick + 证据帧）、已测敏感度给出的可改方向。 */
function observation(dir: string, st: it.RunState, c: it.Candidate) {
  const d = readCandidate(dir, c.id);
  const ticks: any[] = d.ticks ?? [];
  const violations = (c.violations ?? []).map((v) => {
    const key = METRICS[v.metric]?.perTick;
    let worst: any;
    const pool = v.variant ? ticks.filter((t) => t.variant === v.variant) : ticks;
    if (key && pool.length) worst = [...pool].sort((a, b) => (v.bound === 'max' ? b[key] - a[key] : a[key] - b[key]))[0];
    const idx = worst ? ticks.indexOf(worst) : -1;
    const multi = new Set(ticks.map((t) => t.variant)).size > 1;
    const helps = st.goal.params.map((prm) => {
      const s = st.opt.sens[prm.name]?.[v.metric];
      if (s === undefined || s === 0) return undefined;
      const dir = (v.bound === 'max' ? -1 : 1) * Math.sign(s);
      return { param: prm.name, slope: s, direction: dir < 0 ? 'decrease' : 'increase' };
    }).filter(Boolean);
    return { ...v, meaning: METRICS[v.metric]?.meaning, worstTick: worst?.tick, worstVariant: multi ? worst?.variant : undefined, evidence: { sheet: c.sheet, frame: idx >= 0 ? d.frames?.[idx] : undefined }, measuredHelps: helps };
  });
  return {
    candidate: c.id, parent: c.parent, actor: c.actor, kind: c.kind, status: c.status, decision: c.decision, decisionReason: c.decisionReason,
    params: c.params, score: c.score, metrics: c.metrics, violations, satisfied: st.goal.objectives.map((o) => o.metric).filter((m) => !c.violations?.some((v) => v.metric === m)),
    scope: it.samplingScope(st, c),
    perTick: ticks.map((t) => ({ tick: t.tick, variant: t.variant, particles: t.particles, coverage: t.coverage, border: t.border, occlusion: t.occlusion, clipped: t.clipped, contrast: t.contrast, centerOffset: t.centerOffset })),
    sheet: c.sheet, frames: d.frames, simulation: d.simulation, error: c.error,
    diagnostics: (d.diagnostics ?? []).slice(0, 8).map((x: any) => ({ code: x.code, severity: x.severity, message: x.message, ticks: x.ticks, source: x.source, fix: x.fix })),
  };
}

function paramTable(st: it.RunState) {
  const best = it.cand(st, st.best);
  return st.goal.params.map((prm) => ({
    name: prm.name, pointer: prm.pointer, value: best?.params[prm.name], initial: prm.initial, min: prm.min, max: prm.max, integer: prm.integer || undefined,
    step: st.opt.step[prm.name], source: prm.source, note: prm.note,
    sensitivity: st.opt.sens[prm.name] ? Object.fromEntries(st.goal.objectives.map((o) => [o.metric, st.opt.sens[prm.name][o.metric]])) : undefined,
  }));
}

function summary(st: it.RunState, p?: Project) {
  const best = it.cand(st, st.best)!;
  const base = it.cand(st, st.baseline);
  return {
    runId: st.runId, runStatus: st.status, terminal: st.terminal, epoch: st.epoch, seq: st.seq,
    evaluations: st.evaluations, budget: st.goal.budget,
    baseline: base ? { candidate: base.id, score: base.score } : undefined,
    best: { candidate: best.id, score: best.score, sheet: best.sheet },
    improvement: base?.score !== undefined && best.score !== undefined ? Math.round((base.score - best.score) * 1e6) / 1e6 : undefined,
    applied: st.applied,
    verification: rv.verificationOf(st, p),
  };
}

function nextFor(project: string, st: it.RunState, p?: Project): string[] {
  const r = `"project":"${project}","runId":"${st.runId}"`;
  if (st.status === 'conflict') return [`iterate_control {${r},"action":"adopt_sources"}（以当前源文件为新基线）`, `iterate_control {${r},"action":"cancel"}`];
  if (st.status === 'paused' && st.pausedFrom === 'finished') return [`iterate_control {${r},"action":"resume"}（回到已结束状态）`, `iterate_control {${r},"action":"review","by":"human"}（暂停中只接受人工发起的复核）`];
  if (st.status === 'paused') return [`iterate_step {${r},"values":{…},"reason":"…","actor":"human"}（人工接手）`, `iterate_control {${r},"action":"resume"}`];
  const improved = st.best !== st.baseline;
  const out: string[] = [];
  const cur = it.currentReview(p, st, st.best);
  const rev = cur && !cur.stale ? cur : undefined;
  if (cur?.stale) out.push(`iterate_control {${r},"action":"review","candidate":"${st.best}","variants":${JSON.stringify(cur.variants)}}（复核 ${cur.id} 之后源文件变了，结论失效：重新复核）`);
  const scored = it.cand(st, st.best)?.score === 0;
  if (rev?.verdict === 'failed') out.push(`iterate_control {${r},"action":"resample","review":"${rev.id}"}（采样达标但逐 tick 复核 ${rev.id} 未通过：把失败帧加入采样集，重评基线与 ${rev.candidate} 后继续调参）`);
  else if (rev?.verdict === 'incomplete' && rev.stoppedBy !== 'complete') out.push(`iterate_control {${r},"action":"review","review":"${rev.id}"}（续扫复核 ${rev.id}，已扫 ${rev.frames.done}/${rev.frames.total} 帧）`);
  else if (!it.reviewPassedAll(rev) && (scored || improved)) out.push(`iterate_control {${r},"action":"review","variants":["*"]}（得分只覆盖采样帧：逐 tick 复核 ${st.best}${scored ? '，0 分 ≠ 整段达标' : ''}）`);
  if (st.status === 'finished') out.push(`iterate_control {${r},"action":"reopen","addEvaluations":8}（继续迭代）`);
  if (st.status === 'ready') out.push(`iterate_step {${r},"values":{"<参数>":<值>},"reason":"<简短公开理由>"}`, `iterate_auto {${r},"maxSteps":6}`);
  if (improved) out.push(`iterate_apply {${r},"candidate":"best"} → export {"project":"${project}","version":"selected"} → verify_package${rev?.verdict === 'failed' ? `（注意：${st.best} 逐 tick 复核未通过）` : it.reviewPassedAll(rev) ? '' : rev?.verdict === 'passed' ? '（部分变体未逐 tick 复核）' : '（只在采样帧上评估过）'}`);
  if (st.applied && st.applied.candidate !== st.baseline) out.push(`回退：iterate_apply {${r},"candidate":"baseline"}`);
  return out;
}

// ---------------- 工具 ----------------

function iterateStart(args: { project: string; goal?: it.GoalInput; goalFile?: string; runId?: string; images?: boolean }, env: ToolEnv): ToolOutput {
  const p = openProject(args, env);
  let goalIn: any = args.goal;
  if (args.goal && args.goalFile) throw new ToolError('usage', 'goal 与 goalFile 二选一');
  if (args.goalFile) {
    const abs = p.resolve(args.goalFile);
    if (!isFile(abs)) throw new ToolError('file_missing', `没有文件 ${args.goalFile}`, EXIT.USAGE);
    try {
      goalIn = JSON.parse(readFileSync(abs, 'utf8'));
    } catch (e) {
      throw new ToolError('json_syntax', `${args.goalFile} 不是合法 JSON：${(e as Error).message}`, EXIT.USAGE);
    }
  }
  const run = new eng.Run(p, args.project);
  if (!goalIn) {
    const c = eng.content(run, p.pick('variant')[0]);
    throw new ToolError('goal_required', '需要 goal（或项目内 goalFile）：至少给出可改参数表 params；objectives 省略时用预设 readable', EXIT.USAGE, { suggestedParams: c.scene ? it.suggestParams(c.scene) : [], metrics: METRICS, presets: PRESETS });
  }
  if (!validateGoal(goalIn)) {
    throw new ToolError('invalid_goal', '目标格式不对', EXIT.USAGE, { errors: (validateGoal.errors ?? []).map((e) => ({ pointer: e.instancePath || '/', message: `${e.message}${e.params && 'additionalProperty' in e.params ? `：${(e.params as any).additionalProperty}` : ''}` })), schema: GOAL_SCHEMA });
  }
  be.requireBackend('studio');
  const goal = it.normalizeGoal(p, run, goalIn);
  const stamp = new Date().toISOString().replace(/[-:T]/g, '').slice(0, 14);
  const runId = args.runId ?? `it-${stamp}-${sha256(`${process.pid}-${Date.now()}-${Math.random()}`).slice(0, 4)}`;
  it.createRun(p, goal, runId);
  return lockRun(p, runId, 'iterate_start', args.project, (ctx) => {
    it.emit(ctx, 'run_started', {
      project: { id: p.manifest.id }, goal: { description: goal.description, variant: goal.variant, shot: goal.shot, output: goal.output, ticks: goal.ticks, objectives: goal.objectives, objectivesSource: goal.objectivesSource, budget: goal.budget },
      params: goal.params.map((x) => ({ name: x.name, pointer: x.pointer, min: x.min, max: x.max, step: x.step, integer: x.integer || undefined, initial: x.initial, source: x.source })),
    });
    const { candidate } = it.evaluateBaseline(ctx, 'baseline', 'baseline', '运行开始：评估当前源文件');
    const ok = candidate.status === 'evaluated';
    if (!ok) {
      ctx.state.status = 'finished';
      it.emit(ctx, 'terminated', { reason: 'baseline_failed', detail: candidate.decisionReason, best: candidate.id });
    }
    return {
      exitCode: ok ? EXIT.OK : EXIT.INVALID,
      images: ok && args.images && candidate.sheet ? [candidate.sheet] : undefined,
      data: {
        ok, status: ok ? ctx.state.status : 'invalid', runId, ...summary(ctx.state, p),
        goal: { description: goal.description, variant: goal.variant, shot: goal.shot, output: goal.output, ticks: goal.ticks, objectives: goal.objectives, objectivesSource: goal.objectivesSource },
        params: paramTable(ctx.state),
        observation: observation(ctx.dir, ctx.state, candidate),
        metricsCatalog: METRICS,
        events: `${rel(p.root, p.outDir("iterations"))}/${runId}/events.jsonl`,
        next: ok ? nextFor(args.project, ctx.state, p) : ['先修复基线（validate），再重新 iterate_start'],
      },
    };
  });
}

function iterateStep(args: { project: string; runId: string; values: Record<string, number>; reason: string; actor?: 'external-model' | 'human'; from?: string; images?: boolean }, env: ToolEnv): ToolOutput {
  const p = openProject(args, env);
  return lockRun(p, args.runId, 'iterate_step', args.project, (ctx) => {
    const st = ctx.state;
    it.consumeControl(ctx);
    if (st.status === 'paused' && st.pausedFrom === 'finished') throw new ToolError('run_paused', '运行已结束且被暂停：不能再加候选（resume 回到已结束状态，要继续请 reopen）', EXIT.USAGE, { next: nextFor(args.project, st, p) });
    if (st.status === 'paused' && (args.actor ?? 'external-model') !== 'human') throw new ToolError('run_paused', '运行已暂停：暂停期间只接受人工接手（actor:"human"），或先 iterate_control resume', EXIT.USAGE, { next: nextFor(args.project, st, p) });
    if (st.status === 'cancelled' || st.status === 'conflict' || st.status === 'finished') throw new ToolError(st.status === 'conflict' ? 'source_conflict' : 'run_terminated', `运行状态为 ${st.status}${st.terminal ? `（${st.terminal.reason}）` : ''}，不能再加候选${st.status === 'finished' ? '；要继续请 iterate_control reopen' : ''}`, EXIT.USAGE, { next: nextFor(args.project, st, p) });
    it.guardConflict(ctx);
    it.checkValues(st.goal, args.values);
    if (args.from && !it.cand(st, args.from)?.metrics) throw new ToolError('unknown_candidate', `候选 ${args.from} 不存在或没有成功评估`, EXIT.USAGE);
    const before = it.cand(st, st.best)!;
    const { candidate, improved } = it.runStep(ctx, { values: args.values, actor: args.actor ?? 'external-model', kind: 'manual', reason: args.reason, parent: args.from });
    const failed = candidate.status === 'failed';
    return {
      exitCode: failed ? EXIT.INVALID : EXIT.OK,
      images: args.images && candidate.sheet ? [candidate.sheet] : undefined,
      data: {
        ok: !failed, status: failed ? 'invalid' : improved ? 'improved' : 'rejected', ...summary(st, p),
        previousBest: { candidate: before.id, score: before.score, sheet: before.sheet },
        observation: observation(ctx.dir, st, candidate),
        params: paramTable(st),
        next: nextFor(args.project, st, p),
      },
    };
  });
}

function iterateAuto(args: { project: string; runId: string; maxSteps?: number; images?: boolean }, env: ToolEnv): ToolOutput {
  const p = openProject(args, env);
  return lockRun(p, args.runId, 'iterate_auto', args.project, (ctx) => {
    const st = ctx.state;
    if (st.status === 'paused') throw new ToolError('run_paused', '运行已暂停：先 iterate_control resume（暂停期间可用 iterate_step 人工接手）', EXIT.USAGE);
    if (st.status !== 'ready') throw new ToolError(st.status === 'conflict' ? 'source_conflict' : 'run_terminated', `运行状态为 ${st.status}${st.terminal ? `（${st.terminal.reason}）` : ''}，不能继续自动迭代`, EXIT.USAGE, { next: nextFor(args.project, st, p) });
    const startSeq = st.seq;
    const maxSteps = args.maxSteps ?? 8;
    const steps: any[] = [];
    let stop: string | undefined;
    for (let i = 0; i < maxSteps && !stop; i++) {
      const ctl = it.consumeControl(ctx);
      if (ctl) {
        stop = ctl === 'cancel' ? 'cancelled' : 'paused';
        break;
      }
      const t = it.terminalReason(st);
      if (t) {
        it.terminate(ctx, t.reason, t.detail);
        stop = t.reason;
        break;
      }
      const files = it.conflictFiles(ctx);
      if (files.length) {
        st.status = 'conflict';
        it.emit(ctx, 'conflict', { files, detail: '源文件在运行之外被修改：自动迭代停止，不覆盖', best: st.best });
        stop = 'conflict';
        break;
      }
      const mv = it.chooseMove(st);
      if ('converged' in mv) {
        it.terminate(ctx, 'converged', mv.why);
        stop = 'converged';
        break;
      }
      const { candidate, improved } = it.runStep(ctx, { values: { [mv.param]: mv.to }, actor: 'optimizer', kind: st.opt.sens[mv.param] ? 'move' : 'probe', reason: mv.why });
      it.afterOptimizerStep(st, mv, improved);
      it.saveState(ctx);
      steps.push({ candidate: candidate.id, move: `${mv.param} ${mv.from}→${mv.to}`, why: mv.why, status: candidate.status, score: candidate.score, decision: candidate.decision, decisionReason: candidate.decisionReason });
    }
    if (!stop) {
      const t = it.terminalReason(st);
      if (t) {
        it.terminate(ctx, t.reason, t.detail);
        stop = t.reason;
      }
    }
    const best = it.cand(st, st.best)!;
    const conflict = stop === 'conflict';
    return {
      exitCode: conflict ? EXIT.USAGE : EXIT.OK,
      images: args.images && best.sheet ? [best.sheet] : undefined,
      data: {
        ok: !conflict, status: st.status, stoppedBy: stop ?? 'max_steps',
        errors: conflict ? [{ code: 'source_conflict', message: '源文件在本次迭代之外被修改：自动迭代停止，不覆盖', files: it.conflictFiles(ctx) }] : undefined, ...summary(st, p), steps,
        bestObservation: observation(ctx.dir, st, best),
        params: paramTable(st),
        events: { from: startSeq + 1, to: st.seq, file: `${rel(p.root, p.outDir("iterations"))}/${st.runId}/events.jsonl` },
        note: '内置优化器是有界、确定性的坐标搜索（实测敏感度 + 线性预测），不是语言模型；每步之间读 control.json，可暂停/取消',
        next: stop ? nextFor(args.project, st, p) : [`iterate_auto {"project":"${args.project}","runId":"${st.runId}"}（继续）`, ...nextFor(args.project, st, p)],
      },
    };
  });
}

function iterateStatus(args: { project: string; runId?: string; since?: number; limit?: number; candidate?: string; images?: boolean }, env: ToolEnv): ToolOutput {
  const p = openProject(args, env);
  if (!args.runId) return { exitCode: EXIT.OK, data: { ok: true, runs: it.listRuns(p), metricsCatalog: METRICS, presets: PRESETS, goalSchema: GOAL_SCHEMA } };
  const { dir, state } = it.loadState(p, args.runId);
  const c = args.candidate ? it.cand(state, args.candidate) : it.cand(state, state.best);
  if (!c) throw new ToolError('unknown_candidate', `没有候选 ${args.candidate}`, EXIT.USAGE, { candidates: state.candidates.map((x) => x.id) });
  const lock = it.lockInfo(dir);
  const events = it.readEvents(dir, args.since ?? 0, args.limit ?? 200);
  return {
    exitCode: EXIT.OK,
    images: args.images && c.sheet ? [c.sheet] : undefined,
    data: {
      ok: true, ...summary(state, p),
      busy: lock?.alive ? { tool: lock.tool, since: lock.since } : undefined,
      interrupted: lock?.alive ? undefined : (() => {
        const u = it.unclosedSteps(dir);
        if (state.inFlight && !u.some((x) => x.candidate === state.inFlight!.candidate)) u.push(state.inFlight);
        return u.length ? u : undefined;
      })(),
      control: it.readControl(dir),
      sampling: it.currentSampling(state), samplingHistory: state.samplingHistory?.length ? state.samplingHistory : undefined,
      reviews: state.reviews?.length ? state.reviews : undefined,
      candidates: state.candidates.map((x) => ({ id: x.id, step: x.step, epoch: x.epoch, parent: x.parent, actor: x.actor, kind: x.kind, status: x.status, decision: x.decision, score: x.score, sampling: x.sampling, comparable: x.sampling === it.currentSampling(state).id && x.epoch === state.epoch, sheet: x.sheet, change: Object.entries(x.params).filter(([k, v]) => it.cand(state, state.baseline)?.params[k] !== v).map(([k, v]) => `${k}=${v}`).join(' ') || '(基线值)' })),
      observation: observation(dir, state, c),
      params: paramTable(state),
      events, eventsFile: `${rel(p.root, p.outDir("iterations"))}/${state.runId}/events.jsonl`,
      next: nextFor(args.project, state, p),
    },
  };
}

type ControlArgs = {
  project: string; runId: string; action: 'pause' | 'resume' | 'cancel' | 'finish' | 'reopen' | 'adopt_sources' | 'review' | 'resample';
  by?: string; reason?: string; addEvaluations?: number;
  candidate?: string; review?: string; variants?: string[]; from?: number; to?: number; every?: number; maxFrames?: number; ticks?: (string | number)[]; images?: boolean;
};

/** 逐 tick 复核：结论三值（passed / failed / incomplete），不改候选、最佳、预算与源文件。 */
function reviewOutput(args: ControlArgs, ctx: it.Ctx): ToolOutput {
  const st = ctx.state;
  const p = ctx.p;
  const r = rv.runReview(ctx, { candidate: args.candidate, variants: args.variants, from: args.from, to: args.to, every: args.every, maxFrames: args.maxFrames, review: args.review, by: args.by ?? 'client' });
  if (!r.started) return { exitCode: EXIT.OK, data: { ok: true, status: r.stoppedBy, action: 'review', started: false, note: `待处理的 ${r.stoppedBy === 'cancelled' ? '取消' : '暂停'} 请求先生效，未开始复核`, ...summary(st, p), next: nextFor(args.project, st, p) } };
  const j = r.judged;
  const runRef = `"project":"${args.project}","runId":"${st.runId}"`;
  const next: string[] = [];
  if (j.verdict === 'failed') {
    if (r.nextSampling && 'id' in r.nextSampling) {
      next.push(`iterate_control {${runRef},"action":"resample","review":"${r.rec.reviewId}"}（本运行换采样集：加入 ${r.nextSampling.addedVariants.length ? `变体 ${r.nextSampling.addedVariants.join(',')}、` : ''}tick ${r.nextSampling.added.join(',') || '（无新增）'}，重评基线与 ${r.rec.candidate}，之后 iterate_step / iterate_auto 继续；旧分数不再比较）`);
      if (r.nextGoal) next.push(`iterate_start {"project":"${args.project}","goalFile":"${r.nextGoal}"}（另开一轮，基线为当前源文件）`);
    }
    next.push(`iterate_step {${runRef},"values":{…},"reason":"<针对失败帧的公开理由>"}（直接按失败帧调参；注意当前采样集看不到这些帧）`);
    if (j.frames.remaining > 0 && r.stoppedBy !== 'conflict' && r.stoppedBy !== 'sources_changed') next.push(`iterate_control {${runRef},"action":"review","review":"${r.rec.reviewId}","maxFrames":${Math.min(rv.MAX_REVIEW_FRAMES, Math.max(j.frames.remaining, 20))}}（还有 ${j.frames.remaining} 帧没扫，其他变体/时段可能还有失败帧）`);
  } else if (j.verdict === 'incomplete' && j.frames.remaining > 0 && r.stoppedBy !== 'conflict' && r.stoppedBy !== 'sources_changed') {
    next.push(`iterate_control {${runRef},"action":"review","review":"${r.rec.reviewId}","maxFrames":${Math.min(rv.MAX_REVIEW_FRAMES, Math.max(j.frames.remaining, 20))}}（续扫剩余 ${j.frames.remaining} 帧）`);
  } else if (j.verdict === 'incomplete' && !j.complete) {
    next.push(`iterate_control {${runRef},"action":"review","candidate":"${r.rec.candidate}","variants":${JSON.stringify(r.rec.variants)}}（范围/步长不覆盖整段：按 0..end、每个整数 tick 复核才能下整段结论）`);
  }
  if (j.verdict === 'passed') next.push(`iterate_apply {${runRef},"candidate":"${r.rec.candidate}"}（逐 tick 复核已通过；写回仍由调用方决定，工具不自动应用/导出）`);
  next.push(...nextFor(args.project, st, p).filter((x) => !x.includes('"action":"review"') && !x.includes('"action":"resample"')));
  const failed = j.verdict === 'failed';
  return {
    exitCode: failed ? EXIT.INVALID : EXIT.OK,
    images: args.images && r.evidence?.sheet ? [r.evidence.sheet] : undefined,
    data: {
      ok: !failed, status: j.verdict, action: 'review', review: r.rec.reviewId, candidate: r.rec.candidate, params: r.rec.params,
      version: { scenes: r.rec.bindings.scenes, applied: st.applied?.candidate === r.rec.candidate ? st.applied.versionId : undefined },
      scope: { kind: 'dense', variants: r.rec.variants, range: r.rec.range, shot: r.rec.shot, output: r.rec.output },
      verdict: j.verdict, stoppedBy: r.stoppedBy, claim: r.claim, variantVerdicts: r.variantVerdicts, unverifiable: r.rec.skipped,
      verified: j.verified, frames: j.frames,
      objectives: j.objectives,
      failed: j.objectives.filter((o) => o.verdict === 'fail').map((o) => o.metric),
      passed: j.objectives.filter((o) => o.verdict === 'pass').map((o) => o.metric),
      undetermined: j.objectives.filter((o) => o.verdict === 'undetermined').map((o) => o.metric),
      failedFrames: r.fails.slice(0, 12),
      errors: r.rec.errors.length ? r.rec.errors.map((e) => ({ code: e.code, message: `[${e.variant}] ${e.message}` })) : undefined,
      diagnostics: [
        ...r.fails.slice(0, 6).map((f) => ({ code: 'review_failed', severity: 'error', stage: 'review', message: `${f.variant} T${f.tick}：${f.metric}=${f.value} ${f.bound === 'max' ? '超上限' : '低于下限'} ${f.limit}${f.failingTicks ? `（超出的帧：${f.failingTicks}）` : ''}`, tick: f.tick, target: f.variant })),
        ...(j.verdict === 'incomplete' ? [{ code: 'review_incomplete', severity: 'info', stage: 'review', message: r.claim }] : []),
      ],
      evidence: r.evidence, nextSampling: r.nextSampling, nextGoal: r.nextGoal,
      note: '复核分数与候选的采样得分属于不同采样集，不互相比较；复核不改候选/最佳/预算，不写回、不导出',
      reviewFile: `${rel(p.root, p.outDir("iterations"))}/${st.runId}/reviews/${r.rec.reviewId}/review.json`,
      events: { to: r.seq, file: `${rel(p.root, p.outDir("iterations"))}/${st.runId}/events.jsonl` },
      ...summary(st, p),
      next,
    },
  };
}

function resampleOutput(args: ControlArgs, ctx: it.Ctx): ToolOutput {
  const st = ctx.state;
  const p = ctx.p;
  const r = rv.resample(ctx, { review: args.review, variants: args.variants, ticks: args.ticks, candidate: args.candidate, by: args.by ?? 'client', addEvaluations: args.addEvaluations });
  if (!r.started) return { exitCode: EXIT.OK, data: { ok: true, status: r.stoppedBy, action: 'resample', started: false, note: '待处理的暂停/取消请求先生效，未换采样集', ...summary(st, p), next: nextFor(args.project, st, p) } };
  if (!r.ok) return { exitCode: EXIT.INVALID, data: { ok: false, status: 'invalid', action: 'resample', note: '新采样集上基线评估失败：运行已还原到原采样集', observation: observation(ctx.dir, st, r.baseline), ...summary(st, p), next: nextFor(args.project, st, p) } };
  const shown = r.carried ?? r.baseline;
  return {
    exitCode: EXIT.OK,
    images: args.images && shown.sheet ? [shown.sheet] : undefined,
    data: {
      ok: true, status: st.status, action: 'resample', fromReview: r.fromReview,
      sampling: r.sampling, previousSampling: r.previous,
      baselineObservation: observation(ctx.dir, st, r.baseline),
      carried: r.carried ? { from: r.carriedFrom, as: r.carried.id, improved: r.improved, observation: observation(ctx.dir, st, r.carried) } : { from: r.carriedFrom, note: '与基线参数相同，只重评基线' },
      note: '旧采样集上的得分不再参与比较（候选表里 comparable:false）；之后的 iterate_step / iterate_auto 只与新采样集上的最佳比较',
      params: paramTable(st), ...summary(st, p), next: nextFor(args.project, st, p),
    },
  };
}

function iterateControl(args: ControlArgs, env: ToolEnv): ToolOutput {
  const p = openProject(args, env);
  const { dir } = it.loadState(p, args.runId);
  const by = args.by ?? 'client';
  const lock = it.lockInfo(dir);
  if ((args.action === 'pause' || args.action === 'cancel') && lock?.alive) {
    it.writeControl(dir, { request: args.action, by, at: new Date().toISOString() });
    return { exitCode: EXIT.OK, data: { ok: true, status: 'requested', action: args.action, effective: `${lock.tool} 结束当前一步后生效（同步执行，不会打断进行中的渲染）`, next: [`iterate_status {"project":"${args.project}","runId":"${args.runId}"}`] } };
  }
  return lockRun(p, args.runId, 'iterate_control', args.project, (ctx) => {
    const st = ctx.state;
    if (args.action === 'review') return reviewOutput(args, ctx);
    if (args.action === 'resample') return resampleOutput(args, ctx);
    if (args.action === 'pause') {
      if (st.status !== 'ready' && st.status !== 'finished') throw new ToolError('bad_state', `状态 ${st.status} 不能暂停`, EXIT.USAGE);
      if (st.status === 'finished') st.pausedFrom = 'finished';
      st.status = 'paused';
      it.writeControl(dir, {});
      it.emit(ctx, 'paused', { by, best: st.best, from: st.pausedFrom });
    } else if (args.action === 'resume') {
      if (st.status !== 'paused') {
        const pending = it.readControl(dir).request;
        if (!pending) throw new ToolError('bad_state', `状态 ${st.status} 不需要恢复`, EXIT.USAGE);
        it.writeControl(dir, {});
        return { exitCode: EXIT.OK, data: { ok: true, status: st.status, action: args.action, cleared: pending, note: `撤回了尚未生效的 ${pending} 请求`, ...summary(st, p), next: nextFor(args.project, st, p) } };
      }
      it.guardConflict(ctx);
      st.status = st.pausedFrom ?? 'ready';
      st.pausedFrom = undefined;
      it.writeControl(dir, {});
      it.emit(ctx, 'resumed', { by, best: st.best, to: st.status });
    } else if (args.action === 'cancel') {
      if (st.status === 'cancelled') throw new ToolError('bad_state', '已取消', EXIT.USAGE);
      it.writeControl(dir, {});
      it.terminate(ctx, 'cancelled', `由 ${by} 取消${args.reason ? `：${args.reason}` : ''}`);
    } else if (args.action === 'finish') {
      if (st.status === 'finished' || st.status === 'cancelled') throw new ToolError('bad_state', `运行已终止（${st.terminal?.reason}）`, EXIT.USAGE);
      if (st.status === 'conflict') throw new ToolError('source_conflict', '先 adopt_sources 或 cancel', EXIT.USAGE);
      if (st.pausedFrom === 'finished') throw new ToolError('bad_state', '运行已结束（暂停中）：不需要再 finish', EXIT.USAGE);
      it.writeControl(dir, {});
      it.terminate(ctx, 'finished_by_caller', `由 ${by} 结束${args.reason ? `：${args.reason}` : ''}`);
    } else if (args.action === 'reopen') {
      if (st.status !== 'finished') throw new ToolError('bad_state', `只有已结束（finished）的运行能重开，当前 ${st.status}${st.pausedFrom ? '（先 resume）' : ''}`, EXIT.USAGE);
      if (st.terminal?.reason === 'baseline_failed' || it.cand(st, st.best)?.score === undefined) throw new ToolError('bad_state', '基线评估失败的运行不能重开：修好内容后用 iterate_start 新开一次', EXIT.USAGE);
      const prev = st.terminal;
      st.status = 'ready';
      st.terminal = undefined;
      st.opt.noImprove = 0;
      st.opt.tried = [];
      if (args.addEvaluations) st.goal.budget.maxEvaluations += args.addEvaluations;
      it.emit(ctx, 'reopened', { by, previous: prev?.reason, reason: args.reason, budget: st.goal.budget });
    } else {
      const files = it.conflictFiles(ctx);
      if (!files.length) throw new ToolError('nothing_to_adopt', '源文件与运行记录一致，没有需要采纳的修改', EXIT.USAGE);
      if (st.status === 'cancelled') throw new ToolError('run_terminated', '运行已取消', EXIT.USAGE);
      const { candidate } = it.adoptSources(ctx, by);
      if (st.status === 'finished') st.status = 'ready';
      return { exitCode: candidate.status === 'evaluated' ? EXIT.OK : EXIT.INVALID, data: { ok: candidate.status === 'evaluated', status: st.status, action: args.action, adopted: files, ...summary(st, p), observation: observation(ctx.dir, st, candidate), next: nextFor(args.project, st, p) } };
    }
    return { exitCode: EXIT.OK, data: { ok: true, status: st.status, action: args.action, ...summary(st, p), next: nextFor(args.project, st, p) } };
  });
}

function iterateApply(args: { project: string; runId: string; candidate?: string; render?: boolean; output?: string; note?: string }, env: ToolEnv): ToolOutput {
  const p = openProject(args, env);
  return lockRun(p, args.runId, 'iterate_apply', args.project, (ctx) => {
    const st = ctx.state;
    if (st.status === 'conflict') throw new ToolError('source_conflict', '源文件与运行记录冲突：先 adopt_sources 或 cancel', EXIT.USAGE);
    it.guardConflict(ctx);
    const ref = args.candidate ?? 'best';
    const id = ref === 'best' ? st.best : ref === 'baseline' ? st.baseline : ref;
    const c = it.cand(st, id);
    if (!c) throw new ToolError('unknown_candidate', `没有候选 ${ref}`, EXIT.USAGE, { candidates: st.candidates.map((x) => x.id) });
    if (c.status !== 'evaluated') throw new ToolError('candidate_failed', `候选 ${c.id} 评估失败，不能写回`, EXIT.USAGE);
    const rollback = c.id === st.baseline;
    const w = it.writeCandidate(ctx, c);
    if (!w.verified) throw new ToolError('apply_unverified', '写回后重新合成，参数值与候选不一致（未知原因，已写入的文件见 files）', EXIT.RUNTIME, { files: w.files });
    let version: any;
    const diagnostics: any[] = [];
    if (args.render !== false) {
      const fresh = p.reopen();
      const run = new eng.Run(fresh, args.project);
      const output = fresh.pick('output', args.output ?? st.goal.output)[0];
      const cc = eng.content(run, st.goal.variant);
      const s = cc.ok ? eng.composeScene(run, cc, st.goal.shot) : undefined;
      const v = s?.ok ? eng.validate(run, s) : undefined;
      if (!v?.ok) throw new ToolError('render_failed', '写回后的内容未通过校验（不应发生）', EXIT.RUNTIME);
      const r = eng.renderFull(run, cc, s!, v, output);
      diagnostics.push(...r.diagnostics);
      if (!r.record) throw new ToolError('render_failed', '写回后渲染失败', EXIT.RUNTIME, { diagnostics: r.diagnostics.slice(0, 5) });
      const cdet = readCandidate(ctx.dir, c.id);
      const sel = tryReadJson<any>(fresh.outDir('selection.json')) ?? { history: [] };
      sel.selected = r.record.versionId;
      sel.history.push({ versionId: r.record.versionId, note: args.note ?? `iterate ${st.runId} ${rollback ? '回退到基线' : '采用'} ${c.id}` });
      writeJson(fresh.outDir('selection.json'), sel);
      version = { versionId: r.record.versionId, cache: r.cache, output, cover: r.record.artifacts.cover, preview: r.record.artifacts.preview, selected: true, sceneMatchesCandidate: cdet.sceneSha ? r.record.keys.scene.startsWith(cdet.sceneSha) : undefined };
    }
    const cr = it.currentReview(p, st, c.id);
    const rev = cr && !cr.stale ? cr : undefined;
    if (!rollback && !it.reviewPassedAll(rev)) {
      const missing = rev?.verdict === 'passed' ? Object.entries(rev.byVariant).filter(([, x]) => x !== 'passed').map(([v]) => v) : [];
      diagnostics.push(rev?.verdict === 'failed'
        ? { code: 'review_failed', severity: 'warning', stage: 'iterate', message: `写回的 ${c.id} 逐 tick 复核 ${rev.id} 未通过：采样达标不代表整段达标`, suggestion: `iterate_control {"action":"resample","review":"${rev.id}"}` }
        : { code: 'sampled_only', severity: 'info', stage: 'iterate', message: missing.length ? `写回的 ${c.id} 在 ${missing.join(',')} 上没有整段逐 tick 复核通过（只在采样帧上评估过）` : `写回的 ${c.id} 只在采样帧上评估过（${it.samplingScope(st, c).note}）`, suggestion: `iterate_control {"action":"review"${missing.length ? `,"variants":${JSON.stringify(missing)}` : ''}}` });
    }
    st.applied = { candidate: c.id, versionId: version?.versionId, seq: st.seq + 1 };
    it.emit(ctx, rollback ? 'rolled_back' : 'applied', { candidate: c.id, score: c.score, paramDiff: w.diff, files: w.files, version, verified: w.verified, preview: { after: c.sheet } });
    return {
      exitCode: EXIT.OK,
      data: {
        ok: true, status: rollback ? 'rolled_back' : 'applied', candidate: c.id, score: c.score, paramDiff: w.diff, files: w.files, version, ...summary(st, p), diagnostics,
        note: '源文件已按候选写回（只替换参数数字；回退基线时逐字节还原）。export 用当前源文件，状态仍需 export → verify_package；不会自动导出或确认降级',
        next: [`export {"project":"${args.project}","version":"selected"}`, `verify_package {"project":"${args.project}","package":"<export 返回的 package>"}`, ...(rollback ? [] : [`回退：iterate_apply {"project":"${args.project}","runId":"${st.runId}","candidate":"baseline"}`])],
      },
    };
  });
}

export const ITERATE_TOOLS: ToolDef[] = [
  {
    name: 'iterate_start', title: '开始一次迭代（评估基线）', writes: 'outputs',
    description: '从目标与受约束参数表开始一次迭代运行：goal（或项目内 goalFile）给出 description、objectives（度量上下限，省略则用 preset readable）与 params（允许改的数值字段：合成场景 pointer + min/max）。立即渲染基线的采样帧、去粒子参考帧与纯环境参考帧，测出粒子覆盖、出框、遮挡主体、过曝、对比度、时间覆盖等度量，返回结构化诊断与联系表图（images:true 时附图）。产物在 out/iterations/<runId>/，事件流 events.jsonl 可追加读取。得分只覆盖采样帧（goal.variants × goal.ticks，结果的 verification 写明范围）；整段逐 tick 用 iterate_control action:"review"。不改源文件。',
    inputSchema: { type: 'object', additionalProperties: false, required: ['project'], properties: { ...P, goal: GOAL_SCHEMA, goalFile: { type: 'string', description: '项目内目标 JSON 路径（与 goal 二选一）' }, runId: { type: 'string', pattern: '^[a-z0-9][a-z0-9-]{2,63}$' }, ...IMAGES } },
    handler: iterateStart,
  },
  {
    name: 'iterate_step', title: '评估一个带理由的修改', writes: 'outputs',
    description: '外部模型或人给出一组参数新值（只能是参数表内、上下限内的值，越界报错不截断）与简短公开理由，工具在最佳候选（或 from 指定的候选）上覆盖这些值，真实渲染并度量。得分（加权违反量，0=全部满足）降低至少 minImprovement 才成为新最佳，否则记为拒绝并保留原最佳；候选校验/渲染失败返回 invalid 并回退。不改源文件。',
    inputSchema: { type: 'object', additionalProperties: false, required: ['project', 'runId', 'values', 'reason'], properties: { ...P, ...RUN, values: { type: 'object', minProperties: 1, additionalProperties: { type: 'number' } }, reason: { type: 'string', minLength: 3, maxLength: 400, description: '对外可见的简短理由（会写入事件流）；不要放推理过程或敏感信息' }, actor: { enum: ['external-model', 'human'] }, from: { type: 'string', description: '基于哪个候选（默认最佳）' }, ...IMAGES } },
    handler: iterateStep,
  },
  {
    name: 'iterate_auto', title: '离线自动迭代（有界）', writes: 'outputs',
    description: '内置的有界确定性优化器（不是语言模型）：每步找最突出的违反目标，用已实测的参数敏感度做线性预测挑一个参数一个方向；没有敏感度时按参数表顺序探测；都试过就缩小步长。每步真实渲染复评，变好才接受。在 maxSteps、预算 maxEvaluations、耐心 patience、全部满足或收敛时停止；每步之间读暂停/取消请求。goal_met 指采样集上满足（不代表整段每个 tick），之后应 iterate_control action:"review" 复核。不改源文件。',
    inputSchema: { type: 'object', additionalProperties: false, required: ['project', 'runId'], properties: { ...P, ...RUN, maxSteps: { type: 'integer', minimum: 1, maximum: 100, description: '本次调用最多走几步，默认 8' }, ...IMAGES } },
    handler: iterateAuto,
  },
  {
    name: 'iterate_status', title: '迭代状态与事件', writes: 'none',
    description: '不给 runId：列出项目的全部迭代运行，附度量目录、预设与目标 schema。给 runId：运行状态、最佳/基线、全部候选、某个候选（默认最佳）的结构化观察、参数表与实测敏感度、是否有进程正在推进、待处理的控制请求，以及 seq > since 的事件（增量读取）。只读。',
    inputSchema: { type: 'object', additionalProperties: false, required: ['project'], properties: { ...P, runId: { type: 'string' }, since: { type: 'integer', minimum: 0 }, limit: { type: 'integer', minimum: 1, maximum: 2000 }, candidate: { type: 'string' }, ...IMAGES } },
    handler: iterateStatus,
  },
  {
    name: 'iterate_control', title: '暂停/恢复/取消/采纳人工修改/逐 tick 复核/换采样集', writes: 'outputs',
    description: 'pause：停止自动迭代（另一进程正在跑 iterate_auto 或复核时，当前一步/一块结束后生效），暂停期间可用 iterate_step 人工接手；resume：恢复；cancel：终止运行（仍可 apply 最佳或回退）；finish：外部模型/人宣布结束（写 terminated 事件，之后不再接受候选）；reopen：重开已结束的运行（可追加评估预算）；adopt_sources：源文件在运行之外被改动（状态 conflict）时，以当前源文件为新基线重新评估，之前的度量不再比较。工具从不静默覆盖运行之外的修改。review：对一个已评估候选（默认 best）按整数 tick 逐帧出图度量（variants 默认目标的采样变体，["*"] 为全部；from/to/every 默认 0..end 每 tick；maxFrames 为本次出帧预算，默认 240），用同一组目标判定 passed（所选变体整段每个整数 tick 都满足）/ failed（给出最差帧、超出的 tick 区间、诊断图与新采样集）/ incomplete（预算、范围、暂停、取消、冲突使结论不完整，可用 review:"rNNN" 续扫）；不产生候选、不动最佳与源文件、不写回、不导出。resample：换采样集（review:"rNNN" 用该复核给出的新采样集，或给 variants/ticks），在新 epoch 上重评基线参数与原候选（candidate，默认复核对象或 best），旧采样集的得分不再比较。',
    inputSchema: { type: 'object', additionalProperties: false, required: ['project', 'runId', 'action'], properties: {
      ...P, ...RUN, action: { enum: ['pause', 'resume', 'cancel', 'finish', 'reopen', 'adopt_sources', 'review', 'resample'] },
      by: { type: 'string', maxLength: 40, description: '谁发起（如 human、desktop、external-model）' }, reason: { type: 'string', maxLength: 400, description: '简短公开理由（写入事件流）' },
      addEvaluations: { type: 'integer', minimum: 1, maximum: 200, description: 'reopen / resample 时追加的评估预算' },
      candidate: { type: 'string', description: 'review / resample：候选（"best" 默认、"baseline" 或 cNNN）' },
      review: { type: 'string', pattern: '^r\\d{3,}$', description: 'review：续扫这次复核；resample：用这次复核给出的新采样集' },
      variants: { type: 'array', minItems: 1, maxItems: 8, items: { type: 'string' }, description: 'review：复核哪些变体（["*"] = 全部）；resample：新采样集的变体' },
      from: { type: 'integer', minimum: 0, description: 'review：起始 tick（默认 0）' }, to: { type: 'integer', minimum: 0, description: 'review：结束 tick（默认 durationTicks）' },
      every: { type: 'integer', minimum: 1, description: 'review：步长（默认 1；> 1 时不能给出整段通过）' },
      maxFrames: { type: 'integer', minimum: 1, maximum: rv.MAX_REVIEW_FRAMES, description: `review：本次最多出几帧候选画面（每帧另需 2 张按内容缓存的参考帧），默认 ${rv.DEFAULT_REVIEW_FRAMES}；超出部分不扫，结论为 incomplete` },
      ticks: { type: 'array', minItems: 1, maxItems: 24, items: timeSpec, description: 'resample：新采样时刻' },
      ...IMAGES,
    } },
    handler: iterateControl,
  },
  {
    name: 'iterate_apply', title: '写回候选并出版本（可回退）', writes: 'project',
    description: '把一个已评估的候选（best / baseline / cNNN）写回参数所在的源文件：只替换数字、保留格式；回退 baseline 时逐字节还原首次写回前的文件。先检查源文件未被运行之外修改。随后渲染整片版本并 select（render:false 跳过），next 给出 export {"version":"selected"} 与 verify_package。不导出、不确认降级、不部署。',
    inputSchema: { type: 'object', additionalProperties: false, required: ['project', 'runId'], properties: { ...P, ...RUN, candidate: { type: 'string', description: '"best"（默认）、"baseline" 或候选 id' }, render: { type: 'boolean' }, output: { type: 'string', description: '出版本用的输出，默认目标里的 output' }, note: { type: 'string', maxLength: 200 } } },
    handler: iterateApply,
  },
];
