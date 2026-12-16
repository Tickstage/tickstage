import { test } from 'node:test';
import assert from 'node:assert/strict';
import { defineEffect, project, scene, param, validateScene } from '../src/index.ts';
import type { Scene } from '../src/index.ts';

const spark = defineEffect({
  id: 'falling-light', title: 'Falling Light', durationTicks: 32,
  params: { points: param.int(8, 1, 30) },
  variants: { cluster: { points: 20 } },
  build(s, p, rng) {
    s.camera({ eye: [0, 2, 5], target: [0, 1, 0], fov: 48 });
    s.environment({ sky: [0.1, 0.2, 0.3], ground: [0, 0, 0] });
    s.burst({ start: 0, duration: 4, count: p.points, color: [1, 0.5, 0.1], position: [rng.next(), 1, 0] });
  },
});

test('project bakes typed effect variants and permits a data-only handoff', () => {
  const make = () => project({ id: 'rain', seed: 72, fx: {
    single: scene(spark), cluster: scene(spark, { variant: 'cluster' }), other: scene(spark, { seed: 10 }),
    ring: { kind: 'model', bbmodel: 'models/ring.bbmodel', durationTicks: 52 },
  } });
  const p = make();
  assert.deepEqual(make(), p);
  assert.deepEqual(JSON.parse(JSON.stringify(p)), { ...p, fx: { ...p.fx } });
  assert.deepEqual(p.fx.single, { kind: 'scene', base: 'fx/single.json' });
  assert.equal(p.fx.ring.kind, 'model');
  assert.equal(Object.keys(p.files).length, 3);
  for (const [id, count, seed] of [['single', 8, 72], ['cluster', 20, 72], ['other', 8, 10]] as const) {
    const s = p.files['fx/' + id + '.json'] as Scene;
    assert.deepEqual(validateScene(s).errors, []);
    assert.equal(s.seed, seed);
    assert.equal(s.emitters[0].count, count);
  }
});

test('a scene cannot silently shadow a raw file or skip invalid parameters', () => {
  assert.throws(() => project({ id: 'p', files: { 'fx/a.json': {} }, fx: { a: scene(spark) } }), { code: 'duplicate_file' });
  assert.throws(() => project({ id: 'p', fx: { a: scene(spark, { params: { points: 0 } }) } }), { code: 'invalid_scene' });
});

test('asynchronous emitters cannot yield a silently truncated scene', () => {
  for (const build of [async () => {}, () => Promise.resolve()]) {
    const fx = defineEffect({ id: 'late', title: 'late', params: {}, durationTicks: 10, build });
    assert.throws(() => project({ id: 'p', fx: { a: scene(fx) } }), /must be synchronous/);
  }
});

test('nested async phase, every and repeat callbacks cannot produce valid partial scenes', () => {
  for (const which of ['phase', 'every', 'repeat']) {
    const fx = defineEffect({
      ...spark,
      build(s, p, rng) {
        spark.build(s, p, rng);
        const more = async () => {
          await Promise.resolve();
          s.burst({ start: 2, duration: 1, count: 3, position: [0, 1, 0] });
        };
        if (which === 'phase') s.phase('rain', 0, 5, more);
        if (which === 'every') s.phase('rain', 0, 5).every(2, more);
        if (which === 'repeat') s.repeat(0, 1, 1, more);
      },
    });
    assert.throws(() => project({ id: 'p', fx: { a: scene(fx) } }), /must be synchronous/);
  }
});
