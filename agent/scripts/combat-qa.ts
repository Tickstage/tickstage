#!/usr/bin/env node
/**
 * 战斗工具验收轨迹：以官方 SDK 客户端连上真实 stdio MCP 服务器，在一个新目录里走完
 * 建项目 → 校验 → 单局（默认/外部策略、混合输入）→ 批测 → 失败种子回放 → 查询 → diff → 导演 → 缓存 → 未支持能力 → 坏输入。
 * 参数尽量取自上一步工具输出。所有产物写在 out/agent-combat-qa/<名字>/ 下；目录已存在且非空时拒绝（不清空、不覆盖）。
 *
 *   node agent/scripts/combat-qa.ts [名字]
 */
import { spawnSync } from 'node:child_process';
import { existsSync, mkdirSync, readdirSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { backendEnv } from '../test/helpers.ts';
import { Client } from '@modelcontextprotocol/sdk/client/index.js';
import { StdioClientTransport } from '@modelcontextprotocol/sdk/client/stdio.js';

const STUDIO = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const name = process.argv[2] ?? `run-${new Date().toISOString().replace(/[-:]/g, '').replace(/\..*/, '').replace('T', '-')}`;
if (!/^[a-z0-9][a-z0-9-]{0,63}$/i.test(name)) throw new Error(`名字不合法：${name}`);
const QA = path.join(STUDIO, 'out/agent-combat-qa', name);
if (existsSync(QA) && readdirSync(QA).length) {
  process.stderr.write(`拒绝：${QA} 已存在且非空（本脚本不清空、不覆盖任何目录；换一个名字）\n`);
  process.exit(2);
}
mkdirSync(path.join(QA, 'calls'), { recursive: true });
mkdirSync(path.join(QA, 'work'), { recursive: true });

const client = new Client({ name: 'combat-qa', version: '0' });
const transport = new StdioClientTransport({ command: process.execPath, args: [path.join(STUDIO, 'agent/src/mcp.ts'), '--root', path.join(QA, 'work')], cwd: STUDIO, env: backendEnv(), stderr: 'pipe' });
const t0 = Date.now();
await client.connect(transport);
const listed = await client.listTools();

interface Step { n: number; tool: string; args: unknown; ok: boolean; status?: string; ms: number; bytes: number; note?: string }
const steps: Step[] = [];
const checks: { name: string; pass: boolean; evidence: unknown }[] = [];
let rssMaxKb = 0;
function sampleRss() {
  const pid = (transport as any).pid;
  if (!pid) return;
  const r = spawnSync('ps', ['-o', 'rss=', '-p', String(pid)], { encoding: 'utf8' });
  const kb = Number(r.stdout.trim());
  if (kb > rssMaxKb) rssMaxKb = kb;
}

async function call(tool: string, args: Record<string, unknown>, note?: string): Promise<any> {
  const s = Date.now();
  const r: any = await client.callTool({ name: tool, arguments: args });
  const ms = Date.now() - s;
  sampleRss();
  const data = r.structuredContent;
  const bytes = JSON.stringify(r.content).length;
  const step: Step = { n: steps.length + 1, tool, args, ok: !r.isError, status: data?.status, ms, bytes, note };
  steps.push(step);
  writeFileSync(path.join(QA, 'calls', `${String(step.n).padStart(2, '0')}-${tool}.json`), JSON.stringify({ request: { tool, arguments: args }, isError: r.isError, ms, response: data }, null, 2) + '\n');
  return data;
}
function check(name: string, pass: boolean, evidence: unknown) {
  checks.push({ name, pass, evidence });
}

const P = 'prism';
const names = listed.tools.map((t) => t.name);
check('握手：工具名唯一，保留原有顺序和统一工程入口', new Set(names).size === names.length && names.includes('project_apply') && names[0] === 'capabilities' && names[14] === 'verify_package' && names[15] === 'encounter_capabilities', { count: names.length, first: names[0], last15: names[14] });

const caps = await call('encounter_capabilities', {});
check('真实后端可用，StudioAi 策略与后端探测结果一致', caps.backends.core.available && caps.backends.bridge.available && caps.backends.director.available && caps.policies['studio-ai'].available === caps.backends.studioAi.available && (!caps.backends.studioAi.available || caps.backends.studioAi.commands.includes('run')), { core: caps.backends.core.sha256, bridge: caps.backends.bridge.sha256, director: caps.backends.director.sha256, coreStale: caps.backends.core.stale, bridgeStale: caps.backends.bridge.stale, studioAi: { present: caps.backends.studioAi.present, commands: caps.backends.studioAi.commands } });
await call('encounter_schema', {});
await call('encounter_schema', { topic: 'overrides' });
const ex = await call('encounter_examples', {});
const example = ex.examples.find((e: any) => e.policies && Object.values(e.policies).includes('utility'))?.name ?? ex.examples[0].name;
const created = await call('encounter_create', { dir: P, example }, `范例取自 encounter_examples：第一个带 utility 策略的 ${example}`);
const policies: string[] = created.policies;
const ext = policies.find((x) => x !== 'builtin')!;
const variants: string[] = created.variants;
const shortVar = variants.find((v) => v.includes('warn'))!;
const mixedVar = variants.find((v) => v.includes('mixed'))!;

const val = await call('encounter_validate', { project: P, variants: '*', policies: '*' });
const w = val.diagnostics.find((d: any) => d.code === 'not_controllable');
check('校验：全部变体×策略 valid；混合输入的警告映射到输入文件行列 + tick + actor', val.status === 'valid' && w?.source?.file?.startsWith('inputs/'), { status: val.status, warning: w && { file: w.source.file, line: w.source.line, tick: w.tick, actor: w.actor, path: w.path } });

const b1 = await call('encounter_simulate', { project: P });
const b2 = await call('encounter_simulate', { project: P });
check('默认策略单局 + 同输入命中缓存', b1.status === 'simulated' && b1.cache === 'miss' && b2.cache === 'hit' && b2.runId === b1.runId, { runId: b1.runId, digest: b1.outcome.digest, winner: b1.outcome.winner, ticks: b1.outcome.durationTicks, wallMs: b1.perf.wallMs, backendTiming: b1.perf.backendTiming, replayBytes: b1.replay.bytes, responseBytes: steps.at(-2)!.bytes });
const u1 = await call('encounter_simulate', { project: P, policy: ext, seed: 11 });
check('外部策略单局（BridgeMain + combat-ai 档案）', u1.status === 'simulated' && u1.replay.decisions.count > 0, { runId: u1.runId, digest: u1.outcome.digest, winner: u1.outcome.winner, decisions: u1.replay.decisions.count, rejections: u1.outcome.rejectionCount, bridgeJar: u1.versions.bridgeJar, argv: u1.reproduce.argv.slice(0, 6) });

for (const pol of ['builtin', ext]) {
  const m = await call('encounter_simulate', { project: P, variant: mixedVar, policy: pol });
  const q = await call('encounter_query', { project: P, run: m.runId, types: ['reject', 'control', 'phase'] });
  const pre = await call('encounter_query', { project: P, run: m.runId, actor: 'starcaller', reason: 'preempted' });
  const kinds = q.items.map((e: any) => `${e.tick}:${e.type}:${e.code ?? e.control ?? e.cause}`);
  check(`混合输入 × ${pol}：控制切换、导演转阶段、非法输入被拒、玩家输入抢占`, kinds.includes('0:control:mixed') && kinds.includes('300:phase:director') && kinds.includes('301:reject:not_controllable') && pre.returned >= 1, { run: m.runId, events: kinds, preempted: pre.items.map((e: any) => e.tick) });
}

const sw = await call('encounter_sweep', { project: P, seeds: '1..24', expect: 'party', threads: 3 });
check('批测（core sweep，3 线程）', sw.status === 'swept' && sw.runs === 24, { winRate: sw.winRate, failures: sw.failures, failedSeeds: sw.failedSeeds, durationTicks: sw.durationTicks, cost: sw.cost, aggregateDigest: sw.aggregateDigest, wallMs: sw.perf.wallMs });
if (sw.failedSeeds.length) {
  const seed = sw.failedSeeds[0];
  const fr = await call('encounter_replay', { project: P, sweep: sw.sweepId, seed }, `种子取自 sweep.failedSeeds[0]`);
  check('按失败种子取回回放，digest 与批测轻量运行一致', fr.fromSweep?.digestMatchesSweep === true, fr.fromSweep);
  const deaths = await call('encounter_query', { project: P, run: fr.runId, types: ['death'] });
  check('失败局按事件查询：阵亡序列', deaths.returned >= 1, deaths.items.map((e: any) => ({ tick: e.tick, actor: e.actor, by: e.by })));
}
const usw = await call('encounter_sweep', { project: P, policy: ext, seeds: '1..4', expect: 'party' });
check('外部策略批测（逐局串行，与单局共享缓存）', usw.status === 'swept' && usw.runs === 4, { winRate: usw.winRate, failedSeeds: usw.failedSeeds, cost: usw.cost, aggregateDigest: usw.aggregateDigest });

for (const pol of ['builtin', ext]) {
  const d = await call('encounter_diff', { project: P, a: { variant: 'base', policy: pol, seed: 7 }, b: { variant: shortVar } });
  const fd = d.firstDivergence;
  check(`只改 warnTicks（${pol}）：diff 定位首次分歧`, d.changed.encounter.length === 1 && /warnTicks$/.test(d.changed.encounter[0].pointer) && fd?.eventsOnlyInA?.[0]?.type === 'telegraph', { changed: d.changed.encounter, tick: fd?.tick, subjects: fd?.subjects, explanation: fd?.explanation, durations: [fd?.eventsOnlyInA?.[0]?.duration, fd?.eventsOnlyInB?.[0]?.duration], duration: [d.a.durationTicks, d.b.durationTicks], digests: [d.a.digest, d.b.digest] });
  await call('encounter_query', { project: P, run: d.b.runId, from: fd.tick, to: fd.tick + 40, limit: 20 }, '区间取自 firstDivergence.tick');
}
const dq = await call('encounter_query', { project: P, run: u1.runId, source: 'decisions', actor: 'warden', reason: 'cooldown', from: 400, to: 800, limit: 3, explain: true });
check('按角色/时间/原因查决策并附 combat-ai explain', dq.returned === 3 && /warden/.test(dq.explain?.text ?? ''), { ticks: dq.items.map((x: any) => x.tick), chosen: dq.items.map((x: any) => x.chosen?.option), explainHead: dq.explain?.text?.split('\n').slice(0, 4) });
const big = await call('encounter_query', { project: P, run: u1.runId, source: 'decisions', full: true, limit: 200 });
check('输出上限：完整决策按字节截断并给 nextOffset', big.truncated === true && typeof big.nextOffset === 'number', { returned: big.returned, nextOffset: big.nextOffset, responseBytes: steps.at(-1)!.bytes });

const dp = await call('encounter_direct', { project: P, run: u1.runId });
const dv = await call('encounter_direct', { project: P, run: u1.runId, mode: 'validate' });
check('同一回放交给 director（plan / validate），战斗未重算', dp.status === 'directed' && dp.simulation.recomputed === false && dv.status === 'directed', { plan: dp.summary && { frames: dp.summary.frames, shots: dp.summary.shots, kinds: dp.summary.shotKinds }, validate: dv.summary && { instances: dv.summary.instances, diagnostics: dv.summary.diagnosticsTotal } });
await call('encounter_write', { project: P, path: 'director/shots/overview.json', content: JSON.stringify({ format: 'studio.director.shot', version: 1, id: 'overview', output: { width: 640, height: 360, fps: 24 }, camera: { mode: 'overview' }, particles: false, hud: false }, null, 2) });
await call('encounter_write', { project: P, path: 'tickstage.project.json', ops: [{ op: 'set', pointer: '/preview/director/shots/overview', value: 'director/shots/overview.json' }] });
const uAgain = await call('encounter_simulate', { project: P, policy: ext, seed: 11 });
const dp2 = await call('encounter_direct', { project: P, run: uAgain.runId, shot: 'overview' });
check('只改镜头：战斗命中缓存，导演按新镜头重算', uAgain.cache === 'hit' && uAgain.runId === u1.runId && dp2.cache === 'miss' && dp2.simulation.replaySha256 === dp.simulation.replaySha256, { run: uAgain.runId, revision: [uAgain.versions.revision, uAgain.versions.revisionNow], overview: dp2.summary && { frames: dp2.summary.frames, shots: dp2.summary.shots, kinds: dp2.summary.shotKinds } });
await call('encounter_write', { project: P, path: 'profiles/warden.json', ops: [{ op: 'set', pointer: '/options/@taunt/weight', value: 0.1 }], note: '降低守护的嘲讽权重' });
const uProf = await call('encounter_simulate', { project: P, policy: ext, seed: 11 });
const bSame = await call('encounter_simulate', { project: P });
check('改决策档案：外部策略重算，内置策略不受影响', uProf.cache === 'miss' && uProf.runId !== u1.runId && bSame.cache === 'hit', { before: u1.outcome, after: uProf.outcome, builtin: bSame.cache });
const dProf = await call('encounter_diff', { project: P, a: { run: u1.runId }, b: { run: uProf.runId } });
check('档案改动的首次分歧', !dProf.identical, { tick: dProf.firstDivergence?.tick, subjects: dProf.firstDivergence?.subjects, explanation: dProf.firstDivergence?.explanation });

const rr = await call('encounter_direct', { project: P, run: b1.runId, mode: 'render', dryRun: true }, 'render 已接线：这里只计划（不调 GPU），真出片见 combat-director-qa.ts');
await call('encounter_write', { project: P, path: 'tickstage.project.json', ops: [{ op: 'set', pointer: '/preview/policies/next-ai', value: { kind: 'studio-ai' } }] });
const sai = await call('encounter_simulate', { project: P, policy: 'next-ai' });
const big16 = await call('encounter_sweep', { project: P, policy: ext, seeds: '1..40' });
const ck = await call('encounter_simulate', { project: P, policy: ext, checkpointEvery: 50 });
const nodec = await call('encounter_query', { project: P, run: b1.runId, source: 'decisions' });
check('导演出片可计划（render dryRun，不调 GPU）', rr.status === 'planned' && rr.deps?.ok === true && rr.takes?.[0]?.frames > 0, { frames: rr.takes?.[0]?.frames, seconds: rr.takes?.[0]?.seconds, deps: rr.deps?.files?.map((f: any) => f.path) });
check('未支持能力一律 unavailable，不伪造', [sai, big16, ck, nodec].every((x) => x.status === 'unavailable'), { studioAi: sai.diagnostics?.[0]?.message, bridgeSweep: big16.errors?.[0]?.message, checkpoint: ck.errors?.[0]?.message, builtinDecisions: nodec.errors?.[0]?.message });

const bad = await call('encounter_write', { project: P, path: 'combat/skills/core.json', ops: [{ op: 'set', pointer: '/@facet_cleave/effects/0/warnTiks', value: 20 }] });
const uf = bad.diagnostics?.find((d: any) => d.code === 'unknown_field');
const fixed = await call('encounter_validate', { project: P });
const badSim = await call('encounter_simulate', { project: P, seed: -1 } as any);
const badRun = await call('encounter_query', { project: P, run: 'nope@0000000000' });
check('坏输入：拼写错误定位到文件:行:列并给建议，拒绝写入且工程仍 valid；参数/引用错误为 usage', bad.status === 'invalid' && bad.written === false && uf?.source?.file === 'combat/skills/core.json' && fixed.status === 'valid' && badSim.status === 'usage' && badRun.status === 'usage', { diag: uf && { file: uf.source.file, line: uf.source.line, column: uf.source.column, path: uf.path, hint: uf.hint }, badSeed: badSim.errors?.[0], badRun: badRun.errors?.[0]?.code });
const listing = await call('encounter_replay', { project: P });
check('run 与批测列表', listing.total >= 8, { total: listing.total, sweeps: listing.sweeps });

sampleRss();
await client.close();
const totalMs = Date.now() - t0;
const passed = checks.filter((c) => c.pass).length;
const trace = { name, createdAt: new Date().toISOString(), host: `${process.platform}/${process.arch} node ${process.versions.node}`, server: 'node agent/src/mcp.ts --root out/agent-combat-qa/<name>/work', totalMs, serverRssMaxKb: rssMaxKb || undefined, steps, checks, summary: { checks: checks.length, passed } };
writeFileSync(path.join(QA, 'trace.json'), JSON.stringify(trace, null, 2) + '\n');
writeFileSync(path.join(QA, 'trace.jsonl'), steps.map((s) => JSON.stringify(s)).join('\n') + '\n');
const md = [
  `# 战斗工具验收轨迹 ${name}`,
  '',
  `真实 stdio MCP（官方 SDK 客户端）→ studio-agent → combat/core jar / bridge-core BridgeMain / combat/director。${steps.length} 次调用，${(totalMs / 1000).toFixed(1)} s，服务器进程 RSS 峰值约 ${rssMaxKb ? `${Math.round(rssMaxKb / 1024)} MB` : '未采样'}（不含子进程 JVM）。`,
  '',
  `检查 ${passed}/${checks.length} 通过。`,
  '',
  '| 检查 | 结果 |',
  '|---|---|',
  ...checks.map((c) => `| ${c.name} | ${c.pass ? '通过' : '**失败**'} |`),
  '',
  '| # | 工具 | 状态 | ms | 返回字节 | 说明 |',
  '|---|---|---|---|---|---|',
  ...steps.map((s) => `| ${s.n} | ${s.tool} | ${s.status ?? (s.ok ? 'ok' : 'error')} | ${s.ms} | ${s.bytes} | ${s.note ?? ''} |`),
  '',
  '证据：`calls/NN-<tool>.json`（每次调用的完整请求与响应）、`trace.json`（检查项与证据）、`work/prism/`（项目、物化遭遇、回放、索引、批测、diff、导演结果、修订记录）。',
  '',
].join('\n');
writeFileSync(path.join(QA, 'summary.md'), md);
process.stdout.write(`${QA}\n检查 ${passed}/${checks.length} 通过，${steps.length} 次调用，${(totalMs / 1000).toFixed(1)} s\n`);
for (const c of checks.filter((x) => !x.pass)) process.stdout.write(`失败：${c.name} ${JSON.stringify(c.evidence).slice(0, 400)}\n`);
process.exitCode = passed === checks.length ? 0 : 1;
