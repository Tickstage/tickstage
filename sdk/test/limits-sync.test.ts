// 防漂移：SDK 的 LIMITS 必须与 core 源码中的常量逐项一致（读 Rust 源码文本，不依赖二进制）。
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { existsSync, readFileSync } from 'node:fs';
import path from 'node:path';
import { LIMITS, STUDIO_ROOT } from '../src/index.ts';

const SCENE_RS = path.join(STUDIO_ROOT, 'crates/core/src/scene.rs');
const COLLISION_RS = path.join(STUDIO_ROOT, 'crates/core/src/collision.rs');
const skip = existsSync(SCENE_RS) && existsSync(COLLISION_RS) ? false : '未找到 core 源码';

/** 解析 `pub const NAME: T = <expr>;`，支持 1_000、1e9、8 * 1024 * 1024 */
function consts(src: string): Map<string, number> {
  const out = new Map<string, number>();
  for (const m of src.matchAll(/^\s*(?:pub\s+)?const\s+([A-Z_]+)\s*:\s*\w+\s*=\s*([^;]+);/gm)) {
    const expr = m[2].replace(/_/g, '').trim();
    if (!/^[\d.e\s*+]+$/.test(expr)) continue;
    out.set(m[1], expr.split('*').reduce((a, x) => a * Number(x.trim()), 1));
  }
  return out;
}

test('LIMITS 与 crates/core 的 limits / collision 常量一致', { skip }, () => {
  const scene = readFileSync(SCENE_RS, 'utf8');
  const block = /pub mod limits \{([\s\S]*?)\n\}/.exec(scene);
  assert.ok(block, 'scene.rs 中找不到 pub mod limits');
  const core = consts(block[1]);
  const col = consts(readFileSync(COLLISION_RS, 'utf8'));
  const pairs: [string, number | undefined, number][] = [
    ['MAX_INPUT_BYTES', core.get('MAX_INPUT_BYTES'), LIMITS.maxInputBytes],
    ['MAX_DURATION_TICKS', core.get('MAX_DURATION_TICKS'), LIMITS.maxDurationTicks],
    ['MAX_BLOCKS', core.get('MAX_BLOCKS'), LIMITS.maxBlocks],
    ['MAX_EMITTERS', core.get('MAX_EMITTERS'), LIMITS.maxEmitters],
    ['MAX_DISPLAYS', core.get('MAX_DISPLAYS'), LIMITS.maxDisplays],
    ['MAX_KEYFRAMES_PER_TRACK', core.get('MAX_KEYFRAMES_PER_TRACK'), LIMITS.maxKeyframesPerTrack],
    ['MAX_KEYFRAMES_TOTAL', core.get('MAX_KEYFRAMES_TOTAL'), LIMITS.maxKeyframesTotal],
    ['MAX_PEAK_PARTICLES', core.get('MAX_PEAK_PARTICLES'), LIMITS.maxPeakEstimate],
    ['MAX_PARTICLE_STEPS', core.get('MAX_PARTICLE_STEPS'), LIMITS.maxParticleSteps],
    ['MAX_COLLISION_WORK', core.get('MAX_COLLISION_WORK'), LIMITS.maxCollisionWork],
    ['MAX_COORD', core.get('MAX_COORD'), LIMITS.maxCoord],
    ['MAX_SEED', core.get('MAX_SEED'), LIMITS.maxSeed],
    ['MAX_ID_LEN', core.get('MAX_ID_LEN'), LIMITS.maxIdLen],
    ['CELL', col.get('CELL'), LIMITS.collisionCell],
    ['MAX_CELLS_PER_BLOCK', col.get('MAX_CELLS_PER_BLOCK'), LIMITS.maxCellsPerBlock],
  ];
  for (const [name, coreValue, sdkValue] of pairs) {
    assert.notEqual(coreValue, undefined, `core 缺少常量 ${name}（被改名或删除？）`);
    assert.equal(sdkValue, coreValue, `${name}: core=${coreValue} SDK=${sdkValue}`);
  }
  // 关键帧 tick 上限在 scene.rs 中写作 MAX_DURATION_TICKS as f64 * 2.0
  assert.match(scene, /closed\(\s*0\.0,\s*MAX_DURATION_TICKS as f64 \* 2\.0,?\s*\)/);
  assert.equal(LIMITS.maxKeyTick, LIMITS.maxDurationTicks * 2);
  // 每个 core 上限都应有 SDK 对应项，新增常量时这里会提醒补齐
  const known = new Set(pairs.map((p) => p[0]));
  assert.deepEqual([...core.keys()].filter((k) => !known.has(k)), [], 'core 新增了 SDK 未镜像的上限');
});
