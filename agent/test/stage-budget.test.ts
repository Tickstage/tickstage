import assert from 'node:assert/strict';
import { linkSync, mkdirSync, mkdtempSync, readFileSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import { test, type TestContext } from 'node:test';
import { encodePng } from '../src/png.ts';
import { MANIFEST, tree } from '../src/revisions.ts';
import { authorBudget, deliveryBudget } from '../src/stage-budget.ts';

function fixture(t: TestContext) {
  const root = mkdtempSync(path.join(import.meta.dirname, '.budget-test-'));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  function put(file: string, data: unknown) {
    const dest = path.join(root, file);
    mkdirSync(path.dirname(dest), { recursive: true });
    writeFileSync(dest, typeof data === 'string' ? data : JSON.stringify(data));
  }
  return { root, put };
}

test('counts a shared file once, including 5.x groups, clips and embedded pixels, without predicting actors', t => {
  const { root, put } = fixture(t);
  const png = encodePng({ width: 2, height: 3, rgba: new Uint8Array(24) });
  put('art/face.bbmodel', {
    elements: [{ uuid: 'first' }, { type: 'cube' }, { type: 'mesh' }, { type: 'locator' }],
    groups: [{ uuid: 'a' }, { uuid: 'b' }],
    outliner: [{ uuid: 'a', children: ['first', 'b', { name: 'hand', children: [] }] }],
    animations: [{ name: 'walk', animators: { a: { keyframes: [{}, {}] }, b: { keyframes: [{}] } } }],
    textures: [{ width: 64, height: 64, source: 'data:image/png;base64,' + png.toString('base64') }],
  });
  put('art/unused.bbmodel', 'not JSON');
  put(MANIFEST, { models: { face: { bbmodel: 'art/face.bbmodel' } },
    fx: { spark: { kind: 'model', bbmodel: 'art/face.bbmodel', durationTicks: 15 } },
    targets: { studioCombat: { limits: { maxPartsPerActor: 1 } } } });
  const before = tree(root);
  const result = authorBudget(root);
  assert.deepEqual(result.summary, { models: 1, fx: 1, bbmodels: 1, cubes: 2, meshes: 1, bones: 3,
    modelKeyframes: 3, textures: 1, displayEntities: 'unknown' });
  assert.equal(result.bbmodels[0].locators, 1);
  assert.equal(result.embeddedPngBytes, png.length);
  assert.equal(result.estimatedRgba8Bytes, 24);
  assert.equal(result.limits.maxPartsPerActor.value, 1);
  assert.match(result.limits.maxPartsPerActor.source, /tickstage.project.json/);
  assert.deepEqual(authorBudget(root), result);
  assert.deepEqual(tree(root), before);
});

test('scene includes, source and vanilla FX measure declarations separately from model files', t => {
  const { root, put } = fixture(t);
  put(MANIFEST, { fx: {
    a: { kind: 'scene', base: 'base.json', include: ['pieces/extra.json'] },
    b: { kind: 'source', source: 'fx.json' },
    c: { kind: 'vanilla', particles: [{ count: 88 }], sounds: [{}] },
  } });
  put('base.json', { blocks: Array(90).fill({}), displays: [{ keyframes: [{}, {}] }], durationTicks: 30 });
  put('pieces/extra.json', { emitters: [{ motion: [{}] }], 'x-layers': [{ kind: 'model', model: '../m.bbmodel' }] });
  put('fx.json', { durationTicks: 10, entities: [{ keyframes: [{}] }], layers: [
    { kind: 'model', model: 'm.bbmodel' }, { kind: 'model', status: 'empty' },
  ] });
  put('m.bbmodel', { elements: [{}], textures: [{ path: '/never/open' }] });
  const result = authorBudget(root);
  assert.equal(result.summary.bbmodels, 1);
  assert.equal(result.estimatedRgba8Bytes, null);
  assert.deepEqual(result.fx[0], { id: 'a', kind: 'scene', files: ['base.json', 'pieces/extra.json'],
    modelFiles: ['m.bbmodel'], durationTicks: 30, blocks: 90, displays: 1, emitters: 1, layers: 1, keyframes: 3 });
  assert.deepEqual(result.fx[1], { id: 'b', kind: 'source', files: ['fx.json'], modelFiles: ['m.bbmodel'],
    durationTicks: 10, blocks: 0, displays: 1, emitters: 0, layers: 2, keyframes: 1 });
  assert.equal(result.fx[2].particleSpecs, 1);
  const manifest = readFileSync(new URL('../../combat/actor-pack/src/manifest.rs', import.meta.url), 'utf8');
  assert.match(manifest, new RegExp('max_parts_per_actor: ' + result.limits.maxPartsPerActor.value + ','));
});

test('rejects scripts, traversal, linked directories, linked files and linked roots, ignoring caches', t => {
  const { root, put } = fixture(t);
  put('project/asset/data', {});
  const project = path.join(root, 'project');
  const set = (bbmodel: string) => put('project/' + MANIFEST, { models: { m: { bbmodel } } });
  symlinkSync('asset', path.join(project, 'linked'));
  symlinkSync('asset/data', path.join(project, 'alias'));
  symlinkSync(project, path.join(root, 'pointer'));
  linkSync(path.join(project, 'asset/data'), path.join(root, 'outside'));
  symlinkSync('missing', path.join(project, '.studio-agent'));
  for (const file of ['../outside', '/tmp/external', 'C:\\external', 'linked/data', 'alias', 'asset/data']) {
    set(file);
    assert.throws(() => authorBudget(project), { code: 'unsafe_entry' });
  }
  put('project/' + MANIFEST, { fx: { bad: { kind: 'scene', base: 'scene.json' } } });
  put('project/scene.json', { 'x-layers': [{ kind: 'model', model: '../outside' }] });
  assert.throws(() => authorBudget(project), { code: 'unsafe_entry' });
  put('project/' + MANIFEST, { fx: { script: { kind: 'script', script: 'evil.ts' } } });
  assert.throws(() => authorBudget(project), { code: 'unsupported_fx' });
  put('project/' + MANIFEST, {});
  assert.throws(() => authorBudget(path.join(root, 'pointer')), { code: 'unsafe_entry' });
  assert.equal(authorBudget(project).summary.fx, 0);
});

test('delivery counts rig parts, named and unbound playbacks, and ZIP bytes independently per target', t => {
  const { root, put } = fixture(t);
  for (const target of ['studio-combat', 'vanilla-fx']) {
    const studio = target === 'studio-combat';
    const prefix = 'demo/' + target + '/';
    const effects = studio ? 'plugins/StudioFxPlayer/effects/' : 'effects/';
    const files: Record<string, unknown> = {};
    for (const [id, count] of [['glow', 3], ['dust', 0]] as const) {
      const file = effects + id + '.fxp.json';
      files[file] = {};
      put(prefix + file, { format: 'studio-fx-playback', formatVersion: 1, effect: { id }, durationTicks: 42,
        entities: Array(count).fill({}), timeline: [{ tick: 0, ops: [{}, {}] }, { tick: 5, ops: [{}] }] });
    }
    put(prefix + 'compile-report.json', { projectId: 'demo', target, files,
      output: { effects: studio ? 2 : { spark: 'glow', dust: 'dust' } } });
    put(prefix + 'resourcepack.zip', studio ? '123456' : '123');
    if (!studio) continue;
    const base = prefix + 'plugins/StudioCombat/projects/demo/';
    put(base + 'fx-bindings.json', { bindings: { spark: { effectId: 'glow' }, 'spark#1': { effectId: 'glow' } } });
    put(base + 'actor-pack/actors.json', { limits: { maxEntitiesPerSession: 130 },
      actors: [{ id: 'a', rig: 'rigs/a.json' }, { id: 'b', rig: 'rigs/b.json' }] });
    put(base + 'actor-pack/rigs/a.json', { id: 'a', parts: [{ elements: 120 }, { elements: 2 }] });
    put(base + 'actor-pack/rigs/b.json', { id: 'b', parts: [{ elements: 4 }] });
  }
  const before = tree(root);
  const result = deliveryBudget(root);
  assert.deepEqual(tree(root), before);
  assert.equal(result.summary.multiplayer, 'unknown');
  const [studio, standalone] = result.targets;
  assert.deepEqual(studio.actors?.map(a => a.parts), [2, 1]);
  assert.equal(standalone.actors, null);
  assert.equal(studio.resourcePackBytes, 6);
  assert.equal(standalone.resourcePackBytes, 3);
  assert.equal(studio.limits.maxEntitiesPerSession?.value, 130);
  assert.match(studio.limits.maxEntitiesPerSession!.source, /actors.json/);
  const playback = readFileSync(new URL('../../delivery/packer/src/playback.rs', import.meta.url), 'utf8');
  assert.match(playback, new RegExp('MAX_PLAYBACK_ENTITIES: usize = ' + studio.limits.maxDisplayEntitiesPerFx.value + ';'));
  for (const target of result.targets) {
    assert.deepEqual(target.fx.map(f => [f.id, f.displayEntities, f.ops, f.peakOpsPerTick]),
      [['dust', 0, 3, 2], ['spark', 3, 3, 2]]);
  }
});

test('unsupported delivery remains unknown and does not scan unrelated output', t => {
  const { root, put } = fixture(t);
  put('demo/modelengine/compile-report.json', 'not used');
  put('.cache/studio-combat/compile-report.json', 'not used');
  assert.equal(deliveryBudget(root).summary.status, 'unknown');
  symlinkSync('modelengine', path.join(root, 'demo/vanilla-fx'));
  assert.throws(() => deliveryBudget(root), { code: 'unsafe_entry' });
});

test('invalid playback references cannot escape the verified root', t => {
  const { root, put } = fixture(t);
  put('demo/vanilla-fx/compile-report.json', { projectId: 'demo', target: 'vanilla-fx',
    files: { '../../../external.fxp.json': {} }, output: { effects: {} } });
  assert.throws(() => deliveryBudget(root), { code: 'unsafe_entry' });
});
