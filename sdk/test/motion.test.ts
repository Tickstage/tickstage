import assert from 'node:assert/strict';
import { test } from 'node:test';
import {
  arcPath, bezier2, eulerToMatrix, follow, len, lerp3, polar, progress, rotateVec, sub, TAU, timeline, trail,
  type Vec3,
} from '../src/index.ts';

function near(actual: number, expected: number, tolerance = 1e-9) {
  assert.ok(Math.abs(actual - expected) <= tolerance, `${actual} ≠ ${expected} ± ${tolerance}`);
}

test('弧长取样与参数速度无关，折线合并停顿，拷贝复用的向量', () => {
  let calls = 0;
  const v: Vec3 = [0, 4, 1];
  const path = arcPath(u => {
    calls++;
    v[0] = 16 * Math.max(0, u - 0.5) ** 2;
    return v;
  }, 32);
  v[0] = 99;
  near(path.length, 4);
  for (const u of [0, 0.5, 0.03, 0.9, 1]) {
    near(path.at(u).position[0], 4 * u);
    assert.deepEqual(path.at(u).tangent, [1, 0, 0]);
  }
  assert.deepEqual(path.at(-1).position, [0, 4, 1]);
  assert.deepEqual(path.at(2).position, [4, 4, 1]);
  assert.equal(calls, 33);
});

test('弧长二次贝塞尔等距，切向稳定，乱序与改写返回值不影响结果', () => {
  const path = arcPath(u => bezier2([0, 0, 0], [1, 5, 3], [8, 1, 0], u));
  const frames = Array.from({ length: 41 }, (_, i) => path.at(i / 40));
  for (let i = 1; i < frames.length; i++) {
    near(len(sub(frames[i].position, frames[i - 1].position)), path.length / 40, 0.001);
    const { rotation, tangent } = frames[i];
    near(len(tangent), 1);
    near(len(sub(rotateVec(eulerToMatrix(rotation), [0, 0, 1]), tangent)), 0);
  }
  for (let i = 40; i >= 0; i--) {
    const pose = path.at(i / 40);
    pose.position.fill(99);
    pose.rotation.fill(99);
    pose.tangent.fill(99);
    assert.deepEqual(path.at(i / 40), frames[i]);
  }
});

test('全静止、折返和竖直切向有确定朝向', () => {
  const fixed = arcPath(() => [1, 2, 3]);
  assert.equal(fixed.length, 0);
  assert.deepEqual(fixed.at(1), { position: [1, 2, 3], rotation: [0, 0, 0], tangent: [0, 0, 1] });
  const turn = arcPath(u => [0, 0, Math.abs(u - 0.5)], 2);
  assert.equal(turn.at(0.499).tangent[2], -1);
  assert.equal(turn.at(0.5).tangent[2], 1);
  assert.deepEqual(turn.at(1), turn.at(0));
  const rise = arcPath(u => [Math.max(0, u - 0.5), u, 0], 2);
  near(rise.at(0).rotation[1], rise.at(0.001).rotation[1]);
  for (const sign of [-1, 1]) {
    assert.deepEqual(arcPath(u => [0, sign * u, 0], 1).at(0.4).rotation, [-90 * sign, 0, 0]);
  }
});

test('接近竖直但未经过极点时保持连续朝向，跨弦取样结果一致', () => {
  const path = arcPath(u => [(u - .5) ** 2, u, .001 * u], 255);
  let previous = path.at(.495);
  for (let i = 1; i <= 5000; i++) {
    const pose = path.at(.495 + i * .000002);
    assert.ok(len(sub(pose.rotation, previous.rotation)) < 1);
    near(len(sub(rotateVec(eulerToMatrix(pose.rotation), [0, 0, 1]), pose.tangent)), 0);
    previous = pose;
  }
});

test('水平与竖直双圈沿路展开角度，即使跨过极点也不回绕', () => {
  for (const vertical of [false, true]) {
    const path = arcPath(u => vertical ? [0, Math.sin(2 * TAU * u), Math.cos(2 * TAU * u)] : polar(1, 2 * TAU * u));
    const axis = vertical ? 0 : 1;
    near(path.length, 2 * TAU, 0.002);
    near(Math.abs(path.at(1).rotation[axis] - path.at(0).rotation[axis]), 720);
    near(len(sub(path.at(0).tangent, path.at(1).tangent)), 0);
    for (let i = 1; i <= 512; i++) {
      const { rotation, tangent } = path.at(i / 512);
      assert.ok(len(sub(rotation, path.at((i - 1) / 512).rotation)) < 2);
      near(len(sub(rotateVec(eulerToMatrix(rotation), [0, 0, 1]), tangent)), 0);
    }
  }
});

test('拖尾可读取任意类型的小数刻采样，起始前保持首帧', () => {
  const samples = trail(t => ({ t }), 4, 1.5);
  assert.deepEqual(samples(3.25), [{ t: 3.25 }, { t: 1.75 }, { t: 0.25 }, { t: 0 }]);
  assert.deepEqual(samples(-1), Array(4).fill({ t: 0 }));
});

test('临界阻尼的阶跃与解析解一致，欠阻尼回弹后收敛', () => {
  const goal = (t: number) => t < 1 ? 0 : 1;
  const critical = follow(goal, 60, { period: TAU, damping: 1 });
  const soft = follow(goal, 60, { period: 6, damping: 0.4 });
  for (let i = 0; i <= 60; i++) near(critical(i), 1 - (1 + i) * Math.exp(-i));
  assert.ok(soft(3) > 1.2);
  near(soft(60), 1);
  assert.equal(soft(-1), 0);
  assert.equal(soft(60.5), soft(60));
});

test('骨链嵌套跟随按整刻预烘焙，随机访问、子帧和多次读取不改变结果', () => {
  const calls: number[] = [];
  const v: Vec3 = [1, 0, 0];
  const base = follow(t => {
    calls.push(t);
    v[1] = t * 90;
    return v;
  }, 20);
  const tip = follow(base, 20);
  const pose = trail(tip, 3, 0.5);
  assert.ok(tip(10)[1] < base(10)[1] && tip(10)[1] > 360);
  const frames = pose(12);
  assert.deepEqual(frames[1], lerp3(tip(11), tip(12), 0.5));
  tip(12).fill(Infinity);
  pose(2);
  assert.deepEqual(pose(12), frames);
  assert.deepEqual(calls, Array.from({ length: 21 }, (_, i) => i));
});

test('命名窗口兼容既有进度，标记按半开区间分割，无遗漏或重发', () => {
  const input = { hit: 16, cast: 0, light: 16, end: 40 };
  const clock = timeline(input);
  input.hit = 20;
  assert.equal(clock.marks.hit, 16);
  assert.equal(progress(8, ...clock.range('cast', 'hit')), 0.5);
  assert.deepEqual(clock.events(16, 40), [{ name: 'hit', tick: 16 }, { name: 'light', tick: 16 }]);
  assert.deepEqual(clock.events(), [...clock.events(0, 16), ...clock.events(16, 40), ...clock.events(40)]);
  assert.deepEqual(clock.events(16, 16), []);
  assert.equal(clock.events().at(-1)?.name, 'end');
});

test('输入异常带 motion_invalid 和定位，拒绝异步回调、错误向量及不合法范围', () => {
  const clock = timeline({ a: 0, b: 9 });
  for (const fail of [
    () => arcPath(() => [NaN, 0, 1]), () => arcPath(() => [1, 2, 3], 0),
    () => arcPath(() => [0, 1, 1], 1).at(Infinity),
    () => trail(t => t, -1), () => trail(t => t, 1, -1), () => trail(async () => 1, 1)(0),
    () => follow(t => t, 0), () => follow(t => t, 2, { period: 0 }), () => follow(t => t, 3, { damping: 2 }),
    () => follow(() => [0, Infinity, 0], 1), () => follow(t => t, 2)(NaN),
    () => timeline({ '': 1 }), () => timeline({ a: -1 }), () => timeline({ a: 0.5 }),
    () => clock.range('b', 'a'), () => clock.events(4, 2),
  ]) assert.throws(fail, (err: any) => err.code === 'motion_invalid' && !!err.details.path);
});
