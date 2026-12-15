// 防漂移：DELIVERY_LIMITS.paper 必须与 delivery/packer 源码中的公开常量逐项一致（读源码文本，不依赖二进制）。
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { existsSync, readFileSync } from 'node:fs';
import path from 'node:path';
import { DELIVERY_LIMITS, STUDIO_ROOT } from '../src/index.ts';

const SRC = path.join(STUDIO_ROOT, 'delivery/packer/src');
const files = ['source.rs', 'bake.rs', 'playback.rs', 'scene_import.rs', 'capability.rs'].map((f) => path.join(SRC, f));
const skip = files.every(existsSync) ? false : '未找到 delivery/packer 源码';

function consts(src: string): Map<string, number> {
  const out = new Map<string, number>();
  for (const m of src.matchAll(/^\s*pub\s+const\s+([A-Z_]+)\s*:\s*\w+\s*=\s*([^;]+);/gm)) {
    const expr = m[2].replace(/_/g, '').trim();
    if (/^[\d.e\s*+]+$/.test(expr)) out.set(m[1], expr.split('*').reduce((a, x) => a * Number(x.trim()), 1));
  }
  return out;
}

test('DELIVERY_LIMITS.paper 与 packer 公开常量一致', { skip }, () => {
  const [source, bake, playback, sceneImport, capability] = files.map((f) => readFileSync(f, 'utf8'));
  const s = consts(source);
  const b = consts(bake);
  const p = consts(playback);
  const L = DELIVERY_LIMITS.paper;
  const pairs: [string, number | undefined, number][] = [
    ['source::MAX_ENTITIES', s.get('MAX_ENTITIES'), L.maxEntities],
    ['source::MAX_MODELS', s.get('MAX_MODELS'), L.maxModels],
    ['source::MAX_KEYFRAMES', s.get('MAX_KEYFRAMES'), L.maxKeyframesPerEntity],
    ['source::MAX_DURATION', s.get('MAX_DURATION'), L.maxDurationTicks],
    ['source::MAX_LOCAL', s.get('MAX_LOCAL'), L.maxLocal],
    ['bake::TOL_TRANSLATION', b.get('TOL_TRANSLATION'), L.tolTranslation],
    ['bake::TOL_SCALE', b.get('TOL_SCALE'), L.tolScale],
    ['bake::TOL_ROTATION_DEG', b.get('TOL_ROTATION_DEG'), L.tolRotationDeg],
    ['bake::MAX_SEGMENT_ROTATION_DEG', b.get('MAX_SEGMENT_ROTATION_DEG'), L.maxSegmentRotationDeg],
    ['playback::MAX_PLAYBACK_ENTITIES', p.get('MAX_PLAYBACK_ENTITIES'), L.maxPlaybackEntities],
    ['playback::MAX_OPS', p.get('MAX_OPS'), L.maxOps],
    ['playback::MAX_OPS_PER_TICK', p.get('MAX_OPS_PER_TICK'), L.maxOpsPerTick],
  ];
  for (const [name, packer, sdk] of pairs) {
    assert.notEqual(packer, undefined, `packer 缺少常量 ${name}（被改名或删除？）`);
    assert.equal(sdk, packer, `${name}: packer=${packer} SDK=${sdk}`);
  }
  // 关键帧字段范围写在解析调用里
  assert.match(source, /opt_vec3\("rotation", -36_000\.0, 36_000\.0/);
  assert.equal(L.maxRotationDeg, 36000);
  assert.match(source, /opt_vec3\("scale", -64\.0, 64\.0/);
  assert.equal(L.maxScale, 64);
  assert.match(source, /req_vec3\("translation", -MAX_LOCAL, MAX_LOCAL/);
  // from-scene：每个展示体一个实体，缩放 = scale × size；小数 tick 记为 timing.subtick（approximate）
  assert.match(sceneImport, /for d in &scene\.displays/);
  assert.match(sceneImport, /k\.value\.scale\.mul_elem\(d\.size\)/);
  assert.match(capability, /"timing\.subtick", Approximate/);
  assert.equal(L.integerTicks, true);
});
