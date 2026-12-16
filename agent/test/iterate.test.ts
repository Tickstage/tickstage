/**
 * iterate_*：真实后端（studio + ffmpeg，导出另需 studio-fx）端到端，外加纯函数。
 * 新范例 spore-bloom 从真实画面量出问题 → 定向修改 → 量化提升 → 写回 → 导出复核 → 逐字节回退；
 * lantern-orbit 换一张参数表跑无改善停止与失败候选，证明不特判样例。
 */
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { appendFileSync, readFileSync, readdirSync, unlinkSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import { describe, test } from 'node:test';
import * as it from '../src/iterate.ts';
import { evaluate, penaltyOf } from '../src/iterate-metrics.ts';
import { ITERATE_TOOLS } from '../src/iterate-tools.ts';
import { TOOLS } from '../src/tools.ts';
import { AGENT, canExport, canRender, openMcp, sourceHashes, tmpWorkspace, tool } from './helpers.ts';

const CLI = path.join(AGENT, 'src/cli.ts');
const MCP = path.join(AGENT, 'src/mcp.ts');
const must = (r: any) => {
  assert.equal(r.exitCode, 0, JSON.stringify(r.data).slice(0, 1500));
  return r.data;
};
const events = (proj: string, runId: string) => readFileSync(path.join(proj, 'out/iterations', runId, 'events.jsonl'), 'utf8').trim().split('\n').map((l) => JSON.parse(l));

function assertEventStream(evs: any[], runId: string, ws: string): void {
  evs.forEach((e, i) => {
    assert.equal(e.seq, i + 1, 'seq 从 1 连续递增');
    assert.equal(e.runId, runId);
    assert.equal(e.schema, it.EVENT_SCHEMA);
    assert.equal(e.schemaVersion, 1);
    assert.ok(typeof e.ts === 'string' && typeof e.type === 'string');
  });
  const open = new Map<string, number>();
  for (const e of evs) {
    if (e.type === 'step_started') open.set(e.candidate, e.seq);
    if (e.type === 'step_completed' || e.type === 'step_failed') {
      assert.ok(open.has(e.candidate), `${e.type} ${e.candidate} 前有 step_started`);
      open.delete(e.candidate);
    }
  }
  assert.equal(open.size, 0, '每个开始的步骤都有完成或失败');
  const text = JSON.stringify(evs);
  assert.ok(!text.includes(ws), '事件里没有工作区绝对路径');
  assert.ok(!/\/Users\/|\/private\/|\/home\//.test(text), '事件里没有本机路径');
}

/** 事件流 + 快照 + 每个候选明细都不含本机路径。 */
function assertRunClean(proj: string, runId: string, ws: string): void {
  assertEventStream(events(proj, runId), runId, ws);
  const dir = path.join(proj, 'out/iterations', runId);
  const files = ['run.json', ...readdirSync(dir).filter((n) => /^c\d{3}$/.test(n)).map((n) => `${n}/candidate.json`)];
  for (const f of files) {
    const t = readFileSync(path.join(dir, f), 'utf8');
    assert.ok(!t.includes(ws) && !/\/Users\/|\/private\/|\/home\//.test(t), `${f} 不含本机路径`);
  }
}

// 人逐项写下的确认理由（不是按模板批量生成）
const OPERATOR_ACCEPT: Record<string, string> = {
  'particle.alpha_fade': '孢子淡出在原版里直接省略：粒子寿命短，硬消失可以接受',
  'particle.color_end': '颜色渐变用 dust_color_transition 近似，色相走向一致即可',
  'particle.lifetime': '寿命由原版粒子类型决定，爆发持续时间差几 tick 不影响读感',
  'particle.motion': '自有物理不能逐粒子控制，原版运动近似保留上飘与扩散方向',
  'scene.blocks': '苔石与菌柄是预览布景，交付只要菌伞展示体与粒子',
};

describe('纯函数', () => {
  test('迭代工具保留原有顺序', () => {
    assert.deepEqual(TOOLS.filter((t) => t.name.startsWith('iterate_')).map((t) => t.name), ['iterate_start', 'iterate_step', 'iterate_auto', 'iterate_status', 'iterate_control', 'iterate_apply']);
    assert.ok(ITERATE_TOOLS.every((t) => TOOLS.includes(t)));
  });

  test('惩罚：上下限、权重、0 = 满足', () => {
    assert.equal(penaltyOf({ metric: 'coverage.peak', max: 0.3 }, 0.2), 0);
    assert.ok(Math.abs(penaltyOf({ metric: 'coverage.peak', max: 0.3 }, 0.6) - 1) < 1e-9);
    assert.ok(Math.abs(penaltyOf({ metric: 'contrast.mean', min: 0.2, weight: 2 }, 0.1) - 1) < 1e-9);
    const e = evaluate([{ metric: 'a', max: 1 }, { metric: 'b', min: 1 }], { a: 3, b: 2 });
    assert.equal(e.violations.length, 1);
    assert.deepEqual(e.satisfied, ['b']);
  });

  test('脱敏：项目根变相对、其他绝对路径打码、限长', () => {
    const s = it.scrub({ a: '/Users/x/ws/p/out/a.png', b: ['see /private/tmp/q/x.json now'], c: 'x'.repeat(50) }, ['/Users/x/ws/p'], 20);
    assert.equal(s.a, 'out/a.png');
    assert.equal(s.b[0], 'see <abs> now');
    assert.equal(s.c.length, 20);
  });

  test('写回只替换数字、保留格式；找不到时退回整文件重写', () => {
    const text = '{\n  "emitters": [\n    { "id": "a", "count": 140, "size": 0.42,\n      "speed": 1.0 }\n  ]\n}\n';
    const out = it.editNumbers(text, [{ pointer: '/emitters/0/count', value: 12 }, { pointer: '/emitters/0/speed', value: 0.25 }]);
    assert.equal(out, text.replace('140', '12').replace('1.0 }', '0.25 }'));
    const arr = it.editNumbers('{"c":[1, 2, 3]}', [{ pointer: '/c/1', value: 7.5 }]);
    assert.equal(arr, '{"c":[1, 7.5, 3]}');
    assert.equal(it.fmtNum(0.30000000000000004), '0.3');
  });
});

describe('真实后端：spore-bloom 迭代 → 写回 → 导出 → 回退', { skip: !canRender }, () => {
  const ws = tmpWorkspace('iter-');
  const proj = path.join(ws, 'sb');
  let orig: Record<string, string>;
  let runId = 'auto-1';

  test('基线：真实画面量出出框/糊满/遮挡，诊断带证据帧与源位置；不改源文件', () => {
    must(tool(ws, 'create_project', { dir: 'sb', example: 'spore-bloom' }));
    orig = sourceHashes(proj);
    const d = must(tool(ws, 'iterate_start', { project: 'sb', goalFile: 'goals/readable.json', runId, images: true }));
    assert.equal(d.runStatus, 'ready');
    const o = d.observation;
    assert.ok(o.score > 1, `基线得分 ${o.score}`);
    const bad = o.violations.map((v: any) => v.metric);
    for (const m of ['border.peak', 'coverage.peak', 'occlusion.peak']) assert.ok(bad.includes(m), `基线违反 ${m}：${bad}`);
    for (const v of o.violations) {
      assert.ok(typeof v.worstTick === 'number');
      assert.ok(v.evidence.frame && readFileSync(path.join(proj, v.evidence.frame)).length > 100);
    }
    assert.ok(readFileSync(path.join(proj, o.sheet)).subarray(1, 4).toString() === 'PNG');
    const bloom = d.params.find((x: any) => x.name === 'bloom.count');
    assert.deepEqual([bloom.source.file, bloom.source.pointer, bloom.value], ['scene/bloom.json', '/emitters/0/count', 140]);
    assert.deepEqual(sourceHashes(proj), orig);
  });

  test('人给的修改：越界/表外参数清楚报错；有理由的修改真实复评并给出接受或拒绝理由', () => {
    const oob = tool(ws, 'iterate_step', { project: 'sb', runId, values: { 'bloom.count': 500 }, reason: '试试更多' });
    assert.equal(oob.exitCode, 2);
    assert.equal(oob.data.errors[0].code, 'param_out_of_bounds');
    const unk = tool(ws, 'iterate_step', { project: 'sb', runId, values: { 'bloom.color': 0.5 }, reason: '改颜色' });
    assert.equal(unk.data.errors[0].code, 'param_unknown');
    const d = must(tool(ws, 'iterate_step', { project: 'sb', runId, values: { 'bloom.speed': 0.16 }, reason: '孢子云冲出画框：减速让它停在画面内', actor: 'external-model' }));
    assert.ok(['improved', 'rejected'].includes(d.status));
    assert.match(d.observation.decisionReason, /得分/);
    assert.deepEqual(sourceHashes(proj), orig);
  });

  test('自动迭代：有界、确定性；分数量化下降，事件流完整无本机路径', () => {
    const d = must(tool(ws, 'iterate_auto', { project: 'sb', runId, maxSteps: 40 }));
    assert.ok(['goal_met', 'no_improvement', 'budget_exhausted', 'converged'].includes(d.stoppedBy), d.stoppedBy);
    assert.ok(d.best.score < d.baseline.score * 0.2, `得分 ${d.baseline.score} → ${d.best.score}`);
    assert.ok(d.steps.length >= 2 && d.steps.every((s: any) => s.why.length > 10));
    assert.ok(d.steps.some((s: any) => /实测 d\(/.test(s.why)), '至少一步按实测敏感度定向修改');
    assert.ok(d.evaluations <= 24, '不超预算');
    assertEventStream(events(proj, runId), runId, ws);
    assert.deepEqual(sourceHashes(proj), orig, '迭代过程不改源文件');
    const again = tool(ws, 'iterate_auto', { project: 'sb', runId });
    assert.equal(again.exitCode, 2);
    assert.equal(again.data.errors[0].code, 'run_terminated');
  });

  test('写回最佳 → 版本与候选场景一致并已选定 → 导出先被拦（不自动确认）→ 人确认后导出复核 → 包与版本绑定', { skip: !canExport }, () => {
    const a = must(tool(ws, 'iterate_apply', { project: 'sb', runId }));
    assert.equal(a.status, 'applied');
    assert.ok(a.files.every((f: any) => f.mode !== 'restored'));
    assert.equal(a.version.sceneMatchesCandidate, true);
    const man0 = readFileSync(path.join(proj, 'tickstage.project.json'), 'utf8');
    const ex = tool(ws, 'export', { project: 'sb', version: 'selected' });
    assert.equal(ex.data.status, 'blocked');
    assert.equal(readFileSync(path.join(proj, 'tickstage.project.json'), 'utf8'), man0, '迭代与导出都不写 accept');
    assert.deepEqual(ex.data.blocked.map((b: any) => b.feature).sort(), Object.keys(OPERATOR_ACCEPT).sort(), '被拦的降级项与人确认的清单逐项一致');
    const accept = ex.data.blocked.map((b: any) => ({ feature: b.feature, action: b.action, reason: OPERATOR_ACCEPT[b.feature] }));
    must(tool(ws, 'patch_json', { project: 'sb', file: 'tickstage.project.json', ops: [{ op: 'set', pointer: '/targets/vanillaFx/accept', value: accept }] }));
    const ex2 = must(tool(ws, 'export', { project: 'sb', version: 'selected' }));
    assert.equal(ex2.status, 'exported');
    assert.ok(!ex2.diagnostics.some((x: any) => x.code === 'stale_version'), '导出内容就是选定版本的内容');
    must(tool(ws, 'verify_package', { project: 'sb', package: ex2.package }));
    const rep = must(tool(ws, 'report', { project: 'sb', version: 'selected' }));
    assert.equal(rep.packageBinding.status, 'verified');
  });

  test('回退基线：参数文件逐字节还原（清单里人写的 accept 保留）', () => {
    const r = must(tool(ws, 'iterate_apply', { project: 'sb', runId, candidate: 'baseline', render: false }));
    assert.equal(r.status, 'rolled_back');
    const now = sourceHashes(proj);
    for (const f of ['scene/bloom.json', 'scene/spores.json']) assert.equal(now[f], orig[f], f);
    assert.equal(events(proj, runId).at(-1).type, 'rolled_back');
  });
});

describe('真实后端：另一张参数表（lantern-orbit）— 失败候选、无改善停止、控制与冲突', { skip: !canRender }, () => {
  const ws = tmpWorkspace('iter2-');
  const proj = path.join(ws, 'lo');
  const goal = {
    description: '要求一个本来就做不到的覆盖率，用来检验无改善时会停下并保持源文件',
    objectives: [{ metric: 'coverage.peak', min: 0.6 }],
    params: [
      { name: 'embers.lifetime', pointer: '/emitters/@embers/lifetime', min: 30, max: 50, step: 5, integer: true },
      { name: 'pulse.end', pointer: '/emitters/@pulse/end', min: 61, max: 200, integer: true },
    ],
    budget: { maxEvaluations: 12, patience: 3, minImprovement: 0.5 },
  };

  test('失败候选：校验不过 → step_failed、最佳不变、源文件不变', () => {
    must(tool(ws, 'create_project', { dir: 'lo', example: 'lantern-orbit' }));
    const h0 = sourceHashes(proj);
    must(tool(ws, 'iterate_start', { project: 'lo', goal, runId: 'neg-1' }));
    const r = tool(ws, 'iterate_step', { project: 'lo', runId: 'neg-1', values: { 'pulse.end': 150 }, reason: '把脉冲拉长' });
    assert.equal(r.exitCode, 1);
    assert.equal(r.data.status, 'invalid');
    assert.equal(r.data.observation.error.code, 'candidate_invalid');
    assert.equal(r.data.best.candidate, 'c000');
    assert.equal(events(proj, 'neg-1').at(-1).type, 'step_failed');
    assert.deepEqual(sourceHashes(proj), h0);
  });

  test('无改善：耐心耗尽停止，最佳仍是基线，建议不写回', () => {
    const h0 = sourceHashes(proj);
    const d = must(tool(ws, 'iterate_auto', { project: 'lo', runId: 'neg-1', maxSteps: 20 }));
    assert.equal(d.stoppedBy, 'no_improvement');
    assert.equal(d.best.candidate, 'c000');
    const term = events(proj, 'neg-1').find((e) => e.type === 'terminated');
    assert.equal(term.improved, false);
    assert.match(term.recommendation, /无需 apply/);
    assert.deepEqual(sourceHashes(proj), h0);
    assertRunClean(proj, 'neg-1', ws);
    assert.equal(tool(ws, 'iterate_step', { project: 'lo', runId: 'neg-1', values: { 'embers.lifetime': 40 }, reason: '结束后再试' }).data.errors[0].code, 'run_terminated', '终止是终态');
  });

  test('正例（同一套工具、另一个范例与参数表）：余烬太弱 → 量化提升', () => {
    const g = {
      objectives: [{ metric: 'coverage.mean', min: 0.015 }, { metric: 'occlusion.peak', max: 0.25 }],
      params: [{ name: 'embers.size', pointer: '/emitters/@embers/size', min: 0.04, max: 0.4 }, { name: 'embers.count', pointer: '/emitters/@embers/count', min: 1, max: 8 }],
      budget: { maxEvaluations: 16 },
    };
    const s = must(tool(ws, 'iterate_start', { project: 'lo', goal: g, runId: 'pos-1' }));
    assert.ok(s.observation.violations.some((v: any) => v.metric === 'coverage.mean'));
    const a = must(tool(ws, 'iterate_auto', { project: 'lo', runId: 'pos-1', maxSteps: 15 }));
    assert.ok(a.best.score < a.baseline.score / 2, `${a.baseline.score} → ${a.best.score}`);
    assertRunClean(proj, 'pos-1', ws);
  });

  test('参数落在变体 set（源是清单）：写回改清单里那一条，基础片段不动', () => {
    const h0 = sourceHashes(proj);
    const g = { variant: 'storm', objectives: [{ metric: 'coverage.mean', min: 0.02 }], params: [{ name: 'embers.count', pointer: '/emitters/@embers/count', min: 1, max: 12, step: 4 }] };
    const s = must(tool(ws, 'iterate_start', { project: 'lo', goal: g, runId: 'var-1' }));
    assert.deepEqual([s.params[0].source.file, s.params[0].value], ['tickstage.project.json', 6]);
    must(tool(ws, 'iterate_step', { project: 'lo', runId: 'var-1', values: { 'embers.count': 10 }, reason: '加密余烬' }));
    const ap = must(tool(ws, 'iterate_apply', { project: 'lo', runId: 'var-1', candidate: 'c001', render: false }));
    assert.deepEqual(ap.files.map((f: any) => [f.file, f.mode]), [['tickstage.project.json', 'edited']]);
    const man = JSON.parse(readFileSync(path.join(proj, 'tickstage.project.json'), 'utf8'));
    assert.equal(man.preview.fxVariants.storm.set['/emitters/@embers/count'], 10);
    assert.equal(sourceHashes(proj)['scene/embers.json'], h0['scene/embers.json']);
    must(tool(ws, 'iterate_apply', { project: 'lo', runId: 'var-1', candidate: 'baseline', render: false }));
    assert.deepEqual(sourceHashes(proj), h0, '回退后逐字节还原');
  });

  test('暂停/人工接手/恢复/取消；另一个进程持有时只登记请求', () => {
    const g2 = { ...goal, objectives: [{ metric: 'coverage.peak', max: 0.001 }], budget: { maxEvaluations: 30, patience: 10, minImprovement: 0 } };
    must(tool(ws, 'iterate_start', { project: 'lo', goal: g2, runId: 'ctl-1' }));
    const dir = path.join(proj, 'out/iterations/ctl-1');
    // 模拟另一个活着的进程持锁
    writeFileSync(path.join(dir, 'lock'), JSON.stringify({ pid: process.ppid, tool: 'iterate_auto', since: 'x' }));
    const busy = tool(ws, 'iterate_step', { project: 'lo', runId: 'ctl-1', values: { 'embers.lifetime': 35 }, reason: '试一下' });
    assert.equal(busy.data.errors[0].code, 'run_busy');
    const req = must(tool(ws, 'iterate_control', { project: 'lo', runId: 'ctl-1', action: 'pause', by: 'desktop' }));
    assert.equal(req.status, 'requested');
    unlinkSync(path.join(dir, 'lock'));
    const a = must(tool(ws, 'iterate_auto', { project: 'lo', runId: 'ctl-1', maxSteps: 5 }));
    assert.equal(a.stoppedBy, 'paused');
    assert.equal(a.steps.length, 0, '请求在第一步之前生效');
    assert.equal(tool(ws, 'iterate_auto', { project: 'lo', runId: 'ctl-1' }).data.errors[0].code, 'run_paused');
    const human = must(tool(ws, 'iterate_step', { project: 'lo', runId: 'ctl-1', values: { 'embers.lifetime': 31 }, reason: '暂停时人工接手：缩短余烬寿命', actor: 'human' }));
    assert.equal(human.observation.actor, 'human');
    must(tool(ws, 'iterate_control', { project: 'lo', runId: 'ctl-1', action: 'resume' }));
    const b = must(tool(ws, 'iterate_auto', { project: 'lo', runId: 'ctl-1', maxSteps: 1 }));
    assert.equal(b.steps.length, 1);
    must(tool(ws, 'iterate_control', { project: 'lo', runId: 'ctl-1', action: 'cancel' }));
    assert.equal(tool(ws, 'iterate_step', { project: 'lo', runId: 'ctl-1', values: { 'embers.lifetime': 40 }, reason: 'x y z' }).data.errors[0].code, 'run_terminated');
    const types = events(proj, 'ctl-1').map((e) => e.type);
    for (const t of ['paused', 'resumed', 'terminated']) assert.ok(types.includes(t), t);
  });

  test('外部模型逐步走时同样服从暂停/取消请求（请求在它的下一步生效）', () => {
    must(tool(ws, 'iterate_start', { project: 'lo', goal, runId: 'ctl-2' }));
    const dir = path.join(proj, 'out/iterations/ctl-2');
    const hold = () => writeFileSync(path.join(dir, 'lock'), JSON.stringify({ pid: process.ppid, tool: 'iterate_step', since: 'x' }));
    hold();
    assert.equal(must(tool(ws, 'iterate_control', { project: 'lo', runId: 'ctl-2', action: 'pause', by: 'desktop' })).status, 'requested');
    unlinkSync(path.join(dir, 'lock'));
    const m = tool(ws, 'iterate_step', { project: 'lo', runId: 'ctl-2', values: { 'embers.lifetime': 35 }, reason: '模型下一步' });
    assert.equal(m.data.errors[0].code, 'run_paused');
    must(tool(ws, 'iterate_step', { project: 'lo', runId: 'ctl-2', values: { 'embers.lifetime': 35 }, reason: '人接手', actor: 'human' }));
    must(tool(ws, 'iterate_control', { project: 'lo', runId: 'ctl-2', action: 'resume' }));
    hold();
    assert.equal(must(tool(ws, 'iterate_control', { project: 'lo', runId: 'ctl-2', action: 'cancel', by: 'desktop' })).status, 'requested');
    unlinkSync(path.join(dir, 'lock'));
    assert.equal(tool(ws, 'iterate_step', { project: 'lo', runId: 'ctl-2', values: { 'embers.lifetime': 40 }, reason: '模型下一步' }).data.errors[0].code, 'run_terminated');
    assert.equal(events(proj, 'ctl-2').filter((e) => e.type === 'terminated')[0].reason, 'cancelled');
    assertRunClean(proj, 'ctl-1', ws);
  });

  test('人在运行之外改了源文件：拒绝继续与写回，显式采纳后以新基线继续；回退不抹掉人的修改', () => {
    must(tool(ws, 'iterate_start', { project: 'lo', goal, runId: 'cfl-1' }));
    must(tool(ws, 'iterate_step', { project: 'lo', runId: 'cfl-1', values: { 'embers.lifetime': 45 }, reason: '延长寿命' }));
    must(tool(ws, 'iterate_apply', { project: 'lo', runId: 'cfl-1', candidate: 'c001', render: false }));
    must(tool(ws, 'patch_json', { project: 'lo', file: 'scene/embers.json', ops: [{ op: 'set', pointer: '/emitters/0/count', value: 5 }] }));
    const r = tool(ws, 'iterate_step', { project: 'lo', runId: 'cfl-1', values: { 'embers.lifetime': 35 }, reason: '缩短寿命' });
    assert.equal(r.data.errors[0].code, 'source_conflict');
    assert.equal(r.data.errors[0].files[0].file, 'scene/embers.json');
    assert.equal(tool(ws, 'iterate_apply', { project: 'lo', runId: 'cfl-1', candidate: 'baseline' }).data.errors[0].code, 'source_conflict');
    const embers = readFileSync(path.join(proj, 'scene/embers.json'), 'utf8');
    const ad = must(tool(ws, 'iterate_control', { project: 'lo', runId: 'cfl-1', action: 'adopt_sources', by: 'human' }));
    assert.equal(ad.observation.kind, 'rebase');
    assert.equal(ad.epoch, 1);
    assert.equal(ad.baseline.candidate, ad.observation.candidate, '新基线就是采纳的当前文件');
    assert.equal(readFileSync(path.join(proj, 'scene/embers.json'), 'utf8'), embers, '采纳不改人写的内容');
    const next = must(tool(ws, 'iterate_step', { project: 'lo', runId: 'cfl-1', values: { 'embers.lifetime': 35 }, reason: '采纳后继续' }));
    must(tool(ws, 'iterate_apply', { project: 'lo', runId: 'cfl-1', candidate: next.observation.candidate, render: false }));
    const mid = JSON.parse(readFileSync(path.join(proj, 'scene/embers.json'), 'utf8'));
    assert.deepEqual([mid.emitters[0].count, mid.emitters[0].lifetime], [5, 35]);
    must(tool(ws, 'iterate_apply', { project: 'lo', runId: 'cfl-1', candidate: 'baseline', render: false }));
    const after = JSON.parse(readFileSync(path.join(proj, 'scene/embers.json'), 'utf8'));
    assert.equal(after.emitters[0].count, 5, '回退到新基线：人改的 count 仍在（不还原到首次写回前的字节）');
    assert.equal(after.emitters[0].lifetime, 45);
    assertRunClean(proj, 'cfl-1', ws);
  });

  test('进程中途退出（事件已写、快照未写，尾行残缺）：接管时把那一步记为中断失败，候选 id 不复用', () => {
    must(tool(ws, 'iterate_start', { project: 'lo', goal, runId: 'int-1' }));
    const dir = path.join(proj, 'out/iterations/int-1');
    const last = events(proj, 'int-1').at(-1);
    appendFileSync(path.join(dir, 'events.jsonl'), JSON.stringify({ ...last, seq: last.seq + 1, type: 'step_started', step: 1, candidate: 'c001', kind: 'probe', actor: 'optimizer' }) + '\n{"schema":"studio-agent.iter');
    writeFileSync(path.join(dir, 'lock'), JSON.stringify({ pid: 2 ** 22 + 12345, tool: 'iterate_auto', since: 'x' }));
    const s = must(tool(ws, 'iterate_status', { project: 'lo', runId: 'int-1' }));
    assert.deepEqual(s.interrupted, [{ step: 1, candidate: 'c001' }]);
    const a = must(tool(ws, 'iterate_auto', { project: 'lo', runId: 'int-1', maxSteps: 1 }));
    assert.equal(a.steps[0].candidate, 'c002', '中断的 c001 不复用');
    const f = events(proj, 'int-1').find((e) => e.type === 'step_failed');
    assert.equal(f.error.code, 'interrupted');
    assertRunClean(proj, 'int-1', ws);
  });
});

describe('后端不可用：如实报 unavailable，不建运行、不记成候选失败、不耗耐心', () => {
  const bad = { ...process.env, STUDIO_BIN: '/nonexistent/studio-bin' } as Record<string, string>;
  const run = (ws: string, args: string[], env: Record<string, string> = process.env as Record<string, string>) => {
    const r = spawnSync(process.execPath, [CLI, '--root', ws, ...args], { cwd: ws, encoding: 'utf8', env });
    return { code: r.status, json: JSON.parse(r.stdout) };
  };
  test('iterate_start：退出码 3，不建运行目录', () => {
    const ws = tmpWorkspace('iter-na-');
    assert.equal(run(ws, ['create_project', '--dir', 'sb', '--example', 'spore-bloom']).code, 0);
    const r = run(ws, ['iterate_start', '--project', 'sb', '--goal-file', 'goals/readable.json', '--run-id', 'na-1'], bad);
    assert.deepEqual([r.code, r.json.status], [3, 'unavailable']);
    assert.ok(!readdirSync(path.join(ws, 'sb')).includes('out') || !readdirSync(path.join(ws, 'sb/out')).includes('iterations'));
  });
  test('iterate_step / iterate_auto 途中后端消失：退出码 3，运行仍可继续', { skip: !canRender }, () => {
    const ws = tmpWorkspace('iter-na2-');
    run(ws, ['create_project', '--dir', 'sb', '--example', 'spore-bloom']);
    assert.equal(run(ws, ['iterate_start', '--project', 'sb', '--goal-file', 'goals/readable.json', '--run-id', 'na-2']).code, 0);
    const st = run(ws, ['iterate_step', '--project', 'sb', '--run-id', 'na-2', '--json', '{"values":{"bloom.count":60},"reason":"减数量"}'], bad);
    assert.deepEqual([st.code, st.json.status], [3, 'unavailable']);
    const au = run(ws, ['iterate_auto', '--project', 'sb', '--run-id', 'na-2', '--max-steps', '3'], bad);
    assert.deepEqual([au.code, au.json.status], [3, 'unavailable']);
    const s = run(ws, ['iterate_status', '--project', 'sb', '--run-id', 'na-2']).json;
    assert.equal(s.runStatus, 'ready');
    assert.equal(s.evaluations, 1, '只有基线算评估');
    const evs = events(path.join(ws, 'sb'), 'na-2').filter((e) => e.type === 'step_failed');
    assert.ok(evs.length === 2 && evs.every((e) => e.infrastructure === true && e.error.code === 'unavailable'));
    const ok = run(ws, ['iterate_step', '--project', 'sb', '--run-id', 'na-2', '--json', '{"values":{"bloom.count":60},"reason":"后端回来了"}']);
    assert.equal(ok.json.status, 'improved');
  });
});

describe('CLI 与 stdio MCP', { skip: !canRender }, () => {
  test('CLI 退出码；MCP 带图观察并能逐步走', async (t) => {
    const ws = tmpWorkspace('iter-mcp-');
    const cli = (args: string[]) => {
      const r = spawnSync(process.execPath, [CLI, '--root', ws, ...args], { cwd: ws, encoding: 'utf8', env: process.env });
      return { code: r.status, json: JSON.parse(r.stdout) };
    };
    assert.equal(cli(['create_project', '--dir', 'sb', '--example', 'spore-bloom']).code, 0);
    for (const t of ['iterate_status', 'iterate_auto', 'iterate_apply']) {
      const r = cli([t, '--project', 'sb', '--run-id', 'nope']);
      assert.deepEqual([r.code, r.json.errors[0].code], [2, 'unknown_run'], t);
    }
    const rs = cli(['iterate_step', '--project', 'sb', '--run-id', 'nope', '--json', '{"values":{"a":1},"reason":"abc"}']);
    assert.deepEqual([rs.code, rs.json.errors[0].code], [2, 'unknown_run']);
    const noGoal = cli(['iterate_start', '--project', 'sb']);
    assert.equal(noGoal.code, 2);
    assert.ok(noGoal.json.errors[0].suggestedParams.length > 0, '没给目标时给出可粘贴的参数表');
    const { client } = await openMcp(t, { root: ws, cwd: ws, name: 'iter-test' });
    const names = (await client.listTools()).tools.map((t) => t.name);
    for (const t of ITERATE_TOOLS) assert.ok(names.includes(t.name));
    const s: any = await client.callTool({ name: 'iterate_start', arguments: { project: 'sb', goalFile: 'goals/readable.json', runId: 'mcp-1', images: true } });
    assert.equal(s.isError, false, JSON.stringify(s.structuredContent).slice(0, 800));
    assert.ok(s.content.some((c: any) => c.type === 'image' && c.mimeType === 'image/png'), 'MCP 附联系表');
    const st: any = await client.callTool({ name: 'iterate_step', arguments: { project: 'sb', runId: 'mcp-1', values: { 'bloom.count': 60 }, reason: '覆盖与出框都超：先减爆发数量' } });
    assert.equal(st.isError, false);
    assert.equal(st.structuredContent.status, 'improved');
    const fin: any = await client.callTool({ name: 'iterate_control', arguments: { project: 'sb', runId: 'mcp-1', action: 'finish', by: 'external-model', reason: '一步已够，交给人看' } });
    assert.equal(fin.isError, false);
    const after: any = await client.callTool({ name: 'iterate_step', arguments: { project: 'sb', runId: 'mcp-1', values: { 'bloom.count': 50 }, reason: '再减一点' } });
    assert.equal(after.structuredContent.errors[0].code, 'run_terminated');
    const re: any = await client.callTool({ name: 'iterate_control', arguments: { project: 'sb', runId: 'mcp-1', action: 'reopen', addEvaluations: 4 } });
    assert.equal(re.structuredContent.runStatus, 'ready');
    await client.close();
    const viaCli = cli(['iterate_status', '--project', 'sb', '--run-id', 'mcp-1', '--since', '0']);
    assert.equal(viaCli.code, 0);
    assert.equal(viaCli.json.best.candidate, 'c001');
    const types = viaCli.json.events.map((e: any) => e.type);
    assert.ok(types.includes('terminated') && types.includes('reopened'));
    assert.deepEqual(viaCli.json.events.map((e: any) => e.seq), viaCli.json.events.map((_: any, i: number) => i + 1));
  });
});
