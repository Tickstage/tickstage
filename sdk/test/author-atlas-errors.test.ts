import assert from 'node:assert/strict';
import { test } from 'node:test';
import { buildAtlas, tile, type Face, type Tile } from '../src/author/atlas.ts';

const white = () => '#ffffff';
function throws(fn: () => unknown, code: string, path: string, details: Record<string, unknown> = {}) {
  assert.throws(fn, (error: Error & { code: string; details: Record<string, unknown> }) => {
    assert.ok(error instanceof Error);
    assert.equal(error.code, code);
    assert.ok(error.message.includes(path));
    assert.equal(error.details.path, path);
    for (const [key, value] of Object.entries(details)) assert.deepEqual(error.details[key], value);
    return true;
  });
}

test('预算约束考虑外扩、向下取整到二次幂，单图越界时不调用 pixel', () => {
  let calls = 0;
  const t = tile('big', [1023, 1], () => { calls++; return white(); });
  throws(() => buildAtlas([{ paint: white(), faces: { up: t } }]), 'atlas_overflow', 'boxes[0].faces.up',
    { key: 'big', width: 1023, height: 1, maxSize: 1024, limit: 1024 });
  assert.equal(calls, 0);
  const box = { paint: tile('fits', [6, 6], white) };
  assert.equal(buildAtlas([box], { maxSize: 9 }).size, 8);
  throws(() => buildAtlas([box], { maxSize: 7 }), 'atlas_overflow', 'boxes[0].paint', { limit: 4 });
  throws(() => buildAtlas([{ paint: tile('over', [4095, 1], white) }], { maxSize: 8192 }),
    'atlas_overflow', 'boxes[0].paint', { limit: 4096 });
});

test('区分面积超额和有空余但放不下的长条，报出无法放入的素材', () => {
  const boxes = Array.from({ length: 5 }, (_, i) => ({ paint: tile('t' + i, [2, 2], () => [i, 0, 0, 255]) }));
  assert.equal(buildAtlas(boxes.slice(0, 4), { maxSize: 8 }).size, 8);
  throws(() => buildAtlas(boxes, { maxSize: 8 }), 'atlas_overflow', 'boxes[4].paint', { key: 't4' });
  const strips = [{ paint: tile('vertical', [1, 6], white) }, { paint: tile('horizontal', [6, 1], white) }];
  throws(() => buildAtlas(strips, { maxSize: 8 }), 'atlas_overflow', 'boxes[1].paint', { key: 'horizontal' });
  assert.equal(buildAtlas(strips).size, 16);
});

test('同名定义按尺寸与 RGBA 检查，冲突同时定位两个声明，跨构建互不影响', () => {
  const a = tile('shared', [1, 1], white);
  const b = tile('shared', [1, 1], () => '#ffffffff');
  const boxes = [{ paint: white(), faces: { down: a } }, { paint: b }];
  assert.equal(buildAtlas(boxes).size, 4);
  for (const t of [tile('shared', [1, 1], () => '#fffffe'), tile('shared', [1, 2], white)]) {
    throws(() => buildAtlas([...boxes, { paint: t }]), 'tile_conflict', 'boxes[2].paint',
      { id: 'shared', firstPath: 'boxes[0].faces.down' });
    buildAtlas([{ paint: t }]);
  }
});

test('拒绝非法贴图、选项、纯色和面描述，错误路径精确到面', () => {
  for (const n of [-1, 0, 1.2, Infinity, NaN, 2 ** 54]) {
    throws(() => tile('bad', [n, 1], white), 'invalid_tile_size', 'tile');
    throws(() => buildAtlas([], { maxSize: n }), 'invalid_atlas_size', 'maxSize');
    if (n !== 0) throws(() => buildAtlas([], { seed: n }), 'invalid_seed', 'seed');
  }
  throws(() => tile('  ', [1, 1], white), 'invalid_tile', 'tile');
  throws(() => tile('bad', [1, 1], null as never), 'invalid_tile', 'tile');
  for (const paint of ['#123', '#deadbeeg', '112233', '#1234567', '#123456789', '#ffffff ']) {
    throws(() => buildAtlas([{ paint }]), 'invalid_paint', 'boxes[0].paint');
  }
  throws(() => buildAtlas([{ paint: white(), faces: { top: null } as never }]), 'invalid_face', 'boxes[0].faces.top');
  const t = tile('small', [3, 2], white);
  const check = (spec: unknown, code: string) => throws(() => buildAtlas([{ paint: white(), faces: { east: spec as Face } }]),
    code, 'boxes[0].faces.east');
  for (const uv of [[0, 0, 4, 2], [-1, 0, 1, 1], [1, 0, 1, 1], [0, 0, 1, NaN], [0, 0, 1], null]) check({ tile: t, uv }, 'invalid_uv');
  for (const props of [{ rotate: 45 }, { flipU: 1 }, { flipV: 'true' }, { rotation: 90 }]) check({ tile: t, ...props }, 'invalid_face');
  check({ tile: white() }, 'invalid_tile');
  check('blue', 'invalid_paint');
});

test('非法 RGBA 与回调异常保留贴图 id、局部坐标与原异常', () => {
  for (const value of ['#1234', [0, 0, 0], [0, 1, 2, 256], [-1, 0, 0, 0], [0, 0, 0, 1.2], [NaN, 0, 0, 0], Array(4), null]) {
    const t = tile('invalid', [3, 3], ((x, y) => x === 1 && y === 2 ? value : white()) as Tile['pixel']);
    throws(() => buildAtlas([{ paint: t }]), 'invalid_pixel', 'boxes[0].paint', { id: 'invalid', x: 1, y: 2 });
  }
  const cause = new Error('pixel failure');
  const bad = tile('broken', [1, 1], () => { throw cause; });
  assert.throws(() => buildAtlas([{ paint: bad }]), {
    code: 'tile_pixel_failed', details: { path: 'boxes[0].paint', id: 'broken', x: 0, y: 0 }, cause,
  });
});
