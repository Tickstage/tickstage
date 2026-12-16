/**
 * studio-ai 运行时接入（policy kind "studio-ai"）：复用 Paper 策略与拆分遭遇，经 StudioAi 由 core 结算。
 * 后端只从环境变量 STUDIO_COMBAT_AI_RUNTIME 取（含 StudioAi 的 jar 或 classes 目录）；未配置时相关用例带原因跳过。
 * 「旧 bridge jar 不被当成 runtime」「范例自包含」两组不依赖后端，无条件运行。
 * RUNTIME_QA_DIR：设置时工作区建在它下面（不删除），并把关键工具输出写进 <工作区>/evidence/ 作为证据。
 * STUDIO_PAPER_AI_EVIDENCE：Paper 导出的 <局>.ai 目录（只读），设置时核对策略档案与它逐字节相同。
 */
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, realpathSync, statSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import { before, describe, test } from 'node:test';
import { STUDIO_AI_ENTRY, aiRuntime, combatPaths, combatToolchain, probeDirector, zipHasEntry } from '../src/combat-backend.ts';
import { DIRECT_VERSION, DIRECT_WORK_VERSION } from '../src/combat-direct.ts';
import { runtimeRefs } from '../src/combat-runtime-config.ts';
import { TOOLS } from '../src/tools.ts';
import { keyOf } from '../src/util.ts';
import { AGENT, STUDIO, openMcp, tmpWorkspace, tool } from './helpers.ts';

const ACCEPT = { seed: 11, durationTicks: 1714, digest: '741a7ee1b897edf8', winner: 'party', fingerprint: 'ff41660926b98e69' };
const EXAMPLE = path.join(STUDIO, 'examples/projects/paper-party-ai');
const PAPER_EXAMPLE = path.join(STUDIO, 'examples/combat-paper-ai/party-warden-first');
const CONFIG = 'ai/party-warden-first/party-warden-first.runtime.json';

const ctc = combatToolchain();
const canCore = ctc.java.available && ctc.core.available;
const rtFp = aiRuntime();
const canRuntime = canCore && rtFp.available;
const skipCore = canCore ? false : 'combat/core jar 或 java 缺失';
const skipRuntime = canRuntime ? false : `studio-ai runtime 未配置或不可用（STUDIO_COMBAT_AI_RUNTIME）：${rtFp.reason ?? 'core 缺失'}`;
const skipDirector = canRuntime && probeDirector().available ? false : 'studio-director 或 studio-ai runtime 缺失';
const skipRender = skipDirector || (probeDirector().renderAvailable ? false : 'studio-director 没有 render/still');

const sha = (f: string) => createHash('sha256').update(readFileSync(f)).digest('hex');
function files(dir: string): string[] {
  const out: string[] = [];
  const walk = (d: string) => {
    for (const e of readdirSync(d, { withFileTypes: true })) {
      const p = path.join(d, e.name);
      if (e.isDirectory()) walk(p);
      else out.push(path.relative(dir, p).split(path.sep).join('/'));
    }
  };
  walk(dir);
  return out.sort();
}

function workspace(prefix: string): string {
  const base = process.env.RUNTIME_QA_DIR;
  if (!base) return tmpWorkspace(prefix);
  mkdirSync(base, { recursive: true });
  return realpathSync(mkdtempSync(path.join(base, prefix)));
}

let ws: string;
function evidence(name: string, v: unknown): void {
  if (!process.env.RUNTIME_QA_DIR) return;
  mkdirSync(path.join(ws, 'evidence'), { recursive: true });
  writeFileSync(path.join(ws, 'evidence', `${name}.json`), JSON.stringify(v, null, 2) + '\n');
}
const T = (project: string) => (name: string, args: Record<string, unknown> = {}) => tool(ws, name, { project, ...args });
function create(dir: string) {
  const r = tool(ws, 'encounter_create', { dir, example: 'paper-party-ai' });
  assert.equal(r.exitCode, 0, JSON.stringify(r.data));
  return T(dir);
}

function withRuntimeEnv<T>(value: string | undefined, fn: () => T): T {
  const old = process.env.STUDIO_COMBAT_AI_RUNTIME;
  if (value === undefined) delete process.env.STUDIO_COMBAT_AI_RUNTIME;
  else process.env.STUDIO_COMBAT_AI_RUNTIME = value;
  try {
    return fn();
  } finally {
    if (old === undefined) delete process.env.STUDIO_COMBAT_AI_RUNTIME;
    else process.env.STUDIO_COMBAT_AI_RUNTIME = old;
  }
}

before(() => {
  ws = workspace('rt-');
});

describe('后端身份（按内容判定，不看文件名）', () => {
  test('不存在的路径、空 classes 目录、伪装成 jar 的文件、旧 bridge jar 都不算 studio-ai runtime', () => {
    const missing = withRuntimeEnv(path.join(ws, 'nope.jar'), () => aiRuntime());
    assert.equal(missing.available, false);
    assert.equal(missing.kind, 'missing');
    assert.equal(missing.source, 'env');
    const emptyDir = path.join(ws, 'empty-classes');
    mkdirSync(emptyDir, { recursive: true });
    const dir = withRuntimeEnv(emptyDir, () => aiRuntime());
    assert.equal(dir.kind, 'classes');
    assert.equal(dir.entry, false);
    assert.match(dir.reason!, /StudioAi/);
    const fake = path.join(ws, 'studio-combat-paper-0.1.0.jar');
    writeFileSync(fake, 'not a zip');
    const f = withRuntimeEnv(fake, () => aiRuntime());
    assert.equal(f.available, false);
    assert.match(f.reason!, /无法按 jar 读取/);
    const bridge = combatPaths().bridgeJar;
    if (existsSync(bridge) && !zipHasEntry(bridge, STUDIO_AI_ENTRY)) {
      assert.equal(zipHasEntry(bridge, 'studio/combat/ai/bridge/BridgeMain.class'), true, '中央目录解析正确');
      const old = withRuntimeEnv(undefined, () => aiRuntime());
      assert.equal(old.source, 'bridge-jar');
      assert.equal(old.available, false);
      assert.equal(old.entry, false);
      assert.match(old.reason!, /旧版/);
      const explicit = withRuntimeEnv(bridge, () => aiRuntime());
      assert.equal(explicit.available, false, '显式指定旧 bridge jar 也拒绝');
    }
    // 工具层：旧 jar 时 simulate 报 unavailable（不回退、不伪造）
    if (canCore) {
      const P = create('identity');
      const s = withRuntimeEnv(fake, () => P('encounter_simulate', { seed: 11 }));
      assert.equal(s.exitCode, 3);
      assert.equal(s.data.status, 'unavailable');
      assert.equal(s.data.diagnostics[0].code, 'runtime_unavailable');
      assert.equal(s.data.diagnostics[0].detail.available, false);
      const caps = withRuntimeEnv(fake, () => tool(ws, 'encounter_capabilities').data);
      assert.equal(caps.policies['studio-ai'].available, false);
      assert.equal(caps.backends.studioAi.source, 'env');
      evidence('identity-refused', { missing, dir, fake: f, simulate: s.data, capabilities: caps.policies['studio-ai'] });
    }
  });
});

describe('范例自包含（创建即得可运行档案，不依赖父目录）', () => {
  test('ai/party-warden-first 档案与 Paper 范例逐字节相同，依赖全在项目内，encounter 与清单一致', () => {
    const rt = files(path.join(EXAMPLE, 'ai/party-warden-first'));
    assert.deepEqual(rt, files(PAPER_EXAMPLE).filter((f) => !f.endsWith('.encounter.json')));
    const portable = rt.filter((f) => !f.endsWith('.runtime.json'));
    const config = (f: string) => {
      const { encounter, description, ...rest } = JSON.parse(readFileSync(f, 'utf8'));
      return { ...rest, encounter: { id: encounter.id } };
    };
    assert.deepEqual(config(path.join(EXAMPLE, CONFIG)), config(path.join(PAPER_EXAMPLE, path.basename(CONFIG))));
    for (const f of portable) assert.equal(sha(path.join(EXAMPLE, 'ai/party-warden-first', f)), sha(path.join(PAPER_EXAMPLE, f)), f);
    const ev = process.env.STUDIO_PAPER_AI_EVIDENCE;
    if (ev) for (const f of portable) assert.equal(sha(path.join(EXAMPLE, 'ai/party-warden-first', f)), sha(path.join(ev, f)), `与 Paper 导出 ${f} 相同`);
    const m = JSON.parse(readFileSync(path.join(EXAMPLE, 'tickstage.project.json'), 'utf8')).preview;
    assert.equal(m.policies['party-ai'].config, CONFIG);
    const refs = runtimeRefs(JSON.parse(readFileSync(path.join(EXAMPLE, CONFIG), 'utf8')), CONFIG);
    assert.ok(refs.length >= 7);
    for (const r of refs) {
      assert.equal(r.error, undefined, r.raw);
      assert.ok(!r.rel!.startsWith('..'), r.rel);
      assert.ok(existsSync(path.join(EXAMPLE, r.rel!)), r.rel);
    }
    assert.equal(m.encounter, undefined);
    assert.equal(refs.find((r) => r.role === 'encounter')!.rel, 'combat/encounters/prism-choir.json');
    // 导演配置与资产逐字节来自 prism-choir
    for (const f of ['director/visuals.json', 'director/stage.json', 'director/shots/auto.json', 'models/prism_ward.bbmodel', 'choreography/star_rite.json']) {
      assert.equal(sha(path.join(EXAMPLE, f)), sha(path.join(STUDIO, 'examples/projects/prism-choir', f)), f);
    }
  });
});

describe('静态检查（调后端之前拒绝，定位到 配置文件:行:列）', () => {
  test('绝对路径、越出项目、缺文件、encounter 与清单不一致、旧占位写法', { skip: skipCore }, () => {
    const P = create('static');
    const cfg = JSON.parse(readFileSync(path.join(EXAMPLE, CONFIG), 'utf8'));
    const write = (name: string, mut: (c: any) => void) => {
      const c = structuredClone(cfg);
      mut(c);
      assert.equal(P('encounter_write', { path: `ai/party-warden-first/${name}.runtime.json`, content: JSON.stringify(c, null, 2) }).exitCode, 0);
      assert.equal(P('encounter_write', { path: 'tickstage.project.json', ops: [{ op: 'set', pointer: `/preview/policies/${name}`, value: { kind: 'studio-ai', config: `ai/party-warden-first/${name}.runtime.json` } }] }).exitCode, 0);
    };
    write('abs', (c) => (c.actors.warden.profile = '/etc/passwd'));
    write('escape', (c) => (c.actors.mender.profile = '../../../outside.json'));
    write('missing', (c) => (c.templates.lumen_sprite.profile = 'profiles/nope.json'));
    P('encounter_write', { path: 'other.encounter.json', content: '{"format":"studio.encounter","version":1,"id":"prism-choir"}\n' });
    write('otherenc', (c) => (c.encounter.path = '../../other.encounter.json'));
    P('encounter_write', { path: 'tickstage.project.json', ops: [{ op: 'set', pointer: '/preview/policies/legacy', value: { kind: 'studio-ai' } }] });
    const v = P('encounter_validate', { policies: ['abs', 'escape', 'missing', 'otherenc', 'legacy'] });
    evidence('static-diagnostics', v.data);
    assert.equal(v.data.status, 'invalid');
    const by = (pol: string, code: string) => v.data.diagnostics.find((d: any) => d.policy === pol && d.code === code);
    for (const [pol, code, ptr] of [['abs', 'absolute_path', '/actors/warden/profile'], ['escape', 'path_outside_project', '/actors/mender/profile'], ['missing', 'missing_file', '/templates/lumen_sprite/profile'], ['otherenc', 'runtime_encounter_mismatch', '/encounter/path']]) {
      const d = by(pol, code);
      assert.ok(d, `${pol}:${code} ${JSON.stringify(v.data.diagnostics.filter((x: any) => x.policy === pol))}`);
      assert.equal(d.source.file, `ai/party-warden-first/${pol}.runtime.json`);
      assert.equal(d.source.pointer, ptr);
      assert.ok(d.source.line > 1);
    }
    assert.equal(v.data.policies.legacy, 'unavailable');
    assert.equal(v.data.policies.abs, 'invalid');
    assert.equal(P('encounter_simulate', { policy: 'escape' }).data.status, 'invalid');
    // 统一工程每次物化前都检查全部依赖，先移除故意损坏的引用。
    P('encounter_write', { path: 'tickstage.project.json', ops: ['abs', 'escape', 'missing', 'otherenc'].map((k) => ({ op: 'remove', pointer: '/preview/policies/' + k })) });
    // 旧占位写法：simulate 仍报 unavailable + policy_unavailable（与旧行为一致）
    const s = P('encounter_simulate', { policy: 'legacy' });
    assert.equal(s.exitCode, 3);
    assert.equal(s.data.diagnostics[0].code, 'policy_unavailable');
    assert.ok(s.data.diagnostics[0].detail.adapterPoint);
    assert.equal(P('encounter_simulate', { policy: 'escape' }).data.status, 'usage');
    // set 只用于 studio-ai
    assert.equal(P('encounter_simulate', { policy: 'builtin', set: ['mender.options.mend.weight=1'] }).data.errors[0].code, 'unsupported');
    assert.equal(P('encounter_simulate', { set: ['nonsense'] }).data.diagnostics[0].code, 'bad_set');
  });
});

describe('验收：复用 Paper 的角色策略，core 结算', () => {
  let P: ReturnType<typeof T>;
  let run11: any;
  before(() => {
    if (canRuntime) P = create('accept');
  });

  test(`seed 11：${ACCEPT.durationTicks} tick、digest ${ACCEPT.digest}、${ACCEPT.winner} 胜、指纹 ${ACCEPT.fingerprint}；命中缓存；身份与产物`, { skip: skipRuntime }, () => {
    const caps = tool(ws, 'encounter_capabilities').data;
    assert.equal(caps.policies['studio-ai'].available, true);
    assert.equal(caps.backends.studioAi.sha256, sha(rtFp.path).slice(0, 16));
    const v = P('encounter_validate', { variants: '*', policies: '*' });
    assert.equal(v.data.status, 'valid', JSON.stringify(v.data.diagnostics));
    const s = P('encounter_simulate', { seed: ACCEPT.seed });
    evidence('simulate-seed11', s.data);
    assert.equal(s.exitCode, 0, JSON.stringify(s.data));
    assert.equal(s.data.policyKind, 'studio-ai');
    assert.equal(s.data.outcome.durationTicks, ACCEPT.durationTicks);
    assert.equal(s.data.outcome.digest, ACCEPT.digest);
    assert.equal(s.data.outcome.winner, ACCEPT.winner);
    assert.equal(s.data.runtime.fingerprint, ACCEPT.fingerprint);
    assert.equal(s.data.runtime.encounter.materialized, true);
    assert.equal(s.data.runtime.encounter.substituted, false);
    assert.equal(s.data.runtime.backend.sha256, sha(rtFp.path).slice(0, 16));
    assert.equal(s.data.runtime.bindings.actors.colossus, 'core');
    assert.equal(s.data.runtime.bindings.templates.lumen_sprite, 'profiles/lumen-sprite.json');
    assert.ok(s.data.replay.decisions.count > 1000);
    assert.ok(Object.keys(s.data.replay.decisions.byActor).some((a) => a.startsWith('binder.lumen_sprite.')), '召唤物由档案决策');
    assert.ok(!JSON.stringify(s.data).includes(STUDIO + '/'), '结果里没有本机绝对路径');
    assert.ok(!JSON.stringify(s.data).includes(ws), '结果里没有工作区绝对路径');
    run11 = s.data;
    const again = P('encounter_simulate', { seed: ACCEPT.seed });
    assert.equal(again.data.cache, 'hit');
    // replay 是标准 studio.replay，摘要 digest 与 StudioAi 报告一致
    const rep = JSON.parse(readFileSync(path.join(ws, 'accept', s.data.replay.file), 'utf8'));
    assert.equal(rep.format, 'studio.replay');
    assert.equal(rep.durationTicks, ACCEPT.durationTicks);
    // 同遭遇全 core 对照的 digest 不同：AI 真的在驱动角色
    const core = P('encounter_simulate', { policy: 'builtin', seed: ACCEPT.seed });
    assert.notEqual(core.data.outcome.digest, ACCEPT.digest);
  });

  test('查询真实账本 + explain --ledger（核对指纹）', { skip: skipRuntime }, () => {
    const q = P('encounter_query', { run: run11.runId, source: 'decisions', actor: 'mender', from: 400, to: 600, limit: 3, explain: true });
    evidence('query-explain-seed11', q.data);
    assert.equal(q.exitCode, 0, JSON.stringify(q.data));
    assert.equal(q.data.returned, 3);
    assert.ok(q.data.items.every((x: any) => x.actor === 'mender' && x.verdict && x.outcome));
    assert.equal(q.data.explain.ok, true, JSON.stringify(q.data.explain));
    assert.equal(q.data.explain.fingerprintChecked, true);
    assert.equal(q.data.explain.fingerprint, ACCEPT.fingerprint);
    assert.deepEqual(q.data.explain.records.map((r: any) => r.id), q.data.items.map((x: any) => x.id));
    const sp = P('encounter_query', { run: run11.runId, source: 'decisions', actor: 'binder.lumen_sprite.1', limit: 2 });
    assert.ok(sp.data.returned >= 1, '召唤物实例可按 id 查询');
    const bad = P('encounter_query', { run: run11.runId, source: 'decisions', actor: 'mendr' });
    assert.notEqual(bad.exitCode, 0);
    assert.match(JSON.stringify(bad.data), /unknown_actor/);
    assert.match(JSON.stringify(bad.data), /mender/, '给出最近的角色名');
  });

  test('批测 + 失败种子取回 + 拒绝原因（账本与 core reject 事件互证）', { skip: skipRuntime }, () => {
    const sw = P('encounter_sweep', { seeds: '9..12', expect: 'party' });
    evidence('sweep-9-12', sw.data);
    assert.equal(sw.exitCode, 0, JSON.stringify(sw.data));
    assert.equal(sw.data.policyKind, 'studio-ai');
    assert.equal(sw.data.runs, 4);
    assert.equal(sw.data.perSeedSample.find((x: any) => x.seed === 11).digest, ACCEPT.digest);
    assert.ok(sw.data.runtime.baseline.winners, '带同种子 core 对照');
    assert.equal(sw.data.runtime.fingerprint, ACCEPT.fingerprint);
    assert.equal(P('encounter_sweep', { seeds: '9..12', expect: 'party' }).data.cache, 'hit');
    const rr = P('encounter_replay', { sweep: sw.data.sweepId, seed: 9 });
    assert.equal(rr.exitCode, 0, JSON.stringify(rr.data));
    assert.equal(rr.data.fromSweep.digestMatchesSweep, true);
    const rej = P('encounter_query', { run: rr.data.runId, source: 'decisions', types: ['rejected'] });
    evidence('query-rejections-seed9', rej.data);
    assert.ok(rej.data.returned >= 1);
    for (const x of rej.data.items) assert.equal(x.verdict.status, 'rejected');
    const byCode = P('encounter_query', { run: rr.data.runId, source: 'decisions', reason: 'invalid_target' });
    assert.equal(byCode.data.returned, rej.data.items.filter((x: any) => x.verdict.code === 'invalid_target').length);
    assert.ok(rej.data.available.rejectReasons.invalid_target >= 1);
    const ev = P('encounter_query', { run: rr.data.runId, source: 'events', types: ['reject'] });
    const evKeys = new Set(ev.data.items.filter((e: any) => e.source === 'policy').map((e: any) => `${e.tick}:${e.actor}:${e.code}`));
    for (const x of rej.data.items) assert.ok(evKeys.has(`${x.verdict.tick}:${x.actor}:${x.verdict.code}`), `账本拒绝 ${x.id} 在 core 事件里`);
    const stale = P('encounter_query', { run: rr.data.runId, source: 'decisions', reason: 'stale_perception' });
    assert.ok(stale.data.items.every((x: any) => x.diagnosis?.kind === 'stale_perception'));
  });

  test('diff 附 whatif（同种子 core 同步结算；保留分歧与原因；digest 与两局一致）', { skip: skipRuntime }, () => {
    const d = P('encounter_diff', { a: { seed: 11 }, b: { seed: 11, set: ['mender.options.mend.weight=1.0'] } });
    evidence('diff-whatif-rerun', d.data);
    assert.equal(d.exitCode, 0, JSON.stringify(d.data));
    assert.equal(d.data.a.digest, ACCEPT.digest);
    assert.notEqual(d.data.b.digest, ACCEPT.digest);
    const w = d.data.whatif;
    assert.equal(w.ran, true, JSON.stringify(w));
    assert.equal(w.ok, true, JSON.stringify(w));
    assert.deepEqual([w.consistentWithRuns.a, w.consistentWithRuns.b], [true, true]);
    assert.equal(w.firstDecisionDivergence.actorA, 'mender');
    assert.ok(w.firstDecisionDivergence.cause);
    assert.ok(w.firstEventDivergence.causes.length >= 1);
    assert.equal(d.data.firstDivergence.tick, w.firstEventDivergence.tick, 'core diff 与 whatif 的首个结算分歧 tick 一致');
    const o = P('encounter_diff', { a: { seed: 11 }, b: { seed: 11, set: ['mender.options.mend.weight=1.0'] }, whatif: { mode: 'observation', actor: 'mender', tick: w.firstDecisionDivergence.tick } });
    evidence('diff-whatif-observation', o.data);
    assert.equal(o.data.whatif.ok, true, JSON.stringify(o.data.whatif));
    assert.equal(o.data.whatif.baseline.reproducesRecorded, true);
    // a 带 set：如实不跑
    const n = P('encounter_diff', { a: { seed: 11, set: ['mender.options.mend.weight=1.0'] }, b: { seed: 11 } });
    assert.equal(n.data.whatif.ran, false);
    assert.equal(P('encounter_diff', { a: { seed: 11 }, b: { seed: 11, set: ['mender.options.mend.weight=1.0'] }, whatif: false }).data.whatif, undefined);
  });

  test('变体替换 encounter（指纹如实变化）；改档案必重算、改回命中缓存', { skip: skipRuntime }, () => {
    const v = P('encounter_simulate', { variant: 'short-warn', seed: 11 });
    assert.equal(v.exitCode, 0, JSON.stringify(v.data));
    assert.equal(v.data.runtime.encounter.substituted, true);
    assert.notEqual(v.data.runtime.fingerprint, ACCEPT.fingerprint);
    const f = 'ai/party-warden-first/warden-first/mender.json';
    const before = readFileSync(path.join(ws, 'accept', f), 'utf8');
    try {
      const bad = JSON.parse(before);
      bad.bogusKey = 1;
      P('encounter_write', { path: f, content: JSON.stringify(bad, null, 2) + '\n' });
      const inv = P('encounter_simulate', { seed: 11 });
      evidence('profile-invalid', inv.data);
      assert.equal(inv.data.status, 'invalid', JSON.stringify(inv.data));
      const pd = inv.data.diagnostics.find((d: any) => d.code === 'profile_schema');
      assert.ok(pd, JSON.stringify(inv.data.diagnostics));
      assert.equal(pd.source.file, f, '定位到档案文件本身');
      assert.match(pd.source.via, /#\/actors\/mender\/profile$/);
      // 改文件与 --set 等价：同一处权重改成 1.0，digest 与 set 版一致
      const prof = JSON.parse(before);
      prof.options.find((o: any) => o.id === 'mend').weight = 1.0;
      P('encounter_write', { path: f, content: JSON.stringify(prof, null, 2) + '\n' });
      const changed = P('encounter_simulate', { seed: 11 });
      assert.equal(changed.data.cache, 'miss', JSON.stringify(changed.data));
      assert.notEqual(changed.data.runtime.fingerprint, ACCEPT.fingerprint);
      const viaSet = P('encounter_simulate', { seed: 11, set: ['mender.options.mend.weight=1.0'] });
      assert.equal(changed.data.outcome.digest, viaSet.data.outcome.digest);
    } finally {
      P('encounter_write', { path: f, content: before });
    }
    const back = P('encounter_simulate', { seed: 11 });
    assert.equal(back.data.cache, 'hit');
    assert.equal(back.data.outcome.digest, ACCEPT.digest);
  });

  test('导演：同一份回放，只改镜头不重算战斗', { skip: skipDirector }, () => {
    const a = P('encounter_direct', { run: run11.runId, mode: 'plan' });
    assert.equal(a.exitCode, 0, JSON.stringify(a.data));
    assert.equal(a.data.simulation.recomputed, false);
    const b = P('encounter_direct', { run: run11.runId, mode: 'plan', camera: { mode: 'orbit', actor: 'colossus' } });
    assert.equal(b.exitCode, 0, JSON.stringify(b.data));
    assert.equal(b.data.simulation.replaySha256, a.data.simulation.replaySha256);
    const s = P('encounter_simulate', { seed: 11 });
    assert.equal(s.data.cache, 'hit');
    assert.equal(s.data.runId, run11.runId);
    evidence('direct-plan-camera', { plan: a.data.summary, camera: b.data.simulation, simulateAfter: { runId: s.data.runId, cache: s.data.cache } });
  });

  test('导演出片：studio-ai 回放的作品说明如实写 StudioAi 来源（不写成内置策略）；修复前键的旧缓存不命中；builtin 对照', { skip: skipRender }, async (t) => {
    const proj = path.join(ws, 'accept');
    const run = run11.runId;
    const runDir = path.join(proj, path.dirname(run11.replay.file));
    const small = { width: 320, height: 180, fps: 20 };
    const first = P('encounter_direct', { run, mode: 'render', range: { fromTick: 400, toTick: 440 }, output: small });
    if (first.data.status === 'unavailable' && first.data.errors?.[0]?.code === 'gpu_unavailable') {
      t.skip('GPU 不可用（director 报 gpu_unavailable）');
      return;
    }
    assert.equal(first.exitCode, 0, JSON.stringify(first.data).slice(0, 2000));
    assert.equal(first.data.versions.work, DIRECT_WORK_VERSION);
    assert.equal(first.data.simulation.policyKind, 'studio-ai');
    assert.equal(first.data.simulation.backend, 'StudioAi run');

    // 另一个区间：先只计划，按修复前的键公式（没有 work 字段）算出旧键，种一个完整、产物哈希自洽、但说明写成内置策略的旧 take
    const params = { run, mode: 'render', range: { fromTick: 440, toTick: 480 }, output: small };
    const dry = P('encounter_direct', { ...params, dryRun: true });
    assert.equal(dry.exitCode, 0, JSON.stringify(dry.data));
    const take = dry.data.takes[0];
    const doc = JSON.parse(readFileSync(path.join(proj, take.shotRequest), 'utf8'));
    delete doc.id;
    const textSha = (rel: string) => createHash('sha256').update(readFileSync(path.join(proj, rel), 'utf8')).digest('hex');
    const manifest = JSON.parse(readFileSync(path.join(proj, 'tickstage.project.json'), 'utf8')).preview;
    const parts = {
      stage: 'encounter-direct', direct: DIRECT_VERSION, mode: 'render', replay: sha(path.join(runDir, 'replay.json')),
      visuals: textSha(manifest.director.visuals), stage: textSha(manifest.director.stage),
      deps: dry.data.deps.files.map((f: any) => [f.path, sha(path.join(proj, f.path))]), shot: doc, tick: null,
      backend: { platform: process.platform, arch: process.arch, director: combatToolchain().director.sha256 },
    };
    assert.equal(keyOf({ ...parts, work: DIRECT_WORK_VERSION }).slice(0, 16), take.key, '键公式与工具一致（只差 work 字段）');
    const oldKey = keyOf(parts);
    const directorDir = path.join(proj, 'out/encounter/director', run);
    const oldDir = path.join(directorDir, `render.${take.take}@${oldKey.slice(0, 10)}`);
    cpSync(path.dirname(path.join(proj, first.data.takes[0].work)), oldDir, { recursive: true });
    const stale = JSON.parse(readFileSync(path.join(oldDir, 'work/report.json'), 'utf8'));
    stale.source = { ...stale.source, replayKindNote: '真实模拟回放：combat/core simulate（内置数据驱动策略），不是手写夹具', reproduceCwd: 'studio/' };
    for (const k of ['policyKind', 'backend', 'runtime']) delete stale.source[k];
    writeFileSync(path.join(oldDir, 'work/report.json'), JSON.stringify(stale, null, 2) + '\n');
    const oldRes = JSON.parse(readFileSync(path.join(oldDir, 'result.json'), 'utf8'));
    oldRes.key = oldKey;
    oldRes.artifacts['work.report'] = { file: 'work/report.json', sha256: sha(path.join(oldDir, 'work/report.json')), bytes: statSync(path.join(oldDir, 'work/report.json')).size };
    writeFileSync(path.join(oldDir, 'result.json'), JSON.stringify(oldRes, null, 2) + '\n');
    const oldReportSha = sha(path.join(oldDir, 'work/report.json'));

    const r = P('encounter_direct', { ...params, outDir: 'gallery-sai' });
    evidence('direct-render-studio-ai', r.data);
    assert.equal(r.exitCode, 0, JSON.stringify(r.data).slice(0, 2000));
    assert.deepEqual(r.data.cache, { hit: 0, rendered: 1 }, '修复前键的旧 take 不会被命中');
    assert.equal(r.data.takes[0].key, take.key);
    assert.equal(sha(path.join(oldDir, 'work/report.json')), oldReportSha, '旧缓存原样保留，不改写');

    const work = path.join(ws, 'gallery-sai', take.take);
    const rep = JSON.parse(readFileSync(path.join(work, 'report.json'), 'utf8'));
    evidence('work-report-studio-ai', rep);
    assert.equal(rep.source.replayKind, 'simulation');
    assert.equal(rep.source.policyKind, 'studio-ai');
    assert.equal(rep.source.backend, 'StudioAi run');
    assert.match(rep.source.replayKindNote, /StudioAi run/);
    assert.match(rep.source.replayKindNote, /绑为 core 的仍由 core 内置策略驱动/);
    assert.doesNotMatch(rep.source.replayKindNote, /combat\/core simulate|内置数据驱动|BridgeMain/);
    assert.equal(rep.source.runtime.config, CONFIG);
    // 逐项绑定：小队由档案驱动，Boss 交给 core（说明里不能笼统说全由 AI 驱动）
    assert.deepEqual(rep.source.runtime.bindings, run11.runtime.bindings);
    assert.equal(rep.source.runtime.bindings.actors.colossus, 'core');
    for (const a of ['warden', 'mender', 'starcaller', 'binder']) assert.match(rep.source.runtime.bindings.actors[a], /\.json$/, `${a} 由档案驱动`);
    assert.equal(rep.source.runtime.bindings.templates.lumen_sprite, 'profiles/lumen-sprite.json');
    assert.equal(rep.source.runtime.fingerprint, ACCEPT.fingerprint);
    assert.equal(rep.source.runtime.backendSha256, rtFp.sha256!.slice(0, 16));
    assert.equal(rep.source.runtime.backendSource, rtFp.source);
    assert.equal(rep.source.runtime.ledger.file, 'decisions.json');
    assert.equal(rep.source.runtime.ledger.sha256, sha(path.join(runDir, 'decisions.json')).slice(0, 16));
    assert.equal(rep.source.params.policy, 'party-ai');
    assert.equal(rep.source.replay.digest, ACCEPT.digest);
    assert.equal(rep.source.replay.sha256, sha(path.join(runDir, 'replay.json')));
    assert.equal(sha(path.join(work, 'replay.json')), sha(path.join(runDir, 'replay.json')), '作品里的回放就是这局 StudioAi 的回放');
    assert.match(rep.source.reproduceCwd, /^<project>\//, 'studio-ai 的复现命令在暂存目录里跑');
    assert.ok(rep.source.reproduce.includes('run') && rep.source.reproduce.includes(CONFIG));
    for (const f of ['report.json', 'director.report.json']) {
      const text = readFileSync(path.join(work, f), 'utf8');
      assert.ok(!text.includes(ws) && !text.includes(STUDIO + '/'), `${f} 不含本机路径`);
    }
    const { scanLibrary, publicEntry } = await import('../../web/lib/scan.mjs');
    const lib = await scanLibrary([path.join(ws, 'gallery-sai')]);
    assert.equal(lib.entries.length, 1);
    assert.deepEqual(publicEntry(lib.entries[0]).notes, [], JSON.stringify(publicEntry(lib.entries[0]).notes));

    // 同项目 builtin 局对照：仍标 combat/core simulate，复现目录是 studio/
    const core = P('encounter_simulate', { policy: 'builtin', seed: ACCEPT.seed });
    const cr = P('encounter_direct', { run: core.data.runId, mode: 'render', range: { fromTick: 400, toTick: 440 }, output: small, outDir: 'gallery-core' });
    assert.equal(cr.exitCode, 0, JSON.stringify(cr.data).slice(0, 2000));
    assert.equal(cr.data.simulation.policyKind, 'builtin');
    const crep = JSON.parse(readFileSync(path.join(ws, 'gallery-core', cr.data.takes[0].take, 'report.json'), 'utf8'));
    assert.equal(crep.source.policyKind, 'builtin');
    assert.equal(crep.source.backend, 'combat/core simulate');
    assert.match(crep.source.replayKindNote, /combat\/core simulate（内置数据驱动策略）/);
    assert.equal(crep.source.runtime, undefined);
    assert.equal(crep.source.reproduceCwd, '<STUDIO_ROOT>');
    evidence('work-report-builtin', crep.source);
  });
});

describe('CLI 与 stdio MCP', () => {
  test('CLI：encounter_simulate 的 JSON 与退出码', { skip: skipRuntime }, () => {
    tool(ws, 'encounter_create', { dir: 'cli-p', example: 'paper-party-ai' });
    const r = spawnSync(process.execPath, [path.join(AGENT, 'src/cli.ts'), '--root', ws, 'encounter_simulate', '--project', 'cli-p', '--seed', '11'], { cwd: ws, env: process.env, encoding: 'utf8' });
    assert.equal(r.status, 0, r.stderr);
    const j = JSON.parse(r.stdout);
    evidence('cli-simulate', j);
    assert.equal(j.outcome.digest, ACCEPT.digest);
    assert.equal(j.runtime.fingerprint, ACCEPT.fingerprint);
  });

  test('MCP 工具表与 CLI 一致，建范例 → 模拟 → 查账本 → whatif', { skip: skipRuntime }, async (t) => {
    const { client } = await openMcp(t, { root: ws, cwd: path.dirname(AGENT), name: 'runtime-test' });
    const listed = await client.listTools();
    assert.deepEqual(listed.tools.map((t) => t.name), TOOLS.map((t) => t.name));
    const sim = listed.tools.find((t) => t.name === 'encounter_simulate')!;
    assert.ok((sim.inputSchema as any).properties.set, 'simulate 有可选 set');
    const call = async (name: string, args: Record<string, unknown>) => (await client.callTool({ name, arguments: args })) as any;
    assert.equal((await call('encounter_create', { dir: 'mcp-p', example: 'paper-party-ai' })).isError, false);
    const s = await call('encounter_simulate', { project: 'mcp-p' });
    assert.equal(s.isError, false, JSON.stringify(s.structuredContent));
    assert.equal(s.structuredContent.outcome.digest, ACCEPT.digest, '清单 defaults 即 Paper 默认种子 11');
    const q = await call('encounter_query', { project: 'mcp-p', run: s.structuredContent.runId, source: 'decisions', types: ['landed'], limit: 2 });
    assert.equal(q.structuredContent.returned, 2);
    const d = await call('encounter_diff', { project: 'mcp-p', a: { run: s.structuredContent.runId }, b: { seed: 11, set: ['mender.options.mend.weight=1.0'] } });
    assert.equal(d.structuredContent.whatif.ok, true);
    evidence('mcp-session', { tools: listed.tools.length, simulate: s.structuredContent, query: q.structuredContent, diff: { a: d.structuredContent.a, b: d.structuredContent.b, whatif: { consistentWithRuns: d.structuredContent.whatif.consistentWithRuns, firstDecisionDivergence: { tick: d.structuredContent.whatif.firstDecisionDivergence.tick, cause: d.structuredContent.whatif.firstDecisionDivergence.cause } } } });
    await client.close();
  });
});
