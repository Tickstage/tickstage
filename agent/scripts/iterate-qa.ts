#!/usr/bin/env node
/**
 * 迭代验收轨迹：在一个新目录里用真实后端，经 CLI 子进程与官方 SDK stdio MCP 客户端走完
 *  A（CLI，离线自主）新范例 spore-bloom：基线出图度量 → iterate_auto → 加密采样复核 → iterate_apply 写回出版本 → compare
 *    → export 先被拦 → 操作者逐项写理由确认 → export → verify_package → report 绑定 → 回退基线逐字节且命中原版本缓存 → 再采用最佳
 *  B（MCP，外部模型逐步）：带图观察 → 几步带理由修改（脚本扮演外部模型，规则见 pickMove）→ finish → apply；不确认降级，导出保持 blocked
 *  C（负例）lantern-orbit：失败候选回退、无改善耐心耗尽停止（源文件不变）
 *  D（跨进程）后台 iterate_auto 子进程运行中，另一进程 pause → 当前步后停 → 人工 step → resume → cancel
 *  E（冲突）运行外改源文件 → 拒绝 → adopt_sources
 * 产物写在 out/agent-iteration-qa/<名字>/ 下；目录已存在且非空时拒绝（不清空、不覆盖）。
 *
 *   node agent/scripts/iterate-qa.ts [名字]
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
const QA = path.join(STUDIO, 'out/agent-iteration-qa', name);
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

const steps: { n: number; via: string; tool: string; code?: number; ok: boolean; status?: string; ms: number; note?: string }[] = [];
const checks: { scenario: string; name: string; pass: boolean; evidence: unknown }[] = [];
function record(via: string, tool: string, args: unknown, ok: boolean, code: number | undefined, data: any, ms: number, note?: string) {
  const n = steps.length + 1;
  steps.push({ n, via, tool, code, ok, status: data?.status ?? data?.runStatus, ms, note });
  writeFileSync(path.join(CALLS, `${String(n).padStart(3, '0')}-${via}-${tool}.json`), JSON.stringify(clean({ via, tool, arguments: args, exitCode: code, ms, note, response: data }), null, 2) + '\n');
}
function cli(tool: string, args: Record<string, unknown>, note?: string): { code: number; json: any } {
  const t = Date.now();
  const r = spawnSync(process.execPath, [CLI, '--root', WS, tool, '--json', JSON.stringify(args)], { cwd: WS, encoding: 'utf8', env: process.env });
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
const srcHashes = (proj: string, files: string[]) => Object.fromEntries(files.map((f) => [f, sha(path.join(WS, proj, f))]));
const evs = (proj: string, runId: string) => readFileSync(path.join(WS, proj, 'out/iterations', runId, 'events.jsonl'), 'utf8').trim().split('\n').map((l) => JSON.parse(l));
function streamOk(proj: string, runId: string): { ok: boolean; events: number; types: Record<string, number>; leaks: string[] } {
  const list = evs(proj, runId);
  const types: Record<string, number> = {};
  for (const e of list) types[e.type] = (types[e.type] ?? 0) + 1;
  const contiguous = list.every((e, i) => e.seq === i + 1 && e.runId === runId && e.schemaVersion === 1);
  const open = new Set<string>();
  for (const e of list) {
    if (e.type === 'step_started') open.add(e.candidate);
    if (e.type === 'step_completed' || e.type === 'step_failed') open.delete(e.candidate);
  }
  const dir = path.join(WS, proj, 'out/iterations', runId);
  const texts = ['events.jsonl', 'run.json', ...readdirSync(dir).filter((n) => /^c\d{3}$/.test(n)).map((n) => `${n}/candidate.json`)].map((f) => [f, readFileSync(path.join(dir, f), 'utf8')] as const);
  const leaks = texts.filter(([, t]) => t.includes(WS) || t.includes(STUDIO) || /\/Users\/|\/private\/|\/home\//.test(t)).map(([f]) => f);
  return { ok: contiguous && open.size === 0 && !leaks.length, events: list.length, types, leaks };
}
const OPERATOR_ACCEPT: Record<string, string> = {
  'particle.alpha_fade': '孢子淡出在原版里直接省略：粒子寿命短，硬消失可以接受',
  'particle.color_end': '颜色渐变用 dust_color_transition 近似，色相走向一致即可',
  'particle.lifetime': '寿命由原版粒子类型决定，爆发持续时间差几 tick 不影响读感',
  'particle.motion': '自有物理不能逐粒子控制，原版运动近似保留上飘与扩散方向',
  'scene.blocks': '苔石与菌柄是预览布景，交付只要菌伞展示体与粒子',
};
const DENSE = Array.from({ length: 19 }, (_, i) => `${(i + 1) * 5}%`);
const t0 = Date.now();
const summary: Record<string, any> = {};

// ---------------- A：CLI，离线自主 ----------------
{
  const S = 'A';
  cli('create_project', { dir: 'sb', example: 'spore-bloom' });
  const goal = JSON.parse(readFileSync(path.join(WS, 'sb/goals/readable.json'), 'utf8'));
  const files = ['scene/bloom.json', 'scene/spores.json', 'scene/base.json', 'tickstage.project.json'];
  const h0 = srcHashes('sb', files);
  const vA = cli('render', { project: 'sb' }, '基线整片版本（之后用于 compare 与回退命中缓存）').json.items[0];
  const st = cli('iterate_start', { project: 'sb', goalFile: 'goals/readable.json', runId: 'auto-a' }).json;
  check(S, '基线从真实画面量出问题（出框/糊满/遮挡）', st.observation.violations.length >= 3, st.observation.violations.map((v: any) => `${v.metric}=${v.value} ${v.bound} ${v.limit} @t${v.worstTick}`));
  const au = cli('iterate_auto', { project: 'sb', runId: 'auto-a', maxSteps: 40 }).json;
  check(S, '有界自动迭代停止并量化下降', au.best.score < st.observation.score, { stoppedBy: au.stoppedBy, evaluations: au.evaluations, baseline: au.baseline.score, best: au.best.score });
  check(S, '有按实测敏感度定向的步骤', au.steps.some((x: any) => /实测 d\(/.test(x.why)), au.steps.map((x: any) => `${x.candidate} ${x.move} ${x.decision}`));
  check(S, '迭代全程不改源文件', JSON.stringify(srcHashes('sb', files)) === JSON.stringify(h0), {});
  const db = cli('iterate_start', { project: 'sb', goal: { ...goal, ticks: DENSE }, runId: 'dense-before' }, '加密采样（19 个时刻）复核基线').json;
  const ap = cli('iterate_apply', { project: 'sb', runId: 'auto-a' }).json;
  check(S, '写回最佳：只改参数数字，出版本并选定，场景与候选一致', ap.status === 'applied' && ap.version?.sceneMatchesCandidate === true, { files: ap.files, diff: ap.paramDiff, version: ap.version?.versionId });
  const da = cli('iterate_start', { project: 'sb', goal: { ...goal, ticks: DENSE }, runId: 'dense-after' }, '加密采样复核写回后的源文件').json;
  check(S, '加密采样下同样提升（不是采样假象）', da.observation.score < db.observation.score, { before: db.observation.score, after: da.observation.score, beforeMetrics: db.observation.metrics, afterMetrics: da.observation.metrics });
  const cmp = cli('compare', { project: 'sb', a: vA.versionId, b: ap.version.versionId, ticks: ['55%', '75%'] }).json;
  const ex1 = cli('export', { project: 'sb', version: 'selected' }, '未确认降级：应被拦').json;
  const blockedSet = (ex1.blocked ?? []).map((b: any) => b.feature).sort();
  check(S, '导出先被能力检查拦下，工具未写 accept', ex1.status === 'blocked' && JSON.stringify(blockedSet) === JSON.stringify(Object.keys(OPERATOR_ACCEPT).sort()), blockedSet);
  cli('patch_json', { project: 'sb', file: 'tickstage.project.json', ops: [{ op: 'set', pointer: '/targets/vanillaFx/accept', value: ex1.blocked.map((b: any) => ({ feature: b.feature, action: b.action, reason: OPERATOR_ACCEPT[b.feature] })) }] }, '操作者逐项写理由确认降级（不是工具自动确认）');
  const ex2 = cli('export', { project: 'sb', version: 'selected' }).json;
  const vp = cli('verify_package', { project: 'sb', package: ex2.package }).json;
  const rep = cli('report', { project: 'sb', version: 'selected' }).json;
  check(S, '导出并独立复核，包与选定版本绑定', ex2.status === 'exported' && vp.ok && rep.packageBinding?.status === 'verified' && !ex2.diagnostics.some((d: any) => d.code === 'stale_version'), { package: ex2.package, binding: rep.packageBinding?.status });
  const rb = cli('iterate_apply', { project: 'sb', runId: 'auto-a', candidate: 'baseline' }).json;
  const hb = srcHashes('sb', files.slice(0, 3));
  check(S, '回退基线：参数文件逐字节还原，命中原基线版本缓存', JSON.stringify(hb) === JSON.stringify(Object.fromEntries(files.slice(0, 3).map((f) => [f, h0[f]]))) && rb.version.versionId === vA.versionId && rb.version.cache === 'hit', { version: rb.version.versionId, cache: rb.version.cache });
  const re = cli('iterate_apply', { project: 'sb', runId: 'auto-a' }, '再次采用最佳，交付保持最佳').json;
  check(S, '再次采用最佳命中最佳版本缓存', re.version.versionId === ap.version.versionId && re.version.cache === 'hit', re.version);
  const s1 = streamOk('sb', 'auto-a');
  check(S, '事件流 seq 连续、步骤闭合、无本机路径', s1.ok, s1);
  const best = au.bestObservation;
  for (const [f, to] of [[st.observation.sheet, 'A-baseline-sheet.png'], [best.sheet, 'A-best-sheet.png'], [cmp.pixel?.[1]?.sideBySide, 'A-compare-t75-side.png']] as const) if (f) cp(path.join(WS, 'sb', f), path.join(EVID, to));
  summary.A = { goal: goal.description, baseline: { score: st.observation.score, metrics: st.observation.metrics }, best: { candidate: au.best.candidate, score: au.best.score, metrics: best.metrics, params: best.params }, stoppedBy: au.stoppedBy, evaluations: au.evaluations, dense: { before: db.observation.score, after: da.observation.score }, versions: { baseline: vA.versionId, best: ap.version.versionId }, compare: cmp.pixel?.map((x: any) => ({ tick: x.tick, changedRatio: x.changedRatio })), package: ex2.package, events: s1.events };
}

// ---------------- B：MCP，外部模型逐步 ----------------
const client = new Client({ name: 'iterate-qa', version: '0' });
await client.connect(new StdioClientTransport({ command: process.execPath, args: [path.join(STUDIO, 'agent/src/mcp.ts'), '--root', WS], cwd: WS, env: { ...process.env } as Record<string, string>, stderr: 'pipe' }));
async function mcp(tool: string, args: Record<string, unknown>, note?: string): Promise<{ data: any; images: any[] }> {
  const t = Date.now();
  const r: any = await client.callTool({ name: tool, arguments: args });
  const images = (r.content ?? []).filter((c: any) => c.type === 'image');
  record('mcp', tool, args, !r.isError, r.isError ? 1 : 0, { ...r.structuredContent, mcpImages: images.length }, Date.now() - t, note);
  return { data: r.structuredContent, images };
}
/** 脚本扮演外部模型（不是语言模型）：针对最突出的违反项，有实测方向就照做，否则先减爆发速度。 */
function pickMove(obs: any, params: any[]): { values: Record<string, number>; reason: string } | undefined {
  const v = obs.violations?.[0];
  if (!v) return undefined;
  const help = v.measuredHelps?.[0];
  const name = help?.param ?? 'bloom.speed';
  const p = params.find((x: any) => x.name === name);
  const dir = help ? (help.direction === 'decrease' ? -1 : 1) : -1;
  const to = Math.min(p.max, Math.max(p.min, Number((p.value + dir * p.step).toFixed(4))));
  return { values: { [name]: to }, reason: `${v.metric}=${v.value} ${v.bound === 'max' ? '超上限' : '低于下限'} ${v.limit}（最差 t${v.worstTick}）：${help ? `实测 ${name} 斜率 ${help.slope}` : `先${dir < 0 ? '减' : '加'} ${name}`}` };
}
{
  const S = 'B';
  await mcp('create_project', { dir: 'sb2', example: 'spore-bloom' });
  const s = await mcp('iterate_start', { project: 'sb2', goalFile: 'goals/readable.json', runId: 'model-b', images: true });
  if (s.images[0]) writeFileSync(path.join(EVID, 'B-mcp-start-image.png'), Buffer.from(s.images[0].data, 'base64'));
  check(S, 'MCP 观察附联系表图与结构化诊断', s.images.length === 1 && s.data.observation.violations.length > 0, { violations: s.data.observation.violations.map((v: any) => v.metric) });
  let obs = s.data.observation;
  let params = s.data.params;
  const trail: any[] = [];
  for (let i = 0; i < 5; i++) {
    const mv = pickMove(obs, params);
    if (!mv) break;
    const r = await mcp('iterate_step', { project: 'sb2', runId: 'model-b', values: mv.values, reason: mv.reason, actor: 'external-model' });
    trail.push({ values: mv.values, reason: mv.reason, status: r.data.status, score: r.data.observation?.score, decisionReason: r.data.observation?.decisionReason });
    params = r.data.params ?? params;
    const st = await mcp('iterate_status', { project: 'sb2', runId: 'model-b' });
    obs = st.data.observation;
  }
  const fin = await mcp('iterate_control', { project: 'sb2', runId: 'model-b', action: 'finish', by: 'external-model', reason: '几步后交给人看' });
  const ap = await mcp('iterate_apply', { project: 'sb2', runId: 'model-b' });
  const ex = await mcp('export', { project: 'sb2', version: 'selected' }, '没有人确认降级：保持 blocked');
  const s2 = streamOk('sb2', 'model-b');
  check(S, '逐步修改有改善、finish 终止、写回出版本；未确认降级时导出仍被拦', trail.some((x) => x.status === 'improved') && fin.data.runStatus === 'finished' && ap.data.status === 'applied' && ex.data.status === 'blocked', { trail, best: ap.data.best });
  check(S, 'MCP 运行事件流合规', s2.ok, s2);
  summary.B = { trail, best: ap.data.best, baseline: ap.data.baseline, export: ex.data.status };
}
await client.close();

// ---------------- C：负例 ----------------
{
  const S = 'C';
  cli('create_project', { dir: 'lo', example: 'lantern-orbit' });
  const files = ['scene/base.json', 'scene/embers.json', 'scene/pulse.json', 'tickstage.project.json'];
  const h0 = srcHashes('lo', files);
  const goal = {
    description: '要求一个做不到的覆盖率：检验无改善时停下并保持源文件',
    objectives: [{ metric: 'coverage.peak', min: 0.6 }],
    params: [{ name: 'embers.lifetime', pointer: '/emitters/@embers/lifetime', min: 30, max: 50, step: 5, integer: true }, { name: 'pulse.end', pointer: '/emitters/@pulse/end', min: 61, max: 200, integer: true }],
    budget: { maxEvaluations: 12, patience: 3, minImprovement: 0.5 },
  };
  cli('iterate_start', { project: 'lo', goal, runId: 'neg-c' });
  const bad = cli('iterate_step', { project: 'lo', runId: 'neg-c', values: { 'pulse.end': 150 }, reason: '把脉冲拉长到 150' });
  check(S, '失败候选：校验不过返回 invalid（退出码 1），最佳仍为基线', bad.code === 1 && bad.json.observation.error.code === 'candidate_invalid' && bad.json.best.candidate === 'c000', bad.json.observation.error);
  const au = cli('iterate_auto', { project: 'lo', runId: 'neg-c', maxSteps: 20 }).json;
  check(S, '无改善：耐心耗尽停止，最佳是基线，建议不写回，源文件不变', au.stoppedBy === 'no_improvement' && au.best.candidate === 'c000' && JSON.stringify(srcHashes('lo', files)) === JSON.stringify(h0), { stoppedBy: au.stoppedBy, steps: au.steps.map((x: any) => `${x.candidate} ${x.move} ${x.decision}`) });
  const oob = cli('iterate_step', { project: 'lo', runId: 'neg-c', values: { 'embers.lifetime': 99 }, reason: '越界' });
  check(S, '终止后/越界的请求清楚失败（退出码 2）', oob.code === 2, oob.json.errors?.[0]);
  check(S, '负例事件流合规', streamOk('lo', 'neg-c').ok, streamOk('lo', 'neg-c'));
  summary.C = { stoppedBy: au.stoppedBy, failed: bad.json.observation.error };
}

// ---------------- D：跨进程暂停 ----------------
{
  const S = 'D';
  const goal = {
    objectives: [{ metric: 'coverage.peak', max: 0.0005 }],
    params: [{ name: 'embers.lifetime', pointer: '/emitters/@embers/lifetime', min: 10, max: 60, step: 10, integer: true }, { name: 'embers.size', pointer: '/emitters/@embers/size', min: 0.02, max: 0.3 }, { name: 'pulse.count', pointer: '/emitters/@pulse/count', min: 2, max: 80 }],
    budget: { maxEvaluations: 80, patience: 60, minImprovement: 0 },
  };
  cli('iterate_start', { project: 'lo', goal, runId: 'pause-d' });
  const evFile = path.join(WS, 'lo/out/iterations/pause-d/events.jsonl');
  const child = spawn(process.execPath, [CLI, '--root', WS, 'iterate_auto', '--json', JSON.stringify({ project: 'lo', runId: 'pause-d', maxSteps: 60 })], { cwd: WS, env: process.env, stdio: ['ignore', 'pipe', 'pipe'] });
  let out = '';
  child.stdout.on('data', (d) => (out += d));
  const exited = new Promise<number>((r) => child.on('exit', (c) => r(c ?? -1)));
  for (let i = 0; i < 2000; i++) {
    const t = existsSync(evFile) ? readFileSync(evFile, 'utf8') : '';
    if ((t.match(/"actor":"optimizer"[^\n]*"type":"step_completed"|"type":"step_completed"[^\n]*"actor":"optimizer"/g) ?? []).length >= 1) break;
    await new Promise((r) => setTimeout(r, 15));
  }
  const pr = cli('iterate_control', { project: 'lo', runId: 'pause-d', action: 'pause', by: 'desktop' }, '另一进程在 iterate_auto 运行中请求暂停');
  const code = await exited;
  const autoOut = JSON.parse(out);
  record('cli', 'iterate_auto(background)', { project: 'lo', runId: 'pause-d', maxSteps: 60 }, code === 0, code, autoOut, 0, '后台子进程');
  check(S, '运行中请求只登记，当前步结束后暂停；步数少于上限', pr.json.status === 'requested' && autoOut.stoppedBy === 'paused' && autoOut.steps.length < 60, { request: pr.json.status, stepsBeforePause: autoOut.steps.length });
  const ms = cli('iterate_step', { project: 'lo', runId: 'pause-d', values: { 'embers.size': 0.05 }, reason: '模型想继续' }, '暂停期间外部模型的下一步应被拒');
  check(S, '暂停期间外部模型的下一步被拒（run_paused），只接受人工接手', ms.code === 2 && ms.json.errors?.[0]?.code === 'run_paused', ms.json.errors?.[0]);
  const hs = cli('iterate_step', { project: 'lo', runId: 'pause-d', values: { 'embers.size': 0.05 }, reason: '暂停时人工接手：把余烬缩小', actor: 'human' });
  cli('iterate_control', { project: 'lo', runId: 'pause-d', action: 'resume', by: 'human' });
  const more = cli('iterate_auto', { project: 'lo', runId: 'pause-d', maxSteps: 2 }).json;
  const cc = cli('iterate_control', { project: 'lo', runId: 'pause-d', action: 'cancel', by: 'human', reason: '验收结束' }).json;
  const types = Object.keys(streamOk('lo', 'pause-d').types);
  check(S, '人工接手、恢复后继续、取消终止，事件齐全', hs.code === 0 && hs.json.observation.actor === 'human' && more.steps.length === 2 && cc.runStatus === 'cancelled' && ['paused', 'resumed', 'terminated'].every((t) => types.includes(t)), { types });
  check(S, '暂停运行事件流合规', streamOk('lo', 'pause-d').ok, streamOk('lo', 'pause-d'));
  summary.D = { stepsBeforePause: autoOut.steps.length };
}

// ---------------- E：冲突 ----------------
{
  const S = 'E';
  const goal = { objectives: [{ metric: 'coverage.mean', min: 0.015 }], params: [{ name: 'embers.size', pointer: '/emitters/@embers/size', min: 0.04, max: 0.4 }] };
  cli('iterate_start', { project: 'lo', goal, runId: 'conflict-e' });
  cli('patch_json', { project: 'lo', file: 'scene/embers.json', ops: [{ op: 'set', pointer: '/emitters/0/count', value: 5 }] }, '人在运行之外改源文件');
  const r = cli('iterate_step', { project: 'lo', runId: 'conflict-e', values: { 'embers.size': 0.2 }, reason: '放大余烬' });
  const ad = cli('iterate_control', { project: 'lo', runId: 'conflict-e', action: 'adopt_sources', by: 'human' }).json;
  const after = cli('iterate_step', { project: 'lo', runId: 'conflict-e', values: { 'embers.size': 0.2 }, reason: '采纳后放大余烬' }).json;
  check(S, '运行外修改：拒绝并指出文件；显式采纳为新基线后继续', r.json.errors?.[0]?.code === 'source_conflict' && ad.observation?.kind === 'rebase' && after.ok, { files: r.json.errors?.[0]?.files, newBaseline: ad.baseline });
  check(S, '冲突运行事件流合规', streamOk('lo', 'conflict-e').ok, streamOk('lo', 'conflict-e'));
}

const pass = checks.every((c) => c.pass);
writeFileSync(path.join(QA, 'summary.json'), JSON.stringify(clean({ name, pass, ms: Date.now() - t0, checks, steps, summary }), null, 2) + '\n');
const md = [
  `# 迭代验收 ${name}`, '', `结论：${pass ? '全部通过' : '有失败项'}（${checks.filter((c) => c.pass).length}/${checks.length}），用时 ${((Date.now() - t0) / 1000).toFixed(1)} s，工具调用 ${steps.length} 次。`, '',
  '| 场景 | 检查 | 结果 |', '|---|---|---|', ...checks.map((c) => `| ${c.scenario} | ${c.name} | ${c.pass ? '通过' : '**失败**'} |`), '',
  '## A：spore-bloom 自主迭代', '', '```json', JSON.stringify(clean(summary.A), null, 2), '```', '',
  '## B：MCP 外部模型逐步（脚本扮演，规则见 iterate-qa.ts 的 pickMove）', '', '```json', JSON.stringify(clean(summary.B), null, 2), '```', '',
  '证据：evidence/ 下有基线与最佳联系表、MCP 返回的图、compare 并排图；calls/ 是每次调用的请求与返回（已去掉本机路径）；work/ 是真实项目与产物。',
  '度量来自离线 GPU 预览，导出包按操作者确认的降级近似交付；均未在游戏内验证。',
].join('\n');
writeFileSync(path.join(QA, 'SUMMARY.md'), md + '\n');
process.stdout.write(JSON.stringify({ pass, dir: path.relative(STUDIO, QA), checks: checks.length, failed: checks.filter((c) => !c.pass).map((c) => `${c.scenario}:${c.name}`) }, null, 2) + '\n');
process.exitCode = pass ? 0 : 1;
