import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { inflateSync } from 'node:zlib';
import { model, tile, type Vec3, type ModelAsset } from '../src/index.ts';
import { optimizeModel } from '../src/author/optimize.ts';

// 交付打包器输出单个 IDAT、无滤波的 RGBA8 扫描行。
function pixels(png: Buffer) {
  const width = png.readUInt32BE(16), height = png.readUInt32BE(20);
  assert.equal(png.toString('ascii', 37, 41), 'IDAT');
  const rgba = inflateSync(png.subarray(41, 41 + png.readUInt32BE(33)));
  assert.equal(rgba.length, height * (4 * width + 1));
  return rgba;
}

const pack = process.env.STUDIO_ACTOR_PACK_BIN;
test('角色包实际回读展示部件、实体数和原版物品渲染', { skip: !pack && '需要 STUDIO_ACTOR_PACK_BIN' }, t => {
  const dir = mkdtempSync(join(tmpdir(), 'model-pack-'));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const stripe = tile('stripe', [7, 4], (x, y) => [30 * x, 60 * y, x === 1 ? 255 : 0, 255]);
  const original = model('wheel', m => {
    const root = m.bone('root', { origin: [0, 16, 0] });
    for (let n = 0; n < 12; n++) {
      const rotation: Vec3 = [0, 0, n * 30];
      root.box('tick' + n, { center: [0, 29, 0], size: [3, 5, 2], rotation, paint: stripe,
        faces: { south: { tile: stripe, rotate: 90, flipU: true }, west: '#ffee44', up: '#44eeee' } });
    }
    m.clip('idle', 40, { loop: true }).track('root', 'rotation', [[0, [0, 0, 0]], [40, [0, 360, 0]]]);
  });

  function build(asset: ModelAsset, name: string) {
    const manifest = join(dir, name + '.json');
    const out = join(dir, name);
    writeFileSync(join(dir, name + '.bbmodel'), JSON.stringify(asset.bbmodel));
    writeFileSync(manifest, JSON.stringify({ format: 'studio.actorpack', version: 1,
      actors: [{ id: asset.id, bbmodel: name + '.bbmodel', match: { models: [asset.id] } }] }));
    execFileSync(pack!, ['build', manifest, '--out', out]);
    const report = JSON.parse(readFileSync(join(out, 'build.json'), 'utf8'));
    assert.ok(report.ok && report.vanillaCheck.ok);
    const rig = JSON.parse(readFileSync(join(out, report.server.dir, 'rigs', 'wheel.rig.json'), 'utf8'));
    assert.equal(rig.parts.length, report.actors[0].parts);
    return { parts: rig.parts.length, entities: report.actors[0].entities, png: readFileSync(join(out, 'preview', 'wheel.png')) };
  }
  const before = build(original, 'before');
  const after = build(optimizeModel(original).model, 'after');
  assert.deepEqual([before.parts, after.parts], [12, 3]);
  assert.deepEqual([before.entities, after.entities], [13, 4]);
  // 合批改变单精度运算顺序，光照在舍入边界会相差一级，轮廓允许少数采样点落在相邻面。
  const a = pixels(before.png), b = pixels(after.png);
  assert.equal(a.length, b.length);
  const changed = a.reduce((sum, v, i) => sum + Number(Math.abs(v - b[i]) > 1), 0);
  assert.ok(changed <= 12, '物品模型预览通道差值超过 1 的数量为 ' + changed);
});
