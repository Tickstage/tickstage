import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { crc32, inflateSync } from 'node:zlib';
import { buildAtlas, tile, type Atlas, type AtlasBox, type AtlasFace, type Face, type Side } from '../src/author/atlas.ts';
import { Rng } from '../src/rng.ts';

const sides: Side[] = ['north', 'east', 'south', 'west', 'up', 'down'];

// 独立读回 PNG，包括每段长度、CRC、RGBA8 头和完整扫描行。
function decode({ source, size }: Atlas) {
  assert.match(source, /^data:image\/png;base64,/);
  const png = Buffer.from(source.split(',')[1], 'base64');
  assert.equal(png.subarray(0, 8).toString('hex'), '89504e470d0a1a0a');
  let offset = 8;
  function chunk(type: string) {
    const length = png.readUInt32BE(offset);
    assert.equal(png.toString('ascii', offset + 4, offset + 8), type);
    const data = png.subarray(offset + 8, offset + 8 + length);
    assert.equal(png.readUInt32BE(offset + 8 + length), crc32(png.subarray(offset + 4, offset + 8 + length)));
    offset += length + 12;
    return data;
  }
  const header = chunk('IHDR');
  assert.equal(header.readUInt32BE(), size);
  assert.equal(header.readUInt32BE(4), size);
  assert.deepEqual([...header.subarray(8)], [8, 6, 0, 0, 0]);
  const rows = inflateSync(chunk('IDAT'));
  assert.equal(chunk('IEND').length, 0);
  assert.equal(offset, png.length);
  const stride = size * 4 + 1;
  assert.equal(rows.length, stride * size);
  for (let y = 0; y < size; y++) assert.equal(rows[y * stride], 0);
  return (x: number, y: number) => {
    assert.ok(x >= 0 && x < size && y >= 0 && y < size);
    const i = y * stride + 1 + x * 4;
    return [...rows.subarray(i, i + 4)];
  };
}

// 以面外视角读 TL/TR/BR/BL，取边界内侧半个纹素。
function corners(get: ReturnType<typeof decode>, { uv: [u, v, s, t], rotation = 0 }: AtlasFace) {
  const du = Math.sign(s - u) / 2, dv = Math.sign(t - v) / 2;
  const colors = [[u + du, v + dv], [s - du, v + dv], [s - du, t - dv], [u + du, t - dv]]
    .map(([x, y]) => get(Math.floor(x), Math.floor(y)));
  for (let i = 0; i < rotation; i += 90) colors.unshift(colors.pop()!);
  return colors;
}

test('模型读取器六面从外看均按左上、右上、右下、左下取样，顶底各有独立方向', () => {
  const model = readFileSync(new URL('../../crates/model/src/model.rs', import.meta.url), 'utf8');
  const geometry = readFileSync(new URL('../../crates/model/src/geometry.rs', import.meta.url), 'utf8');
  assert.deepEqual(JSON.parse(/const FACE_NAMES: .*? = (\[.*?\]);/.exec(model)![1]), sides);
  const table = /const FACE_CORNERS: .*? = (\[[\s\S]*?\n\]);/.exec(geometry)![1];
  const vertices: number[][][] = JSON.parse(table.replace(/\/\/.*$/gm, '').replace(/,\s*]/g, ']'));
  // 每行分别给出四角在 (x,y,z) 的位置，0 为 min，1 为 max。
  const expected: Record<Side, string[]> = {
    north: ['110', '010', '000', '100'],
    east: ['111', '110', '100', '101'],
    south: ['011', '111', '101', '001'],
    west: ['010', '011', '001', '000'],
    up: ['010', '110', '111', '011'],
    down: ['001', '101', '100', '000'],
  };
  const faces: AtlasBox['faces'] = {};
  sides.forEach((side, i) => {
    faces[side] = tile(side, [3, 2], (x, y) => [i, x, y, 255]);
  });
  const atlas = buildAtlas([{ paint: '#abcdef', faces }]);
  const get = decode(atlas);
  assert.deepEqual(Object.keys(atlas.faces[0]), sides);
  sides.forEach((side, i) => {
    const face = atlas.faces[0][side];
    assert.equal(face.texture, 0);
    const samples = corners(get, face);
    const mapped = Object.fromEntries(vertices[i].map((v, j) => [v.join(''), samples[j]]));
    assert.deepEqual(expected[side].map(k => mapped[k]), [[i, 0, 0, 255], [i, 2, 0, 255], [i, 2, 1, 255], [i, 0, 1, 255]], side);
  });
});

test('非方形局部 uv 先翻转再顺时针旋转，六面 × 16 种组合均保留角点', () => {
  const t = tile('crop', [6, 5], (x, y) => [x, y, 3, 255]);
  const uv: [number, number, number, number] = [2, 1, 5, 3];
  const orders = [[0, 1, 2, 3], [3, 0, 1, 2], [2, 3, 0, 1], [1, 2, 3, 0]];
  for (const rotate of [0, 90, 180, 270] as const) {
    for (const flipU of [false, true]) for (const flipV of [false, true]) {
      const spec: Face = { tile: t, uv, rotate, flipU, flipV };
      const atlas = buildAtlas([{ paint: t, faces: Object.fromEntries(sides.map(side => [side, spec])) }]);
      const get = decode(atlas);
      const xs = flipU ? [4, 2] : [2, 4], ys = flipV ? [2, 1] : [1, 2];
      const expected = orders[rotate / 90].map(i => [xs[+(i === 1 || i === 2)], ys[+(i >= 2)], 3, 255]);
      for (const side of sides) assert.deepEqual(corners(get, atlas.faces[0][side]), expected);
    }
  }
  assert.deepEqual(uv, [2, 1, 5, 3]);
});

test('透明像素保留 RGB，null 禁用面；无有效面时无需调用画笔', () => {
  const t = tile('unused', [4096, 4096], () => { throw new Error('未使用'); });
  const disabled = Object.fromEntries(sides.map(side => [side, null]));
  const empty = buildAtlas([{ paint: t, faces: disabled }]);
  assert.equal(empty.size, 1);
  assert.deepEqual(decode(empty)(0, 0), [0, 0, 0, 0]);
  assert.equal(empty.source, buildAtlas([]).source);
  for (const face of Object.values(empty.faces[0])) assert.equal(face.texture, null);
  const atlas = buildAtlas([{ paint: '#AABBCC00', faces: { south: '#01020380', down: null } }]);
  const get = decode(atlas);
  assert.deepEqual(corners(get, atlas.faces[0].north)[0], [170, 187, 204, 0]);
  assert.deepEqual(corners(get, atlas.faces[0].south)[0], [1, 2, 3, 128]);
  assert.equal(atlas.faces[0].down.texture, null);
});

test('相同定义只绘制一次，同内容异名、标准化纯色和单像素贴图共享区域', () => {
  let count = 0;
  const t = tile('one', [1, 1], () => { count++; return [171, 205, 239, 255]; });
  const boxes = [t, '#Abcdef', '#abcdefff', tile('alias', [1, 1], () => '#abcdef'), t].map(paint => ({ paint }));
  const atlas = buildAtlas(boxes, { maxSize: 4 });
  assert.equal(count, 1);
  assert.equal(atlas.size, 4);
  for (const faces of atlas.faces) for (const face of Object.values(faces)) assert.deepEqual(face.uv, [1, 1, 2, 2]);
  assert.equal(atlas.source, buildAtlas([{ paint: '#abcdef' }]).source);
  assert.deepEqual(JSON.parse(JSON.stringify(atlas)), atlas);
  const sameBytes = buildAtlas([{ paint: tile('a', [2, 1], () => '#ffffff'), faces: { up: tile('b', [1, 2], () => '#ffffff') } }]);
  assert.notDeepEqual(sameBytes.faces[0].up.uv, sameBytes.faces[0].north.uv);
});

test('不同尺寸的贴图四边与四角独立外扩 1px，其余区域透明；重排输入不改变图集', () => {
  const rng = new Rng(42);
  const boxes = Array.from({ length: 80 }, (_, i) => ({
    paint: tile('t' + i, [rng.int(1, 10), rng.int(1, 10)], (x, y) => [i, x, y, x * y]),
  }));
  const atlas = buildAtlas(boxes);
  const reversed = buildAtlas(boxes.toReversed());
  assert.equal(reversed.source, atlas.source);
  assert.deepEqual(reversed.faces.toReversed(), atlas.faces);
  const get = decode(atlas);
  assert.equal(atlas.size & (atlas.size - 1), 0);
  const occupied = new Set<number>();
  for (const [i, { paint }] of boxes.entries()) {
    const [w, h] = paint.size;
    const [u, v, s, t] = atlas.faces[i].north.uv;
    assert.deepEqual([s - u, t - v], [w, h]);
    for (let y = -1; y <= h; y++) for (let x = -1; x <= w; x++) {
      const key = (v + y) * atlas.size + u + x;
      assert.ok(!occupied.has(key));
      occupied.add(key);
      const a = Math.max(0, Math.min(w - 1, x)), b = Math.max(0, Math.min(h - 1, y));
      assert.deepEqual(get(u + x, v + y), [i, a, b, a * b]);
    }
  }
  for (let i = 0; i < atlas.size ** 2; i++) {
    if (!occupied.has(i)) assert.deepEqual(get(i % atlas.size, Math.floor(i / atlas.size)), [0, 0, 0, 0]);
  }
});

test('局部坐标的随机流与其他像素消耗量、素材排布和尺寸无关，随 seed 和 id 改变', () => {
  function sample(id: string, seed: number, extra = false) {
    const paint = tile(id, [extra ? 7 : 3, 4], (x, y, rng) => {
      if (extra && x === 0 && y === 0) for (let i = 0; i < 23; i++) rng.next();
      return [rng.int(0, 255), rng.int(0, 255), rng.int(0, 255), 255];
    });
    const atlas = buildAtlas(extra ? [{ paint: '#eeeeee' }, { paint }] : [{ paint }], { seed });
    const [u, v] = atlas.faces.at(-1)!.west.uv;
    const get = decode(atlas);
    return [get(u + 1, v), get(u + 2, v + 3)];
  }
  assert.deepEqual(sample('a', 7), sample('a', 7, true));
  assert.notDeepEqual(sample('a', 7), sample('a', 8));
  assert.notDeepEqual(sample('a', 7), sample('b', 7));
});
