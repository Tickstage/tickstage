// 非正式合成数据。此测试只覆盖创作证据和副本，绝不运行实机检查或写验收报告。
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, readdirSync, readFileSync, renameSync, rmSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import { test } from 'node:test';
import { encodePng } from '../../agent/src/png.ts';
import { buildModel } from '../../agent/src/author-model.ts';
import { sha256 } from '../../agent/src/util.ts';
import { creation } from '../../agent/test/aurora.ts';
import { checkContent, geometry, sampleIndex, verifyCombat } from '../checks/A8-content.mjs';
import { callTool, toolEnv } from '../../agent/src/tools.ts';
import { proveBasicAttack } from '../checks/A8-basic.mjs';
import { prepare } from '../checks/A8-author.mjs';
import { digest, json, repo } from '../checks/A8-io.mjs';

function fixture() {
  const models = ['unit', 'marker'].map((id, i) => ({
    id, effectOnly: !!i, bones: [{ name: 'test', origin: [0, 0, 0],
      cubes: [{ from: [0, 0, 0], to: [4, 8 + i, 10], color: '#777777' }] }],
    actions: i ? {} : { idle: 'a', cast: 'b', dead: 'c' },
    animations: ['a', 'b', 'c'].map((name, n) => ({ name, durationTicks: 20,
      frames: [0, 20].map(tick => ({ tick, bone: 'test', channel: 'rotation', value: [0, tick + n, 0] })) })),
  }));
  const damage = { type: 'damage', amount: 1 };
  const circle = { type: 'area', shape: 'circle', radius: 4, effects: [damage] };
  const area = { type: 'area', shape: 'rect', width: 2, length: 7, warnTicks: 3, effects: [damage] };
  const skill = (id, effect, props) => ({ id, target: 'enemy', cooldownTicks: 72, range: 7,
    windupTicks: 2, effects: [effect], ...props });
  const skills = [
    skill('a', damage, { fx: { release: 'f' } }), skill('b', area, { fx: { cast: 'p' } }),
    skill('c', { type: 'shield', amount: 1, durationTicks: 5 }, { target: 'self' }),
    skill('d', { type: 'repeat', everyTicks: 5, count: 2, effects: [circle] }),
    skill('e', { ...damage, amount: 6 }, { cooldownTicks: 15 }),
  ];
  const first = ['a', 'b', 'c'], second = ['d', ...first];
  const brain = ids => ({ rules: ids.map(ability => ({ ability, target: ability === 'c' ? 'self' : 'focus' })) });
  return {
    models, fx: {
      f: { kind: 'model', bbmodel: 'models/marker.bbmodel', play: [{ animation: 'a' }], durationTicks: 20 },
      p: { kind: 'vanilla', particles: [{ particle: 'minecraft:flame', count: 2 }] },
    },
    combat: {
      skills, mobs: [{ id: 'unit', role: 'boss', model: 'unit', defaultTeam: 'red', hp: 60, drops: 'test',
        vanillaBase: { entityType: 'minecraft:zombie' }, abilities: first, brain: brain(second),
        phases: [{ id: 'one' }, { id: 'two', hpBelow: 0.5, abilities: second }] }],
      drops: [{ id: 'test', attribution: 'killer', entries: [{ mode: 'chance', chance: 1,
        item: { material: 'minecraft:stone', amount: 1 } }] }],
      encounters: [{ id: 'test', seed: 7, maxTicks: 800, arena: { shape: 'circle', center: [0, 64, 0], radius: 12 },
        live: { damageMode: 'core', allowVanillaWeaponDamage: true }, actors: [
          { kind: 'player_slot', id: 'tester', team: 'blue', role: 'scout', hp: 100, pos: [0, 64, -2],
            abilities: ['e'], primaryAbility: 'e', brain: brain(['e']) },
          { kind: 'mob', id: 'unit', mobRef: 'unit', pos: [0, 64, 1] },
        ] }],
    },
  };
}

test('非正式 CLI --trace 合成夹具，重放、复测、源文件清单和篡改拒绝', { skip: !process.env.A8_NATIVE }, t => {
  const out = path.join(repo, 'out');
  mkdirSync(out, { recursive: true });
  const temp = mkdtempSync(path.join(out, 'a8-test-'));
  t.after(() => rmSync(temp, { recursive: true, force: true }));
  const ws = path.join(temp, 'new');
  mkdirSync(ws);
  const project = 'fixture', source = path.join(ws, project);
  const call = (name, args = {}) => {
    const r = spawnSync(process.execPath, ['agent/src/cli.ts', '--root', ws, '--trace', name, '--json',
      JSON.stringify(name === 'project_create' ? args : { project, ...args })], { cwd: repo, encoding: 'utf8' });
    assert.equal(r.status, 0, (r.stderr + r.stdout).slice(0, 1500));
    return JSON.parse(r.stdout);
  };
  call('project_create', { dir: project, id: project });
  call('project_apply', fixture());
  const base = call('project_balance', { seeds: [7, 9] });
  const [view] = call('encounter_direct', { mode: 'still', run: base.runs[0].runId, tick: 10 }).takes;
  call('project_apply', { edits: [{ path: 'combat/mobs/unit.json', ops: [{ op: 'set', pointer: '/hp', value: 80 }] }],
    note: '自测延长时长以观察重复技能' });
  call('project_validate');
  const final = call('project_balance', { against: base.id });
  const hash = digest(ws, 'tickstage.calls.jsonl');
  const run = (approved = hash) => prepare(mkdtempSync(path.join(temp, 'work-')), ws, approved);
  assert.throws(() => run('0'.repeat(64)), /复核/);
  const log = path.join(ws, 'tickstage.calls.jsonl');
  const original = readFileSync(log, 'utf8');
  const forged = original.trim().split('\n').map(line => JSON.parse(line));
  forged[1].args.models[0].bones[0].cubes[0].color = '#111111';
  writeFileSync(log, forged.map(c => JSON.stringify(c)).join('\n') + '\n');
  assert.throws(() => run(digest(ws, 'tickstage.calls.jsonl')), /重放/);
  writeFileSync(log, original);
  writeFileSync(path.join(source, 'private.json'), 'ignored');
  const input = run();
  assert.equal(input.balance.after, final.id);
  assert.equal(input.balance.trigger.fx, 'f');
  assert.equal(input.balance.attack.mode, 'balance');
  assert.equal(input.balance.attack.ability, 'e');
  assert.equal(json(repo, input.balance.attack.replay).summary.winner, 'blue');
  assert.equal(input.balance.double.ticks[1] - input.balance.double.ticks[0], 5);
  const dir = path.dirname(path.join(source, view.image));
  const picture = path.join(dir, 'still.png'), result = path.join(dir, 'result.json');
  const bytes = readFileSync(picture), meta = json(dir, 'result.json');
  for (const data of [Buffer.concat([bytes.subarray(0, 16), Buffer.alloc(24)]),
    encodePng({ width: view.width, height: view.height, rgba: new Uint8Array(view.width * view.height * 4).fill(255) })]) {
    writeFileSync(picture, data);
    const still = { file: 'still.png', bytes: data.length, sha256: sha256(data) };
    writeFileSync(result, JSON.stringify({ ...meta, artifacts: { still } }));
    assert.throws(run, /PNG/);
  }
  writeFileSync(picture, bytes);
  for (const change of [{ visibility: undefined }, { key: '0'.repeat(64) }]) {
    writeFileSync(result, JSON.stringify({ ...meta, ...change }));
    assert.throws(run, /缓存键或可见性/);
  }
  writeFileSync(result, JSON.stringify(meta));
  const other = path.join(path.dirname(dir), 'still.wrong@0000000000');
  renameSync(dir, other);
  assert.throws(run, /ENOENT/);
  renameSync(other, dir);
  // 只运行 A3/A4 的离线派生函数，核对跨语言的 case 契约。
  const derived = spawnSync('python3', ['-B', '-c', [
    'import json, sys',
    'from pathlib import Path',
    'from live_project import make_project',
    'print(json.dumps(make_project(Path(sys.argv[1]), Path(sys.argv[2]), False)))',
  ].join('\n'), input.project, path.join(temp, 'controlled')], { cwd: path.join(repo, 'acceptance/lib'), encoding: 'utf8' });
  assert.equal(derived.status, 0, derived.stderr);
  const live = JSON.parse(derived.stdout);
  for (const k of ['project', 'mob', 'skill', 'model', 'modelHash', 'fxModel', 'fxHash', 'stage', 'ref', 'play', 'drop']) {
    assert.deepEqual(live[k], input.content[k], k);
  }
  assert.deepEqual(readdirSync(input.project).sort(), ['combat', 'director', 'models', 'tickstage.project.json']);
  const changed = path.join(input.project, 'extra.json');
  writeFileSync(changed, '{}');
  assert.throws(input.unchanged, /混入/);
  rmSync(changed);
  const marker = readFileSync(path.join(source, 'models/marker.bbmodel'));
  writeFileSync(path.join(source, 'models/marker.bbmodel'), '{}');
  assert.throws(input.unchanged, /变化/);
  assert.throws(run, /重放产物/);
  const report = path.join('out/balance', final.id + '.json');
  const fake = json(source, report);
  fake.report.rows[0].digest = '0000000000000000';
  writeFileSync(path.join(source, report), JSON.stringify(fake));
  assert.throws(run, /分析报告/);
  // 恢复原件，依次通过公开工具生成可通过校验但无法证明目标效果的反例。
  writeFileSync(path.join(source, 'models/marker.bbmodel'), marker);
  const simulate = skills => {
    call('project_apply', { combat: { skills } });
    const test = call('project_balance', { seeds: [7, 9] });
    return test.runs.map(({ runId }) => ({ runId, ...json(source, 'out/encounter/runs/' + runId + '/replay.json') }));
  };
  for (const [change, expected] of [
    [s => { s[1].effects[0].affects = 'allies'; }, /潮线/],
    [s => { s[2].effects = [{ type: 'area', at: 'caster', shape: 'circle', radius: 16,
      affects: 'enemies', effects: s[2].effects }]; }, /护盾/],
    [s => { s[3].effects[0].everyTicks = 900; }, /范围冲击/],
  ]) {
    const { skills } = fixture().combat;
    change(skills);
    const runs = simulate(skills);
    assert.throws(() => verifyCombat(input.content, runs), expected);
  }

  const overlap = fixture().combat.skills;
  overlap[3].cooldownTicks = 14;
  overlap[3].effects[0].everyTicks = 31;
  const runs = simulate(overlap);
  const impacts = [{ shape: 'circle', offset: 0 }, { shape: 'circle', offset: 31 }];
  const pair = verifyCombat({ ...input.content, impacts }, runs).double;
  assert.equal(pair.ticks[1] - pair.ticks[0], 31);
  assert.ok(runs.find(r => r.runId === pair.runId).events.some(e => e.type === 'release' && e.ability === 'd'
    && e.tick > pair.release && e.tick < pair.ticks[1]), '必须确有中途重施法');

  const mixed = fixture().combat.skills, wave = mixed[1].effects[0];
  Object.assign(wave, { at: 'caster', width: 0.1, length: 0.2 });
  mixed[1].effects.push({ ...wave, at: 'target', width: 7, length: 2 });
  const misses = simulate(mixed);
  const areas = misses.flatMap(r => r.events.filter(e => e.type === 'area' && e.ability === 'b'));
  assert.ok(areas.some(e => e.length === 0.2) && areas.filter(e => e.length === 0.2).every(e => !e.hits.length));
  assert.ok(areas.some(e => e.length === 2 && e.hits.includes('tester')));
  const waves = [{ width: 0.1, length: 0.2, warn: wave.warnTicks }];
  assert.throws(() => verifyCombat({ ...input.content, waves }, misses), /潮线/);
});

test('非正式结构夹具拒绝样例换皮、模型复用、无效动作、错绑、假阶段、假掉落和技能缺失', () => {
  const samples = sampleIndex(callTool('project_schema', { topic: 'guide' }, toolEnv(repo)).data.apply);
  const inspect = mutate => {
    const f = fixture();
    f.manifest = { id: 'unit', fx: f.fx, preview: { policies: { builtin: { kind: 'builtin' } } },
      models: { unit: { bbmodel: 'models/unit.bbmodel', actions: f.models[0].actions } } };
    if (mutate) mutate(f);
    const models = new Map(f.models.map(m => ['models/' + m.id + '.bbmodel', m]));
    f.inputHashes = Object.fromEntries([...models].map(([file, m]) =>
      [file, sha256(JSON.stringify(buildModel(m), null, 2) + '\n')]));
    return checkContent(f, models, samples);
  };
  assert.equal(inspect().skill, 'a');
  assert.equal(inspect(f => { delete f.combat.encounters[0].actors[0].primaryAbility; }).primary, null);
  assert.equal(inspect(f => { f.combat.encounters[0].live.vanillaDamageScale = 0; }).primary, 'e');
  const copy = structuredClone(creation.models[0]);
  copy.id = 'unit';
  for (const bone of copy.bones) for (const cube of bone.cubes.reverse()) {
    cube.color = '#abcdef';
    for (const key of ['from', 'to']) cube[key] = cube[key].map(n => n * 2 + 3);
  }
  assert.deepEqual(geometry(buildModel(copy)), geometry(buildModel(creation.models[0])));
  assert.throws(() => inspect(f => { f.models[0] = copy; }), /样例/);
  for (const mutate of [
    f => { f.manifest.preview.policies.builtin.kind = 'utility'; },
    f => { delete f.combat.encounters[0].actors[0].primaryAbility; f.combat.encounters[0].live.vanillaDamageScale = 0; },
    f => { f.combat.skills[4].effects[0].amount = 0; },
    f => { f.combat.skills[3].effects[0].everyTicks = 900; },
    f => { f.combat.skills[1].effects[0].affects = 'allies'; },
    f => { f.models[1].bones = f.models[0].bones; },
    f => { f.models[1].animations[0].frames[1].value = [0, 0, 0]; },
    f => { f.manifest.models.unit.actions.dead = 'missing'; },
    f => { f.fx.f.bbmodel = 'models/unit.bbmodel'; },
    f => { f.fx.f.play[0].animation = 'absent'; },
    f => { f.combat.skills[0].fx = { release: { ref: 'f', at: 'target' } }; },
    f => { f.combat.encounters[0].actors[1].mobRef = 'wrong'; },
    f => { f.combat.mobs[0].phases[1].hpBelow = 0.1; },
    f => { f.combat.mobs[0].phases[1].abilities = ['c']; },
    f => { f.combat.drops[0].entries[0].chance = 0.9; },
    f => { f.combat.drops[0].delivery = 'ground'; },
    f => { f.combat.skills[3].effects[0].everyTicks = 0; },
    f => { f.combat.skills[2].effects[0].amount = 0; },
    f => { f.combat.skills[1].fx = {}; },
    f => { f.combat.skills.push({ ...creation.combat.skills[0], id: 'renamed' }); },
  ]) assert.throws(() => inspect(mutate), String(mutate));
});

test('同一目标多次 hit、多个目标、错时、跨释放和跨种子均不能充当两次冲击', () => {
  const content = { actor: 'unit', player: 'tester', primary: 'attack', phase: 'low',
    waves: [{ width: 2, length: 7, warn: 1 }],
    required: ['line', 'bell', 'shield', 'double'], impacts: [{ shape: 'circle', offset: 0 }, { shape: 'circle', offset: 5 }],
    stage: 'release', ref: 'fx' };
  const event = (tick, ability, type, extra) => ({ tick, actor: 'unit', ability, type, ...extra });
  const hit = (tick, ability) => event(tick, ability, 'hit', { target: 'tester', amount: 1 });
  const area = (tick, id) => event(tick, 'double', 'area', { id, shape: 'circle', hits: ['tester'] });
  const common = [
    event(0, 'attack', 'hit', { actor: 'tester', target: 'unit', amount: 1 }),
    event(0, 'line', 'release'), event(0, 'line', 'telegraph', { id: 1, shape: 'rect', width: 2, length: 7, duration: 1 }),
    event(1, 'line', 'area', { id: 1, shape: 'rect', width: 2, length: 7, telegraphed: true, hits: ['tester'] }), hit(1, 'line'),
    event(2, 'bell', 'release', { fx: 'fx' }), hit(2, 'bell'),
    event(3, 'shield', 'release'), event(3, 'shield', 'shield', { op: 'gain', amount: 1, duration: 3, total: 1, target: 'unit' }),
    event(4, null, 'phase', { phase: 'low', cause: 'hp' }), event(5, 'double', 'release'),
  ];
  const first = [area(5, 2), hit(5, 'double')], second = [area(10, 3), hit(10, 'double')];
  const run = (...events) => ({ runId: 'test', events: [...common, ...events], durationTicks: 20 });
  assert.deepEqual(verifyCombat(content, [run(...first, ...second)]).double.ticks, [5, 10]);
  const overlap = { ...content, impacts: [{ shape: 'circle', offset: 0 }, { shape: 'circle', offset: 31 }] };
  const sequence = { runId: 'overlap', durationTicks: 170, events: [...common.slice(0, -1),
    event(124, 'double', 'release'), area(124, 2), hit(124, 'double'),
    event(140, 'double', 'release'), area(140, 3), hit(140, 'double'),
    area(155, 4), hit(155, 'double')] };
  const proof = verifyCombat(overlap, [sequence]).double;
  assert.equal(proof.release, 124);
  assert.deepEqual(proof.ticks, [124, 155]);
  assert.deepEqual(proof.areas, [2, 4]);
  const missed = run(...first, ...second);
  missed.events.splice(3, 1, { ...common[3], hits: [] },
    event(1, 'line', 'area', { id: 9, shape: 'rect', width: 7, length: 2, hits: ['tester'] }));
  assert.throws(() => verifyCombat(content, [missed]), /潮线/);
  for (const change of [{ id: 99 }, { duration: 2 }, { width: 3 }]) {
    const wrong = run(...first, ...second);
    wrong.events[2] = { ...wrong.events[2], ...change };
    assert.throws(() => verifyCombat(content, [wrong]), /潮线/);
  }
  for (const runs of [
    [run(...first, hit(5, 'double'))],
    [run(...first, { ...hit(5, 'double'), target: 'other' })],
    [run(...first, area(10, 2), hit(10, 'double'))],
    [run(...first, area(11, 3), hit(11, 'double'))],
    [run(...first, event(10, 'double', 'release'), ...second)],
    [run(...first), run(...second)],
  ]) assert.throws(() => verifyCombat(content, runs), /范围冲击/);
});

test('原工程普攻独立实证拒绝弱主攻击借其他技能获胜和原版伤害上限不足', { skip: !process.env.A8_NATIVE }, t => {
  const out = path.join(repo, 'out');
  mkdirSync(out, { recursive: true });
  const root = mkdtempSync(path.join(out, 'a8-basic-'));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const env = toolEnv(root, [root]);
  function duel(name, primary, amount, cap) {
    const f = fixture();
    f.combat.mobs[0].hp = 80;
    const enc = f.combat.encounters[0], player = enc.actors[0];
    enc.live.maxVanillaHitDamage = cap;
    if (!primary) delete player.primaryAbility;
    else {
      const skill = f.combat.skills[4];
      f.combat.skills.push({ ...structuredClone(skill), id: 'other' });
      skill.effects[0].amount = amount;
      if (amount === 1) skill.cooldownTicks = 900;
      player.abilities.push('other');
      player.brain.rules.push({ ability: 'other', target: 'focus' });
    }
    const created = callTool('project_create', { dir: name, id: name, ...f }, env);
    assert.equal(created.exitCode, 0, JSON.stringify(created.data.diagnostics));
    const project = path.join(root, name);
    const result = callTool('project_balance', { project: name, seeds: [7, 9] }, env);
    assert.equal(result.exitCode, 0);
    const final = json(project, result.data.file).report;
    const runs = final.rows.map(({ runId }) => ({ runId, ...json(project, 'out/encounter/runs/' + runId + '/replay.json') }));
    assert.ok(runs.every(r => r.summary.winner === 'blue'));
    if (primary) {
      assert.ok(runs.every(r => ['e', 'other'].every(k =>
        r.events.some(e => e.type === 'hit' && e.ability === k && e.actor === player.id && e.amount > 0))));
    }
    const content = { encounter: enc.id, actor: 'unit', player: player.id, primary: player.primaryAbility,
      live: enc.live, team: player.team };
    const temp = mkdtempSync(path.join(root, 'independent-'));
    return () => proveBasicAttack({ project, temp, work: temp, content, final, runs });
  }
  assert.throws(duel('weak', true, 1, 80), /只靠普通攻击/);
  assert.throws(duel('capped', false, 6, 0.05), /只靠普通攻击/);
  assert.equal(duel('mapped', true, 6, 80)().mode, 'independent');
  assert.equal(duel('vanilla', false, 6, 80)().ability, 'external_attack');
});
