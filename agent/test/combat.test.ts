import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { cpSync, readFileSync, readdirSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import { before, describe, test } from 'node:test';
import { combatPaths, combatToolchain } from '../src/combat-backend.ts';
import { corePathToPointer } from '../src/combat-project.ts';
import { buildIndex, scan } from '../src/combat-replay.ts';
import { COMBAT_TOOLS, validateTool } from '../src/combat-tools.ts';
import { defaultWorkspace } from '../src/tools.ts';
import { AGENT, STUDIO, tmpWorkspace, tool } from './helpers.ts';

const ctc = combatToolchain();
const canCore = ctc.java.available && ctc.core.available;
const skipCore = canCore ? false : 'combat/core jar 或 java 缺失';

let ws: string;
const T = (project: string) => (name: string, args: Record<string, unknown> = {}) => tool(ws, name, { project, ...args });
function create(dir: string, example = 'prism-choir') {
  cpSync(path.join(STUDIO, 'examples/projects', example), path.join(ws, dir), { recursive: true });
  return T(dir);
}

before(() => {
  ws = tmpWorkspace('enc-');
});

test('战斗工具仅处理模拟、回放、查询、对比与导演', () => {
  assert.deepEqual(COMBAT_TOOLS.map(t => t.name), ['combat_tape', 'encounter_simulate', 'encounter_sweep', 'encounter_replay', 'encounter_query', 'encounter_diff', 'encounter_direct']);
});

describe('回放索引（按字节偏移，不复制、不整体解析）', () => {
  test('转义、括号与多字节字符串；跨读取块的区间扫描与整体解析一致', () => {
    const dir = tmpWorkspace('enc-idx-');
    const nasty = ['a"b', 'x]}{[y', '\\', '棱镜\u2028✨', 'end,"'];
    const events = Array.from({ length: 9000 }, (_, i) => ({ tick: Math.floor(i / 3), type: i % 7 ? 'hit' : 'reject', actor: `a${i % 5}`, code: i % 7 ? undefined : 'cooldown', note: nasty[i % nasty.length].repeat(1 + (i % 4)) }));
    const frames = Array.from({ length: 3000 }, (_, t) => ({ tick: t, actors: [{ id: 'a0', pos: [t, 64, -t], hp: 100 - (t % 100) }] }));
    const replay = { format: 'studio.replay', version: 1, id: 'idx', seed: 3, durationTicks: 2999, actors: [{ id: 'a0' }], frames, events, checkpoints: [{ tick: 0, digest: 'x' }], summary: { winner: 'a', digest: 'y' } };
    const file = path.join(dir, 'replay.json');
    writeFileSync(file, JSON.stringify(replay, null, 1));
    const idx = buildIndex(dir, file);
    assert.equal(idx.events, events.length);
    assert.equal(idx.frames, frames.length);
    assert.equal(idx.reasons['reject:cooldown'], events.filter((e) => e.type === 'reject').length);
    assert.equal(idx.summary.digest, 'y');
    for (const [from, to] of [[0, 0], [49, 51], [777, 2100], [2990, 5000]]) {
      const got = [...scan(dir, idx.arrays.events, from, to)].filter((e) => e.tick >= from && e.tick <= to);
      assert.deepEqual(got, JSON.parse(JSON.stringify(events)).filter((e: any) => e.tick >= from && e.tick <= to), `${from}..${to}`);
      const fr = [...scan(dir, idx.arrays.frames, from, to)].filter((f) => f.tick >= from && f.tick <= to);
      assert.equal(fr.length, Math.max(0, Math.min(to, 2999) - from + 1));
    }
  });
});

describe('覆盖语法与 core 一致', () => {
  test('core 诊断路径转 JSON Pointer', () => {
    assert.equal(corePathToPointer('$.abilities[7].effects[0].warnTiks'), '/abilities/7/effects/0/warnTiks');
  });

  test('物化文件与 core 自带 --set / --inputs 的 digest 相同', { skip: skipCore }, () => {
    const P = create('equiv');
    const proj = path.join(ws, 'equiv');
    for (const [variant, extra] of [['short-warn', ['--set', 'abilities[id=facet_cleave].effects[0].warnTicks=18']], ['mixed', ['--inputs', path.join(proj, 'inputs/mixed.json')]]] as const) {
      const ours = P('encounter_simulate', { variant, seed: 5 });
      assert.equal(ours.exitCode, 0, JSON.stringify(ours.data));
      const r = spawnSync(ctc.java.path, ['-jar', combatPaths().coreJar, 'simulate', path.join(AGENT, '../examples/combat/prism-choir.encounter.json'), '--seed', '5', '--summary-only', ...extra], { encoding: 'utf8' });
      assert.equal(JSON.parse(r.stdout).outcome.digest, ours.data.outcome.digest, variant);
    }
  });
});

describe('校验与坏输入', () => {
  test('清单拒绝未知策略和缺少配置的 studio-ai', () => {
    const P = create('invalid-policy');
    const file = path.join(ws, 'invalid-policy/tickstage.project.json');
    const doc = JSON.parse(readFileSync(file, 'utf8'));
    for (const kind of ['unknown', 'studio-ai']) {
      doc.preview.policies.bad = { kind };
      writeFileSync(file, JSON.stringify(doc, null, 2));
      const result = P('encounter_simulate', { policy: 'bad' });
      assert.equal(result.data.status, 'invalid');
      assert.equal(result.data.errors[0].code, 'manifest_invalid');
    }
  });

  test('全部变体 × 策略：mixed 的输入警告映射回输入文件行列', { skip: skipCore }, () => {
    const P = create('val');
    const v = validateTool({ project: 'val', variants: '*', policies: '*' }, { cwd: ws, ws: defaultWorkspace(ws, [ws], []) });
    assert.equal(v.data.status, 'valid', JSON.stringify(v.data.diagnostics));
    assert.deepEqual(v.data.policies, { builtin: 'valid' });
    const w = v.data.diagnostics.find((d: any) => d.code === 'not_controllable' && d.actor === 'colossus');
    assert.equal(w.source.file, 'inputs/mixed.json');
    assert.equal(w.tick, 301);
    assert.ok(w.source.line > 1 && w.path.startsWith('$.inputs['));
    const short = v.data.targets.find((t: any) => t.variant === 'short-warn');
    assert.deepEqual(short.sets.map((s: any) => s.pointer), ['/abilities/16/effects/0/warnTicks']);
    assert.equal(validateTool({ project: 'val', variants: '*', policies: '*' }, { cwd: ws, ws: defaultWorkspace(ws, [ws], []) }).data.targets[0].cache, 'hit');
  });
});

describe('模拟、批测、查询、diff、导演（真实后端）', () => {
  let P: ReturnType<typeof T>;
  let builtinRun: string;
  before(() => {
    if (canCore) P = create('main');
  });

  test('单局：builtin；同输入重跑命中缓存；结果只含回放索引', { skip: skipCore }, () => {
    const b = P('encounter_simulate', { seed: 7 });
    assert.equal(b.exitCode, 0, JSON.stringify(b.data));
    assert.equal(b.data.cache, 'miss');
    assert.equal(b.data.policyKind, 'builtin');
    assert.match(b.data.outcome.digest, /^[0-9a-f]{16}$/);
    assert.ok(b.data.versions.coreJar && b.data.versions.sources && b.data.versions.materialized);
    assert.equal(b.data.reproduce.argv[3], 'simulate');
    assert.ok(b.data.reproduce.equivalentFromSources);
    assert.ok(b.data.perf.wallMs > 0);
    assert.ok(JSON.stringify(b.data).length < 16000, '回放全文不进结果');
    builtinRun = b.data.runId;
    const b2 = P('encounter_simulate', { seed: 7 });
    assert.equal(b2.data.cache, 'hit');
    assert.equal(b2.data.runId, builtinRun);
  });

  test('混合输入：外部输入与策略共存，非法输入被 core 拒绝', { skip: skipCore }, () => {
    const policy = 'builtin';
    const r = P('encounter_simulate', { variant: 'mixed', policy, seed: 7 });
    assert.equal(r.exitCode, 0, JSON.stringify(r.data));
    const q = P('encounter_query', { run: r.data.runId, types: ['reject', 'control', 'phase'] });
    const kinds = q.data.items.map((e: any) => `${e.tick}:${e.type}:${e.code ?? e.control ?? e.cause}`);
    assert.ok(kinds.includes('0:control:mixed'), `${policy} ${kinds}`);
    assert.ok(kinds.includes('300:phase:director'), `${policy} ${kinds}`);
    assert.ok(kinds.includes('301:reject:not_controllable'), `${policy} ${kinds}`);
    const pre = P('encounter_query', { run: r.data.runId, actor: 'starcaller', reason: 'preempted' });
    assert.ok(pre.data.returned >= 1, `${policy}：玩家输入抢占策略`);
  });

  test('批测：builtin 并行轻量、失败种子按需取回并核对 digest', { skip: skipCore }, () => {
    const s = P('encounter_sweep', { seeds: '1..12', expect: 'party', threads: 3 });
    assert.equal(s.exitCode, 0, JSON.stringify(s.data));
    assert.equal(s.data.runs, 12);
    assert.match(s.data.aggregateDigest, /^[0-9a-f]{16}$/);
    assert.ok(s.data.cost.meanMsPerRun > 0);
    assert.equal(P('encounter_sweep', { seeds: '1..12', expect: 'party', threads: 1 }).data.cache, 'hit', '线程数不进缓存键');
    if (s.data.failedSeeds.length) {
      const seed = s.data.failedSeeds[0];
      const r = P('encounter_replay', { sweep: s.data.sweepId, seed });
      assert.equal(r.exitCode, 0, JSON.stringify(r.data));
      assert.equal(r.data.fromSweep.digestMatchesSweep, true);
      assert.equal(r.data.fromSweep.failed, true);
      assert.ok(r.data.index.reasons && r.data.index.checkpoints.length);
    }
    const list = P('encounter_replay');
    assert.ok(list.data.runs.some((x: any) => x.runId === builtinRun));
    assert.ok(list.data.sweeps.includes(s.data.sweepId));
  });

  test('diff：只改 warnTicks，首次分歧定位到 tick、主体与 telegraph 的 duration', { skip: skipCore }, () => {
    const policy = 'builtin';
    const d = P('encounter_diff', { a: { variant: 'base', policy, seed: 7 }, b: { variant: 'short-warn' } });
    assert.equal(d.exitCode, 0, JSON.stringify(d.data));
    assert.equal(d.data.identical, false);
    assert.deepEqual(d.data.changed.encounter.map((x: any) => [x.pointer, x.a, x.b]), [['/abilities/16/effects/0/warnTicks', 26, 18]]);
    const fd = d.data.firstDivergence;
    assert.ok(fd.tick > 0);
    assert.ok(fd.subjects.includes('colossus'));
    assert.equal(fd.eventsOnlyInA[0].type, 'telegraph');
    assert.equal(fd.eventsOnlyInA[0].ability, 'facet_cleave');
    assert.equal(fd.eventsOnlyInA[0].duration, 26);
    assert.equal(fd.eventsOnlyInB[0].duration, 18);
    assert.ok(d.data.lastCommonCheckpoint.tick <= fd.tick);
    const same = P('encounter_diff', { a: { run: builtinRun }, b: { run: builtinRun } });
    assert.equal(same.data.identical, true);
    assert.equal(same.data.firstDivergence, null);
  });

  test('查询：按角色/时间/类型/原因，分页一致，帧抽样', { skip: skipCore }, () => {
    const all = P('encounter_query', { run: builtinRun, actor: 'colossus', types: ['telegraph'], limit: 200 });
    assert.ok(all.data.returned > 4);
    assert.ok(all.data.items.every((e: any) => e.type === 'telegraph' && (e.actor === 'colossus' || e.target === 'colossus')));
    const p1 = P('encounter_query', { run: builtinRun, actor: 'colossus', types: ['telegraph'], limit: 2 });
    const p2 = P('encounter_query', { run: builtinRun, actor: 'colossus', types: ['telegraph'], limit: 2, offset: p1.data.nextOffset });
    assert.deepEqual([...p1.data.items, ...p2.data.items], all.data.items.slice(0, 4));
    const win = P('encounter_query', { run: builtinRun, from: 500, to: 520 });
    assert.ok(win.data.items.every((e: any) => e.tick >= 500 && e.tick <= 520));
    const hp = P('encounter_query', { run: builtinRun, reason: 'hp', types: ['phase'] });
    assert.equal(hp.data.items[0].phase, 'shatter');
    const fr = P('encounter_query', { run: builtinRun, source: 'frames', actor: 'warden', from: 100, to: 300, stride: 100 });
    assert.deepEqual(fr.data.items.map((f: any) => f.tick), [100, 200, 300]);
    assert.ok(fr.data.items.every((f: any) => f.actors.length === 1 && f.actors[0].id === 'warden'));
    const nod = P('encounter_query', { run: builtinRun, source: 'decisions' });
    assert.equal(nod.data.status, 'unavailable');
    const ua = P('encounter_query', { run: builtinRun, actor: 'wardn' });
    assert.equal(ua.data.errors[0].code, 'unknown_actor');
    assert.match(ua.data.errors[0].message, /warden/);
    const big = P('encounter_query', { run: builtinRun, source: 'frames', stride: 1, limit: 200 });
    assert.ok(big.data.truncated && JSON.stringify(big.data.items, null, 2).length <= 24 * 1024);
    assert.ok(big.data.returned >= 1 && big.data.nextOffset === big.data.returned);
  });

  test('缓存产物被篡改：不命中、重跑、旧目录改名保留', { skip: skipCore }, () => {
    const Q = create('damage');
    const r = Q('encounter_simulate', { seed: 2 });
    const f = path.join(ws, 'damage', r.data.replay.file);
    writeFileSync(f, readFileSync(f, 'utf8').replace('"durationTicks"', '"durationTicks" ').slice(0, 1000));
    const r2 = Q('encounter_simulate', { seed: 2 });
    assert.equal(r2.data.cache, 'damaged-rerun');
    assert.equal(r2.data.outcome.digest, r.data.outcome.digest);
    assert.equal(Q('encounter_simulate', { seed: 2 }).data.cache, 'hit');
    const runs = readdirSync(path.join(ws, 'damage/out/encounter/runs'));
    assert.ok(runs.some((n) => n.startsWith(`${r.data.runId}.damaged-`)), runs.join(','));
  });
});

test('Paper skill receipts annotate matching damage without double counting melee',async()=>{
  const {paperJudgments}=await import('../src/combat-replay.ts');
  const report=paperJudgments([
    '[TickstageSkill] charge_start tick=1 player=A skill=cleave',
    '[TickstageSkill] charge_release tick=9 player=A skill=cleave',
    '[TickstageMobs] damage tick=9 from=a to=b sides=PLAYER_ALLY/BOSS_ENEMY amount=14',
    '[TickstageSkill] hit_check tick=9 skill=cleave from=a to=b outcome=APPLIED amount=14 crit=false',
    '[TickstageMobs] damage tick=11 from=guardian to=b sides=PLAYER_ALLY/BOSS_ENEMY amount=2',
    '[TickstageMobs] faction_skip tick=12 from=a to=guardian sides=PLAYER_ALLY/PLAYER_ALLY',
  ].join('\n'));
  assert.equal(report.stats.hits,2);
  assert.equal(report.stats.damage,16);
  assert.equal(report.stats.bySkill.cleave,14);
  assert.equal(report.stats.bySkill.melee,2);
  assert.equal(report.stats.skips,1);
  assert.equal(report.stats.friendlyDamage,0);
});
