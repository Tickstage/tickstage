#!/usr/bin/env node
/**
 * 逐 tick 复核验收：真实后端，CLI 子进程 + 官方 SDK stdio MCP 客户端。
 *  A 复现反例：spore-bloom 内置搜索最佳（c018）在 5 个采样时刻 0 分 → 逐 tick 双变体复核（先用预算截断、再续扫）→ T83 出框
 *  B 复现反例：外部候选 c002 白天逐 tick 全过、夜间 T83 出框
 *  X 独立核对：反例与修复候选均用「改源文件副本 + 分段 iterate_start」逐 tick 重验
 *  C 修复（内置搜索）：resample（失败帧进采样集）→ iterate_auto → 复核，直到整段通过或轮数用完
 *  D 修复（MCP 外部模型逐步，脚本扮演，保量策略）：从 c002 出发 → resample → 按诊断逐步改 → 复核
 *  E 控制：后台复核进行中另一进程 pause / cancel → 块间生效；暂停时外部模型不能发起复核；续扫
 *  F 不污染：全程源文件不变、没有 applied、没有选定版本、没有导出包
 * 产物写在 out/iteration-dense-qa/<名字>/；目录已存在且非空时拒绝（不清空、不覆盖）。
 *
 *   node agent/scripts/iterate-dense-qa.ts [名字]
 */
import { spawn, spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { copyFileSync as cp, existsSync, mkdirSync, readFileSync, readdirSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { Client } from '@modelcontextprotocol/sdk/client/index.js';
import { StdioClientTransport } from '@modelcontextprotocol/sdk/client/stdio.js';
import { scrub } from '../src/iterate.ts';

const STUDIO = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const name = process.argv[2] ?? `run-${new Date().toISOString().replace(/[-:]/g, '').replace(/\..*/, '').replace('T', '-')}`;
if (!/^[a-z0-9][a-z0-9-]{0,63}$/i.test(name)) throw new Error(`名字不合法：${name}`);
const QA = path.join(STUDIO, 'out/iteration-dense-qa', name);
if (existsSync(QA) && readdirSync(QA).length) {
  process.stderr.write(`拒绝：${QA} 已存在且非空（本脚本不清空、不覆盖任何目录；换一个名字）\n`);
  process.exit(2);
}
const WS = path.join(QA, 'work');
const CALLS = path.join(QA, 'calls');
const EVID = path.join(QA, 'evidence');
for (const d of [WS, CALLS, EVID]) mkdirSync(d, { recursive: true });
const CLI = path.join(STUDIO, 'agent/src/cli.ts');
const clean = <T>(v: T): T => scrub(v, [WS, STUDIO]);
// 固定两组参数。每次从仓库样例重新生成逐帧对照，避免依赖本机历史输出。
const PRIOR = {
  c018: { 'bloom.count': 10, 'bloom.size': 0.3816, 'bloom.speed': 0.24, 'drift.count': 6 },
  c002: { 'bloom.count': 90, 'bloom.size': 0.2, 'bloom.speed': 0.12, 'drift.count': 2 },
};

const steps: { n: number; via: string; tool: string; code?: number; ok: boolean; status?: string; ms: number; note?: string }[] = [];
const checks: { scenario: string; name: string; pass: boolean; evidence: unknown }[] = [];
function record(via: string, tool: string, args: unknown, ok: boolean, code: number | undefined, data: any, ms: number, note?: string) {
  const n = steps.length + 1;
  steps.push({ n, via, tool, code, ok, status: data?.status ?? data?.runStatus, ms, note });
  writeFileSync(path.join(CALLS, `${String(n).padStart(3, '0')}-${via}-${tool}.json`), JSON.stringify(clean({ via, tool, arguments: args, exitCode: code, ms, note, response: data }), null, 2) + '\n');
}
function cli(tool: string, args: Record<string, unknown>, note?: string): { code: number; json: any } {
  const t = Date.now();
  const r = spawnSync(process.execPath, [CLI, '--root', WS, tool, '--json', JSON.stringify(args)], { cwd: WS, encoding: 'utf8', env: process.env, maxBuffer: 64 << 20 });
  let json: any;
  try {
    json = JSON.parse(r.stdout);
  } catch {
    json = { parseError: r.stdout.slice(0, 500), stderr: r.stderr.slice(-500) };
  }
  record('cli', tool, args, r.status === 0, r.status ?? -1, json, Date.now() - t, note);
  return { code: r.status ?? -1, json };
}
function check(scenario: string, name: string, pass: boolean, evidence: unknown) {
  checks.push({ scenario, name, pass, evidence: clean(evidence) });
  process.stderr.write(`${pass ? '✔' : '✖'} [${scenario}] ${name}\n`);
}
const sha = (f: string) => createHash('sha256').update(readFileSync(f)).digest('hex');
const SRC = ['scene/bloom.json', 'scene/spores.json', 'scene/base.json', 'cameras/front.json', 'tickstage.project.json', 'goals/readable.json'];
const srcHashes = (proj: string) => Object.fromEntries(SRC.map((f) => [f, sha(path.join(WS, proj, f))]));
const evs = (proj: string, runId: string) => readFileSync(path.join(WS, proj, 'out/iterations', runId, 'events.jsonl'), 'utf8').trim().split('\n').map((l) => JSON.parse(l));
function streamOk(proj: string, runId: string) {
  const list = evs(proj, runId);
  const types: Record<string, number> = {};
  for (const e of list) types[e.type] = (types[e.type] ?? 0) + 1;
  const contiguous = list.every((e, i) => e.seq === i + 1 && e.runId === runId && e.schemaVersion === 1);
  const open = new Set<string>();
  for (const e of list) {
    if (e.type === 'step_started') open.add(e.candidate);
    if (e.type === 'step_completed' || e.type === 'step_failed') open.delete(e.candidate);
    if (e.type === 'review_started') open.add(`review:${e.review}`);
    if (e.type === 'review_completed') open.delete(`review:${e.review}`);
  }
  const dir = path.join(WS, proj, 'out/iterations', runId);
  const reviews = existsSync(path.join(dir, 'reviews')) ? readdirSync(path.join(dir, 'reviews')).map((r) => `reviews/${r}/review.json`) : [];
  const texts = ['events.jsonl', 'run.json', ...reviews].map((f) => [f, readFileSync(path.join(dir, f), 'utf8')] as const);
  const leaks = texts.filter(([, t]) => t.includes(WS) || t.includes(STUDIO) || /\/Users\/|\/private\/|\/home\//.test(t)).map(([f]) => f);
  return { ok: contiguous && open.size === 0 && !leaks.length, events: list.length, types, open: [...open], leaks };
}
const copyEvidence = (proj: string, rel: string | undefined, to: string) => {
  if (rel && existsSync(path.join(WS, proj, rel))) cp(path.join(WS, proj, rel), path.join(EVID, to));
};
const reviewFile = (proj: string, runId: string, id: string) => JSON.parse(readFileSync(path.join(WS, proj, 'out/iterations', runId, 'reviews', id, 'review.json'), 'utf8'));
const brief = (rv: any) => ({ review: rv.review, candidate: rv.candidate, params: rv.params, verdict: rv.verdict, stoppedBy: rv.stoppedBy, claim: rv.claim, frames: rv.frames, failed: rv.failed, worst: rv.failedFrames?.slice(0, 3), perVariant: Object.fromEntries((rv.objectives ?? []).map((o: any) => [o.metric, o.perVariant])) });
const t0 = Date.now();
const summary: Record<string, any> = {};
const ROUNDS = 3;

/** 独立重验：项目副本里把参数直接写进源文件（patch_json），再分段（每段 ≤ 21 个整数 tick）iterate_start 出帧度量。 */
function independentCheck(label: string, params: Record<string, number>, rec: any) {
  const dir = `check-${label}`;
  cli('create_project', { dir, example: 'spore-bloom' }, `独立重验 ${label}：新副本`);
  const byFile: Record<string, any[]> = { 'scene/bloom.json': [], 'scene/spores.json': [] };
  for (const [k, v] of Object.entries(params)) {
    const [id, field] = k.split('.');
    byFile[id === 'bloom' ? 'scene/bloom.json' : 'scene/spores.json'].push({ op: 'set', pointer: `/emitters/0/${field}`, value: v });
  }
  for (const [file, ops] of Object.entries(byFile)) if (ops.length) cli('patch_json', { project: dir, file, ops }, '把候选参数直接写进副本的源文件');
  const goal = JSON.parse(readFileSync(path.join(WS, dir, 'goals/readable.json'), 'utf8'));
  delete goal.format;
  delete goal.formatVersion;
  const out: Record<string, { worstBorder: [number, number]; mismatched: number[] }> = {};
  for (const variant of ['default', 'night']) {
    const rows: any[] = [];
    for (let k = 0; k < 5; k++) {
      const ticks = Array.from({ length: k === 4 ? 21 : 20 }, (_, i) => 20 * k + i);
      const r = cli('iterate_start', { project: dir, runId: `${variant}-${k}`, goal: { ...goal, variant, ticks } }, `独立重验 ${label} ${variant} T${ticks[0]}-${ticks.at(-1)}`);
      rows.push(...JSON.parse(readFileSync(path.join(WS, dir, 'out/iterations', `${variant}-${k}`, 'c000/candidate.json'), 'utf8')).ticks);
      void r;
    }
    const w = rows.reduce((a, b) => (b.border > a.border ? b : a));
    const mism = rows.filter((o) => {
      const n = rec.ticks[variant]?.find((x: any) => x.tick === o.tick);
      return !n || ['coverage', 'border', 'occlusion', 'clipped', 'contrast'].some((key) => n[key] !== o[key]);
    }).map((o) => o.tick);
    out[variant] = { worstBorder: [w.tick, w.border], mismatched: mism };
  }
  return out;
}

// ---------------- A：复现反例 c018 ----------------
cli('create_project', { dir: 'sb', example: 'spore-bloom' });
const h0 = srcHashes('sb');
const goalFile = 'goals/readable.json';
const objectives0 = JSON.parse(readFileSync(path.join(WS, 'sb', goalFile), 'utf8')).objectives;
{
  const S = 'A';
  cli('iterate_start', { project: 'sb', goalFile, runId: 'auto-a' });
  const au = cli('iterate_auto', { project: 'sb', runId: 'auto-a', maxSteps: 40 }).json;
  const prior = PRIOR.c018;
  check(S, '内置搜索复现 c018（固定参数），采样 0 分', au.stoppedBy === 'goal_met' && au.best.candidate === 'c018' && JSON.stringify(au.bestObservation.params) === JSON.stringify(prior), { stoppedBy: au.stoppedBy, best: au.best, params: au.bestObservation.params });
  check(S, '普通结果只声明覆盖采样帧（verification / terminated / next）', au.verification.kind === 'sampled' && au.verification.frames === 5 && /只覆盖采样帧/.test(au.verification.claim) && evs('sb', 'auto-a').some((e) => e.type === 'terminated' && /采样之外的 tick 未验证/.test(e.detail)) && /"action":"review"/.test(au.next[0]), { verification: au.verification, next0: au.next[0] });
  const r1 = cli('iterate_control', { project: 'sb', runId: 'auto-a', action: 'review', variants: ['default', 'night'], maxFrames: 120 }, '扫描预算 120 帧（不够两变体整段 202 帧）');
  check(S, '预算截断：只扫 120 帧，已能判定失败；night 未扫完，给出续扫入口', r1.code === 1 && r1.json.verdict === 'failed' && r1.json.stoppedBy === 'budget' && r1.json.frames.done === 120 && r1.json.verified.night.wholeSegment === false && r1.json.next.some((x: string) => /"review":"r001"/.test(x) && /没扫/.test(x)), { frames: r1.json.frames, verified: r1.json.verified, worst: r1.json.failedFrames?.[0] });
  const r2 = cli('iterate_control', { project: 'sb', runId: 'auto-a', action: 'review', review: 'r001' }, '续扫剩余帧').json;
  const fd = r2.failedFrames.find((f: any) => f.variant === 'default');
  const fn = r2.failedFrames.find((f: any) => f.variant === 'night');
  check(S, '复现：default T83 border.peak=0.047796、night T83 =0.058004（上限 0.03）', r2.verdict === 'failed' && fd?.tick === 83 && fd.value === 0.047796 && fn?.tick === 83 && fn.value === 0.058004 && fn.limit === 0.03, { claim: r2.claim, failedFrames: r2.failedFrames });
  check(S, '输出具体最差 tick、超出区间、图、候选与参数、通过/失败项、已验证范围', r2.candidate === 'c018' && fn.failingTicks === 'T76,T78-79,T81-86' && r2.evidence?.sheet && r2.passed.length === 5 && r2.failed[0] === 'border.peak' && r2.verified.default.wholeSegment && r2.verified.night.wholeSegment, { evidence: r2.evidence, passed: r2.passed, failed: r2.failed, verified: r2.verified });
  check(S, '失败帧反馈：新采样集（加 night 与失败 tick）+ 可执行入口（resample / next-goal.json）', r2.nextSampling?.addedVariants?.includes('night') && r2.nextSampling.added.includes(83) && /"action":"resample","review":"r001"/.test(r2.next[0]) && r2.next.some((x: string) => x.includes(r2.nextGoal)), { nextSampling: r2.nextSampling, next: r2.next.slice(0, 2) });
  const rec = reviewFile('sb', 'auto-a', 'r001');
  const control = independentCheck('a', prior, rec);
  check('X', 'c018 与独立渲染的两个变体逐 tick 一致', !control.default.mismatched.length && !control.night.mismatched.length, control);
  copyEvidence('sb', r2.evidence?.sheet, 'A-c018-review-sheet.png');
  copyEvidence('sb', r2.evidence?.frames?.find((f: any) => f.variant === 'night')?.mask, 'A-c018-night-t83-mask.png');
  copyEvidence('sb', au.best.sheet, 'A-c018-sampled-sheet.png');
  summary.A = { sampled: { candidate: au.best.candidate, score: au.best.score, params: au.bestObservation.params, verification: au.verification }, review: brief(r2), nextSampling: r2.nextSampling, nextGoal: r2.nextGoal };
}

// ---------------- B：复现反例 c002（外部模型） ----------------
{
  const S = 'B';
  const prior = PRIOR.c002;
  cli('iterate_start', { project: 'sb', goalFile, runId: 'model-b' });
  const st = cli('iterate_step', { project: 'sb', runId: 'model-b', values: prior, reason: '外部候选 c002（白天达标）', actor: 'external-model' }).json;
  const r = cli('iterate_control', { project: 'sb', runId: 'model-b', action: 'review', variants: ['*'] }).json;
  const night = r.failedFrames?.find((f: any) => f.variant === 'night');
  const border = r.objectives.find((o: any) => o.metric === 'border.peak');
  check(S, '复现：c002 采样 0 分；逐 tick default 全过（border 0.023797），night T83=0.040765 失败', st.observation.score === 0 && r.verdict === 'failed' && night?.tick === 83 && night.value === 0.040765 && border.perVariant.default === 0.023797 && !r.failedFrames.some((f: any) => f.variant === 'default'), { claim: r.claim, perVariant: border.perVariant, failingTicks: night?.failingTicks });
  const rec = reviewFile('sb', 'model-b', r.review);
  const control = independentCheck('b', prior, rec);
  check('X', 'c002 与独立渲染的两个变体逐 tick 一致', !control.default.mismatched.length && !control.night.mismatched.length, control);
  copyEvidence('sb', r.evidence?.sheet, 'B-c002-review-sheet.png');
  summary.B = { candidate: st.observation.candidate, params: prior, review: brief(r) };
}

// ---------------- C：修复（内置搜索，失败帧进采样集） ----------------
let fixC: any;
{
  const S = 'C';
  const rounds: any[] = [];
  let review = 'r001';
  for (let round = 1; round <= ROUNDS; round++) {
    const rs = cli('iterate_control', { project: 'sb', runId: 'auto-a', action: 'resample', review, addEvaluations: 40 }, `第 ${round} 轮：失败帧进采样集，重评基线与原候选`).json;
    const au = cli('iterate_auto', { project: 'sb', runId: 'auto-a', maxSteps: 40 }).json;
    const rv = cli('iterate_control', { project: 'sb', runId: 'auto-a', action: 'review', variants: ['*'] }, `第 ${round} 轮最佳逐 tick 两变体复核`).json;
    rounds.push({ round, sampling: rs.sampling, carried: rs.carried && { from: rs.carried.from, as: rs.carried.as, score: rs.carried.observation?.score, worst: rs.carried.observation?.violations?.[0] }, auto: { stoppedBy: au.stoppedBy, best: au.best, evaluations: au.evaluations, params: au.bestObservation?.params }, review: brief(rv) });
    if (round === 1) check(S, '换采样集后 c018 在新采样集上不再 0 分（失败帧被看见），旧分数标为不可比', rs.ok && rs.carried?.observation?.score > 0 && rs.carried.observation.violations[0].worstVariant === 'night' && rs.carried.observation.violations[0].worstTick === 83 && cli('iterate_status', { project: 'sb', runId: 'auto-a' }).json.candidates.find((c: any) => c.id === 'c018').comparable === false, rounds[0]);
    fixC = { rv, au };
    if (rv.verdict !== 'failed') break;
    review = rv.review;
  }
  check(S, `修复候选逐 tick 两变体整段通过（≤ ${ROUNDS} 轮）`, fixC.rv.verdict === 'passed' && fixC.rv.verified.default.wholeSegment && fixC.rv.verified.night.wholeSegment, rounds.map((r) => ({ round: r.round, best: r.auto.best, verdict: r.review.verdict, claim: r.review.claim })));
  check(S, '同一组目标（阈值未改）', JSON.stringify(fixC.rv.objectives.map((o: any) => ({ metric: o.metric, min: o.min, max: o.max }))) === JSON.stringify(objectives0.map((o: any) => ({ metric: o.metric, min: o.min, max: o.max }))), objectives0);
  copyEvidence('sb', fixC.rv.evidence?.sheet, 'C-fix-review-sheet.png');
  summary.C = { rounds };
}

// ---------------- D：修复（MCP 外部模型逐步，脚本扮演，保量） ----------------
/**
 * 脚本扮演外部模型（不是语言模型）。保量策略：不改名字以 .count 结尾的数量参数；看诊断：出框（border 超上限）是爆发云扩得太远，
 * 先降速度、再缩尺寸——有实测方向（measuredHelps）就沿实测方向，否则按这个顺序探测；每步改当前值的 15%。被拒的参数本轮不再试。
 */
function pickKeepVolume(obs: any, params: any[], tried: Set<string>): { values: Record<string, number>; reason: string } | undefined {
  const v = obs.violations?.[0];
  if (!v) return undefined;
  const order = params.filter((p) => !p.name.endsWith('.count')).sort((a, b) => Number(!/speed/.test(a.name)) - Number(!/speed/.test(b.name)));
  for (const p of order) {
    if (tried.has(p.name)) continue;
    const help = v.measuredHelps?.find((h: any) => h.param === p.name);
    const dir = help ? (help.direction === 'decrease' ? -1 : 1) : v.bound === 'max' ? -1 : 1;
    const to = Math.min(p.max, Math.max(p.min, Number((p.value * (1 + dir * 0.15)).toFixed(4))));
    if (to === p.value) continue;
    const where = `${v.worstVariant ?? ''} T${v.worstTick}`.trim();
    return { values: { [p.name]: to }, reason: `${v.metric}=${v.value} ${v.bound === 'max' ? '超上限' : '低于下限'} ${v.limit}（最差 ${where}）：${help ? `实测 ${p.name} 斜率 ${help.slope}，` : ''}${dir < 0 ? '减' : '加'} ${p.name} 15%，不减数量保体量` };
  }
  return undefined;
}
let fixD: any;
{
  const S = 'D';
  const client = new Client({ name: 'iterate-dense-qa', version: '0' });
  await client.connect(new StdioClientTransport({ command: process.execPath, args: [path.join(STUDIO, 'agent/src/mcp.ts'), '--root', WS], cwd: WS, env: { ...process.env } as Record<string, string>, stderr: 'pipe' }));
  const mcp = async (tool: string, args: Record<string, unknown>, note?: string) => {
    const t = Date.now();
    const r: any = await client.callTool({ name: tool, arguments: args });
    const images = (r.content ?? []).filter((c: any) => c.type === 'image');
    record('mcp', tool, args, !r.isError, r.isError ? 1 : 0, { ...r.structuredContent, mcpImages: images.length }, Date.now() - t, note);
    return { data: r.structuredContent, images };
  };
  const runId = 'model-b';
  const first = (await mcp('iterate_control', { project: 'sb', runId, action: 'review', review: 'r001', images: true }, '外部模型读取 c002 的复核结论（已扫完，不再出帧）'));
  if (first.images[0]) writeFileSync(path.join(EVID, 'D-mcp-review-image.png'), Buffer.from(first.images[0].data, 'base64'));
  check(S, 'MCP：复核结果带证据图与结构化失败帧，可被外部模型读取', first.images.length === 1 && first.data.failedFrames?.[0]?.variant === 'night' && first.data.diagnostics?.[0]?.code === 'review_failed', { failedFrames: first.data.failedFrames, next: first.data.next?.slice(0, 2) });
  let review = 'r001';
  const rounds: any[] = [];
  for (let round = 1; round <= ROUNDS; round++) {
    const rs = (await mcp('iterate_control', { project: 'sb', runId, action: 'resample', review, addEvaluations: 20, by: 'external-model' }, `第 ${round} 轮：把复核失败帧加入采样集，重评基线与原候选`)).data;
    let obs = rs.carried?.observation ?? rs.baselineObservation;
    let params = rs.params;
    const trail: any[] = [];
    const tried = new Set<string>();
    for (let i = 0; i < 8 && obs.score > 0; i++) {
      const mv = pickKeepVolume(obs, params, tried);
      if (!mv) break;
      const r = (await mcp('iterate_step', { project: 'sb', runId, values: mv.values, reason: mv.reason, actor: 'external-model' })).data;
      trail.push({ values: mv.values, reason: mv.reason, status: r.status, score: r.observation?.score });
      if (r.status !== 'improved') tried.add(Object.keys(mv.values)[0]);
      params = r.params ?? params;
      obs = (await mcp('iterate_status', { project: 'sb', runId })).data.observation;
    }
    const rv = (await mcp('iterate_control', { project: 'sb', runId, action: 'review', variants: ['*'], images: true }, `第 ${round} 轮最佳逐 tick 两变体复核`));
    if (rv.images[0]) writeFileSync(path.join(EVID, `D-round${round}-review-image.png`), Buffer.from(rv.images[0].data, 'base64'));
    rounds.push({ round, sampling: rs.sampling, carried: rs.carried && { from: rs.carried.from, as: rs.carried.as, score: rs.carried.observation?.score }, trail, best: obs.candidate, params: obs.params, review: brief(rv.data) });
    fixD = rv.data;
    if (rv.data.verdict !== 'failed') break;
    review = rv.data.review;
  }
  await mcp('iterate_control', { project: 'sb', runId, action: 'finish', by: 'external-model', reason: '逐 tick 复核后交给人决定是否写回' });
  await client.close();
  check(S, `保量修复：外部模型逐步（MCP）后逐 tick 两变体整段通过（≤ ${ROUNDS} 轮）`, fixD.verdict === 'passed' && fixD.verified.default.wholeSegment && fixD.verified.night.wholeSegment, rounds.map((r) => ({ round: r.round, trail: r.trail, best: r.best, params: r.params, verdict: r.review.verdict, claim: r.review.claim })));
  summary.D = { rounds };
}

// ---------------- X：修复候选独立重验 + 体量对比 ----------------
{
  const volume = (rv: any) => {
    const o = (m: string) => rv.objectives.find((x: any) => x.metric === m);
    return { candidate: rv.candidate, params: rv.params, verdict: rv.verdict, 'coverage.peak': o('coverage.peak')?.perVariant, 'border.peak': o('border.peak')?.perVariant, 'particles.peak(dense)': Math.max(...Object.values(reviewFile('sb', rv === fixD ? 'model-b' : 'auto-a', rv.review).ticks as Record<string, any[]>).flat().map((t: any) => t.particles ?? 0)) };
  };
  const ic = fixC?.rv?.verdict === 'passed' ? independentCheck('c', fixC.rv.params, reviewFile('sb', 'auto-a', fixC.rv.review)) : undefined;
  const id = fixD?.verdict === 'passed' ? independentCheck('d', fixD.params, reviewFile('sb', 'model-b', fixD.review)) : undefined;
  const okc = !!ic && Object.values(ic).every((x) => !x.mismatched.length && x.worstBorder[1] <= 0.03);
  const okd = !!id && Object.values(id).every((x) => !x.mismatched.length && x.worstBorder[1] <= 0.03);
  check('X', '修复候选独立重验：参数直接写进副本源文件、分段出帧，两变体逐 tick 与复核一致且不出框', okc && okd, { C: ic, D: id });
  summary.X = { fixes: { C: fixC?.rv && volume(fixC.rv), D: fixD && volume(fixD) }, independent: { C: ic, D: id }, counterexamples: { c018: summary.A?.review?.perVariant?.['coverage.peak'], c002: summary.B?.review?.perVariant?.['coverage.peak'] } };
}

// ---------------- E：控制（跨进程暂停/取消） ----------------
async function backgroundReview(runId: string, action: 'pause' | 'cancel', candidate: string) {
  const evFile = path.join(WS, 'sb/out/iterations', runId, 'events.jsonl');
  const args = { project: 'sb', runId, action: 'review', candidate, variants: ['*'], maxFrames: 400 };
  const child = spawn(process.execPath, [CLI, '--root', WS, 'iterate_control', '--json', JSON.stringify(args)], { cwd: WS, env: process.env, stdio: ['ignore', 'pipe', 'pipe'] });
  let out = '';
  child.stdout.on('data', (d) => (out += d));
  const exited = new Promise<number>((r) => child.on('exit', (c) => r(c ?? -1)));
  for (let i = 0; i < 4000; i++) {
    if (existsSync(evFile) && readFileSync(evFile, 'utf8').includes('"type":"review_started"')) break;
    await new Promise((r) => setTimeout(r, 5));
  }
  const req = cli('iterate_control', { project: 'sb', runId, action, by: 'desktop' }, `另一进程在复核进行中请求 ${action}`);
  const code = await exited;
  let json: any;
  try {
    json = JSON.parse(out);
  } catch {
    json = { parseError: out.slice(0, 300) };
  }
  record('cli', 'iterate_control(review,background)', args, code === 0 || code === 1, code, json, 0, '后台子进程');
  return { req: req.json, res: json };
}
{
  const S = 'E';
  // 已结束的运行（主流程：auto goal_met 之后复核）上暂停
  cli('iterate_start', { project: 'sb', goalFile, runId: 'ctl-p' });
  cli('iterate_control', { project: 'sb', runId: 'ctl-p', action: 'finish', by: 'external-model', reason: '结束后做复核' });
  const p = await backgroundReview('ctl-p', 'pause', 'baseline');
  check(S, '已结束运行的复核进行中另一进程 pause：只登记，块间生效，运行进入 paused；结论不虚报', p.req.status === 'requested' && p.res.stoppedBy === 'paused' && p.res.frames.done < p.res.frames.total && p.res.runStatus === 'paused', { request: p.req.status, stoppedBy: p.res.stoppedBy, frames: p.res.frames, verdict: p.res.verdict, runStatus: p.res.runStatus });
  const ext = cli('iterate_control', { project: 'sb', runId: 'ctl-p', action: 'review', review: p.res.review, by: 'external-model' }, '暂停中外部模型发起复核：应被拒');
  const rsx = cli('iterate_control', { project: 'sb', runId: 'ctl-p', action: 'resample', ticks: [10, 83], by: 'external-model' }, '暂停中换采样集：应被拒');
  check(S, '暂停期间外部模型不能续扫、不能换采样集（run_paused）', ext.code === 2 && ext.json.errors?.[0]?.code === 'run_paused' && rsx.code === 2 && rsx.json.errors?.[0]?.code === 'run_paused', { review: ext.json.errors?.[0], resample: rsx.json.errors?.[0] });
  const back = cli('iterate_control', { project: 'sb', runId: 'ctl-p', action: 'resume', by: 'human' }).json;
  check(S, 'resume 回到已结束状态（不是 ready）', back.runStatus === 'finished', { runStatus: back.runStatus });
  const cont = cli('iterate_control', { project: 'sb', runId: 'ctl-p', action: 'review', review: p.res.review, maxFrames: 400 }).json;
  check(S, '续扫：同一复核从中断处补齐，基线整段结论为 failed', cont.stoppedBy === 'complete' && cont.frames.remaining === 0 && cont.verdict === 'failed', { frames: cont.frames, claim: cont.claim });
  cli('iterate_start', { project: 'sb', goalFile, runId: 'ctl-c' });
  const fresh = cli('iterate_step', { project: 'sb', runId: 'ctl-c', values: { 'bloom.size': 0.41 }, reason: '一个没出过整段帧的候选，用来测取消' }).json;
  const c = await backgroundReview('ctl-c', 'cancel', fresh.observation.candidate);
  check(S, '复核进行中另一进程 cancel：块间生效，运行取消', c.req.status === 'requested' && c.res.stoppedBy === 'cancelled' && c.res.runStatus === 'cancelled' && c.res.frames.done < c.res.frames.total, { stoppedBy: c.res.stoppedBy, frames: c.res.frames, runStatus: c.res.runStatus });
  for (const r of ['auto-a', 'model-b', 'ctl-p', 'ctl-c']) {
    const s = streamOk('sb', r);
    check(S, `${r} 事件流：seq 连续、步骤与复核都闭合、无本机路径`, s.ok, s);
  }
}

// ---------------- F：不污染 ----------------
{
  const allEvents = ['auto-a', 'model-b', 'ctl-p', 'ctl-c'].flatMap((r) => evs('sb', r));
  check('F', '全程源文件逐字节不变、没有 applied/rolled_back、没有选定版本、没有导出包', JSON.stringify(srcHashes('sb')) === JSON.stringify(h0) && !allEvents.some((e) => e.type === 'applied' || e.type === 'rolled_back') && !existsSync(path.join(WS, 'sb/out/selection.json')) && !existsSync(path.join(WS, 'sb/out/packages')), { sources: Object.keys(h0) });
}

const pass = checks.every((c) => c.pass);
writeFileSync(path.join(QA, 'summary.json'), JSON.stringify(clean({ name, pass, ms: Date.now() - t0, checks, steps, summary }), null, 2) + '\n');
const md = [
  `# 逐 tick 复核验收 ${name}`, '', `结论：${pass ? '全部通过' : '有失败项'}（${checks.filter((c) => c.pass).length}/${checks.length}），用时 ${((Date.now() - t0) / 1000).toFixed(1)} s，工具调用 ${steps.length} 次。`, '',
  '| 场景 | 检查 | 结果 |', '|---|---|---|', ...checks.map((c) => `| ${c.scenario} | ${c.name} | ${c.pass ? '通过' : '**失败**'} |`), '',
  '## A 反例 c018（内置搜索，采样 0 分）', '', '```json', JSON.stringify(clean(summary.A), null, 2), '```', '',
  '## B 反例 c002（外部模型，白天达标）', '', '```json', JSON.stringify(clean(summary.B), null, 2), '```', '',
  '## C 修复：内置搜索（resample → auto → review）', '', '```json', JSON.stringify(clean(summary.C), null, 2), '```', '',
  '## D 修复：MCP 外部模型逐步（脚本扮演，保量策略见 pickKeepVolume）', '', '```json', JSON.stringify(clean(summary.D), null, 2), '```', '',
  '## X 体量对比与独立重验', '', '```json', JSON.stringify(clean(summary.X), null, 2), '```', '',
  '证据：evidence/ 是复核联系表（上排成片、下排诊断图）、失败帧诊断图、MCP 返回的图；calls/ 是每次调用的请求与返回（已去本机路径）；work/ 是真实项目与产物。',
  '度量来自离线 GPU 预览（draft 480x270），只近似 Minecraft 观感；全程未写回、未导出、未在游戏内验证。',
].join('\n');
writeFileSync(path.join(QA, 'SUMMARY.md'), md + '\n');
process.stdout.write(JSON.stringify({ pass, dir: path.relative(STUDIO, QA), checks: checks.length, failed: checks.filter((c) => !c.pass).map((c) => `${c.scenario}:${c.name}`) }, null, 2) + '\n');
process.exitCode = pass ? 0 : 1;
