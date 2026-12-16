// 非正式合成数据。此测试只覆盖创作证据和副本，绝不运行实机检查或写验收报告。
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { readFileSync, mkdirSync, mkdtempSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import { test } from 'node:test';
import { buildModel } from '../../agent/src/author-model.ts';
import { sha256 } from '../../agent/src/util.ts';
import { creation } from '../../agent/test/aurora.ts';
import { checkContent, geometry, sampleIndex } from '../checks/A8-content.mjs';
import { callTool, toolEnv } from '../../agent/src/tools.ts';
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
  call('encounter_direct', { mode: 'still', run: base.runs[0].runId, tick: 10 });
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
  writeFileSync(path.join(source, 'models/marker.bbmodel'), '{}');
  assert.throws(input.unchanged, /变化/);
  assert.throws(run, /重放产物/);
  const report = path.join('out/balance', final.id + '.json');
  const fake = json(source, report);
  fake.report.rows[0].digest = '0000000000000000';
  writeFileSync(path.join(source, report), JSON.stringify(fake));
  assert.throws(run, /分析报告/);
});

test('非正式结构夹具拒绝样例换皮、模型复用、无效动作、错绑、假阶段、假掉落和技能缺失', () => {
  const samples = sampleIndex(callTool('project_schema', { topic: 'guide' }, toolEnv(repo)).data.apply);
  const inspect = mutate => {
    const f = fixture();
    f.manifest = { id: 'unit', fx: f.fx, preview: {},
      models: { unit: { bbmodel: 'models/unit.bbmodel', actions: f.models[0].actions } } };
    if (mutate) mutate(f);
    const models = new Map(f.models.map(m => ['models/' + m.id + '.bbmodel', m]));
    f.inputHashes = Object.fromEntries([...models].map(([file, m]) =>
      [file, sha256(JSON.stringify(buildModel(m), null, 2) + '\n')]));
    return checkContent(f, models, samples);
  };
  assert.equal(inspect().skill, 'a');
  const copy = structuredClone(creation.models[0]);
  copy.id = 'unit';
  for (const bone of copy.bones) for (const cube of bone.cubes.reverse()) {
    cube.color = '#abcdef';
    for (const key of ['from', 'to']) cube[key] = cube[key].map(n => n * 2 + 3);
  }
  assert.deepEqual(geometry(buildModel(copy)), geometry(buildModel(creation.models[0])));
  assert.throws(() => inspect(f => { f.models[0] = copy; }), /样例/);
  for (const mutate of [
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
