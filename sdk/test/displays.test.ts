import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
  buildEffect,
  checkInputSize,
  collisionDensity,
  composeEuler,
  defineEffect,
  displayPoseAt,
  eulerToMatrix,
  formatScene,
  LIMITS,
  loadEffect,
  matrixToEuler,
  unwrapEuler,
  validateScene,
} from '../src/index.ts';
import type { BuildResult, Scene } from '../src/index.ts';

const base = (): Scene => ({
  version: 1,
  id: 'unit.disp',
  seed: 1,
  durationTicks: 40,
  camera: { eye: [0, 2, 8], target: [0, 1, 0], fov: 50 },
  environment: { sky: [0.1, 0.1, 0.2], ground: [0.2, 0.2, 0.2] },
  blocks: [],
  emitters: [],
  displays: [{ id: 'gear', color: [0.8, 0.6, 0.2], keyframes: [{ tick: 0, translation: [0, 2, 0] }, { tick: 40, translation: [0, 2, 0], rotation: [0, 360, 0] }] }],
});

const codes = (r: { errors: { code: string; path: string }[] }) => r.errors.map((e) => `${e.code}@${e.path}`);

test('纯展示体场景：通过、零警告（不再报 no_emitters / not_checked）；真正空场景仍提示', () => {
  const r = validateScene(base());
  assert.equal(r.ok, true, JSON.stringify(r.errors));
  assert.deepEqual(r.warnings, []);
  assert.equal(r.stats!.displays, 1);
  assert.equal(r.stats!.keyframes, 2);
  const still = base();
  still.displays![0].keyframes = [{ tick: 0, translation: [0, 2, 0] }];
  assert.deepEqual(validateScene(still).warnings, [], '单关键帧的静态展示体也算内容，不报 long_tail/no_emitters');
  const empty = { ...base(), displays: [] };
  assert.deepEqual(validateScene(empty).warnings.map((w) => w.code), ['no_emitters']);
  const { displays: _d, ...noDisplays } = base();
  assert.deepEqual(validateScene(noDisplays).warnings.map((w) => w.code), ['no_emitters']);
});

test('displays 字段校验与 core 同码同路径', () => {
  const cases: [(s: Record<string, any>) => void, string][] = [
    [(s) => delete s.displays[0].keyframes, 'missing_field@displays[0].keyframes'],
    [(s) => delete s.displays[0].id, 'missing_field@displays[0].id'],
    [(s) => (s.displays[0].id = 'bad id'), 'invalid_value@displays[0].id'],
    [(s) => s.displays.push({ ...s.displays[0] }), 'duplicate_id@displays[1].id'],
    [(s) => (s.displays[0].keyframes = []), 'out_of_range@displays[0].keyframes'],
    [(s) => (s.displays[0].keyframes[1].tick = 0), 'invalid_order@displays[0].keyframes[1].tick'],
    [(s) => (s.displays[0].keyframes[1].tick = LIMITS.maxKeyTick + 1), 'out_of_range@displays[0].keyframes[1].tick'],
    [(s) => (s.displays[0].keyframes[1].scale = [1, 1025, 1]), 'out_of_range@displays[0].keyframes[1].scale[1]'],
    [(s) => (s.displays[0].keyframes[1].rotation = [0, 1e5 + 1, 0]), 'out_of_range@displays[0].keyframes[1].rotation[1]'],
    [(s) => (s.displays[0].size = [1, 0, 1]), 'out_of_range@displays[0].size[1]'],
    [(s) => (s.displays[0].keyframes[0].ease = 'bounce'), 'invalid_value@displays[0].keyframes[0].ease'],
    [(s) => delete s.displays[0].keyframes[0].translation, 'missing_field@displays[0].keyframes[0].translation'],
    [(s) => (s.displays = Array.from({ length: LIMITS.maxDisplays + 1 }, (_, i) => ({ ...s.displays[0], id: `d${i}` }))), 'limit_exceeded@displays'],
    [(s) => (s.displays[0].keyframes = Array.from({ length: LIMITS.maxKeyframesPerTrack + 1 }, (_, i) => ({ tick: i, translation: [0, 0, 0] }))), 'limit_exceeded@displays[0].keyframes'],
    [
      (s) =>
        (s.displays = Array.from({ length: 65 }, (_, d) => ({
          id: `d${d}`,
          color: [1, 1, 1],
          keyframes: Array.from({ length: 1024 }, (_, i) => ({ tick: i, translation: [0, 0, 0] })),
        }))),
      'limit_exceeded@',
    ],
  ];
  for (const [mutate, expect] of cases) {
    const s = base() as unknown as Record<string, any>;
    mutate(s);
    const r = validateScene(s, { collapse: false });
    assert.equal(r.ok, false, expect);
    assert.ok(codes(r).includes(expect), `期望 ${expect}，实际 ${codes(r)}`);
  }
  // 合法边界：scale 0 与负值、rotation ±1e5、单轨 1024 帧
  const ok = base() as unknown as Record<string, any>;
  ok.displays[0].keyframes[1].scale = [0, -1024, 1024];
  ok.displays[0].keyframes[1].rotation = [-1e5, 1e5, 0];
  ok.displays.push({ id: 'dense', color: [1, 1, 1], keyframes: Array.from({ length: 1024 }, (_, i) => ({ tick: i, translation: [0, 0, 0] })) });
  assert.equal(validateScene(ok).ok, true, JSON.stringify(validateScene(ok).errors));
});

test('attach：错误挂点报 unknown_reference；displays 本身有错时与 core 一样不再追报', () => {
  const em = { kind: 'ring', start: 0, end: 10, position: [0, 0, 0], color: [1, 1, 1], count: 1, radius: 0.5, speed: 0.1, lifetime: 10, size: 0.1, gravity: 0 };
  const s = base() as unknown as Record<string, any>;
  s.emitters = [{ ...em, attach: 'gear' }, { ...em, attach: 'nope' }];
  assert.deepEqual(codes(validateScene(s)), ['unknown_reference@emitters[1].attach']);
  s.displays[0].color = [2, 0, 0];
  assert.deepEqual(codes(validateScene(s)), ['out_of_range@displays[0].color[0]']);
  s.emitters[1].attach = 3;
  assert.ok(codes(validateScene(s)).includes('wrong_type@emitters[1].attach'));
});

test('预算边界与 core 一致：发射器 4096/4097、end/start 范围、未取整峰值、碰撞工作量、输入大小', () => {
  const em = { kind: 'burst', start: 0, end: 1, position: [0, 1, 0], color: [1, 1, 1], count: 1, radius: 0.5, speed: 0.1, lifetime: 1, size: 0.1, gravity: 0 };
  const s = base() as unknown as Record<string, any>;
  for (const [n, ok] of [[257, true], [4096, true], [4097, false]] as const) {
    s.emitters = Array.from({ length: n }, () => ({ ...em }));
    const r = validateScene(s);
    assert.equal(r.ok, ok, `${n}: ${codes(r)}`);
    if (!ok) assert.deepEqual(codes(r), ['limit_exceeded@emitters']);
  }
  s.emitters = [{ ...em, end: 0 }];
  assert.deepEqual(codes(validateScene(s)), ['out_of_range@emitters[0].end']);
  s.emitters = [{ ...em, start: 41, end: 40 }];
  assert.ok(codes(validateScene(s)).includes('out_of_range@emitters[0].start'));
  // 峰值 500.001×400 ≈ 200000.4 > 200000：先取整再比较会漏报
  s.durationTicks = 400;
  s.emitters = [{ ...em, count: 500.001, end: 400, lifetime: 399 }];
  assert.deepEqual(codes(validateScene(s)), ['limit_exceeded@emitters']);
  // 碰撞：22 个重叠的大方块（各跨 72 格）× 9.5e8 碰撞步 > 2e10，峰值与步数都在预算内
  s.durationTicks = 5000;
  s.blocks = Array.from({ length: 22 }, () => ({ position: [0, 0, 0], size: [20, 2, 20], color: [0.5, 0.5, 0.5] }));
  assert.equal(collisionDensity(s.blocks), 22);
  s.emitters = [{ ...em, end: 5000, count: 190, lifetime: 1000 }];
  let r = validateScene(s);
  assert.ok(r.stats!.collisionWork > LIMITS.maxCollisionWork);
  assert.deepEqual(codes(r), ['limit_exceeded@blocks']);
  s.emitters[0].collide = false;
  assert.equal(validateScene(s).ok, true);
  s.emitters[0].collide = true;
  s.blocks.forEach((b: Record<string, unknown>) => (b.collide = false));
  r = validateScene(s);
  assert.equal(r.ok, true, JSON.stringify(r.errors));
  assert.equal(r.stats!.collisionDensity, 1);
  assert.equal(checkInputSize('x'.repeat(LIMITS.maxInputBytes)), undefined);
  assert.equal(checkInputSize('é'.repeat(LIMITS.maxInputBytes / 2 + 1))?.code, 'input_too_large');
});

test('构建器：display 句柄、path 首尾相接与展开角度、attach 句柄、脚本行定位', () => {
  const fx = defineEffect({
    id: 'disp-unit',
    title: 't',
    params: {},
    durationTicks: 40,
    build(s) {
      s.camera({ eye: [0, 2, 8], target: [0, 1, 0], fov: 50 });
      s.environment({ sky: [0, 0, 0], ground: [0.1, 0.1, 0.1] });
      const hub = s.display('hub', { color: [1, 0.5, 0], size: [0.5, 0.5, 0.5] });
      hub.key(0, { translation: [0, 1, 0], rotation: [0, -170, 0] }).hold(10);
      hub.path(10, 30, (t) => ({ translation: [t, 1, 0], rotation: [0, -170 - 40 * t, 0] }), { keys: 5 });
      hub.path(30, 40, (t) => ({ translation: [1, 1 + t, 0], rotation: [0, 170, 0] }), { keys: 2, ease: 'smooth' });
      s.ring({ start: 0, end: 20, attach: hub, count: 2, collide: false });
    },
  });
  const r = buildEffect(fx);
  assert.equal(r.ok, true, JSON.stringify(r.errors));
  assert.deepEqual(r.warnings, []);
  const d = r.scene!.displays![0];
  assert.deepEqual(d.keyframes.map((k) => k.tick), [0, 10, 15, 20, 25, 30, 40]);
  // 第二段 path 的首帧覆盖 tick 30；170° 被展开为 -190°，不会反向转一圈
  assert.deepEqual(d.keyframes.map((k) => k.rotation![1]), [-170, -170, -180, -190, -200, -190, -190]);
  assert.equal(d.keyframes[5].ease, 'smooth');
  assert.equal(r.scene!.emitters[0].attach, 'hub');
  assert.deepEqual(JSON.parse(r.json!), r.scene);
  assert.equal(formatScene(r.scene!), r.json);
  assert.deepEqual(displayPoseAt(d, 5), { translation: [0, 1, 0], rotation: [0, -170, 0], scale: [1, 1, 1] });

  const bad = defineEffect({
    ...fx,
    build(s) {
      fx.build(s, {} as never, s.rng);
      s.display('late', { color: [1, 1, 1] }).key(10, { translation: [0, 0, 0] }).key(5, { translation: [0, 0, 0] });
    },
  });
  const b = buildEffect(bad);
  assert.equal(b.ok, false);
  const order = b.errors.find((e) => e.code === 'invalid_order')!;
  assert.equal(order.path, 'displays[1].keyframes[1].tick');
  assert.match(order.source!, /displays\.test\.ts:\d+:\d+$/);
  const ghost = defineEffect({
    ...fx,
    build(s) {
      fx.build(s, {} as never, s.rng);
      s.burst({ start: 0, attach: 'ghost' });
    },
  });
  const g = buildEffect(ghost);
  const ref = g.errors.find((e) => e.code === 'unknown_reference')!;
  assert.equal(ref.path, 'emitters[1].attach');
  assert.match(ref.hint!, /hub/);
  assert.match(ref.source!, /displays\.test\.ts/);
});

test('displayPoseAt 与 core anim::sample 语义一致（钳制、step、smooth、关键帧处取新值）', () => {
  const d = {
    keyframes: [
      { tick: 10, translation: [0, 0, 0] as [number, number, number], ease: 'linear' as const },
      { tick: 20, translation: [10, 0, 0] as [number, number, number], ease: 'smooth' as const },
      { tick: 30, translation: [0, 0, 0] as [number, number, number], ease: 'step' as const },
      { tick: 40, translation: [5, 0, 0] as [number, number, number] },
    ],
  };
  const x = (t: number) => displayPoseAt(d, t).translation[0];
  assert.equal(x(0), 0);
  assert.equal(x(15), 5);
  assert.equal(x(25), 5);
  assert.ok(x(22) > 8);
  assert.equal(x(39.99), 0);
  assert.equal(x(40), 5);
  assert.equal(x(99), 5);
});

test('欧拉角工具：与 core 的 Rz·Ry·Rx 约定一致，组合与展开正确', () => {
  const close = (a: number[], b: number[]) => a.every((v, i) => Math.abs(v - b[i]) < 1e-9);
  for (const e of [[10, 20, 30], [-170, 80, 45], [0, -89, 179]] as [number, number, number][]) {
    const m = eulerToMatrix(e);
    assert.ok(close(eulerToMatrix(matrixToEuler(m)).flat(), m.flat()), JSON.stringify(e));
  }
  const ry90 = eulerToMatrix([0, 90, 0]);
  assert.ok(close([ry90[0][0], ry90[2][0]], [0, -1]), 'Ry(90) 把 +X 转到 -Z');
  assert.ok(close(composeEuler([0, 0, 30], [0, 40, 0]), [0, 40, 30]));
  assert.deepEqual(unwrapEuler([0, 350, -170], [0, -5, 175]), [0, 355, -185]);
});

test('示例 star-astrolabe：零发射器、全部变体与极值参数合法且零警告、预算内、可重现', async () => {
  const { effect } = await loadEffect('star-astrolabe');
  assert.ok(effect);
  const jobs = [{}, { variant: 'nocturne' }, { variant: 'jade' }, { variant: 'swift' }, { params: { rings: 4, density: 1.2, speed: 2, tilt: 1.3 } }, { params: { rings: 2, density: 0.6, speed: 0.5, tilt: 0.4 } }];
  for (const job of jobs) {
    const r: BuildResult = buildEffect(effect, job);
    assert.equal(r.ok, true, `${JSON.stringify(job)}: ${JSON.stringify(r.errors)}`);
    assert.deepEqual(r.warnings, [], JSON.stringify(job));
    assert.equal(r.scene!.emitters.length, 0);
    const st = r.manifest.stats!;
    assert.ok(st.displays >= 60 && st.displays <= LIMITS.maxDisplays, `displays ${st.displays}`);
    assert.ok(st.keyframes <= LIMITS.maxKeyframesTotal);
    assert.equal(checkInputSize(r.json!), undefined);
    assert.equal(buildEffect(effect, job).json, r.json);
  }
  assert.deepEqual(buildEffect(effect).manifest.phases.map((p) => p.name), ['展开', '运转', '收束']);
});
