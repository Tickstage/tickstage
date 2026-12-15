// 交付目标的上限镜像与检查。预览（studio-core）上限见 validate.ts 的 LIMITS，始终强制；
// Paper 交付（delivery/packer）上限只在效果或构建选项显式声明 targets 含 'paper' 时阻断，
// 否则只写进 manifest.delivery 供参考，不产生警告。
import type { Scene, SceneIssue } from './types.ts';

export const TARGETS = ['preview', 'paper'] as const;
export type Target = (typeof TARGETS)[number];

/**
 * delivery/packer 的公开常量镜像（`studio-fx capabilities` 不输出数值上限，故以源码 `pub const` 为准）：
 * src/source.rs（MAX_ENTITIES、MAX_KEYFRAMES、MAX_DURATION、MAX_LOCAL、MAX_MODELS、关键帧旋转/缩放范围）、
 * src/bake.rs（TOL_*、MAX_SEGMENT_ROTATION_DEG）、src/playback.rs（MAX_OPS*、MAX_PLAYBACK_ENTITIES）。
 * test/delivery-sync.test.ts 逐项比对源码，防止漂移。
 */
export const DELIVERY_LIMITS = {
  paper: {
    /** from-scene 把每个展示体转成一个 item_display 实体 */
    maxEntities: 64,
    maxModels: 128,
    maxKeyframesPerEntity: 1024,
    maxDurationTicks: 12000,
    /** 关键帧平移每轴 ±64（相对特效原点） */
    maxLocal: 64,
    /** 关键帧缩放（= scale × size）每轴 ±64 */
    maxScale: 64,
    /** 关键帧欧拉角每轴 ±36000 度 */
    maxRotationDeg: 36000,
    maxPlaybackEntities: 64,
    maxOps: 200000,
    maxOpsPerTick: 1024,
    /** packer 烘焙到客户端线性插值时的容差（叠加在 SDK 烘焙误差之上） */
    tolTranslation: 0.02,
    tolScale: 0.02,
    tolRotationDeg: 2,
    maxSegmentRotationDeg: 120,
    /** 小数 tick 关键帧在 packer 里是 timing.subtick（approximate，需要确认），因此要求整 tick */
    integerTicks: true,
  },
};

export interface DeliveryCheck {
  target: Target;
  fits: boolean;
  usage: { entities: number; maxEntities: number; durationTicks: number; maxDurationTicks: number; maxKeysPerEntity: number };
  issues: SceneIssue[];
  /** 非上限类的能力提示（由 packer 的能力表决定是否需要确认） */
  notes: string[];
}

/** 检查场景能否不降级地交给 Paper 打包器（只看上限与整 tick；粒子等能力的近似由 packer 能力表裁决） */
export function checkPaper(scene: Scene): DeliveryCheck {
  const L = DELIVERY_LIMITS.paper;
  const issues: SceneIssue[] = [];
  const err = (path: string, message: string, value?: unknown, hint?: string) =>
    issues.push({ code: 'target_limit', severity: 'error', path, message, ...(value !== undefined ? { value } : {}), ...(hint ? { hint } : {}) });
  const displays = scene.displays ?? [];
  if (displays.length > L.maxEntities) {
    err('displays', `Paper 交付：展示体 ${displays.length} 个，超过打包器实体上限 ${L.maxEntities}（预览上限另为 256）`, displays.length, '合并静止部件、减少分段，或把纯装饰部件移出该交付版本');
  }
  if (scene.durationTicks > L.maxDurationTicks) err('durationTicks', `Paper 交付：时长 ${scene.durationTicks} tick 超过 ${L.maxDurationTicks}`, scene.durationTicks);
  let maxKeys = 0;
  displays.forEach((d, i) => {
    maxKeys = Math.max(maxKeys, d.keyframes.length);
    if (d.keyframes.length > L.maxKeyframesPerEntity) err(`displays[${i}].keyframes`, `Paper 交付：关键帧 ${d.keyframes.length} 超过 ${L.maxKeyframesPerEntity}`, d.keyframes.length);
    const size = d.size ?? [1, 1, 1];
    d.keyframes.forEach((k, j) => {
      const p = `displays[${i}].keyframes[${j}]`;
      if (!Number.isInteger(k.tick)) err(`${p}.tick`, `Paper 交付：小数 tick ${k.tick} 会被取整（timing.subtick 近似）`, k.tick, '关键帧放在整 tick 上（rig 烘焙默认如此）');
      if (k.translation.some((v) => Math.abs(v) > L.maxLocal)) err(`${p}.translation`, `Paper 交付：平移超出 ±${L.maxLocal} 格`, k.translation, '把特效原点放在作品中心附近');
      const s = k.scale ?? [1, 1, 1];
      if (s.some((v, a) => Math.abs(v * size[a]) > L.maxScale)) err(`${p}.scale`, `Paper 交付：scale×size 超出 ±${L.maxScale}`, s.map((v, a) => v * size[a]));
      if ((k.rotation ?? [0, 0, 0]).some((v) => Math.abs(v) > L.maxRotationDeg)) err(`${p}.rotation`, `Paper 交付：欧拉角超出 ±${L.maxRotationDeg}°`, k.rotation, '缩短连续多圈旋转的时长');
    });
  });
  const notes: string[] = [];
  if (scene.blocks.length) notes.push('scene.blocks：静态方块不进交付包（packer 能力 unsupported，导出需显式 omit）');
  if (scene.emitters.length) notes.push('emitters：粒子按 packer 能力表近似（particle.* approximate，导出需逐项确认）');
  if (scene.camera.keyframes?.length) notes.push('camera.keyframes：镜头控制需要客户端 mod（camera.control requires_mod）');
  return {
    target: 'paper',
    fits: issues.length === 0,
    usage: { entities: displays.length, maxEntities: L.maxEntities, durationTicks: scene.durationTicks, maxDurationTicks: L.maxDurationTicks, maxKeysPerEntity: maxKeys },
    issues,
    notes,
  };
}

/** 解析目标列表；非法名抛错 */
export function parseTargets(v: unknown): Target[] {
  const list = typeof v === 'string' ? v.split(',').map((x) => x.trim()).filter(Boolean) : v;
  if (!Array.isArray(list)) throw new Error('targets 应为数组或逗号分隔字符串');
  for (const t of list) if (!(TARGETS as readonly unknown[]).includes(t)) throw new Error(`未知交付目标 "${String(t)}"（可选 ${TARGETS.join('|')}）`);
  return [...new Set(list as Target[])];
}
