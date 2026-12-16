import assert from 'node:assert/strict';
import { test } from 'node:test';
import type { Vec3 } from '../src/types.ts';
import { model } from '../src/author/model.ts';
import type { ModelAsset, ModelWriter } from '../src/author/model.ts';
import { buildAtlas, tile } from '../src/author/atlas.ts';

// 只从公开的 JSON 读取，避免测试依赖构造器内部状态。
function read(asset: ModelAsset) {
  assert.deepEqual(JSON.parse(JSON.stringify(asset)), asset);
  return asset.bbmodel as Record<string, any>;
}
const origin: Vec3 = [0, 0, 0];
const unit = { from: origin, to: [1, 1, 1] as Vec3, paint: '#cc4421' };
function base(m: ModelWriter) {
  return m.bone('root', { origin }).box('panel', unit);
}

test('静态坐标和角度不翻转，支持先写子骨骼、两种盒子和挂点', () => {
  const bb = read(model('dial', m => {
    m.bone('hand', { origin: [4, 16, -2], parent: 'root', rotation: [-10, 15, 30] })
      .box('bar', { center: [4, 20, -2], size: [2, 8, 4], rotation: [7, 8, 9], paint: '#cb9421' })
      .locator('tip', { position: [4, 24, -2], rotation: [10, -25, 80] });
    m.bone('root', { origin: [-1, 8, 3] })
      .box('plate', { ...unit, origin: [-2, 3, 4] })
      .locator('bottom', [0, 0, 0]);
  }));
  const [bar, tip, plate, bottom] = bb.elements;
  const [root] = bb.outliner;
  const child = root.children.find((c: any) => c.name === 'hand');
  assert.equal(bb.outliner.length, 1);
  assert.deepEqual(root.origin, [-1, 8, 3]);
  assert.deepEqual(child.origin, [4, 16, -2]);
  assert.deepEqual(child.rotation, [-10, 15, 30]);
  assert.deepEqual(child.children, [bar.uuid, tip.uuid]);
  assert.ok(root.children.includes(plate.uuid) && root.children.includes(bottom.uuid));
  assert.deepEqual([bar.from, bar.to, bar.origin, bar.rotation], [[3, 16, -4], [5, 24, 0], [4, 16, -2], [7, 8, 9]]);
  assert.deepEqual([plate.from, plate.to, plate.origin], [origin, [1, 1, 1], [-2, 3, 4]]);
  assert.deepEqual([tip.type, tip.position, tip.rotation], ['locator', [4, 24, -2], [10, -25, 80]]);
  assert.deepEqual([bottom.position, bottom.rotation], [origin, origin]);
});

test('角色和特效只转换动画增量，20 tick/秒，保留静态角、倍率及多圈', () => {
  function draw(m: ModelWriter) {
    m.clip('turn', 40, { loop: true })
      .track('arm', 'rotation', [[40, [450, -1080, 720]], [0, [0, 0, 0], 'catmullrom']])
      .track('arm', 'position', [[20, [16, -8, 4], 'step']])
      .track('arm', 'scale', [[20, [2, 3, 4]]]);
    m.bone('arm', { origin: [16, 3, -2], rotation: [35, 40, -50] }).box('plate', unit);
  }
  const actions = { idle: { anim: 'turn', mode: 'loop' } };
  const hitbox = { mode: 'explicit', width: 1, height: 2 };
  const actor = model('dial', draw, { forward: '-z', scale: 2, actions, hitbox, effectOnly: false });
  const fx = model('dial', draw, { effectOnly: true });
  const bb = read(actor);
  assert.deepEqual(actor, { id: 'dial', bbmodel: bb, forward: '-z', scale: 2, actions, hitbox, effectOnly: false });
  assert.deepEqual(fx, { id: 'dial', bbmodel: bb, effectOnly: true });
  actions.idle.anim = 'other';
  hitbox.width = 9;
  assert.deepEqual(actor.actions, { idle: { anim: 'turn', mode: 'loop' } });
  assert.equal(actor.hitbox?.width, 1);
  const [arm] = bb.outliner;
  assert.deepEqual(arm.rotation, [35, 40, -50]);
  const [clip] = bb.animations;
  assert.deepEqual([clip.loop, clip.snapping, clip.length], ['loop', 20, 2]);
  assert.deepEqual(clip.animators[arm.uuid].keyframes.map((k: any) => [k.channel, k.time, k.interpolation, k.data_points[0]]), [
    ['rotation', 0, 'catmullrom', { x: 0, y: 0, z: 0 }],
    ['position', 1, 'step', { x: -16, y: -8, z: 4 }],
    ['scale', 1, 'linear', { x: 2, y: 3, z: 4 }],
    ['rotation', 2, 'linear', { x: -450, y: 1080, z: 720 }],
  ]);
});

test('采样按局部区间归一化，整除、不整除及步长超过区间时恰好写一次结束键', () => {
  for (const [step, ticks] of [[4, [3, 7, 11]], [3, [3, 6, 9, 11]], [20, [3, 11]]] as const) {
    const calls: number[][] = [];
    const tmp: Vec3 = [0, 0, 0];
    const bb = read(model('dial', m => {
      base(m);
      m.clip('turn', 11).sample('root', 'rotation', [3, 11], step, (t, u) => {
        calls.push([t, u]);
        tmp[1] = 1080 * u;
        return tmp;
      });
    }));
    tmp[1] = -1;
    assert.deepEqual(calls, ticks.map(t => [t, (t - 3) / 8]));
    const [clip] = bb.animations;
    assert.equal(clip.loop, 'once');
    const keys = clip.animators[bb.outliner[0].uuid].keyframes;
    assert.equal(keys.at(-1).time, clip.length);
    assert.deepEqual(keys.map((k: any) => [k.time, k.data_points[0].y]), calls.map(([t, u]) => [t / 20, u === 0 ? 0 : -1080 * u]));
  }
});

test('增删无关部件、关键帧及修改外观不扰动逻辑 UUID，重建字节相同', () => {
  function build(extra: boolean) {
    return read(model('dial', m => {
      if (extra) m.bone('other', { origin }).box('panel', unit);
      const b = m.bone('root', { origin });
      if (extra) b.box('decoration', unit);
      b.box('panel', { ...unit, paint: extra ? '#666666' : unit.paint }).locator('anchor', origin);
      if (extra) m.clip('idle', 4).track('root', 'position', [[1, origin]]);
      const c = m.clip('move', 8);
      if (extra) c.track('root', 'position', [[0, origin]]);
      c.track('root', 'position', [[4, [extra ? 7 : 5, 0, 0]]]);
    }));
  }
  const first = build(false), second = build(true);
  assert.equal(JSON.stringify(first), JSON.stringify(build(false)));
  function ids(bb: ReturnType<typeof read>) {
    const root = bb.outliner.find((g: any) => g.name === 'root');
    const move = bb.animations.find((a: any) => a.name === 'move');
    const key = move.animators[root.uuid].keyframes.find((k: any) => k.time === 0.2);
    return [root.uuid, ...root.children.slice(-2), bb.textures[0].uuid, move.uuid, key.uuid];
  }
  assert.deepEqual(ids(first), ids(second));
  const all = [...JSON.stringify(second).matchAll(/"uuid":"([^"]+)"/g)].map(m => m[1]);
  assert.equal(all.length, new Set(all).size);
  for (const id of all) assert.match(id, /^[a-f0-9]{8}-(?:[a-f0-9]{4}-){3}[a-f0-9]{12}$/);
});

test('按盒子顺序绑定图集，挂点不占图集条目，seed 和 atlas 仅用于烘焙', () => {
  const enamel = tile('enamel', [4, 4], (x, y, rng) => x === y ? '#ffff30' : [rng.int(0, 255), 30, 80, 255]);
  const a = { paint: '#bb6611', faces: { north: null, south: { tile: enamel, rotate: 90 as const, flipU: true } } };
  const b = { paint: enamel, faces: { up: null } };
  const asset = model('dial', m => {
    m.bone('root', { origin }).box('a', { ...unit, ...a }).locator('mid', origin).box('b', { ...unit, ...b });
  }, { seed: 37, atlas: 64 });
  const bb = read(asset);
  const expected = buildAtlas([a, b], { seed: 37, maxSize: 64 });
  assert.deepEqual(Object.keys(asset), ['id', 'bbmodel']);
  assert.deepEqual(bb.resolution, { width: expected.size, height: expected.size });
  assert.deepEqual(bb.elements.map((e: any) => e.faces), [expected.faces[0], undefined, expected.faces[1]]);
  const [t] = bb.textures;
  assert.deepEqual([t.source, t.width, t.height, t.uv_width, t.uv_height],
    [expected.source, expected.size, expected.size, expected.size, expected.size]);
});

test('box snapshots reused face options and their UV tuples', () => {
  const arrow = tile('arrow', [8, 4], (x, y) => [x, y, 32, 255]);
  const uv: [number, number, number, number] = [0, 0, 8, 4];
  const face = { tile: arrow, uv, flipU: false };
  const bb = read(model('pair', m => {
    const b = m.bone('root', { origin });
    b.box('left', { ...unit, faces: { south: face } });
    face.flipU = true;
    uv[2] = 6;
    b.box('right', { ...unit, faces: { south: face } });
  }));
  const [a, b] = bb.elements.map((e: any) => e.faces.south.uv);
  assert.equal(a[2] - a[0], 8);
  assert.equal(b[2] - b[0], -6);
});
