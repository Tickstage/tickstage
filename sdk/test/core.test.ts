import { test } from 'node:test';
import assert from 'node:assert/strict';
import { Rng, deriveSeed, validateScene, SceneBuilder, defineEffect, buildEffect, describeEffect, variantNames, param, formatScene, collapseIssues } from '../src/index.ts';
import type { Scene } from '../src/index.ts';

const minimal = (): Scene => ({
  version: 1,
  id: 'unit.min',
  seed: 1,
  durationTicks: 40,
  camera: { eye: [0, 2, 8], target: [0, 1, 0], fov: 50 },
  environment: { sky: [0.1, 0.1, 0.2], ground: [0.2, 0.2, 0.2] },
  blocks: [{ position: [0, 0, 0], size: [1, 1, 1], color: [0.5, 0.5, 0.5] }],
  emitters: [{ kind: 'ring', start: 0, end: 20, position: [0, 1, 0], color: [1, 0.5, 0], count: 4, radius: 1, speed: 0.1, lifetime: 20, size: 0.1, gravity: 0 }],
});

test('Rng 同种子同序列，fork 与主流消耗无关', () => {
  const a = new Rng(42);
  const b = new Rng(42);
  assert.deepEqual([a.next(), a.next(), a.next()], [b.next(), b.next(), b.next()]);
  const c = new Rng(42);
  c.next();
  assert.equal(c.fork('x').next(), new Rng(42).fork('x').next());
  assert.notEqual(new Rng(1).next(), new Rng(2).next());
  assert.equal(deriveSeed(5, 'a'), deriveSeed(5, 'a'));
  for (let i = 0; i < 1000; i++) {
    const v = a.next();
    assert.ok(v >= 0 && v < 1);
  }
});

test('合法最小场景通过校验并给出统计；未知字段只警告，x- 与 meta 放行', () => {
  const r = validateScene(minimal());
  assert.equal(r.ok, true, JSON.stringify(r.errors));
  const extra = { ...minimal(), extra: 1, 'x-note': 1, meta: { any: true } };
  const w = validateScene(extra);
  assert.equal(w.ok, true);
  assert.deepEqual(w.warnings.map((i) => [i.code, i.path]), [['unknown_field', 'extra']]);
  assert.equal(r.stats?.peakParticles, 80);
  assert.equal(r.stats?.totalParticles, 80);
});

test('校验错误带稳定 code 与 JSON Pointer', () => {
  const cases: [(s: Record<string, any>) => void, string, string][] = [
    [(s) => delete s.camera.fov, 'missing_field', 'camera.fov'],
    [(s) => ((s.emitters[0].start = 10), (s.emitters[0].end = 5)), 'invalid_order', 'emitters[0].end'],
    [(s) => (s.emitters[0].end = 41), 'out_of_range', 'emitters[0].end'],
    [(s) => (s.emitters[0].kind = 'fountain'), 'invalid_value', 'emitters[0].kind'],
    [(s) => (s.emitters[0].color = [255, 0, 0]), 'out_of_range', 'emitters[0].color[0]'],
    [(s) => (s.emitters[0].radius = NaN), 'wrong_type', 'emitters[0].radius'],
    [(s) => (s.emitters[0].lifetime = 1.5), 'not_integer', 'emitters[0].lifetime'],
    [(s) => (s.blocks[0].size = [1, 0, 1]), 'out_of_range', 'blocks[0].size[1]'],
    [(s) => (s.camera.target = [0, 2, 8]), 'degenerate', 'camera.target'],
    [(s) => (s.camera.fov = 175), 'out_of_range', 'camera.fov'],
    [(s) => (s.version = 2), 'unsupported_version', 'version'],
    [(s) => (s.id = 'Bad Id'), 'invalid_value', 'id'],
    [(s) => (s.seed = -1), 'out_of_range', 'seed'],
    [(s) => (s.emitters[0].motion = [{ tick: 5, offset: [0, 0, 0] }, { tick: 5, offset: [1, 0, 0] }]), 'invalid_order', 'emitters[0].motion[1].tick'],
    [(s) => (s.emitters[0].axis = [0, 0, 0]), 'degenerate', 'emitters[0].axis'],
    [(s) => (s.emitters = Array.from({ length: 4097 }, () => ({ ...s.emitters[0] }))), 'limit_exceeded', 'emitters'],
    [(s) => ((s.emitters[0].count = 1000), (s.durationTicks = 400), (s.emitters[0].end = 400), (s.emitters[0].lifetime = 300)), 'limit_exceeded', 'emitters'],
  ];
  for (const [mutate, code, path] of cases) {
    const s = minimal() as unknown as Record<string, any>;
    mutate(s);
    const r = validateScene(s);
    assert.equal(r.ok, false, code);
    assert.ok(
      r.errors.some((e) => e.code === code && e.path === path),
      `期望 ${code} @ ${path}，实际 ${JSON.stringify(r.errors)}`,
    );
  }
});

test('同类问题被折叠并记录省略条数', () => {
  const issues = Array.from({ length: 10 }, (_, i) => ({ code: 'X', severity: 'error' as const, path: `/emitters/${i}/end`, message: 'm' }));
  const out = collapseIssues(issues);
  assert.equal(out.length, 3);
  assert.equal(out[2].more, 7);
});

test('animate：只动位置时编译为单个发射器 + motion 关键帧', () => {
  const b = new SceneBuilder('unit.anim', 1, 100, new Rng(1));
  b.animate('trail', { start: 10, end: 30, keys: 5, position: (t) => [t * 10, 1, 0], count: 3 });
  const em = b.toScene().emitters;
  assert.equal(em.length, 1);
  assert.deepEqual(em[0].position, [0, 1, 0]);
  assert.deepEqual(em[0].motion!.map((k) => k.tick), [10, 15, 20, 25, 30]);
  assert.deepEqual(em[0].motion!.at(-1)!.offset, [10, 0, 0]);
});

test('animate：其它属性随 t 变化时分段，段间无缝且轨迹连续', () => {
  const b = new SceneBuilder('unit.seg', 1, 100, new Rng(1));
  b.animate('spiral', { start: 10, end: 30, segments: 4, position: (t) => [t * 8, 0, 0], radius: (t) => 1 + t, id: 'sp' });
  const em = b.toScene().emitters;
  assert.equal(em.length, 4);
  assert.equal(em[0].start, 10);
  assert.equal(em.at(-1)!.end, 30);
  for (let i = 1; i < em.length; i++) {
    assert.equal(em[i].start, em[i - 1].end);
    const prevEnd = em[i - 1].position[0] + em[i - 1].motion!.at(-1)!.offset[0];
    assert.equal(em[i].position[0], prevEnd);
  }
  assert.deepEqual(em.map((e) => e.radius), [1.125, 1.375, 1.625, 1.875]);
  assert.deepEqual(em.map((e) => e.id), ['sp.0', 'sp.1', 'sp.2', 'sp.3']);
  assert.equal(validateScene(b.toScene()).errors.filter((e) => !e.path.startsWith('camera')).length, 0);
});

test('emit：寿命取整为整数、小数 count 保留、未设置的扩展字段不写出', () => {
  const b = new SceneBuilder('unit.emit', 1, 100, new Rng(1));
  b.trail({ start: 0, end: 10, count: 0.25, lifetime: 12.6 });
  const e = b.toScene().emitters[0];
  assert.equal(e.lifetime, 13);
  assert.equal(e.count, 0.25);
  assert.deepEqual(Object.keys(e), ['kind', 'start', 'end', 'position', 'color', 'count', 'radius', 'speed', 'lifetime', 'size', 'gravity']);
});

test('构建器：丢弃空发射器、截断颜色、缺相机都给出诊断', () => {
  const b = new SceneBuilder('unit.diag', 1, 50, new Rng(1));
  b.burst({ start: 0, count: 0 });
  b.ring({ start: 5, end: 5 });
  b.environment({ sky: [1.2, 0, 0], ground: [0, 0, 0] });
  const codes = b.issues().map((i) => i.code);
  assert.deepEqual(codes.sort(), ['color_clamped', 'emitter_dropped', 'missing_camera']);
  assert.match(b.issues().find((i) => i.code === 'emitter_dropped')!.source!, /core\.test\.ts:\d+:\d+$/);
  assert.equal(b.toScene().environment.sky[0], 1);
});

const probe = defineEffect({
  id: 'probe',
  title: 'probe',
  params: { n: param.int(3, 1, 10), tint: param.color('#ff8800'), mode: param.choice(['a', 'b'], 'a'), on: param.bool(true) },
  variants: { many: { n: 9 }, blue: { tint: '#0044ff' } },
  durationTicks: 60,
  build(s, p, rng) {
    s.camera({ eye: [0, 3, 10], target: [0, 1, 0], fov: 50 });
    s.environment({ sky: [0, 0, 0.1], ground: [0.1, 0.1, 0.1] });
    for (let i = 0; i < p.n; i++) {
      s.burst({ start: i * 5, position: [rng.range(-3, 3), 1, 0], color: p.tint, count: p.on ? 5 : 1, speed: p.mode === 'a' ? 0.1 : 0.3 });
    }
  },
});

test('参数化效果可以直接传给描述、变体列表和构建入口', () => {
  assert.deepEqual(variantNames(probe), ['default', 'many', 'blue']);
  const description = describeEffect(probe);
  assert.equal(description.id, probe.id);
  assert.deepEqual(description.variants, { default: {}, many: { n: 9 }, blue: { tint: '#0044ff' } });
  assert.equal(buildEffect(probe, { variant: 'many' }).manifest.params.n, 9);
});

test('同输入字节一致，种子/变体/参数改变输出', () => {
  const a = buildEffect(probe, { seed: 5 });
  const b = buildEffect(probe, { seed: 5 });
  assert.equal(a.ok, true);
  assert.equal(a.json, b.json);
  assert.equal(a.manifest.sha256, b.manifest.sha256);
  assert.equal(a.scene!.id, 'probe.default.5');
  assert.notEqual(buildEffect(probe, { seed: 6 }).json, a.json);
  const many = buildEffect(probe, { seed: 5, variant: 'many' });
  assert.equal(many.scene!.emitters.length, 9);
  const blue = buildEffect(probe, { seed: 5, variant: 'blue', params: { mode: 'b' } });
  assert.deepEqual(blue.scene!.emitters[0].color, [0, 0.2667, 1]);
  assert.equal(blue.scene!.emitters[0].speed, 0.3);
  assert.deepEqual(blue.manifest.params, { n: 3, tint: '#0044ff', mode: 'b', on: true });
});

test('参数与变体错误是机器可读的', () => {
  const codes = (r: ReturnType<typeof buildEffect>) => r.errors.map((e) => e.code);
  assert.deepEqual(codes(buildEffect(probe, { variant: 'nope' })), ['variant_unknown']);
  assert.deepEqual(codes(buildEffect(probe, { params: { zzz: 1 } })), ['param_unknown']);
  assert.deepEqual(codes(buildEffect(probe, { params: { n: 99 } })), ['param_invalid']);
  assert.deepEqual(codes(buildEffect(probe, { params: { mode: 'c' } })), ['param_invalid']);
  assert.deepEqual(codes(buildEffect(probe, { params: { tint: 'red' } })), ['param_invalid']);
  assert.deepEqual(codes(buildEffect(probe, { seed: -3 })), ['invalid_seed']);
});

test('脚本异常与非确定性调用被拦截并定位到脚本行', () => {
  const thrower = defineEffect({
    id: 'thrower',
    title: 't',
    params: {},
    durationTicks: 10,
    build() {
      throw new Error('boom');
    },
  });
  const r = buildEffect(thrower);
  assert.equal(r.errors[0].code, 'script_error');
  assert.match(r.errors[0].source!, /core\.test\.ts:\d+/);

  const random = defineEffect({
    id: 'random',
    title: 'r',
    params: {},
    durationTicks: 10,
    build(s) {
      s.burst({ start: Math.random() * 5 });
    },
  });
  const r2 = buildEffect(random);
  assert.equal(r2.errors[0].code, 'nondeterminism');
  assert.equal(typeof Math.random(), 'number', 'Math.random 应在构建后恢复');

  const late = defineEffect({
    id: 'late',
    title: 'l',
    params: {},
    durationTicks: 10,
    build(s) {
      s.camera({ eye: [0, 0, 5], target: [0, 0, 0], fov: 40 });
      s.environment({ sky: [0, 0, 0], ground: [0, 0, 0] });
      s.ring({ start: 5, end: 15 });
    },
  });
  const r3 = buildEffect(late);
  assert.equal(r3.errors[0].code, 'out_of_range');
  assert.equal(r3.errors[0].path, 'emitters[0].end');
  assert.match(r3.errors[0].source!, /core\.test\.ts:\d+:\d+$/);
});

test('formatScene 输出可被 JSON.parse 还原且以换行结尾', () => {
  const s = minimal();
  const text = formatScene(s);
  assert.deepEqual(JSON.parse(text), s);
  assert.ok(text.endsWith('}\n'));
});

test('方块光和晴天参数可通过脚本往返，越界输入保留错误路径', () => {
  const b = new SceneBuilder('unit.world', 1, 40, new Rng(1));
  const scene = minimal();
  b.camera(scene.camera);
  b.environment({ ...scene.environment, timeOfDay: 18000, gamma: 0.5, groundHalfExtent: 0, clouds: false, groundMaterial: 'stone_bricks' });
  b.box([-1, 0, -1], [1, 1, 1], [1, 1, 1], { lightEmission: 15 });
  const doc = b.toScene();
  assert.equal(doc.blocks[0].lightEmission, 15);
  assert.equal(doc.environment.clouds, false);
  assert.equal(doc.environment.groundHalfExtent, 0);
  assert.equal(doc.environment.timeOfDay, 18000);
  assert.equal(doc.environment.groundMaterial, 'stone_bricks');
  assert.ok(validateScene(doc).ok);
  doc.blocks[0].lightEmission = 16;
  assert.ok(validateScene(doc).errors.some(e => e.path === 'blocks[0].lightEmission'));
});
