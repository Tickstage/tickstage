import { test } from 'node:test';
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { existsSync, mkdtempSync, writeFileSync } from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import {
  axisAngleMatrix,
  buildEffect,
  curve,
  defineEffect,
  displayPoseAt,
  eulerToMatrix,
  loadEffect,
  matrixToEulerNear,
  matrixToQuat,
  mulMat3,
  quatFromAxisAngle,
  quatFromEuler,
  quatMul,
  quatSlerp,
  quatToMatrix,
  rotateVec,
  rotationAngleDeg,
  spinDeg,
  stagger,
  STUDIO_ROOT,
  validateScene,
  variantNames,
} from '../src/index.ts';
import { Rng, SceneBuilder } from '../src/index.ts';
import type { BuildResult, Mat3, Rig, Vec3 } from '../src/index.ts';

const near = (a: number, b: number, eps = 1e-9, msg = '') => assert.ok(Math.abs(a - b) <= eps, `${msg} ${a} ≉ ${b}`);
const nearV = (a: readonly number[], b: readonly number[], eps = 1e-9, msg = '') => a.forEach((x, i) => near(x, b[i], eps, `${msg}[${i}]`));
const nearM = (a: Mat3, b: Mat3, eps = 1e-9) => a.forEach((row, i) => nearV(row, b[i], eps, `m${i}`));

/** 用一个最小效果包住 rig 脚本 */
function rigEffect(body: (s: SceneBuilder) => void, extra: Record<string, unknown> = {}) {
  return defineEffect({
    id: 'rig-unit',
    title: 'rig',
    params: {},
    durationTicks: 80,
    ...extra,
    build(s) {
      s.camera({ eye: [0, 4, 12], target: [0, 2, 0], fov: 50 });
      s.environment({ sky: [0.1, 0.1, 0.2], ground: [0.2, 0.2, 0.2] });
      body(s);
    },
  });
}
const codes = (r: BuildResult) => r.errors.map((e) => e.code);
const SIM = process.env.STUDIO_SIM ?? path.join(STUDIO_ROOT, 'target/debug/studio-sim');
const skipSim = existsSync(SIM) ? false : `未找到 ${SIM}`;


test('坐标约定：右手系 Y 向上，正角按右手定则；欧拉 R = Rz·Ry·Rx', () => {
  nearV(rotateVec(eulerToMatrix([0, 90, 0]), [1, 0, 0]), [0, 0, -1], 1e-12, '+Y 90°: +X→−Z');
  nearV(rotateVec(eulerToMatrix([0, 90, 0]), [0, 0, 1]), [1, 0, 0], 1e-12, '+Y 90°: +Z→+X');
  nearV(rotateVec(eulerToMatrix([90, 0, 0]), [0, 1, 0]), [0, 0, 1], 1e-12, '+X 90°: +Y→+Z');
  nearV(rotateVec(eulerToMatrix([90, 0, 0]), [0, 0, 1]), [0, -1, 0], 1e-12, '+X 90°: +Z→−Y（+Z 端下沉）');
  nearV(rotateVec(eulerToMatrix([0, 0, 90]), [1, 0, 0]), [0, 1, 0], 1e-12, '+Z 90°: +X→+Y');
  const e: Vec3 = [30, -50, 70];
  nearM(eulerToMatrix(e), mulMat3(mulMat3(axisAngleMatrix([0, 0, 1], 70), axisAngleMatrix([0, 1, 0], -50)), axisAngleMatrix([1, 0, 0], 30)), 1e-12);
});

test('四元数：与矩阵组合一致、往返、最短弧 slerp', () => {
  const a: Vec3 = [20, 75, -40];
  const b: Vec3 = [-110, 10, 160];
  nearM(quatToMatrix(quatFromEuler(a)), eulerToMatrix(a), 1e-12);
  nearM(quatToMatrix(quatMul(quatFromEuler(a), quatFromEuler(b))), mulMat3(eulerToMatrix(a), eulerToMatrix(b)), 1e-12);
  nearM(quatToMatrix(matrixToQuat(eulerToMatrix(b))), eulerToMatrix(b), 1e-12);
  const q0 = quatFromAxisAngle([0, 1, 0], 10);
  const q1 = quatFromAxisAngle([0, 1, 0], 350); // 最短弧走 −20°，不是 +340°
  near(rotationAngleDeg(quatToMatrix(quatSlerp(q0, q1, 0.5)), eulerToMatrix([0, 0, 0])), 0, 1e-9);
  near(rotationAngleDeg(eulerToMatrix([0, 0, 0]), eulerToMatrix([0, 37, 0])), 37, 1e-9);
});

test('matrixToEulerNear：多圈连续展开、等价双解、万向锁穿越都不跳变', () => {
  let prev: Vec3 | undefined;
  for (let t = 0; t <= 1440; t += 5) {
    // 倾斜 30° 的环绕自身法线转 4 圈：分量都非线性
    const m = mulMat3(eulerToMatrix([30, 0, 0]), axisAngleMatrix([0, 1, 0], t));
    const e = matrixToEulerNear(m, prev);
    nearM(eulerToMatrix(e), m, 1e-9);
    if (prev) assert.ok(Math.max(...e.map((v, i) => Math.abs(v - prev![i]))) < 20, `t=${t} 跳变 ${e} vs ${prev}`);
    prev = e;
  }
  assert.ok(Math.abs(prev![1]) > 1000 || Math.abs(prev![0]) > 1000 || Math.abs(prev![2]) > 1000, '多圈累计而非回绕');
  // 局部 X 绕 Z 轴转过竖直方向，再绕 Y 转过 ±Z（万向锁）
  prev = undefined;
  for (let t = 0; t <= 360; t += 2) {
    const m = mulMat3(axisAngleMatrix([1, 0, 0], 15), axisAngleMatrix([0, 1, 0], t));
    const e = matrixToEulerNear(m, prev);
    nearM(eulerToMatrix(e), m, 1e-9);
    if (prev) assert.ok(Math.max(...e.map((v, i) => Math.abs(v - prev![i]))) < 90, `万向锁附近 t=${t} 跳变`);
    prev = e;
  }
  const lock = eulerToMatrix([10, 90, 0]);
  nearM(eulerToMatrix(matrixToEulerNear(lock, [40, 80, 0])), lock, 1e-9);
});

test('时间工具：stagger 错峰、curve 分段、spinDeg 不取模', () => {
  near(stagger(0, 0, 4, 0, 40, 0.5), 0);
  near(stagger(20, 0, 4, 0, 40, 0.5), 1);
  near(stagger(20, 3, 4, 0, 40, 0.5), 0);
  near(stagger(40, 3, 4, 0, 40, 0.5), 1);
  const c = curve([[0, 1], [10, 3], [20, 3]]);
  near(c(-5), 1);
  near(c(5), 2);
  near(c(25), 3);
  near(spinDeg(200, 90), 900);
  assert.throws(() => curve([[0, 1], [0, 2]]), /tick 必须大于/);
});

test('层级求值：pivot 铰点固定、三层嵌套、inherit yaw / none / scale', () => {
  let rig!: Rig;
  const e = rigEffect((s) => {
    rig = s.rig('r');
    const root = rig.node('root', { pose: (t) => ({ translation: [1, 2, 3], rotation: [0, t, 0], scale: 2 }) });
    const mid = rig.node('mid', { parent: root, pose: (t) => ({ translation: [1, 0, 0], rotation: [0, 0, t / 2] }) });
    rig.part('leaf', { parent: mid, color: [1, 1, 1], size: [0.2, 0.2, 1], pose: (t) => ({ translation: [0, 0, 1], pivot: [0, 0, -0.5], rotation: [-t, 0, 0] }) });
    rig.part('yaw', { parent: mid, inherit: { rotation: 'yaw' }, color: [1, 1, 1], pose: { translation: [0, 1, 0] } });
    rig.part('pos', { parent: mid, inherit: { rotation: 'none', scale: false }, color: [1, 1, 1], pose: { translation: [0, 1, 0] } });
  });
  const r = buildEffect(e);
  assert.equal(r.ok, true, JSON.stringify(r.errors));
  for (const tick of [0, 13.25, 47.5]) {
    const R0 = eulerToMatrix([0, tick, 0]);
    const R1 = mulMat3(R0, eulerToMatrix([0, 0, tick / 2]));
    const midT = [1 + 2 * rotateVec(R0, [1, 0, 0])[0], 2 + 2 * rotateVec(R0, [1, 0, 0])[1], 3 + 2 * rotateVec(R0, [1, 0, 0])[2]];
    const leaf = rig.worldAt('leaf', tick);
    nearM(leaf.rotation, mulMat3(R1, eulerToMatrix([-tick, 0, 0])), 1e-9);
    nearV(leaf.scale, [2, 2, 2]);
    // 铰点（局部 [0,0,−0.5]）不随开合移动：= mid 坐标系中 translation+pivot = [0,0,0.5]
    const hinge = rig.nodes.get('leaf')!.pointAt(tick, [0, 0, -0.5]);
    const hingeExpect = rotateVec(R1, [0, 0, 1]);
    nearV(hinge, [midT[0] + hingeExpect[0], midT[1] + hingeExpect[1], midT[2] + hingeExpect[2]], 1e-9, 'hinge');
    const yaw = rig.worldAt('yaw', tick);
    nearM(yaw.rotation, R0, 1e-9); // 只取父级 yaw：mid 的绕 Z 倾斜被丢掉
    const pos = rig.worldAt('pos', tick);
    nearM(pos.rotation, eulerToMatrix([0, 0, 0]), 1e-12);
    nearV(pos.scale, [1, 1, 1]);
    nearV(pos.translation, [midT[0], midT[1] + 1, midT[2]], 1e-9, 'pos-follow');
  }
});

test('烘焙：用 core 插值语义在小数 tick 复核误差 ≤ 容差；多圈匀速按两种语义插帧且每段 < 170°', () => {
  let rig!: Rig;
  const e = rigEffect((s) => {
    rig = s.rig('r', { tolerance: { position: 0.01, rotationDeg: 1 } });
    const root = rig.node('root', { pose: (t) => ({ translation: [0, 3, 0], rotation: [20, 0, 0], spin: { axis: [0, 1, 0], deg: spinDeg(t, 120) } }) });
    for (let i = 0; i < 4; i++) {
      const arm = rig.node(`arm${i}`, { parent: root, pose: { rotation: [0, i * 90, 0] } });
      rig.part(`p${i}`, { parent: arm, color: [1, 0.5, 0.5], size: [0.3, 0.05, 1.2], pose: (t) => ({ translation: [0, 0, 1], pivot: [0, 0, -0.6], rotation: [-70 * stagger(t, i, 4, 5, 60, 0.5, 'inOutSine'), 0, 0] }) });
    }
    rig.part('spinner', { color: [1, 1, 1], pose: (t) => ({ translation: [3, 1, 0], rotation: [0, spinDeg(t, 360), 0] }) });
  });
  const r = buildEffect(e);
  assert.equal(r.ok, true, JSON.stringify(r.errors));
  const rep = r.manifest.rigs![0];
  assert.ok(rep.preview.position <= 0.01 && rep.slerp.position <= 0.01, JSON.stringify(rep.preview));
  const spinner = r.scene!.displays!.find((d) => d.id === 'r.spinner')!;
  // 预览语义两帧就够；但最短弧插值会把 0→1440° 走成 0°，所以按两种语义都满足容差，每段 < 170°
  assert.ok(spinner.keyframes.length >= 9 && spinner.keyframes.length <= 16, `关键帧 ${spinner.keyframes.length}`);
  assert.equal(spinner.keyframes.at(-1)!.rotation![1], 360 * 4, '4 秒 4 圈 → 1440°，不回绕');
  for (let i = 1; i < spinner.keyframes.length; i++) {
    const step = spinner.keyframes[i].rotation![1] - spinner.keyframes[i - 1].rotation![1];
    assert.ok(step > 0 && step < 170, `第 ${i} 段 ${step}°`);
  }
  for (const d of r.scene!.displays!) {
    const node = d.id.slice(2);
    const size = rig.nodes.get(node)!.part!.size;
    for (let tick = 0; tick <= 80; tick += 0.37) {
      const k = displayPoseAt(d, tick);
      const w = rig.worldAt(node, tick);
      const R = eulerToMatrix(k.rotation);
      for (const c of [[-0.5, -0.5, -0.5], [0.5, 0.5, 0.5], [0.5, -0.5, 0.5]] as Vec3[]) {
        const loc = (s: Vec3): Vec3 => [c[0] * size[0] * s[0], c[1] * size[1] * s[1], c[2] * size[2] * s[2]];
        const a = rotateVec(R, loc(k.scale));
        const b = rotateVec(w.rotation, loc(w.scale));
        const err = Math.hypot(k.translation[0] + a[0] - w.translation[0] - b[0], k.translation[1] + a[1] - w.translation[1] - b[1], k.translation[2] + a[2] - w.translation[2] - b[2]);
        assert.ok(err <= 0.01 + 2e-4, `${d.id} tick ${tick} 角点误差 ${err}`);
      }
    }
  }
});

test('诊断：循环、未知父级、重复 id、剪切、非有限值、rotation+quat、无载体挂点，都拒绝且定位到脚本行', () => {
  const cases: [string, (s: SceneBuilder) => void][] = [
    ['rig_cycle', (s) => { const r = s.rig('r'); r.part('a', { parent: 'b', color: [1, 1, 1] }); r.node('b', { parent: 'a' }); }],
    ['rig_unknown_parent', (s) => { s.rig('r').part('a', { parent: 'ghost', color: [1, 1, 1] }); }],
    ['rig_duplicate_id', (s) => { const r = s.rig('r'); r.part('a', { color: [1, 1, 1] }); r.part('a', { color: [1, 1, 1] }); }],
    ['rig_shear', (s) => { const r = s.rig('r'); const g = r.node('g', { pose: { scale: [2, 1, 1] } }); r.part('a', { parent: g, color: [1, 1, 1], pose: { rotation: [0, 0, 30] } }); }],
    ['rig_nonfinite', (s) => { s.rig('r').part('a', { color: [1, 1, 1], pose: (t) => ({ translation: [0, t > 10 ? NaN : 0, 0] }) }); }],
    ['rig_invalid_pose', (s) => { s.rig('r').part('a', { color: [1, 1, 1], pose: { rotation: [0, 1, 0], quat: [0, 0, 0, 1] } }); }],
    ['rig_attach_no_geometry', (s) => { const r = s.rig('r'); const g = r.node('g'); r.part('a', { parent: g, color: [1, 1, 1] }); s.ring({ start: 0, end: 10, attach: g }); }],
  ];
  for (const [code, body] of cases) {
    const r = buildEffect(rigEffect(body));
    assert.equal(r.ok, false, code);
    const hit = r.errors.find((e) => e.code === code);
    assert.ok(hit, `${code}: ${JSON.stringify(r.errors)}`);
    assert.match(hit.source ?? '', /rig\.test\.ts:\d+:\d+/, `${code} 定位到脚本行`);
  }
  // 非均匀缩放与轴对齐旋转可以表示（不误报）
  const ok = buildEffect(rigEffect((s) => { const r = s.rig('r'); const g = r.node('g', { pose: { scale: [2, 1, 3] } }); r.part('a', { parent: g, color: [1, 1, 1], pose: { rotation: [0, 90, 0] } }); }));
  assert.equal(ok.ok, true, JSON.stringify(ok.errors));
  nearV(ok.scene!.displays![0].keyframes[0].scale!, [3, 1, 2], 1e-9);
});

test('预算与采样不足：给出实际误差与预算，不静默降级', () => {
  const budget = buildEffect(rigEffect((s) => {
    s.rig('r', { maxKeysPerPart: 4 }).part('a', { color: [1, 1, 1], size: [0.2, 0.2, 2], pose: (t) => ({ translation: [0, 2, 0], rotation: [30 * Math.sin(t / 4), 0, 0] }) });
  }));
  assert.deepEqual(codes(budget), ['rig_budget']);
  assert.match(budget.errors[0].message, /用满 4 个关键帧.*预览误差 [\d.]+ 方块/);
  const fast = buildEffect(rigEffect((s) => {
    s.rig('r').part('a', { color: [1, 1, 1], size: [0.2, 0.2, 2], pose: (t) => ({ translation: [0, 2, 0], rotation: [20, 0, 0], spin: { axis: [1, 1, 0], deg: spinDeg(t, 900) } }) });
  }));
  assert.ok(codes(fast).includes('rig_undersampled'), JSON.stringify(fast.errors));
  // 显式放宽容差即可通过，并在报告里写出实际误差
  const loose = buildEffect(rigEffect((s) => {
    s.rig('r', { tolerance: { position: 0.5, rotationDeg: 30 } }).part('a', { color: [1, 1, 1], size: [0.2, 0.2, 2], pose: (t) => ({ translation: [0, 2, 0], rotation: [20, 0, 0], spin: { axis: [1, 1, 0], deg: spinDeg(t, 900) } }) });
  }));
  assert.equal(loose.ok, true, JSON.stringify(loose.errors));
  assert.ok(loose.manifest.rigs![0].preview.rotationDeg > 2);
});

test('交付目标：Paper 上限只在显式声明时阻断；未声明时写进 manifest.delivery 且不警告', () => {
  const many = (s: SceneBuilder) => {
    const r = s.rig('r');
    for (let i = 0; i < 70; i++) r.part(`p${i}`, { color: [1, 1, 1], pose: { translation: [i % 10, 1, Math.floor(i / 10)] } });
  };
  const plain = buildEffect(rigEffect(many));
  assert.equal(plain.ok, true);
  assert.deepEqual(plain.warnings, []);
  assert.deepEqual(plain.manifest.targets, ['preview']);
  assert.equal(plain.manifest.delivery!.paper.fits, false);
  assert.equal(plain.manifest.delivery!.paper.usage.entities, 70);
  const paper = buildEffect(rigEffect(many, { targets: ['preview', 'paper'] }));
  assert.equal(paper.ok, false);
  assert.deepEqual(codes(paper), ['target_limit']);
  assert.match(paper.errors[0].message, /70 个，超过打包器实体上限 64/);
  const override = buildEffect(rigEffect(many), { targets: ['paper'] });
  assert.equal(override.ok, false);
  const far = buildEffect(rigEffect((s) => { s.rig('r').part('a', { color: [1, 1, 1], pose: { translation: [80, 1, 0] } }); }, { targets: ['paper'] }));
  assert.deepEqual(codes(far), ['target_limit']);
  assert.equal(far.errors[0].path, 'displays[0].keyframes[0].translation');
  assert.throws(() => buildEffect(rigEffect(() => {}, { targets: ['bedrock'] })).errors.forEach((e) => { throw new Error(e.message); }), /未知交付目标/);
});

test('挂点：发射器挂到 rig 部件 → attach 为烘焙出的展示体 id；直接用 SceneBuilder 也会烘焙', () => {
  const r = buildEffect(rigEffect((s) => {
    const rig = s.rig('r');
    const g = rig.node('g', { pose: (t) => ({ translation: [0, 2, 0], rotation: [0, spinDeg(t, 90), 0] }) });
    const lamp = rig.part('lamp', { parent: g, color: [1, 0.8, 0.3], size: [0.3, 0.3, 0.3], pose: { translation: [1.5, 0, 0] } });
    assert.equal(s.displayCount, 1, '未烘焙的部件计入 displayCount');
    s.ring({ start: 0, end: 40, attach: lamp, position: [0, 0.4, 0], count: 1, lifetime: 10 });
  }));
  assert.equal(r.ok, true, JSON.stringify(r.errors));
  assert.equal(r.scene!.emitters[0].attach, 'r.lamp');
  assert.ok(r.scene!.displays!.some((d) => d.id === 'r.lamp'));
  if (!skipSim) {
    const f = path.join(mkdtempSync(path.join(os.tmpdir(), 'rig-attach-')), 'attach.json');
    writeFileSync(f, r.json!);
    assert.equal(JSON.parse(execFileSync(SIM, ['validate', f, '--strict'], { encoding: 'utf8' })).ok, true);
  }
  const direct = new SceneBuilder('direct', 1, 40, new Rng(1));
  direct.rig('r').part('a', { color: [1, 1, 1], pose: (t) => ({ translation: [t / 10, 1, 0] }) });
  assert.equal(direct.toScene().displays?.length, 1, 'toScene() 自动烘焙，不会静默丢掉部件');
  assert.ok(direct.rigs[0].report);
});

test('烘焙采样量有上限，超出时报 rig_options 而不是耗尽内存', () => {
  const r = buildEffect(rigEffect((s) => {
    const rig = s.rig('r', { checksPerTick: 16 });
    for (let i = 0; i < 64; i++) rig.part(`p${i}`, { color: [1, 1, 1], pose: { translation: [i % 8, 1, 0] } });
  }, { durationTicks: 12000 }));
  assert.ok(codes(r).includes('rig_options'), JSON.stringify(r.errors));
  assert.match(r.errors[0].message, /烘焙采样 \d+/);
});

// ---------- 原创样例：星莲机关 ----------
const lotus = (await loadEffect('astral-lotus')).effect!;

test('astral-lotus：全部变体与极值参数零警告、零粒子零方块、≤64 展示体、字节可重现、层级 ≥5', () => {
  for (const variant of variantNames(lotus)) {
    const r = buildEffect(lotus, { variant });
    assert.equal(r.ok, true, `${variant}: ${JSON.stringify(r.errors).slice(0, 500)}`);
    assert.deepEqual(r.warnings, []);
    assert.equal(buildEffect(lotus, { variant }).json, r.json);
    const sc = r.scene!;
    assert.equal(sc.emitters.length, 0);
    assert.equal(sc.blocks.length, 0);
    assert.ok(sc.displays!.length <= 64 && sc.displays!.length >= 40);
    assert.equal(r.manifest.delivery!.paper.fits, true);
    assert.ok(r.manifest.rigs![0].depth >= 5);
    assert.ok(sc.displays!.every((d) => d.keyframes.every((k) => Number.isInteger(k.tick))));
    assert.equal(validateScene(JSON.parse(r.json!)).ok, true);
  }
  for (const pick of ['min', 'max'] as const) {
    const params: Record<string, number | boolean> = {};
    for (const [k, spec] of Object.entries(lotus.params)) {
      if ((spec.type === 'number' || spec.type === 'int') && spec[pick] !== undefined) params[k] = spec[pick]!;
      if (spec.type === 'bool') params[k] = pick === 'max';
    }
    const r = buildEffect(lotus, { params });
    assert.equal(r.ok, true, `${pick}: ${JSON.stringify(r.errors).slice(0, 500)}`);
  }
});

// ---------- 与 core 联调：rig 的世界位姿 vs studio-sim frame 的 model 矩阵 ----------

test('core 约定对照：倾斜进动父级 × 90° 方位子级 × pivot 开合 × 多圈，在小数 tick 与 core model 矩阵一致', { skip: skipSim }, () => {
  let rig!: Rig;
  const tol = 0.01;
  const e = rigEffect((s) => {
    rig = s.rig('r', { tolerance: { position: tol, rotationDeg: 0.5 } });
    const root = rig.node('root', { pose: (t) => ({ translation: [1, 3, -2], rotation: [25, 0, -15], spin: { axis: [0, 1, 0], deg: spinDeg(t, 200) } }) });
    const arm = rig.node('arm', { parent: root, pose: { rotation: [0, 90, 0], translation: [0.5, 0, 0] } });
    rig.part('p', { parent: arm, color: [1, 0, 0], size: [0.4, 0.1, 1.5], pose: (t) => ({ translation: [0, 0, 1], pivot: [0, 0, -0.75], rotation: [-t, 0, 0], scale: [1, 1 + t / 80, 1] }) });
  });
  const r = buildEffect(e);
  assert.equal(r.ok, true, JSON.stringify(r.errors));
  const dir = mkdtempSync(path.join(os.tmpdir(), 'rig-conv-'));
  const f = path.join(dir, 'conv.json');
  writeFileSync(f, r.json!);
  for (const tick of [0, 7.25, 13.5, 33.75, 61.4, 80]) {
    const fr = JSON.parse(execFileSync(SIM, ['frame', f, '--tick', String(tick)], { encoding: 'utf8' }));
    const d = fr.displays.find((x: { id: string }) => x.id === 'r.p');
    const w = rig.worldAt('p', tick);
    const size = [0.4, 0.1, 1.5];
    let err = 0;
    for (let j = 0; j < 3; j++) for (let i = 0; i < 3; i++) err = Math.max(err, Math.abs(d.model[j * 4 + i] - w.rotation[i][j] * w.scale[j] * size[j]));
    for (let i = 0; i < 3; i++) err = Math.max(err, Math.abs(d.model[12 + i] - w.translation[i]));
    assert.ok(err <= tol, `tick ${tick}: model 偏差 ${err}`);
  }
});

test('astral-lotus 通过 studio-sim validate --strict', { skip: skipSim }, () => {
  const dir = mkdtempSync(path.join(os.tmpdir(), 'rig-lotus-'));
  for (const variant of variantNames(lotus)) {
    const f = path.join(dir, `${variant}.json`);
    writeFileSync(f, buildEffect(lotus, { variant }).json!);
    const out = JSON.parse(execFileSync(SIM, ['validate', f, '--strict'], { encoding: 'utf8' }));
    assert.equal(out.ok, true, `${variant}: ${JSON.stringify(out).slice(0, 400)}`);
  }
});
