/**
 * 逐 tick 复核（iterate_control review）与换采样集（resample）：真实后端。
 * 反例：spore-bloom 的内置搜索最佳在 5 个采样时刻上 0 分，逐 tick 双变体复核在 T83 出框（两个变体都超过 border.peak 上限 0.03，night 更差）。
 * 具体像素值随离线渲染基线变化，断言只看判定、最差帧位置，以及同一数值在复核、结论文字与换采样集之间是否一致。
 * 证明：普通结果只声明覆盖采样帧；复核给出最差帧/区间/证据/新采样集；预算截断与续扫；换采样集后旧分数不比较；
 * 失败不改源文件、不写回、不导出；暂停/取消/冲突/中断/变体来源不一致都如实处理；lantern-orbit 换一张参数表，不按样例特判。
 */
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { appendFileSync, existsSync, readFileSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import { describe, test } from 'node:test';
import * as it from '../src/iterate.ts';
import { combineVariants } from '../src/iterate-metrics.ts';
import { failedFrames, judgeReview } from '../src/iterate-review.ts';
import { canRender, sourceHashes, tmpWorkspace, tool } from './helpers.ts';

const must = (r: any) => {
  assert.equal(r.exitCode, 0, JSON.stringify(r.data).slice(0, 1500));
  return r.data;
};
const events = (proj: string, runId: string) => readFileSync(path.join(proj, 'out/iterations', runId, 'events.jsonl'), 'utf8').trim().split('\n').map((l) => JSON.parse(l));
const sha = (f: string) => createHash('sha256').update(readFileSync(f)).digest('hex');

function assertStream(proj: string, runId: string, ws: string): any[] {
  const evs = events(proj, runId);
  evs.forEach((e, i) => {
    assert.equal(e.seq, i + 1);
    assert.equal(e.schema, it.EVENT_SCHEMA);
  });
  const steps = new Set<string>();
  const reviews = new Set<string>();
  for (const e of evs) {
    if (e.type === 'step_started') steps.add(e.candidate);
    if (e.type === 'step_completed' || e.type === 'step_failed') steps.delete(e.candidate);
    if (e.type === 'review_started') reviews.add(e.review);
    if (e.type === 'review_completed') reviews.delete(e.review);
  }
  assert.equal(steps.size, 0, '步骤都闭合');
  assert.equal(reviews.size, 0, '复核都闭合');
  const text = readFileSync(path.join(proj, 'out/iterations', runId, 'events.jsonl'), 'utf8');
  assert.ok(!text.includes(ws) && !/\/Users\/|\/private\/|\/home\//.test(text), '事件里没有本机路径');
  return evs;
}

/** 把 failingTicks（形如 'T76,T78-79,T81-83'）展开成 tick 列表；格式不对直接抛错。 */
function expandTicks(s: string): number[] {
  assert.match(s, /^T\d+(-\d+)?(,T\d+(-\d+)?)*$/, `failingTicks 格式不对：${JSON.stringify(s)}`);
  return s.split(',').flatMap((r) => {
    const [a, b = a] = r.slice(1).split('-').map(Number);
    assert.ok(a <= b, `区间倒置：${r}`);
    return Array.from({ length: b - a + 1 }, (_, i) => a + i);
  });
}

const tk = (variant: string, tick: number, coverage: number, border = 0) => ({ tick, variant, coverage, border, occlusion: 0, clipped: 0, contrast: coverage ? 0.3 : 0, centerOffset: 0, subjectPixels: 0.1 });

describe('纯函数：按变体判定，不把变体混在一起', () => {
  const objectives = [{ metric: 'active.ratio', min: 0.6 }, { metric: 'border.peak', max: 0.03 }];
  const base = { objectives, errors: [], frames: {}, durations: { default: 4, night: 4 }, range: { from: 0, to: 'end' as const, every: 1 }, variants: ['default', 'night'] };

  test('一个变体的比例类目标不达标，另一个变体不能把它摊平', () => {
    const ticks = { default: [0, 0, 0.01, 0.01, 0].map((c, i) => tk('default', i, c)), night: [0, 1, 2, 3, 4].map((i) => tk('night', i, 0.01)) };
    const merged = combineVariants(objectives, ticks);
    assert.equal(merged.metrics['active.ratio'], 0.4, '取最差变体，不是合并后的 0.7');
    assert.equal(merged.from['active.ratio'], 'default');
    const j = judgeReview({ ...base, ticks });
    assert.equal(j.verdict, 'failed');
    const ar = j.objectives.find((o) => o.metric === 'active.ratio')!;
    assert.deepEqual(ar.verdicts, { default: 'fail', night: 'pass' });
    const ff = failedFrames(base, j);
    assert.deepEqual([ff[0].metric, ff[0].variant, ff[0].value], ['active.ratio', 'default', 0.4], '失败值是该变体的比例，不是单帧值');
  });

  test('部分扫描：峰值类超限可判失败；平均/比例类只给 undetermined；没扫完不说通过', () => {
    const partial = { ...base, ticks: { default: [0, 1, 2, 3, 4].map((i) => tk('default', i, 0.01)), night: [tk('night', 0, 0.01), tk('night', 1, 0.01, 0.05)] } };
    const j = judgeReview(partial);
    assert.equal(j.verdict, 'failed');
    assert.deepEqual(j.objectives.find((o) => o.metric === 'border.peak')!.failingTicks, { night: [[1, 1]] });
    assert.equal(j.objectives.find((o) => o.metric === 'active.ratio')!.verdicts.night, 'undetermined');
    const ok = judgeReview({ ...base, ticks: { default: partial.ticks.default, night: [tk('night', 0, 0.01)] } });
    assert.equal(ok.verdict, 'incomplete');
    assert.equal(ok.verified.night.wholeSegment, false);
  });

  test('后来范围更窄的复核不能盖掉失败结论；只复核部分变体的通过不算整段通过', () => {
    const rs = (id: string, verdict: any, variants: string[], variantVerdicts: any) => ({ id, candidate: 'c002', epoch: 0, verdict, variants, range: { from: 0, to: 'end' as const, every: 1 }, frames: { done: 1, total: 1 }, seq: 0, variantVerdicts });
    const st: any = { goal: { variant: 'default', variants: ['default', 'night'] }, candidates: [], reviews: [rs('r001', 'failed', ['default', 'night'], { default: 'passed', night: 'failed' })] };
    st.reviews.push(rs('r002', 'incomplete', ['default', 'night'], { default: 'incomplete', night: 'incomplete' }), rs('r003', 'passed', ['default'], { default: 'passed' }));
    const r = it.currentReview(undefined, st, 'c002')!;
    assert.equal(r.id, 'r001');
    assert.deepEqual(r.byVariant, { default: 'passed', night: 'failed' });
    assert.equal(it.reviewPassedAll(r), false);
    st.reviews = [rs('r003', 'passed', ['default'], { default: 'passed' })];
    const p = it.currentReview(undefined, st, 'c002')!;
    assert.deepEqual(p.byVariant, { default: 'passed', night: 'unreviewed' });
    assert.equal(it.reviewPassedAll(p), false, 'night 没复核，不能说整段通过');
  });
});

describe('真实后端：spore-bloom 采样达标 ≠ 整段达标', { skip: !canRender }, () => {
  const ws = tmpWorkspace('dense-');
  const proj = path.join(ws, 'sb');
  const runId = 'auto-a';
  let orig: Record<string, string>;
  let c018Sheet: string;
  const LIMIT = 0.03;
  let worst: { variant: string; tick: number; value: number };
  let defaultValue: number;
  /** 从复核落盘的逐 tick 度量独立筛出 border 超限的 tick，不经过工具自己的区间格式化。 */
  const overLimit = (review: string, variant: string): number[] => {
    const rec = JSON.parse(readFileSync(path.join(proj, 'out/iterations', runId, 'reviews', review, 'review.json'), 'utf8'));
    const ticks: any[] = rec.ticks[variant];
    assert.ok(ticks?.length, `review.json 里有 ${variant} 的逐 tick 度量`);
    return ticks.filter((t) => t.border > LIMIT).map((t) => t.tick).sort((a, b) => a - b);
  };

  test('内置搜索采样 0 分；结果、事件与 next 明确只覆盖采样帧', () => {
    must(tool(ws, 'create_project', { dir: 'sb', example: 'spore-bloom' }));
    orig = sourceHashes(proj);
    must(tool(ws, 'iterate_start', { project: 'sb', goalFile: 'goals/readable.json', runId }));
    const a = must(tool(ws, 'iterate_auto', { project: 'sb', runId, maxSteps: 40 }));
    assert.equal(a.stoppedBy, 'goal_met');
    assert.equal(a.best.candidate, 'c018');
    assert.equal(a.bestObservation.score, 0, '采样帧上 0 分');
    assert.deepEqual(a.bestObservation.violations, []);
    assert.deepEqual(a.bestObservation.params, { 'bloom.count': 10, 'bloom.size': 0.3816, 'bloom.speed': 0.24, 'drift.count': 6 });
    assert.equal(a.verification.kind, 'sampled');
    assert.deepEqual(a.verification.variants, ['default']);
    assert.equal(a.verification.frames, 5);
    assert.equal(a.verification.denseReview, undefined);
    assert.match(a.verification.claim, /只覆盖采样帧/);
    assert.equal(a.bestObservation.scope.kind, 'sampled');
    assert.match(a.next[0], /"action":"review"/);
    const term = events(proj, runId).find((e) => e.type === 'terminated');
    assert.equal(term.reason, 'goal_met');
    assert.match(term.detail, /采样之外的 tick 未验证/);
    assert.match(term.recommendation, /逐 tick 复核/);
    c018Sheet = sha(path.join(proj, a.best.sheet));
  });

  test('预算截断：只扫 120 帧，default 已能判定失败（T83），night 未扫完；结论不虚报整段', () => {
    const r = tool(ws, 'iterate_control', { project: 'sb', runId, action: 'review', variants: ['default', 'night'], maxFrames: 120 });
    assert.equal(r.exitCode, 1, '复核失败可归咎于候选：退出码 1');
    const d = r.data;
    assert.equal(d.verdict, 'failed');
    assert.equal(d.stoppedBy, 'budget');
    assert.deepEqual(d.frames, { done: 120, total: 202, remaining: 82 });
    assert.equal(d.verified.default.wholeSegment, true);
    assert.equal(d.verified.night.wholeSegment, false);
    assert.equal(d.verified.night.ticks, 'T0-18');
    assert.equal(d.failedFrames.length, 1, 'night 只扫了 T0-18，没有超限');
    const f0 = d.failedFrames[0];
    assert.deepEqual([f0.variant, f0.tick, f0.metric, f0.limit], ['default', 83, 'border.peak', LIMIT], '已扫完的 default 在 T83 出框');
    assert.ok(f0.value > LIMIT, `default T83 border.peak=${f0.value} 超过上限`);
    assert.deepEqual(expandTicks(f0.failingTicks), overLimit('r001', 'default'), 'failingTicks 与逐 tick 度量一致');
    defaultValue = f0.value;
    assert.equal(d.diagnostics[0].code, 'review_failed');
    assert.ok(d.next.some((x: string) => /"review":"r001"/.test(x) && /82 帧/.test(x)), '给出续扫入口');
  });

  test('续扫：night T83 最差；给出证据图、新采样集与可执行入口；复核不动候选、源文件与选定版本', () => {
    const d = tool(ws, 'iterate_control', { project: 'sb', runId, action: 'review', review: 'r001', images: true }).data;
    assert.equal(d.verdict, 'failed');
    assert.equal(d.stoppedBy, 'complete');
    assert.deepEqual(d.frames, { done: 202, total: 202, remaining: 0 });
    assert.deepEqual(d.failedFrames.map((f: any) => [f.variant, f.tick, f.metric, f.limit]), [['night', 83, 'border.peak', LIMIT], ['default', 83, 'border.peak', LIMIT]], '失败记录按严重程度：night 在前，default 在后');
    const [top, dflt] = d.failedFrames;
    assert.ok(dflt.value > LIMIT, `default T83 border.peak=${dflt.value} 超过上限`);
    assert.ok(top.value > dflt.value, `night ${top.value} 比 default ${dflt.value} 更差`);
    assert.equal(dflt.value, defaultValue, '续扫不改 default 已有的结论');
    for (const f of d.failedFrames) assert.deepEqual(expandTicks(f.failingTicks), overLimit('r001', f.variant), `${f.variant} 的 failingTicks 与逐 tick 度量一致`);
    worst = { variant: top.variant, tick: top.tick, value: top.value };
    assert.deepEqual(d.failed, ['border.peak']);
    assert.deepEqual(d.passed.sort(), ['active.ratio', 'clipped.peak', 'contrast.mean', 'coverage.peak', 'occlusion.peak']);
    assert.ok(d.claim.includes(`最差 night T83 border.peak=${top.value} 超上限 ${LIMIT}；`), d.claim);
    assert.ok(readFileSync(path.join(proj, d.evidence.sheet)).subarray(1, 4).toString() === 'PNG');
    assert.ok(d.evidence.frames.some((f: any) => f.variant === 'night' && f.tick === 83 && existsSync(path.join(proj, f.mask))));
    assert.deepEqual(d.nextSampling.addedVariants, ['night']);
    assert.ok(d.nextSampling.added.includes(worst.tick));
    const goal = JSON.parse(readFileSync(path.join(proj, d.nextGoal), 'utf8'));
    assert.deepEqual(goal.objectives, JSON.parse(readFileSync(path.join(proj, 'goals/readable.json'), 'utf8')).objectives, '同一组目标（不改阈值）');
    assert.ok(d.next[0].includes('"action":"resample","review":"r001"'));
    assert.ok(d.next.some((x: string) => x.startsWith('iterate_start') && x.includes(d.nextGoal)));
    // 不污染
    assert.deepEqual(sourceHashes(proj), orig);
    assert.equal(sha(path.join(proj, 'out/iterations', runId, 'c018/sheet.png')), c018Sheet, '候选的采样证据不被覆盖');
    assert.ok(!existsSync(path.join(proj, 'out/selection.json')), '没有选定版本');
    const evs = assertStream(proj, runId, ws);
    assert.ok(!evs.some((e) => e.type === 'applied'));
    const st = must(tool(ws, 'iterate_status', { project: 'sb', runId }));
    assert.equal(st.best.candidate, 'c018');
    assert.equal(st.evaluations, 19, '复核不计评估数');
    assert.equal(st.verification.denseReview.verdict, 'failed');
    assert.ok(st.next[0].includes('"action":"resample"'));
  });

  test('失败后再做一次部分复核：不盖掉失败结论，next 仍指向换采样集', () => {
    const d = must(tool(ws, 'iterate_control', { project: 'sb', runId, action: 'review', variants: ['default'], from: 0, to: 50 }));
    assert.equal(d.verdict, 'incomplete');
    const st = must(tool(ws, 'iterate_status', { project: 'sb', runId }));
    assert.equal(st.verification.denseReview.review, 'r001');
    assert.equal(st.verification.denseReview.verdict, 'failed');
    assert.equal(st.verification.denseReview.byVariant.night, 'failed');
    assert.ok(st.next[0].includes('"action":"resample","review":"r001"'));
  });

  test('另开一轮：next-goal.json 可直接 iterate_start（两变体采样，同一组目标）', () => {
    const d = must(tool(ws, 'iterate_start', { project: 'sb', goalFile: 'out/iterations/auto-a/reviews/r001/next-goal.json', runId: 'round-b' }));
    assert.deepEqual(d.verification.variants, ['default', 'night']);
    assert.ok(d.observation.perTick.some((t: any) => t.variant === 'night' && t.tick === 83));
  });

  test('换采样集：新 epoch 重评基线与 c018，旧分数标为不可比；继续调参后逐 tick 两变体复核通过', () => {
    const d = must(tool(ws, 'iterate_control', { project: 'sb', runId, action: 'resample', review: 'r001', addEvaluations: 40 }));
    assert.equal(d.sampling.epoch, 1);
    assert.deepEqual(d.sampling.variants, ['default', 'night']);
    assert.equal(d.baselineObservation.kind, 'resample');
    assert.equal(d.carried.from, 'c018');
    const carried = d.carried.observation;
    assert.ok(carried.score > 0, 'c018 在新采样集上不再是 0 分');
    assert.deepEqual([carried.violations[0].metric, carried.violations[0].worstTick, carried.violations[0].worstVariant, carried.violations[0].value], ['border.peak', worst.tick, worst.variant, worst.value], '新采样集上 c018 的最差帧与复核一致');
    const st = must(tool(ws, 'iterate_status', { project: 'sb', runId }));
    assert.equal(st.candidates.find((c: any) => c.id === 'c018').comparable, false);
    assert.equal(st.candidates.find((c: any) => c.id === carried.candidate).comparable, true);
    assert.ok(events(proj, runId).some((e) => e.type === 'resampled' && e.previous.id !== e.sampling.id));
    const again = tool(ws, 'iterate_control', { project: 'sb', runId, action: 'resample', review: 'r001' });
    assert.equal(again.exitCode, 2);
    assert.equal(again.data.errors[0].code, 'no_next_sampling');
    const a = must(tool(ws, 'iterate_auto', { project: 'sb', runId, maxSteps: 40 }));
    assert.equal(a.stoppedBy, 'goal_met');
    const rv = must(tool(ws, 'iterate_control', { project: 'sb', runId, action: 'review', variants: ['*'] }));
    assert.equal(rv.verdict, 'passed', rv.claim);
    assert.equal(rv.verified.night.wholeSegment, true);
    assert.equal(rv.candidate, a.best.candidate);
    assert.match(rv.claim, /逐 tick 复核通过/);
    const st2 = must(tool(ws, 'iterate_status', { project: 'sb', runId }));
    assert.equal(st2.verification.denseReview.verdict, 'passed');
    assert.deepEqual(sourceHashes(proj), orig, '全程不改源文件');
    assertStream(proj, runId, ws);
  });

  test('部分范围或步长 > 1：没有超限也只给 incomplete，不说整段通过', () => {
    const a = must(tool(ws, 'iterate_control', { project: 'sb', runId, action: 'review', from: 60, to: 90 }));
    assert.equal(a.verdict, 'incomplete');
    assert.ok(a.undetermined.includes('border.peak'));
    assert.ok(a.undetermined.includes('active.ratio'));
    const b = must(tool(ws, 'iterate_control', { project: 'sb', runId, action: 'review', every: 2 }));
    assert.equal(b.verdict, 'incomplete');
    assert.equal(b.verified.default.wholeSegment, false);
  });

  test('已结束的运行也能暂停：挡住外部模型的复核与换采样集，resume 回到已结束', () => {
    const dir = path.join(proj, 'out/iterations', runId);
    assert.equal(must(tool(ws, 'iterate_status', { project: 'sb', runId })).runStatus, 'finished');
    writeFileSync(path.join(dir, 'control.json'), JSON.stringify({ request: 'pause', by: 'desktop', at: new Date().toISOString() }));
    const r = must(tool(ws, 'iterate_control', { project: 'sb', runId, action: 'review' }));
    assert.equal(r.started, false);
    assert.equal(r.runStatus, 'paused');
    for (const [name, args] of [['iterate_control', { action: 'review', by: 'external-model' }], ['iterate_control', { action: 'resample', ticks: [10, 83] }], ['iterate_step', { values: { 'bloom.speed': 0.2 }, reason: '暂停中人也不能给已结束运行加候选', actor: 'human' }]] as const) {
      const x = tool(ws, name, { project: 'sb', runId, ...args });
      assert.equal(x.exitCode, 2, name);
      assert.equal(x.data.errors[0].code, 'run_paused', `${name} ${JSON.stringify(args)}`);
    }
    const back = must(tool(ws, 'iterate_control', { project: 'sb', runId, action: 'resume' }));
    assert.equal(back.runStatus, 'finished');
    assert.ok(events(proj, runId).some((e) => e.type === 'paused' && e.from === 'finished'));
  });

  test('待处理的暂停请求先生效；暂停中外部模型不能发起复核，人可以', () => {
    must(tool(ws, 'iterate_control', { project: 'sb', runId, action: 'reopen', addEvaluations: 4 }));
    const dir = path.join(proj, 'out/iterations', runId);
    writeFileSync(path.join(dir, 'control.json'), JSON.stringify({ request: 'pause', by: 'desktop', at: new Date().toISOString() }));
    const r = must(tool(ws, 'iterate_control', { project: 'sb', runId, action: 'review' }));
    assert.equal(r.started, false);
    assert.equal(r.runStatus, 'paused');
    const ext = tool(ws, 'iterate_control', { project: 'sb', runId, action: 'review', by: 'external-model' });
    assert.equal(ext.exitCode, 2);
    assert.equal(ext.data.errors[0].code, 'run_paused');
    const h = must(tool(ws, 'iterate_control', { project: 'sb', runId, action: 'review', by: 'human', maxFrames: 10 }));
    assert.equal(h.verdict, 'incomplete');
    assert.equal(h.stoppedBy, 'budget');
    must(tool(ws, 'iterate_control', { project: 'sb', runId, action: 'resume' }));
  });

  test('复核中途进程退出：接管者把它闭合为 interrupted，已扫的帧可续扫', () => {
    const file = path.join(proj, 'out/iterations', runId, 'events.jsonl');
    const last = events(proj, runId).at(-1);
    const st = must(tool(ws, 'iterate_status', { project: 'sb', runId }));
    const partial = st.reviews.at(-1).id;
    appendFileSync(file, JSON.stringify({ ...last, seq: last.seq + 1, type: 'review_started', review: partial, candidate: st.best.candidate }) + '\n');
    const d = must(tool(ws, 'iterate_control', { project: 'sb', runId, action: 'review', review: partial, maxFrames: 400 }));
    const evs = assertStream(proj, runId, ws);
    assert.ok(evs.some((e) => e.type === 'review_completed' && e.review === partial && e.stoppedBy === 'interrupted'));
    assert.equal(d.verdict, 'passed');
    assert.equal(d.frames.done, 202);
  });

  test('源文件在运行之外被改：复核与换采样集都拒绝，不覆盖；已通过的复核标为失效，改回后恢复', () => {
    const f = path.join(proj, 'scene/bloom.json');
    const before = readFileSync(f);
    assert.equal(must(tool(ws, 'iterate_status', { project: 'sb', runId })).verification.denseReview.verdict, 'passed');
    writeFileSync(f, before.toString().replace('"radius": 0.5', '"radius": 0.45'));
    const stale = tool(ws, 'iterate_status', { project: 'sb', runId }).data;
    assert.equal(stale.verification.denseReview.stale, true);
    assert.match(stale.verification.claim, /不再成立/);
    assert.ok(stale.next.some((x: string) => /结论失效/.test(x)));
    const r = tool(ws, 'iterate_control', { project: 'sb', runId, action: 'review' });
    assert.equal(r.exitCode, 2);
    assert.equal(r.data.errors[0].code, 'source_conflict');
    const s = tool(ws, 'iterate_control', { project: 'sb', runId, action: 'resample', ticks: [10, 50, 83] });
    assert.equal(s.exitCode, 2);
    assert.equal(s.data.errors[0].code, 'source_conflict');
    assert.notEqual(sha(f), createHash('sha256').update(before).digest('hex'), '人改的内容保留');
    writeFileSync(f, before);
    assert.equal(tool(ws, 'iterate_status', { project: 'sb', runId }).data.verification.denseReview.stale, undefined);
  });
});

describe('真实后端：lantern-orbit — 变体来源不一致、采样集上限', { skip: !canRender }, () => {
  const ws = tmpWorkspace('dense2-');

  test('参数在 storm 变体里由清单 set 覆盖：点名的多变体采样与复核拒绝，"*" 跳过并列为不可验证（写回改不到它）', () => {
    must(tool(ws, 'create_project', { dir: 'lo', example: 'lantern-orbit' }));
    const params = [{ name: 'embers.count', pointer: '/emitters/@embers/count', min: 1, max: 12, step: 2 }];
    const bad = tool(ws, 'iterate_start', { project: 'lo', goal: { variants: ['default', 'storm'], objectives: [{ metric: 'coverage.mean', min: 0.02 }], params } });
    assert.equal(bad.exitCode, 2);
    assert.equal(bad.data.errors[0].code, 'param_variant_divergent');
    must(tool(ws, 'iterate_start', { project: 'lo', goal: { objectives: [{ metric: 'coverage.mean', min: 0.02 }], params }, runId: 'lo-1' }));
    const r = tool(ws, 'iterate_control', { project: 'lo', runId: 'lo-1', action: 'review', variants: ['storm'] });
    assert.equal(r.exitCode, 2);
    assert.equal(r.data.errors[0].code, 'param_variant_divergent');
    const star = must(tool(ws, 'iterate_control', { project: 'lo', runId: 'lo-1', action: 'review', variants: ['*'], maxFrames: 20 }));
    assert.deepEqual(star.unverifiable.map((x: any) => x.variant), ['storm'], '"*" 跳过来源不同的变体并如实列出');
    assert.ok(!('storm' in star.verified));
    assert.match(star.claim, /未复核 storm/);
  });

  test('写回同一组值不会让复核失效（绑定的是覆盖参数后的场景）；未复核的写回带 sampled_only 提示', () => {
    const goal = { objectives: [{ metric: 'coverage.mean', max: 0.9 }], params: [{ name: 'embers.size', pointer: '/emitters/@embers/size', min: 0.04, max: 0.4 }] };
    must(tool(ws, 'iterate_start', { project: 'lo', goal, runId: 'lo-apply' }));
    const st = must(tool(ws, 'iterate_step', { project: 'lo', runId: 'lo-apply', values: { 'embers.size': 0.2 }, reason: '放大一点看复核绑定' }));
    const cid = st.observation.candidate;
    const rv = must(tool(ws, 'iterate_control', { project: 'lo', runId: 'lo-apply', action: 'review', candidate: cid }));
    assert.equal(rv.verdict, 'passed', rv.claim);
    const ap = must(tool(ws, 'iterate_apply', { project: 'lo', runId: 'lo-apply', candidate: cid, render: false }));
    assert.ok(!ap.diagnostics.some((d: any) => d.code === 'sampled_only' || d.code === 'review_failed'), JSON.stringify(ap.diagnostics));
    must(tool(ws, 'iterate_apply', { project: 'lo', runId: 'lo-apply', candidate: 'baseline', render: false }));
    must(tool(ws, 'iterate_start', { project: 'lo', goal, runId: 'lo-apply2' }));
    const st2 = must(tool(ws, 'iterate_step', { project: 'lo', runId: 'lo-apply2', values: { 'embers.size': 0.21 }, reason: '不复核直接写回' }));
    const ap2 = must(tool(ws, 'iterate_apply', { project: 'lo', runId: 'lo-apply2', candidate: st2.observation.candidate, render: false }));
    assert.ok(ap2.diagnostics.some((d: any) => d.code === 'sampled_only'));
    must(tool(ws, 'iterate_apply', { project: 'lo', runId: 'lo-apply2', candidate: 'baseline', render: false }));
  });

  test('采样集超过每候选 48 帧时提示改用复核', () => {
    const ticks = Array.from({ length: 24 }, (_, i) => i * 4);
    const goal = { ticks, objectives: [{ metric: 'coverage.mean', min: 0.02 }], params: [{ name: 'embers.size', pointer: '/emitters/@embers/size', min: 0.04, max: 0.4 }] };
    const r = must(tool(ws, 'iterate_start', { project: 'lo', goal: { ...goal, variants: ['default', 'dusk', 'default'] } }));
    assert.deepEqual(r.verification.variants, ['default', 'dusk'], '去重；两变体 × 24 = 48 帧在上限内');
    assert.equal(r.observation.perTick.length, 48);
    const r2 = tool(ws, 'iterate_start', { project: 'lo', goal: { ...goal, variants: ['default', 'dusk', 'storm'] } });
    assert.equal(r2.exitCode, 2);
    assert.match(r2.data.errors[0].message, /review/);
  });
});
