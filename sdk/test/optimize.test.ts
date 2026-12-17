import test from 'node:test';
import assert from 'node:assert/strict';
import { model, tile, eulerToMatrix, rotateVec } from '../src/index.ts';
import type { AtlasFace, Face, ModelAsset, Side, Vec3 } from '../src/index.ts';
import { optimizeModel } from '../src/author/optimize.ts';

type Box = { name: string; uuid: string; from: Vec3; to: Vec3; origin: Vec3; rotation: Vec3; faces: Record<Side, AtlasFace> };
const boxes = (m: ModelAsset) => m.bbmodel.elements as Box[];

// 原生面角顺序 TL,TR,BR,BL。每一位分别选择 X/Y/Z 的 from 或 to。
const corners: Record<Side, number[]> = {
  north: [6, 2, 0, 4], east: [7, 6, 4, 5], south: [3, 7, 5, 1],
  west: [2, 3, 1, 0], up: [2, 6, 7, 3], down: [1, 5, 4, 0],
};
const sides = Object.keys(corners) as Side[];

function faces(phase: number) {
  const result: Partial<Record<Side, Face>> = {};
  for (const [i, s] of sides.entries()) {
    const t = tile(s, [11, 7], (x, y) => [i * 40, x * 24, y * 40, 255]);
    result[s] = { tile: t, uv: [1, 1, 9, 6], rotate: ([0, 90, 180, 270] as const)[(phase + i) % 4],
      flipU: Boolean((phase + i) & 4), flipV: Boolean((phase + i) & 8) };
  }
  return result;
}

// 独立用欧拉矩阵展开各面，在每个 UV 角比较空间点，不依赖优化器的轴置换或面映射。
function vertices(box: Box) {
  const rows: string[] = [];
  const matrix = eulerToMatrix(box.rotation);
  for (const s of sides) {
    const { texture, uv: [l, t, r, b], rotation = 0 } = box.faces[s];
    if (texture === null) continue;
    for (const [i, mask] of corners[s].entries()) {
      const local = box.origin.map((o, axis) => (mask & (4 >> axis) ? box.to : box.from)[axis] - o) as Vec3;
      const position = rotateVec(matrix, local).map((v, j) => Math.round((v + box.origin[j]) * 1e8));
      const uv = [[l, t], [r, t], [r, b], [l, b]][(i + 4 - rotation / 90) % 4];
      rows.push(JSON.stringify([texture, uv, position]));
    }
  }
  return rows.sort();
}

test('三轴正负转角、余角、全组镜像与预旋转均保留六面 UV 的空间位置', () => {
  const original = model('pattern', m => {
    const bone = m.bone('frame', { origin: [5, 0, 1] });
    for (let phase = 0; phase < 16; phase++) {
      const pattern = faces(phase);
      for (let axis = 0; axis < 3; axis++) {
        for (const angle of [-270, -180, -135, -112.5, -90, -60, 67.5, 90, 115.25, 180, 270, 360, 450]) {
          const rotation: Vec3 = [0, 0, 0];
          rotation[axis] = angle;
          bone.box('b' + [phase, axis, angle].join('_'), { rotation, origin: [-2.5, 4, 7.25],
            from: [1, 2, 3], to: [5, 9, 13], paint: '#abcdef', faces: pattern });
        }
      }
    }
  });
  const { model: compact, stats } = optimizeModel(original);
  assert.equal(stats.folded, 16 * 3 * 13);
  assert.equal(stats.axisAligned, 16 * 3 * 8);
  for (const [i, b] of boxes(compact).entries()) {
    const before = boxes(original)[i];
    assert.deepEqual(vertices(b), vertices(before), b.name);
    assert.deepEqual(b.origin, before.origin);
    assert.equal(b.uuid, before.uuid);
    assert.ok(b.rotation.every(v => Math.abs(v) <= 45));
  }
  assert.deepEqual(compact.bbmodel.textures, original.bbmodel.textures);
  assert.deepEqual(optimizeModel(compact).model, compact);
});

test('动画父骨、非均匀缩放、挂点、空面与偏心枢轴保留，结果不共享可变数据', () => {
  const source = model('moving', m => {
    m.bone('root', { origin: [-2, 3, 5], rotation: [14, 32, -17] });
    m.bone('child', { parent: 'root', origin: [1, 9, 0] })
      .box('arm', { center: [4, 5, 7], size: [8, 4, 2], rotation: [0, 0, 90],
        paint: '#123456', faces: { ...faces(3), east: null } })
      .locator('tip', { position: [0, 5, 4], rotation: [0, 90, 0] });
    m.clip('idle', 8).track('root', 'position', [[0, [0, 0, 0]], [8, [3, 1, 2]]])
      .track('root', 'rotation', [[0, [0, 0, 0]], [8, [40, 720, -90]]])
      .track('root', 'scale', [[0, [1, 1, 1]], [8, [2, 0.5, 3]]]);
  }, { actions: { idle: { anim: 'idle' } }, forward: '-z', scale: 2 });
  const copy = structuredClone(source);
  const { model: compact, stats } = optimizeModel(source);
  assert.deepEqual(source, copy);
  assert.equal(stats.folded, 1);
  const [arm, locator] = boxes(compact);
  assert.deepEqual(arm.from, [3, 8, 6]);
  assert.deepEqual(arm.to, [7, 16, 8]);
  assert.equal(arm.faces.up.texture, null);
  assert.deepEqual(vertices(arm), vertices(boxes(source)[0]));
  assert.deepEqual(locator, boxes(source)[1]);
  assert.deepEqual(compact.bbmodel.animations, source.bbmodel.animations);
  assert.deepEqual(compact.bbmodel.outliner, source.bbmodel.outliner);
  assert.deepEqual(compact.actions, source.actions);
  arm.faces.south.uv[0]++;
  compact.actions!.idle = {};
  (compact.bbmodel.animations as unknown[]).length = 0;
  assert.deepEqual(source, copy);
});

test('无法安全解释的变换、原始面属性和精度风险逐件保留，统计可核对', () => {
  const source = model('mixed', m => {
    const b = m.bone('root', { origin: [0, 0, 0] });
    const spec = { from: [0, 1, 2] as Vec3, to: [1, 3, 4] as Vec3, paint: '#abc123', rotation: [90, 0, 0] as Vec3 };
    b.box('compound', { ...spec, rotation: [90, 90, 0] })
      .box('near', { ...spec, rotation: [89.999, 0, 0] })
      .box('far', { ...spec, origin: [0, 1e10, 0] })
      .box('native', { ...spec, rotation: [0, 0, 45] });
    for (const id of ['boxuv', 'stretch', 'inflate', 'badface', 'missing', 'animated', 'ok']) b.box(id, spec);
    m.bone('fixed', { parent: 'root', origin: [1, 2, 3], rotation: [-90, 0, 0] }).box('cancel', spec);
  });
  const parts = boxes(source);
  Object.assign(parts[4], { box_uv: true });
  Object.assign(parts[5], { stretch: [1, 1, 2] });
  Object.assign(parts[6], { inflate: 0.1 });
  parts[7].faces.down.rotation = 27;
  Reflect.deleteProperty(parts[8].faces, 'north');
  source.bbmodel.animations = [{ animators: { [parts[9].uuid]: { type: 'element' } } }];
  const { model: compact, stats } = optimizeModel(source);
  assert.deepEqual(stats, { cubes: 12, folded: 1, axisAligned: 1, skipped: {
    noQuarterTurn: 1, multiAxis: 1, unsupported: 5, directAnimation: 1, precision: 2, staticRotation: 1,
  } });
  for (const [i, b] of boxes(compact).entries()) {
    if (b.name === 'ok') assert.deepEqual(b.rotation, [0, 0, 0]);
    else assert.deepEqual(b, parts[i]);
  }
  source.bbmodel.meta = { model_format: 'other' };
  assert.deepEqual(optimizeModel(source).model, source);
});
