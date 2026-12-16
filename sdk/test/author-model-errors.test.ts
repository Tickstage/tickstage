import assert from 'node:assert/strict';
import { test } from 'node:test';
import { model, type ModelWriter } from '../src/author/model.ts';
import type { Vec3 } from '../src/types.ts';

const origin: Vec3 = [0, 0, 0];
const unit = { from: origin, to: [1, 1, 1] as Vec3, paint: '#cc4421' };
function root(m: ModelWriter) {
  return m.bone('root', { origin }).box('panel', unit);
}
function rejects(draw: (m: ModelWriter) => void, path: string, message?: RegExp) {
  assert.throws(() => model('dial', draw), (error: unknown) => {
    assert.ok(error instanceof Error && 'code' in error && 'details' in error);
    assert.equal(error.code, 'model_invalid');
    assert.deepEqual(error.details, { path });
    assert.ok(error.message.includes(path));
    if (message) assert.match(error.message, message);
    return true;
  });
}

test('逻辑 ID 作用域、父引用及成环错误可定位', () => {
  assert.throws(() => model('../dial', root), { code: 'model_invalid' });
  rejects(m => m.bone('bad/id', { origin }), 'dial/bone/bad/id');
  rejects(m => { root(m); root(m); }, 'dial/bone/root', /重复/);
  rejects(m => root(m).box('panel', unit), 'dial/bone/root/box/panel', /重复/);
  rejects(m => {
    root(m).locator('tip', origin);
    m.bone('other', { origin }).locator('tip', origin);
  }, 'dial/locator/tip', /重复/);
  rejects(m => { m.clip('turn', 8); m.clip('turn', 9); }, 'dial/clip/turn', /重复/);
  rejects(m => m.bone('child', { origin, parent: 'typo' }), 'dial/bone/child/parent', /typo/);
  rejects(m => m.bone('a', { origin, parent: 'a' }), 'dial/bone/a/parent', /循环/);
  rejects(m => {
    m.bone('a', { origin, parent: 'b' });
    m.bone('b', { origin, parent: 'a' });
  }, 'dial/bone/a/parent', /a → b → a/);
  rejects(m => { root(m); m.clip('turn', 2).track('typo', 'scale', [[0, origin]]); }, 'dial/clip/turn/typo/scale', /不存在/);
});

test('拦截空模型、错误边界、退化尺寸及非有限向量', () => {
  rejects(m => m.bone('root', { origin }).locator('tip', origin), 'dial', /方块/);
  rejects(m => m.bone('root', { origin: [0, NaN, 0] }), 'dial/bone/root/origin[1]');
  rejects(m => root(m).locator('tip', [1, Infinity, 0]), 'dial/locator/tip/position[1]');
  const path = 'dial/bone/root/box/bad';
  rejects(m => root(m).box('bad', { ...unit, rotation: [0, 0, 1e50] }), path + '/rotation[2]');
  rejects(m => root(m).box('bad', { ...unit, from: [3, 0, 0] as Vec3 }), path, /from/);
  rejects(m => root(m).box('bad', { ...unit, to: [1, 0, 1] as Vec3 }), path, /from/);
  rejects(m => root(m).box('bad', { center: origin, size: [1, -2, 1], paint: unit.paint }), path + '/size');
  rejects(m => root(m).box('bad', { center: [1e20, 0, 0], size: [1, 1, 1], paint: unit.paint }), path, /精度/);
  // @ts-expect-error JS 调用同样应拒绝混用两种边界。
  rejects(m => root(m).box('bad', { ...unit, center: origin, size: [1, 1, 1] }), path, /混用/);
});

test('轨道和程序采样共享边界、重复键及通道预算检查', () => {
  const path = 'dial/clip/turn/root/position';
  function clip(m: ModelWriter) {
    root(m);
    return m.clip('turn', 10);
  }
  for (const d of [0, -1, 0.5, Infinity, NaN]) rejects(m => m.clip('turn', d), 'dial/clip/turn/durationTicks');
  rejects(m => clip(m), 'dial/clip/turn', /至少/);
  rejects(m => clip(m).track('root', 'position', []), path, /至少/);
  for (const t of [-1, 11, 1.2, NaN]) rejects(m => clip(m).track('root', 'position', [[t, origin]]), path + '/' + t);
  rejects(m => clip(m).track('root', 'position', [[1, origin], [1, origin]]), path + '/1', /重复/);
  rejects(m => clip(m).sample('root', 'position', [0, 10], 6, () => origin)
    .track('root', 'position', [[10, origin]]), path + '/10', /重复/);
  for (const step of [0, -1, Infinity, NaN]) {
    rejects(m => clip(m).sample('root', 'position', [2, 8], step, () => origin), path + '/step');
  }
  rejects(m => clip(m).sample('root', 'position', [2, 1], 2, () => origin), path, /起点/);
  rejects(m => clip(m).sample('root', 'position', [2, 11], 2, () => origin), path + '/11');
  rejects(m => clip(m).sample('root', 'position', [2, 9], 2, t => [0, 1 / (t - 9), 0]), path + '/9[1]');
  rejects(m => clip(m).sample('root', 'position', [0, 9], 2, t => {
    if (t === 4) throw new Error('bad curve');
    return origin;
  }), path + '/4', /bad curve/);
  rejects(m => m.clip('turn', 4096).sample('root', 'position', [0, 4096], 1, () => origin), path + '/4096', /4096/);
  // @ts-expect-error 检查未经过 tsc 的调用。
  rejects(m => clip(m).track('root', 'angle', [[0, origin]]), 'dial/clip/turn/root/angle');
  // @ts-expect-error 不支持的插值不能悄悄变成线性。
  rejects(m => clip(m).track('root', 'position', [[0, origin, 'bogus']]), path + '/0');
});

test('模型选项不能将无效数据带入快照', () => {
  const cyclic: Record<string, unknown> = {};
  cyclic.ref = cyclic;
  for (const opts of [{ scale: 0 }, { scale: Infinity }, { hitbox: { width: NaN } },
    { actions: cyclic }, { actions: { cast: () => 'turn' } }]) {
    assert.throws(() => model('dial', root, opts), { code: 'model_invalid' });
  }
  rejects(async m => { root(m); }, 'dial', /同步/);
  rejects(() => { throw new Error('bad draw'); }, 'dial', /bad draw/);
});

test('透传图集错误码和原始索引，同时定位模型中的方块', () => {
  assert.throws(() => model('dial', m => {
    root(m).locator('tip', origin).box('other', { ...unit, faces: { south: 'bad' } });
  }), { code: 'invalid_paint', details: { path: 'boxes[1].faces.south', modelPath: 'dial/bone/root/box/other.faces.south' } });
  assert.throws(() => model('dial', root, { atlas: 2 }), { code: 'atlas_overflow' });
});

test('回调结束后保留的写入器不能修改已返回的模型', () => {
  let lateBox!: () => void, lateKey!: () => void;
  const asset = model('dial', m => {
    const b = root(m);
    const c = m.clip('turn', 20).track('root', 'rotation', [[0, origin]]);
    lateBox = () => b.box('late', unit);
    lateKey = () => c.track('root', 'rotation', [[20, origin]]);
  });
  const before = JSON.stringify(asset);
  assert.throws(lateBox, { code: 'model_invalid' });
  assert.throws(lateKey, { code: 'model_invalid' });
  assert.equal(JSON.stringify(asset), before);
});
