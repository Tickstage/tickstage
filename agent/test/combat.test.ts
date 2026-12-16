/**
 * 战斗工具（encounter_*）在真实后端上的测试：combat/core jar、bridge-core 的 BridgeMain、combat/director。
 * 覆盖：默认/外部策略、混合输入、单局与批测、只改 warnTicks 的 diff、未支持能力、缓存、坏输入、stdio MCP。
 * 后端产物缺失时相关用例跳过并注明原因。
 */
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { readFileSync, readdirSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import { before, describe, test } from 'node:test';
import { aiRuntime, combatPaths, combatToolchain, probeDirector } from '../src/combat-backend.ts';
import { applyOverride, corePathToPointer } from '../src/combat-project.ts';
import { buildIndex, scan } from '../src/combat-replay.ts';
import { COMBAT_TOOLS } from '../src/combat-tools.ts';
import { ITERATE_TOOLS } from '../src/iterate-tools.ts';
import { TOOLS } from '../src/tools.ts';
import { AGENT, openMcp, tmpWorkspace, tool } from './helpers.ts';

const ctc = combatToolchain();
const canCore = ctc.java.available && ctc.core.available;
const canBridge = canCore && ctc.bridge.available;
const canDirector = canBridge && !!probeDirector().available;
const skipCore = canCore ? false : 'combat/core jar 或 java 缺失';
const skipBridge = canBridge ? false : 'bridge-core jar 或 java 缺失';
const skipDirector = canDirector ? false : 'studio-director 或 bridge 缺失';

let ws: string;
const T = (project: string) => (name: string, args: Record<string, unknown> = {}) => tool(ws, name, { project, ...args });
function create(dir: string, example = 'prism-choir') {
  const r = tool(ws, 'encounter_create', { dir, example });
  assert.equal(r.exitCode, 0, JSON.stringify(r.data));
  return T(dir);
}

before(() => {
  ws = tmpWorkspace('enc-');
});

const OLD_15 = ['capabilities', 'schema', 'examples', 'create_project', 'read_file', 'write_file', 'patch_json', 'validate', 'render', 'versions', 'report', 'compare', 'select', 'export', 'verify_package'];

describe('工具表', () => {
  test('原有 15 个工具的名称与顺序不变，战斗工具追加在后，名称唯一', () => {
    assert.deepEqual(TOOLS.slice(0, 15).map((t) => t.name), OLD_15);
    assert.equal(new Set(TOOLS.map((t) => t.name)).size, TOOLS.length);
    assert.ok(TOOLS.some((t) => t.name === 'project_create'));
    assert.deepEqual(TOOLS.slice(15, 15 + COMBAT_TOOLS.length).map((t) => t.name), COMBAT_TOOLS.map((t) => t.name));
    assert.deepEqual(TOOLS.slice(15 + COMBAT_TOOLS.length, 15 + COMBAT_TOOLS.length + ITERATE_TOOLS.length).map((t) => t.name), ITERATE_TOOLS.map((t) => t.name));
    assert.ok(COMBAT_TOOLS.every((t) => t.name.startsWith('encounter_') && t.description.length > 30));
    assert.ok(!TOOLS.some((t) => /shell|exec|deploy|upload/.test(t.name)));
  });

  test('后端缺失：capabilities 的 combat/director 报 false 并保留 adapterPoint，战斗工具报 unavailable', () => {
    const env = { ...process.env, STUDIO_COMBAT_CORE_JAR: path.join(ws, 'missing-core.jar'), STUDIO_COMBAT_BRIDGE_JAR: path.join(ws, 'missing-bridge.jar'), STUDIO_DIRECTOR_BIN: path.join(ws, 'missing-director') };
    const cli = (args: string[]) => {
      const r = spawnSync(process.execPath, [path.join(AGENT, 'src/cli.ts'), '--root', ws, ...args], { cwd: ws, env, encoding: 'utf8' });
      return { code: r.status, json: JSON.parse(r.stdout) };
    };
    const caps = cli(['capabilities']).json;
    assert.equal(caps.modules.combat.available, false);
    assert.equal(caps.modules.director.available, false);
    assert.ok(caps.modules.combat.adapterPoint && caps.modules.director.adapterPoint);
    assert.equal(cli(['encounter_create', '--dir', 'nojar']).code, 0);
    const sim = cli(['encounter_simulate', '--project', 'nojar']);
    assert.equal(sim.code, 3);
    assert.equal(sim.json.status, 'unavailable');
    assert.match(sim.json.errors[0].hint, /mvn/);
    const ec = cli(['encounter_capabilities']).json;
    assert.equal(ec.backends.core.available, false);
    assert.equal(ec.policies.builtin.available, false);
  });
});

describe('自描述', () => {
  test('capabilities / schema / examples', { skip: skipCore }, () => {
    const c = tool(ws, 'encounter_capabilities');
    assert.equal(c.exitCode, 0);
    assert.equal(c.data.backends.core.available, true);
    // studio-ai 按实际后端探测（STUDIO_COMBAT_AI_RUNTIME，未设置时查共享 bridge jar），不写死；两种结果的回归见下方「studio-ai 可用性」
    const sai = aiRuntime();
    assert.equal(c.data.policies['studio-ai'].available, sai.available, sai.reason);
    assert.equal(c.data.backends.studioAi.available, sai.available);
    // director render/still 已接线（encounter_direct），不再列为未支持；fixture 仍不接
    assert.ok(!c.data.unsupported.some((u: any) => /director render/.test(u.feature)));
    assert.ok(c.data.unsupported.some((u: any) => /director fixture/.test(u.feature)));
    assert.ok(c.data.workflow.some((w: string) => /render/.test(w)));
    const topics = tool(ws, 'encounter_schema').data.topics;
    for (const t of ['project', 'encounter', 'replay', 'profile', 'overrides', 'inputs', 'query', 'director', 'errors', 'versions']) assert.ok(topics.includes(t), t);
    assert.equal(tool(ws, 'encounter_schema', { topic: 'project' }).data.content.schema.properties.format.const, 'tickstage.project');
    const enc = tool(ws, 'encounter_schema', { topic: 'encounter' }).data.content;
    assert.ok(JSON.stringify(enc).includes('warnTicks'), 'encounter schema 来自 core');
    const ex = tool(ws, 'encounter_examples').data.examples.map((e: any) => e.name);
    assert.ok(ex.includes('prism-choir') && ex.includes('bramble-gate'));
    assert.ok(tool(ws, 'encounter_examples', { name: 'prism-choir' }).data.files['combat/skills/core.json']);
  });
});

describe('studio-ai 可用性（按实际后端，不写死）', () => {
  function withRuntime<R>(value: string, fn: () => R): R {
    const old = process.env.STUDIO_COMBAT_AI_RUNTIME;
    process.env.STUDIO_COMBAT_AI_RUNTIME = value;
    try {
      return fn();
    } finally {
      if (old === undefined) delete process.env.STUDIO_COMBAT_AI_RUNTIME;
      else process.env.STUDIO_COMBAT_AI_RUNTIME = old;
    }
  }

  test('不可用：STUDIO_COMBAT_AI_RUNTIME 指向不存在的路径时报 false，附原因与提示', { skip: skipCore }, () => {
    const missing = path.join(ws, 'missing-studio-ai.jar');
    const c = withRuntime(missing, () => tool(ws, 'encounter_capabilities').data);
    const pol = c.policies['studio-ai'];
    assert.equal(pol.available, false);
    assert.match(pol.reason, /不存在/);
    assert.match(pol.hint, /STUDIO_COMBAT_AI_RUNTIME/);
    assert.equal(c.backends.studioAi.available, false);
    assert.equal(c.backends.studioAi.source, 'env');
    assert.equal(c.policies.builtin.available, true, '其他策略不受影响');
  });

  test('可用：当前环境探测到 StudioAi 时报 true，身份与探测一致', { skip: skipCore || (aiRuntime().available ? false : `当前环境 studio-ai 不可用：${aiRuntime().reason}`) }, () => {
    const fp = aiRuntime();
    const pol = tool(ws, 'encounter_capabilities').data.policies['studio-ai'];
    assert.equal(pol.available, true);
    assert.equal(pol.reason, undefined);
    assert.equal(pol.identity.source, fp.source);
    assert.equal(pol.identity.sha256, fp.sha256!.slice(0, 16));
    for (const cmd of ['validate', 'run', 'sweep', 'explain', 'whatif']) assert.ok(pol.identity.commands.includes(cmd), cmd);
  });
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
  test('applyOverride / corePathToPointer', () => {
    const t = { abilities: [{ id: 'a', e: [{ w: 1 }] }, { id: 'b', e: [{ w: 2 }] }] };
    assert.equal(applyOverride(t, 'abilities[id=b].e[0].w', 9), '/abilities/1/e/0/w');
    assert.equal(t.abilities[1].e[0].w, 9);
    assert.throws(() => applyOverride(t, 'abilities[id=zz].e', 1), /no element with id/);
    assert.throws(() => applyOverride(t, 'abilities[0].nope.x', 1), /no field/);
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
  test('全部变体 × 策略：mixed 的输入警告映射回输入文件行列', { skip: skipBridge }, () => {
    const P = create('val');
    const v = P('encounter_validate', { variants: '*', policies: '*' });
    assert.equal(v.data.status, 'valid', JSON.stringify(v.data.diagnostics));
    assert.deepEqual(v.data.policies, { builtin: 'valid', utility: 'valid' });
    const w = v.data.diagnostics.find((d: any) => d.code === 'not_controllable' && d.actor === 'colossus');
    assert.equal(w.source.file, 'inputs/mixed.json');
    assert.equal(w.tick, 301);
    assert.ok(w.source.line > 1 && w.path.startsWith('$.inputs['));
    const short = v.data.targets.find((t: any) => t.variant === 'short-warn');
    assert.deepEqual(short.sets.map((s: any) => s.pointer), ['/abilities/16/effects/0/warnTicks']);
    assert.equal(P('encounter_validate', { variants: '*', policies: '*' }).data.targets[0].cache, 'hit');
  });

  test('坏输入：拼写、语法、覆盖、输入文件、档案挂错角色、档案内容、未知 run/种子、越界写入', { skip: skipBridge }, () => {
    const P = create('bad');
    // 字段拼写：core 的 unknown_field 映射回 combat/skills/core.json 的行列并带建议
    let r = P('encounter_write', { path: 'combat/skills/core.json', ops: [{ op: 'set', pointer: '/@facet_cleave/effects/0/warnTiks', value: 20 }] });
    assert.equal(r.data.status, 'invalid');
    assert.equal(r.data.written, false);
    let v = P('encounter_validate');
    assert.equal(v.exitCode, 0);
    assert.equal(v.data.versions.revision, 1);
    const uf = r.data.diagnostics.find((d: any) => d.code === 'unknown_field');
    assert.equal(uf.source.file, 'combat/skills/core.json');
    assert.ok(uf.source.line > 1);
    assert.match(uf.hint, /warnTicks/);
    // 外部策略也先过 core validate：BridgeMain 只会打印散文错误，这里要拿到带行列的诊断而非 backend_error
    const skills = path.join(ws, 'bad/combat/skills/core.json');
    const original = readFileSync(skills, 'utf8');
    writeFileSync(skills, original.replace('"warnTicks": 26', '"warnTiks": 26'));
    const us = P('encounter_simulate', { policy: 'utility' });
    assert.equal(us.data.status, 'invalid', JSON.stringify(us.data).slice(0, 400));
    assert.equal(us.data.diagnostics[0].code, 'unknown_field');
    assert.equal(us.data.diagnostics[0].source.file, 'combat/skills/core.json');
    assert.equal(P('encounter_write', { path: 'combat/skills/core.json', content: original }).data.status, 'written');
    // JSON 语法错误：照写并警告，validate 给行列
    const good = readFileSync(path.join(ws, 'bad/inputs/mixed.json'), 'utf8');
    r = P('encounter_write', { path: 'inputs/mixed.json', content: good.replace('"tick": 200', '"tick": 200,,') });
    assert.equal(r.data.warnings[0].code, 'json_syntax');
    v = P('encounter_validate', { variants: 'mixed' });
    const js = v.data.diagnostics.find((d: any) => d.code === 'json_syntax');
    assert.equal(js.source.file, 'inputs/mixed.json');
    assert.equal(js.source.line, 3);
    P('encounter_write', { path: 'inputs/mixed.json', content: '{"not":"array"}' });
    assert.equal(P('encounter_validate', { variants: 'mixed' }).data.diagnostics[0].code, 'wrong_type');
    P('encounter_write', { path: 'inputs/mixed.json', content: good });
    // 覆盖路径、档案挂错角色、studio-ai
    P('encounter_write', { path: 'tickstage.project.json', ops: [
      { op: 'set', pointer: '/preview/encounterVariants/oops', value: { set: { 'abilities[id=nope].cooldownTicks': 3 } } },
      { op: 'set', pointer: '/preview/policies/typo', value: { kind: 'utility', profiles: { wardn: 'profiles/warden.json' } } },
    ] });
    v = P('encounter_validate', { variants: 'oops', policies: ['typo'] });
    const bo = v.data.diagnostics.find((d: any) => d.code === 'bad_override');
    assert.equal(bo.source.file, 'tickstage.project.json');
    assert.equal(bo.source.pointer, '/preview/encounterVariants/oops/set/abilities[id=nope].cooldownTicks');
    const ua = v.data.diagnostics.find((d: any) => d.code === 'unknown_actor');
    assert.match(ua.hint, /warden/);
    assert.equal(ua.source.pointer, '/preview/policies/typo/profiles/wardn');
    P('encounter_write', { path: 'tickstage.project.json', ops: [{ op: 'remove', pointer: '/preview/encounterVariants/oops' }] });
    const sim = P('encounter_simulate', { policy: 'typo' });
    assert.equal(sim.data.status, 'invalid');
    assert.equal(sim.data.diagnostics[0].code, 'unknown_actor');
    // 档案内容错误：combat-ai validate 的结果定位到档案文件
    P('encounter_write', { path: 'profiles/binder.json', ops: [{ op: 'set', pointer: '/bogus', value: 1 }] });
    v = P('encounter_validate', { policies: 'utility' });
    const pi = v.data.diagnostics.find((d: any) => d.code === 'profile_invalid');
    assert.equal(pi.source.file, 'profiles/binder.json');
    assert.equal(v.data.policies.utility, 'invalid', '档案内容错误使用它的策略无效');
    assert.equal(v.data.status, 'invalid');
    const ps = P('encounter_simulate', { policy: 'utility' });
    assert.equal(ps.data.status, 'invalid');
    assert.equal(ps.data.diagnostics.find((d: any) => d.code === 'profile_invalid').source.file, 'profiles/binder.json');
    // 原型链键一律拒绝，进程内的 Object.prototype 不受影响
    for (const pointer of ['/__proto__/polluted', '/actors/0/constructor/prototype/polluted']) {
      const w = P('encounter_write', { path: 'combat/skills/core.json', ops: [{ op: 'set', pointer, value: 1 }] });
      assert.notEqual(w.exitCode, 0, pointer);
    }
    P('encounter_write', { path: 'tickstage.project.json', ops: [{ op: 'set', pointer: '/preview/encounterVariants/proto', value: { set: { '__proto__.polluted': 1, 'constructor.prototype.polluted': 1 } } }] });
    const pv = P('encounter_validate', { variants: 'proto' });
    assert.ok(pv.data.diagnostics.filter((d: any) => d.code === 'bad_override').length >= 1, JSON.stringify(pv.data.diagnostics).slice(0, 400));
    assert.equal(({} as any).polluted, undefined);
    // 产物目录不走 encounter_read
    assert.equal(P('encounter_read', { path: 'out/encounter/runs' }).data.errors[0].code, 'path_reserved');
    // 引用与写入边界
    assert.equal(P('encounter_query', { run: 'nope@0000000000' }).data.errors[0].code, 'unknown_run');
    assert.equal(P('encounter_sweep', { seeds: '9..1' }).data.errors[0].code, 'bad_seeds');
    assert.equal(P('encounter_simulate', { variant: 'zzz' }).data.errors[0].code, 'unknown_variant');
    assert.equal(P('encounter_write', { path: 'out/encounter/x.json', content: '{}' }).data.errors[0].code, 'path_reserved');
    assert.equal(P('encounter_write', { path: '../escape.json', content: '{}' }).data.errors[0].code, 'path_outside_project');
    assert.equal(P('encounter_write', { path: 'run.sh', content: '' }).data.errors[0].code, 'write_denied');
    const before = readFileSync(path.join(ws, 'bad/combat/encounters/prism-choir.json'), 'utf8');
    assert.equal(P('encounter_write', { path: 'combat/encounters/prism-choir.json', ops: [{ op: 'set', pointer: '/arena/radius', value: 9 }, { op: 'remove', pointer: '/nope/x' }] }).data.errors[0].code, 'patch_failed');
    assert.equal(readFileSync(path.join(ws, 'bad/combat/encounters/prism-choir.json'), 'utf8'), before, '任一 op 失败文件不变');
    assert.equal(tool(ws, 'encounter_create', { dir: 'bad' }).data.errors[0].code, 'dir_not_empty');
    assert.equal(tool(ws, 'encounter_create', { dir: '/' }).data.errors[0].code, 'outside_workspace');
    assert.equal(tool(ws, 'encounter_simulate', { project: 'bad', bogus: 1 }).data.errors[0].code, 'invalid_argument');
  });
});

describe('模拟、批测、查询、diff、导演（真实后端）', () => {
  let P: ReturnType<typeof T>;
  let builtinRun: string;
  let utilityRun: string;
  before(() => {
    if (canBridge) P = create('main');
  });

  test('单局：builtin 与 utility；同输入重跑命中缓存；结果只含回放索引', { skip: skipBridge }, () => {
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

    const u = P('encounter_simulate', { policy: 'utility', seed: 11 });
    assert.equal(u.exitCode, 0, JSON.stringify(u.data));
    assert.equal(u.data.policyKind, 'utility');
    assert.ok(u.data.versions.bridgeJar);
    assert.ok(u.data.replay.decisions.count > 100);
    assert.ok(u.data.reproduce.argv.includes('studio.combat.ai.bridge.BridgeMain'));
    utilityRun = u.data.runId;
    // 外部策略的回放符合 core 的 studio.replay（core validate 按 format 识别回放）
    const rv = spawnSync(ctc.java.path, ['-jar', combatPaths().coreJar, 'validate', path.join(ws, 'main', u.data.replay.file)], { encoding: 'utf8' });
    assert.equal(JSON.parse(rv.stdout).ok, true, rv.stdout.slice(0, 500));
    // 同种子同档案命中缓存（与直接调用 BridgeMain 的 digest 对照见 docs/agent.md §12.8 验收）
    assert.equal(P('encounter_simulate', { policy: 'utility', seed: 11 }).data.cache, 'hit');
  });

  test('混合输入 × 两种策略：外部输入与策略共存，非法输入被 core 拒绝', { skip: skipBridge }, () => {
    for (const policy of ['builtin', 'utility']) {
      const r = P('encounter_simulate', { variant: 'mixed', policy, seed: 7 });
      assert.equal(r.exitCode, 0, JSON.stringify(r.data));
      const q = P('encounter_query', { run: r.data.runId, types: ['reject', 'control', 'phase'] });
      const kinds = q.data.items.map((e: any) => `${e.tick}:${e.type}:${e.code ?? e.control ?? e.cause}`);
      assert.ok(kinds.includes('0:control:mixed'), `${policy} ${kinds}`);
      assert.ok(kinds.includes('300:phase:director'), `${policy} ${kinds}`);
      assert.ok(kinds.includes('301:reject:not_controllable'), `${policy} ${kinds}`);
      const pre = P('encounter_query', { run: r.data.runId, actor: 'starcaller', reason: 'preempted' });
      assert.ok(pre.data.returned >= 1, `${policy}：玩家输入抢占策略`);
    }
  });

  test('批测：builtin 并行轻量、失败种子按需取回并核对 digest；utility 逐局串行且共享单局缓存', { skip: skipBridge }, () => {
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
    const u = P('encounter_sweep', { policy: 'utility', seeds: '10,11', expect: 'party' });
    assert.equal(u.exitCode, 0, JSON.stringify(u.data));
    assert.equal(u.data.runs, 2);
    const s11 = JSON.parse(readFileSync(path.join(ws, 'main', u.data.perSeedFile), 'utf8')).result.perSeed.find((x: any) => x.seed === 11);
    assert.equal(s11.cache, 'hit', '与单局共享缓存');
    assert.equal(s11.runId, utilityRun);
    const list = P('encounter_replay');
    assert.ok(list.data.runs.some((x: any) => x.runId === utilityRun));
    assert.ok(list.data.sweeps.length >= 2);
  });

  test('diff：只改 warnTicks，首次分歧定位到 tick、主体与 telegraph 的 duration', { skip: skipBridge }, () => {
    for (const policy of ['builtin', 'utility']) {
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
    }
    const same = P('encounter_diff', { a: { run: builtinRun }, b: { run: builtinRun } });
    assert.equal(same.data.identical, true);
    assert.equal(same.data.firstDivergence, null);
  });

  test('查询：按角色/时间/类型/原因，分页一致，决策 explain，帧抽样', { skip: skipBridge }, () => {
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
    const dq = P('encounter_query', { run: utilityRun, source: 'decisions', actor: 'warden', reason: 'cooldown', from: 300, to: 600, limit: 3, explain: true });
    assert.equal(dq.data.returned, 3);
    assert.ok(dq.data.items.every((x: any) => x.actor === 'warden' && x.rejected.some((r: any) => r.reason === 'cooldown')));
    assert.match(dq.data.explain.text, /warden/);
    const nod = P('encounter_query', { run: builtinRun, source: 'decisions' });
    assert.equal(nod.data.status, 'unavailable');
    const ua = P('encounter_query', { run: builtinRun, actor: 'wardn' });
    assert.equal(ua.data.errors[0].code, 'unknown_actor');
    assert.match(ua.data.errors[0].message, /warden/);
    const big = P('encounter_query', { run: utilityRun, source: 'decisions', full: true, limit: 200 });
    assert.ok(big.data.truncated && JSON.stringify(big.data.items, null, 2).length <= 24 * 1024, '字节上限');
    assert.ok(big.data.returned >= 1 && big.data.nextOffset === big.data.returned);
  });

  test('导演：同一回放 validate/plan；只改镜头不重算战斗；改档案或规则必然重算', { skip: skipDirector }, () => {
    const p1 = P('encounter_direct', { run: utilityRun });
    assert.equal(p1.exitCode, 0, JSON.stringify(p1.data));
    assert.equal(p1.data.cache, 'miss');
    assert.equal(p1.data.simulation.recomputed, false);
    assert.ok(p1.data.summary.shots > 0 && p1.data.summary.frames > 0);
    assert.equal(P('encounter_direct', { run: utilityRun }).data.cache, 'hit');
    const dv = P('encounter_direct', { run: builtinRun, mode: 'validate' });
    assert.equal(dv.exitCode, 0, JSON.stringify(dv.data));
    assert.ok(dv.data.summary.frames > 0 && dv.data.summary.instances > 0);
    // 新增一个镜头文件：只动导演配置
    const overview = { format: 'studio.director.shot', version: 1, id: 'overview', output: { width: 640, height: 360, fps: 24 }, camera: { mode: 'overview' }, particles: false, hud: false };
    assert.equal(P('encounter_write', { path: 'director/shots/overview.json', content: JSON.stringify(overview, null, 2) }).data.status, 'written');
    P('encounter_write', { path: 'tickstage.project.json', ops: [{ op: 'set', pointer: '/preview/director/shots/overview', value: 'director/shots/overview.json' }] });
    const again = P('encounter_simulate', { policy: 'utility', seed: 11 });
    assert.equal(again.data.cache, 'hit', '改镜头不影响战斗缓存');
    assert.equal(again.data.runId, utilityRun);
    assert.ok(again.data.versions.revisionNow > again.data.versions.revision);
    assert.equal(P('encounter_simulate', { seed: 7 }).data.cache, 'hit');
    const p2 = P('encounter_direct', { run: utilityRun, shot: 'overview' });
    assert.equal(p2.data.cache, 'miss');
    assert.equal(p2.data.simulation.replaySha256, p1.data.simulation.replaySha256);
    assert.notDeepEqual(p2.data.summary.shotKinds, p1.data.summary.shotKinds);
    // 改决策档案：utility 必须重算，builtin 不受影响
    P('encounter_write', { path: 'profiles/warden.json', ops: [{ op: 'set', pointer: '/options/@taunt/weight', value: 0.1 }] });
    const u2 = P('encounter_simulate', { policy: 'utility', seed: 11 });
    assert.equal(u2.data.cache, 'miss');
    assert.notEqual(u2.data.runId, utilityRun);
    assert.equal(P('encounter_simulate', { seed: 7 }).data.cache, 'hit');
    // 改规则：两种策略都必须重算
    P('encounter_write', { path: 'combat/mobs/core.json', ops: [{ op: 'set', pointer: '/@prism_colossus/hp', value: 6800 }] });
    assert.equal(P('encounter_simulate', { seed: 7 }).data.cache, 'miss');
    assert.equal(P('encounter_simulate', { policy: 'utility', seed: 11 }).data.cache, 'miss');
  });

  // studio-ai 已接入；这里只验省略 config 的旧占位写法，它不论后端是否可用都报 policy_unavailable
  test('未支持能力：studio-ai 旧占位写法（无 config）、外部策略的检查点参数、超量外部批测；导演出片已接线（只计划不调 GPU）', { skip: skipBridge }, () => {
    const Q = create('unsup');
    Q('encounter_write', { path: 'tickstage.project.json', ops: [{ op: 'set', pointer: '/preview/policies/sai', value: { kind: 'studio-ai' } }] });
    const s = Q('encounter_simulate', { policy: 'sai' });
    assert.equal(s.exitCode, 3);
    assert.equal(s.data.status, 'unavailable');
    assert.equal(s.data.diagnostics[0].code, 'policy_unavailable');
    assert.ok(s.data.diagnostics[0].detail.adapterPoint);
    assert.equal(Q('encounter_sweep', { policy: 'sai' }).data.status, 'unavailable');
    const ck = Q('encounter_simulate', { policy: 'utility', checkpointEvery: 50 });
    assert.equal(ck.data.status, 'unavailable');
    assert.equal(ck.data.errors[0].code, 'unsupported');
    assert.equal(Q('encounter_sweep', { policy: 'utility', seeds: '1..40' }).data.errors[0].code, 'unsupported');
    const r = Q('encounter_simulate', { seed: 3 });
    // 以前 render/still 报 unavailable；现在接到 director 的 render/still。这里只验 dryRun（不调 GPU），真出片见 combat-direct.test.ts
    for (const mode of ['render', 'still']) {
      const d = Q('encounter_direct', { run: r.data.runId, mode, dryRun: true, ...(mode === 'still' ? { tick: 100 } : {}) });
      if (!canDirector) {
        assert.equal(d.data.status, 'unavailable', mode);
        continue;
      }
      assert.equal(d.exitCode, 0, JSON.stringify(d.data));
      assert.equal(d.data.status, 'planned', mode);
      assert.equal(d.data.deps.ok, true);
      assert.equal(d.data.simulation.recomputed, false);
    }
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

describe('stdio MCP', () => {
  test('官方 SDK 客户端：工具表与注册表相同，建项目 → 校验 → 单局 → 查询', { skip: skipCore }, async (t) => {
    const dir = tmpWorkspace('enc-mcp-');
    const { client } = await openMcp(t, { root: dir, cwd: path.dirname(AGENT), name: 'combat-test' });
    const listed = await client.listTools();
    assert.deepEqual(listed.tools.map((t) => t.name), TOOLS.map((t) => t.name));
    assert.deepEqual(listed.tools.slice(0, 15).map((t) => t.name), OLD_15);
    const call = async (name: string, args: Record<string, unknown>) => (await client.callTool({ name, arguments: args })) as any;
    assert.equal((await call('encounter_create', { dir: 'p', example: 'bramble-gate' })).isError, false);
    const v = await call('encounter_validate', { project: 'p', variants: '*' });
    assert.equal(v.structuredContent.status, 'valid', JSON.stringify(v.structuredContent));
    const s = await call('encounter_simulate', { project: 'p' });
    assert.equal(s.isError, false, JSON.stringify(s.structuredContent));
    const q = await call('encounter_query', { project: 'p', run: s.structuredContent.runId, types: ['spawn', 'reject'] });
    assert.ok(q.structuredContent.returned >= 1);
    const bad = await call('encounter_simulate', { project: '../x' });
    assert.equal(bad.isError, true);
  });
});
