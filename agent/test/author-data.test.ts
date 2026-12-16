import assert from 'node:assert/strict';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import { test, type TestContext } from 'node:test';
import { materialize, type Draft } from '../src/author-data.ts';
import { buildModel } from '../src/author-model.ts';
import { validateProject } from '../src/author-project.ts';
import { native, toolchain } from '../src/backend.ts';
import { combatToolchain } from '../src/combat-backend.ts';
import { MANIFEST } from '../src/project.ts';
import { callTool, defaultWorkspace } from '../src/tools.ts';
import { dirSha256, readJson } from '../src/util.ts';

const project = toolchain().project.available ? false : '需要 tickstage-project';
const combat = combatToolchain();
const boss = project || (!combat.java.available || !combat.core.available ? '需要 Java 与 core' : false);

function workspace(t: TestContext) {
  const parent = path.resolve(import.meta.dirname, '../../out');
  mkdirSync(parent, { recursive: true });
  const root = mkdtempSync(path.join(parent, 'author-data-'));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const assets = path.join(root, 'assets');
  const candidate = () => mkdtempSync(path.join(root, 'candidate-'));
  const validate = (dir: string) => validateProject(dir, { cwd: root, ws: defaultWorkspace(root) }).data;
  return { root, assets, candidate, validate };
}

function kite(id: string) {
  return buildModel({ id, bones: [{ name: 'mast', origin: [0, 9, 0], cubes: [
    { from: [-5, 3, -1], to: [5, 18, 1], color: '#43ad9e' },
  ] }], animations: [{ name: 'dip', durationTicks: 12, frames: [0, 6, 12].map(tick => ({
    tick, bone: 'mast', channel: 'rotation', value: [-12, tick === 6 ? 24 : 0, 8],
  })) }] });
}
const flare = { kind: 'model', bbmodel: 'models/flare.bbmodel', durationTicks: 12, play: [{ animation: 'dip', mode: 'once' }] };

test('独立原始 bbmodel 保留字节和通道，注册模型而无需遭遇，重建一致', { skip: project }, t => {
  const { candidate, assets, validate } = workspace(t);
  mkdirSync(path.join(assets, 'paper'), { recursive: true });
  const raw = JSON.stringify(kite('wind')) + '\r\n';
  writeFileSync(path.join(assets, 'paper/wind.bbmodel'), raw);
  const draft: Draft = { id: 'kite', namespace: 'reef', title: '纸鸢', models: [{ id: 'glider', bbmodel: 'paper/wind.bbmodel',
    forward: '-z', scale: 1.5, actions: { cast: { anim: 'dip', mode: 'once' } }, hitbox: { mode: 'explicit', width: 1, height: 2 } }] };
  const a = candidate(), b = candidate();
  const before = structuredClone(draft);
  for (const dir of [a, b]) {
    assert.deepEqual(materialize(draft, dir, assets).warnings, []);
    assert.equal(readFileSync(path.join(dir, 'models/glider.bbmodel'), 'utf8'), raw);
    const doc = readJson<any>(path.join(dir, MANIFEST));
    assert.deepEqual(doc.models.glider, { bbmodel: 'models/glider.bbmodel', forward: '-z', scale: 1.5,
      actions: { cast: { anim: 'dip', mode: 'once' } }, hitbox: { mode: 'explicit', width: 1, height: 2 } });
    const look = readJson<any>(path.join(dir, doc.preview.director.visuals)).actors.byModel['reef:glider'];
    assert.deepEqual(look.rig, { actions: { cast: 'dip' }, facing: 180 });
    assert.equal(look.scale, 1.5);
    const result = validate(dir);
    assert.ok(result.ok, JSON.stringify(result));
    assert.deepEqual(result.encounters, []);
  }
  assert.deepEqual(draft, before);
  assert.equal(dirSha256(a), dirSha256(b));
});

test('纯场景与分片，保留预览、交付目标和原生合成结果', { skip: project }, t => {
  const { candidate, assets, validate, root } = workspace(t);
  const dir = candidate();
  const draft = { id: 'bay', fx: { tide: { kind: 'scene', base: 'fx/tide.json', include: ['fx/islet.json'] } },
    targets: { vanillaFx: { enabled: true } }, preview: { fxVariants: { long: { durationTicks: 44 } }, defaults: { variant: 'long' } },
    files: { 'fx/tide.json': { seed: 7, durationTicks: 20, camera: { eye: [0, 3, 6], target: [0, 1, 0], fov: 45 },
      environment: { sky: [0.2, 0.4, 0.6], ground: [0.1, 0.3, 0.4], groundY: 0 } }, 'fx/islet.json': { emitters: [
        { id: 'crest', kind: 'ring', start: 1, end: 18, position: [0, 1, 0], color: [0.3, 0.9, 1], count: 8, radius: 2, speed: 0, lifetime: 9, size: 0.2, gravity: 0 },
      ] } } };
  materialize(draft, dir, assets);
  assert.equal(existsSync(assets), false);
  const result = validate(dir);
  assert.ok(result.ok, JSON.stringify(result));
  assert.deepEqual(result.models, []);
  assert.deepEqual(readJson<any>(path.join(dir, MANIFEST)).targets, draft.targets);
  const out = path.join(root, 'tide.json');
  assert.ok(native('project', ['materialize', dir, '--fx', 'tide', '--variant', 'long', '--out', out]).ok);
  assert.equal(readJson<any>(out).durationTicks, 44);
  assert.equal(readJson<any>(out).emitters[0].id, 'crest');
});

function customBoss(): Draft {
  const skill = (id: string) => ({ id, target: 'enemy', range: 9, cooldownTicks: 26, windupTicks: 6, effects: [{ type: 'damage', amount: 5 }] });
  return {
    id: 'estuary', namespace: 'reef',
    models: [{ id: 'sail', bbmodel: kite('sail'), actions: { cast: 'dip' } }, { id: 'flare', bbmodel: kite('flare'), effectOnly: true }],
    fx: { signal: flare, foam: { kind: 'vanilla', particles: [{ particle: 'minecraft:cloud', count: 2 }] } },
    combat: {
      statuses: [{ id: 'spray', durationTicks: 8, fx: 'foam' }],
      skills: [{ ...skill('surge'), fx: { release: { ref: 'signal', at: 'target', yOffset: 1 }, hit: { ref: 'signal', at: 'actor', yOffset: 2 } } }, { ...skill('reply'), fx: { release: 'foam' } }],
      mobs: [{ id: 'skipper', model: 'sail', role: 'boss', defaultTeam: 'fleet', hp: 90, drops: 'loot',
        vanillaBase: { entityType: 'minecraft:iron_golem' }, abilities: ['surge'], brain: { rules: [{ ability: 'surge' }] },
        phases: [{ id: 'ebb' }, { id: 'flood', hpBelow: 0.4, transitionTicks: 8 }] }],
      drops: [{ id: 'loot', attribution: 'all_contributors', delivery: 'inventory',
        entries: [{ mode: 'chance', chance: 1, item: { material: 'minecraft:paper', amount: 1 } }] }],
      encounters: [{ id: 'port', seed: 7, maxTicks: 640, arena: { shape: 'circle', center: [0, 64, 0], radius: 10 },
        live: { damageMode: 'core', allowVanillaWeaponDamage: true },
        actors: [{ kind: 'player_slot', id: 'pilot', team: 'shore', role: 'pilot', hp: 50, pos: [0, 64, -3],
          abilities: ['reply'], primaryAbility: 'reply', brain: { rules: [{ ability: 'reply' }] } },
        { kind: 'mob', id: 'captain', mobRef: 'skipper', pos: [0, 64, 2] }] }],
    },
    preview: { defaults: { shot: 'harbour' }, encounterVariants: { base: {}, gust: { set: { 'actors[id=pilot].hp': 72 } } } },
    stage: { id: 'quay', bounds: [-16, -16, 16, 16], features: [] },
    shots: { harbour: { camera: { mode: 'orbit', actor: 'captain', distance: 7 }, hud: false } },
    visuals: { actors: { byId: { pilot: { archetype: 'sentinel' } } }, fx: { foam: [{ kind: 'sparks', duration: 3 }] },
      abilities: { surge: { cast: [{ kind: 'flash' }] } } },
  };
}

test('自定义 Boss 全部五张表、导演演员、镜头、手写特效和复用特效的真实回放键', { skip: boss }, t => {
  const { candidate, assets, validate } = workspace(t);
  const dir = candidate(), draft = customBoss();
  const result = materialize(draft, dir, assets);
  assert.deepEqual(result.warnings, []);
  assert.equal(existsSync(path.join(dir, '.studio-agent')), false);
  const doc = readJson<any>(path.join(dir, MANIFEST));
  assert.deepEqual(Object.keys(doc.models), ['sail']);
  assert.deepEqual(doc.combat.skills, ['combat/skills/surge.json', 'combat/skills/reply.json']);
  const director = doc.preview.director;
  assert.equal(doc.preview.defaults.shot, 'harbour');
  assert.equal(readJson<any>(path.join(dir, director.stage)).id, 'quay');
  assert.equal(readJson<any>(path.join(dir, director.shots.harbour)).camera.actor, 'captain');
  const vis = readJson<any>(path.join(dir, director.visuals));
  assert.deepEqual(vis.actors.byId, (draft.visuals!.actors as any).byId);
  assert.deepEqual(vis.abilities, draft.visuals!.abilities);
  assert.deepEqual(vis.actors.byModel['reef:sail'].rig.actions, { cast: 'dip' });
  assert.deepEqual(vis.fx.foam, [{ kind: 'sparks', duration: 3 }]);
  assert.deepEqual(vis.fx.signal, [{ kind: 'model', path: '../models/flare.bbmodel', animation: 'dip', duration: 12, scale: 1, anchor: 'targetFeet', lift: 1 }]);
  assert.deepEqual(vis.fx['signal#1'], [{ ...vis.fx.signal[0], anchor: 'actorFeet', lift: 2 }]);
  const checked = validate(dir);
  assert.ok(checked.ok, JSON.stringify(checked));
  assert.deepEqual(checked.definitions, { statuses: ['spray'], skills: ['surge', 'reply'], mobs: ['skipper'], drops: ['loot'], encounters: ['port'] });
  assert.ok(checked.encounters[0].variants.some((v: any) => v.variant === 'gust'));
});

test('手写导演映射优先，未绑定的事件必须报告', { skip: project }, t => {
  const { candidate, assets } = workspace(t);
  const dir = candidate(), draft = customBoss();
  const custom = [{ kind: 'flash', duration: 4 }];
  draft.visuals = { fx: { signal: custom }, actors: { byModel: { 'reef:sail': { archetype: 'totem' } } } };
  const result = materialize(draft, dir, assets);
  const vis = readJson<any>(path.join(dir, 'director/visuals.json'));
  assert.equal(vis.actors.byModel['reef:sail'].archetype, 'totem');
  assert.deepEqual(vis.fx.signal, custom);
  assert.deepEqual(vis.fx['signal#1'], custom);
  assert.ok(result.warnings.some(w => String(w).includes('foam')), JSON.stringify(result));
});

test('拒绝覆盖、大小写别名、文件目录冲突、非法路径与脚本，失败前不落盘', t => {
  const { candidate, assets } = workspace(t);
  const dir = candidate();
  const draft = { id: 'paper', models: [{ id: 'sail', bbmodel: kite('sail') }], shots: { pier: {} }, combat: { skills: [{ id: 'turn' }] } };
  for (const file of [MANIFEST, 'TICKSTAGE.project.json', 'models/sail.bbmodel', 'director/visuals.json', 'director/stage.json',
    'director/shots/auto.json', 'director/shots/pier.json', 'combat/skills/turn.json', 'models/sail.bbmodel/nested.json',
    '../escape.json', '/abs.json', 'fx//bad.json', 'a/./b.json', 'a/../../b.json', 'C:\\bad.json', '.git/config.json', 'out/data.json',
    'node_modules/lib.json', '.studio-agent/a.json', 'fx/no.ts', 'fx/no.js', 'a\0.json']) {
    assert.throws(() => materialize({ ...draft, files: { [file]: {} } }, dir, assets), { code: /^(path_conflict|path_reserved|write_denied)$/ }, file);
  }
  for (const files of [{ 'fx/a.json': {}, 'fx/A.json': {} }, { 'a.json/b.json': {}, 'a.json': {} }]) {
    assert.throws(() => materialize({ ...draft, files }, dir, assets), { code: 'path_conflict' });
  }
  assert.throws(() => materialize({ id: 'paper', fx: { stray: { kind: 'script', script: 'run.ts' } } }, dir, assets), { code: 'script_untrusted' });
  assert.deepEqual(readdirSync(dir), []);
  writeFileSync(path.join(dir, 'keep'), 'unchanged');
  assert.throws(() => materialize(draft, dir, assets), { code: 'dir_not_empty' });
  assert.equal(readFileSync(path.join(dir, 'keep'), 'utf8'), 'unchanged');
});

test('拒绝原始文件的越界、软链接、坏 JSON 和外部贴图', t => {
  const { root, candidate, assets } = workspace(t);
  const dir = candidate();
  mkdirSync(assets);
  writeFileSync(path.join(root, 'outside.bbmodel'), JSON.stringify(kite('outside')));
  symlinkSync(root, path.join(assets, 'link'));
  symlinkSync(path.join(root, 'outside.bbmodel'), path.join(assets, 'alias.bbmodel'));
  symlinkSync(assets, path.join(root, 'alias-assets'));
  writeFileSync(path.join(assets, 'bad.bbmodel'), '{');
  const raw = (bbmodel: string, base = assets) => materialize({ id: 'reef', models: [{ id: 'sail', bbmodel }] }, dir, base);
  for (const file of ['../outside.bbmodel', '/outside.bbmodel', 'link/outside.bbmodel', 'alias.bbmodel', 'absent.bbmodel', 'bad.bbmodel']) {
    assert.throws(() => raw(file), { code: /^(unsafe_source|path_reserved|file_missing|bbmodel_invalid)$/ });
  }
  for (const suffix of ['', '/']) {
    assert.throws(() => raw('bad.bbmodel', path.join(root, 'alias-assets') + suffix), { code: 'unsafe_source' });
  }
  symlinkSync(dir, path.join(root, 'alias-target'));
  assert.throws(() => materialize({ id: 'reef' }, path.join(root, 'alias-target') + '/', assets), { code: 'dir_not_empty' });
  const bbmodel = { ...kite('kite'), textures: [{ path: '../paint.png' }] };
  assert.throws(() => materialize({ id: 'reef', models: [{ id: 'sail', bbmodel }] }, dir, assets), { code: 'bbmodel_invalid' });
  assert.deepEqual(readdirSync(dir), []);
});

test('拒绝重复、未知或非法的模型、表与镜头标识', t => {
  const { candidate, assets } = workspace(t);
  const dir = candidate(), model = { id: 'kite', bbmodel: kite('kite') };
  for (const value of [{ models: [model, model] }, { combat: { skills: [{ id: 'x' }, { id: 'x' }] } }]) {
    assert.throws(() => materialize({ id: 'reef', ...value }, dir, assets), { code: 'duplicate_id' });
  }
  for (const value of [{ shots: { '../pier': {} } }, { models: [{ ...model, id: '/x' }] }, { combat: { drops: {} } },
    { combat: { secrets: [] } }, { combat: { mobs: [{ id: '../x' }] } }, { fx: { '../bad': {} } }, { preview: { director: null } }]) {
    assert.throws(() => materialize({ id: 'reef', ...value } as Draft, dir, assets), { code: 'draft_invalid' });
  }
  assert.deepEqual(readdirSync(dir), []);
});

test('未被任何入口引用的特效模型被拒绝，场景内嵌模型引用有效', { skip: project }, t => {
  const { candidate, assets, validate } = workspace(t);
  const models = [{ id: 'flare', bbmodel: kite('flare'), effectOnly: true }];
  assert.throws(() => materialize({ id: 'kite', models }, candidate(), assets), { code: 'orphan_model' });
  const dir = candidate();
  materialize({ id: 'kite', models, fx: { drift: { kind: 'scene', base: 'fx/drift.json' } }, files: { 'fx/drift.json': {
    seed: 1, durationTicks: 20, camera: { eye: [0, 3, 6], target: [0, 1, 0], fov: 45 },
    environment: { sky: [0.2, 0.4, 0.6], ground: [0.1, 0.3, 0.4], groundY: 0 },
    'x-layers': [{ kind: 'model', id: 'ribbon', model: '../models/flare.bbmodel', play: flare.play }],
  } } }, dir, assets);
  assert.ok(validate(dir).ok);
});

test('孤立模型、纯特效及战斗定义的错误引用不能通过最终校验', { skip: project }, t => {
  const { candidate, assets, validate } = workspace(t);
  for (const [value, code] of [
    [{ models: [{ id: 'kite', bbmodel: kite('kite'), actions: { cast: 'missing' } }] }, 'dep_actor_anim_missing'],
    [{ models: [{ id: 'flare', bbmodel: kite('flare'), effectOnly: true }], fx: { pulse: { ...flare, play: [{ animation: 'absent' }] } } }, 'dep_animation_missing'],
    [{ fx: { pulse: flare } }, 'dep_missing'],
    [{ fx: { tide: { kind: 'scene', base: 'fx/absent.json' } } }, 'file_missing'],
    [{ combat: { mobs: [{ id: 'pilot', role: 'boss', hp: 40, model: 'missing' }] } }, 'unknown_model_ref'],
    [{ combat: { skills: [{ id: 'breeze', fx: { release: 'typo' }, effects: [{ type: 'damage', amount: 5 }] }] } }, 'unknown_fx_ref'],
  ] as const) {
    const dir = candidate();
    let diagnostics;
    try {
      materialize({ id: 'reef', ...value } as Draft, dir, assets);
      const result = validate(dir);
      assert.equal(result.ok, false);
      diagnostics = result.diagnostics;
    } catch (e: any) {
      if (e.code !== 'director_invalid') throw e;
      diagnostics = e.details.diagnostics;
    }
    assert.ok(diagnostics.some((d: any) => d.code === code), JSON.stringify(diagnostics));
  }
});

test('单独手写的 #1 不被自动锚点覆盖，其他绑定仍由工具维护', { skip: project }, t => {
  const { candidate, assets } = workspace(t);
  const dir = candidate(), draft = customBoss();
  const custom = [{ kind: 'flash', duration: 9 }];
  draft.visuals = { fx: { 'signal#1': custom } };
  materialize(draft, dir, assets);
  const vis = readJson<any>(path.join(dir, 'director/visuals.json'));
  assert.equal(vis.fx.signal[0].anchor, 'targetFeet');
  assert.deepEqual(vis.fx['signal#1'], custom);
  assert.deepEqual(vis['x-autoBindings'].fx, ['signal']);
});

test('真实 core 回放交给导演验证，Boss 使用注册模型且无回退', { skip: boss || (!combat.director.available && '需要导演后端') }, t => {
  const { candidate, assets, root } = workspace(t);
  const dir = candidate();
  materialize(customBoss(), dir, assets);
  const env = { cwd: root, ws: defaultWorkspace(root) };
  const sim = callTool('encounter_simulate', { project: dir, encounter: 'port', seed: 7 }, env);
  assert.equal(sim.exitCode, 0, JSON.stringify(sim.data));
  const checked = callTool('encounter_direct', { project: dir, encounter: 'port', run: sim.data.runId, mode: 'validate' }, env);
  assert.equal(checked.exitCode, 0, JSON.stringify(checked.data));
  assert.equal(checked.data.actors.ok, true);
  assert.ok(checked.data.actors.models.some((m: any) => m.actor === 'captain' && m.binding === 'actors.byModel.reef:sail' && m.model === 'models/sail.bbmodel'));
  const plan = callTool('encounter_direct', { project: dir, encounter: 'port', run: sim.data.runId, mode: 'plan' }, env);
  assert.equal(plan.exitCode, 0, JSON.stringify(plan.data));
  assert.equal(plan.data.shot, 'harbour');
});

test('无遭遇的静态模型特效只登记 FX，缺失自定义导演资源或动画会报错', { skip: project }, t => {
  const { candidate, assets, validate } = workspace(t);
  const dir = candidate();
  const draft = { id: 'reef', models: [{ id: 'flare', bbmodel: kite('flare'), effectOnly: true }],
    fx: { signal: { ...flare, play: [], anchor: { at: 'point', yOffset: 2 } } } };
  materialize(draft, dir, assets);
  assert.deepEqual(readJson<any>(path.join(dir, MANIFEST)).models, {});
  const vis = readJson<any>(path.join(dir, 'director/visuals.json'));
  assert.deepEqual(vis.fx.signal, [{ kind: 'model', path: '../models/flare.bbmodel', duration: 12, scale: 1, anchor: 'pos', lift: 2 }]);
  assert.ok(validate(dir).ok);
  for (const model of ['../../outside.bbmodel', '../models/absent.bbmodel', '../models/flare.bbmodel']) {
    const visuals = { actors: { byId: { sailor: { archetype: 'model', model, rig: { events: { hit: 'absent' } } } } } };
    assert.throws(() => materialize({ ...draft, visuals }, candidate(), assets), { code: 'director_invalid' });
  }
});
