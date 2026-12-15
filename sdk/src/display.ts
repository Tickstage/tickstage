// 展示体（displays）的求值与旋转工具，语义与 studio-core 的 anim.rs / math.rs 一致。
import type { Display, DisplayKey, Ease, Vec3 } from './types.ts';

export type Mat3 = [[number, number, number], [number, number, number], [number, number, number]];

/** 展示体完整位姿（默认值已填） */
export interface ResolvedPose {
  translation: Vec3;
  rotation: Vec3;
  scale: Vec3;
}

export function applyEase(ease: Ease | undefined, u: number): number {
  if (ease === 'step') return 0;
  if (ease === 'smooth') return u * u * (3 - 2 * u);
  return u;
}

/**
 * 关键帧求值（core anim::sample）：早于首帧取首帧、晚于末帧取末帧；
 * 区段 [a,b) 用 a.ease，tick 恰好落在关键帧上时取该帧值。keys 须非空且严格递增。
 */
export function sampleKeys<K extends { tick: number; ease?: Ease }>(keys: readonly K[], tick: number, lerpValue: (a: K, b: K, u: number) => K): K {
  let next = 0;
  while (next < keys.length && keys[next].tick <= tick) next++;
  if (next === 0) return keys[0];
  if (next === keys.length) return keys[next - 1];
  const a = keys[next - 1];
  const b = keys[next];
  return lerpValue(a, b, applyEase(a.ease, (tick - a.tick) / (b.tick - a.tick)));
}

const l3 = (a: Vec3, b: Vec3, u: number): Vec3 => [a[0] + (b[0] - a[0]) * u, a[1] + (b[1] - a[1]) * u, a[2] + (b[2] - a[2]) * u];
const resolve = (k: DisplayKey): ResolvedPose => ({ translation: k.translation, rotation: k.rotation ?? [0, 0, 0], scale: k.scale ?? [1, 1, 1] });

/** 展示体在任意（可为小数）tick 的位姿，等同 core 帧输出里的 translation/rotation/scale */
export function displayPoseAt(display: Pick<Display, 'keyframes'>, tick: number): ResolvedPose {
  const k = sampleKeys(display.keyframes, tick, (a, b, u) => {
    const pa = resolve(a);
    const pb = resolve(b);
    return { tick, translation: l3(pa.translation, pb.translation, u), rotation: l3(pa.rotation, pb.rotation, u), scale: l3(pa.scale, pb.scale, u) };
  });
  return resolve(k);
}

// ---------- 旋转：R = Rz·Ry·Rx（外旋，先 X 再 Y 再 Z），角度单位为度 ----------
const D = Math.PI / 180;

export function eulerToMatrix(deg: Vec3): Mat3 {
  const [sx, cx] = [Math.sin(deg[0] * D), Math.cos(deg[0] * D)];
  const [sy, cy] = [Math.sin(deg[1] * D), Math.cos(deg[1] * D)];
  const [sz, cz] = [Math.sin(deg[2] * D), Math.cos(deg[2] * D)];
  return [
    [cz * cy, cz * sy * sx - sz * cx, cz * sy * cx + sz * sx],
    [sz * cy, sz * sy * sx + cz * cx, sz * sy * cx - cz * sx],
    [-sy, cy * sx, cy * cx],
  ];
}

/** 矩阵 → 欧拉角（度），各分量在 (-180,180]；万向锁（局部 X 指向 ±世界 Z）时取 x=0 */
export function matrixToEuler(m: Mat3): Vec3 {
  const sy = Math.max(-1, Math.min(1, -m[2][0]));
  const y = Math.asin(sy);
  if (Math.abs(Math.cos(y)) > 1e-9) return [Math.atan2(m[2][1], m[2][2]) / D, y / D, Math.atan2(m[1][0], m[0][0]) / D];
  return [0, y / D, Math.atan2(-m[0][1], m[1][1]) / D];
}

export function mulMat3(a: Mat3, b: Mat3): Mat3 {
  const out = [[0, 0, 0], [0, 0, 0], [0, 0, 0]] as Mat3;
  for (let i = 0; i < 3; i++) for (let j = 0; j < 3; j++) out[i][j] = a[i][0] * b[0][j] + a[i][1] * b[1][j] + a[i][2] * b[2][j];
  return out;
}

export function rotateVec(m: Mat3, v: Vec3): Vec3 {
  return [m[0][0] * v[0] + m[0][1] * v[1] + m[0][2] * v[2], m[1][0] * v[0] + m[1][1] * v[1] + m[1][2] * v[2], m[2][0] * v[0] + m[2][1] * v[1] + m[2][2] * v[2]];
}

/** 组合旋转：composeEuler(A, B) 的效果是先做 B 再做 A（R = R_A·R_B），返回等价欧拉角 */
export function composeEuler(...rotations: Vec3[]): Vec3 {
  return matrixToEuler(rotations.map(eulerToMatrix).reduce(mulMat3));
}

/**
 * 把 next 的每个分量平移整圈，使其最接近 prev。
 * core 对欧拉角逐分量线性插值，179° → -179° 会反向转一整圈；连续采样的旋转需要先展开。
 */
export function unwrapEuler(prev: Vec3, next: Vec3): Vec3 {
  return next.map((v, i) => v + 360 * Math.round((prev[i] - v) / 360)) as Vec3;
}
