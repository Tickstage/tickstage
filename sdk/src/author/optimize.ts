import type { Vec3 } from '../types.ts';
import type { AtlasFace, Side } from './atlas.ts';
import type { ModelAsset } from './model.ts';

type Data = Record<string, unknown>;
type Faces = Record<Side, AtlasFace>;

export interface OptimizationStats {
  /** 只统计 cube。实际 ItemDisplay 数量由交付打包器确定。 */
  cubes: number;
  folded: number;
  /** folded 中余角为零的数量。 */
  axisAligned: number;
  skipped: {
    noQuarterTurn: number;
    multiAxis: number;
    unsupported: number;
    staticRotation: number;
    directAnimation: number;
    precision: number;
  };
}

function record(x: unknown): x is Data {
  return x !== null && typeof x === 'object' && !Array.isArray(x);
}

function finite(x: unknown, n: number): boolean {
  return Array.isArray(x) && x.length === n && Array.from(x).every(v =>
    Number.isFinite(v) && Number.isFinite(Math.fround(v)));
}

function vector(x: unknown): x is Vec3 {
  return finite(x, 3);
}

// 从面外看，记录法线以及贴图上边从左到右的方向。与原生 FACE_CORNERS 同向。
// 用 ±1、±2、±3 表示有符号的 X、Y、Z 轴。
const basis: Record<Side, [normal: number, right: number, down: number]> = {
  north: [-3, -1, -2], east: [1, -3, -2], south: [3, 1, -2],
  west: [-1, 3, -2], up: [2, 1, 3], down: [-2, 1, -3],
};
const sides = Object.keys(basis) as Side[];

function perFace(x: unknown): x is Faces {
  if (!record(x) || Object.keys(x).length !== sides.length) return false;
  return sides.every(side => {
    const f = x[side];
    return record(f) && Object.keys(f).every(k => ['texture', 'uv', 'rotation'].includes(k))
      && (f.texture === null || (typeof f.texture === 'number' && Number.isSafeInteger(f.texture) && f.texture >= 0))
      && finite(f.uv, 4) && (f.rotation === undefined || [0, 90, 180, 270].includes(f.rotation as number));
  });
}

// R(angle) = R(remainder) · Q。Q 只交换轴并改变符号，不经三角函数重算边界。
function quarterTurn(axis: number, turns: number) {
  const a = (axis + 1) % 3, b = (axis + 2) % 3, count = (turns % 4 + 4) % 4;
  function rotate(v: Vec3): Vec3 {
    const r: Vec3 = [...v];
    for (let i = 0; i < count; i++) [r[a], r[b]] = [-r[b], r[a]];
    return r;
  }
  const axes = rotate([1, 2, 3]);
  function direction(d: number) {
    const i = axes.findIndex(v => Math.abs(v) === Math.abs(d));
    return Math.sign(d * axes[i]) * (i + 1);
  }
  function remap(faces: Faces) {
    const mapped = {} as Faces;
    for (const side of sides) {
      const [n, u] = basis[side];
      const normal = direction(n);
      const target = sides.find(s => basis[s][0] === normal)!;
      const [, right, down] = basis[target];
      const shift = [right, down, -right, -down].indexOf(direction(u));
      // 保留 UV 端点顺序（包括镜像），只叠加面坐标系的顺时针转角。
      const face = { ...faces[side] };
      if (face.texture !== null && shift) {
        const angle = ((face.rotation ?? 0) + shift * 90) % 360;
        if (angle) face.rotation = angle;
        else delete face.rotation;
      }
      mapped[target] = face;
    }
    return mapped;
  }
  return { rotate, remap };
}

// 静止骨骼的旋转会与方块相乘后再由打包器判定能否合批。保留这些方块，
// 避免把原来互相抵消的旋转拆成更多实体。动画骨骼自身作为独立坐标系。
function constraints(bb: Data) {
  const targeted = new Set<string>(), animated = new Set<string>(), rotated = new Set<string>();
  if (Array.isArray(bb.animations)) for (const clip of bb.animations) {
    if (!record(clip) || !record(clip.animators)) continue;
    for (const [id, track] of Object.entries(clip.animators)) {
      targeted.add(id);
      if (record(track) && track.type === 'bone' && Array.isArray(track.keyframes) &&
          track.keyframes.some(k => ['rotation', 'position', 'scale'].includes(k?.channel))) animated.add(id);
    }
  }
  function walk(items: unknown[], inherited: boolean) {
    for (const item of items) {
      if (typeof item === 'string' && inherited) rotated.add(item);
      if (!record(item) || !Array.isArray(item.children)) continue;
      const anchor = typeof item.uuid === 'string' && animated.has(item.uuid);
      walk(item.children, !anchor && (inherited || !vector(item.rotation) || item.rotation.some(n => n !== 0)));
    }
  }
  if (Array.isArray(bb.outliner)) walk(bb.outliner, false);
  return { targeted, rotated };
}

const fields = new Set(['name', 'uuid', 'type', 'from', 'to', 'origin', 'rotation', 'faces', 'box_uv', 'visibility', 'export']);

/**
 * 显式选择后，对 model() 的独立副本折叠单轴方块旋转。保留原枢轴、骨架、轨道及 UUID。
 * 不识别的元素原样保留。例：const { model: compact, stats } = optimizeModel(original)。
 */
export function optimizeModel(source: ModelAsset): { model: ModelAsset; stats: OptimizationStats } {
  const model = structuredClone(source);
  const stats: OptimizationStats = {
    cubes: 0, folded: 0, axisAligned: 0,
    skipped: { noQuarterTurn: 0, multiAxis: 0, unsupported: 0, staticRotation: 0, directAnimation: 0, precision: 0 },
  };
  const bb = model.bbmodel;
  if (!record(bb) || !Array.isArray(bb.elements)) return { model, stats };
  const supported = record(bb.meta) && bb.meta.model_format === 'free' && bb.meta.format_version === '4.10'
    && bb.meta.box_uv === false && !('groups' in bb);
  const { targeted, rotated } = constraints(bb);
  const { skipped } = stats;
  for (const cube of bb.elements) {
    if (!record(cube) || cube.type !== 'cube') continue;
    stats.cubes++;
    const { origin, from, to, rotation, faces, uuid } = cube;
    if (!supported || typeof uuid !== 'string' || !vector(rotation) || !vector(origin) ||
        !vector(from) || !vector(to) || from.some((v, i) => Math.fround(v) >= Math.fround(to[i])) ||
        Object.keys(cube).some(k => !fields.has(k)) || (cube.box_uv ?? false) !== false || !perFace(faces)) {
      skipped.unsupported++;
      continue;
    }
    if (rotation.filter(Boolean).length > 1) { skipped.multiAxis++; continue; }
    const axis = rotation.findIndex(n => Math.abs(n) > 45);
    if (axis < 0) { skipped.noQuarterTurn++; continue; }
    if (targeted.has(uuid)) { skipped.directAnimation++; continue; }
    if (rotated.has(uuid)) { skipped.staticRotation++; continue; }

    const angle = rotation[axis], turns = Math.round(angle / 90), remainder = angle - turns * 90;
    const { rotate, remap } = quarterTurn(axis, turns);
    const point = (p: Vec3) => rotate([p[0] - origin[0], p[1] - origin[1], p[2] - origin[2]]);
    const p = point(from), q = point(to);
    const lo = origin.map((o, i) => i === axis ? from[i] : o + Math.min(p[i], q[i]));
    const hi = origin.map((o, i) => i === axis ? to[i] : o + Math.max(p[i], q[i]));
    // 大角度、远枢轴和小尺寸可能在原生 f32 中丢失有效位。近似原版角度
    // 也不能交给打包器的矩阵容差吸附到 0、±22.5 或 ±45。
    const radius = Math.hypot(...p) + Math.hypot(...q);
    const nearSnap = [0, 22.5, 45].some(a => Math.abs(remainder) !== a && Math.abs(Math.abs(remainder) - a) < 0.02);
    const tolerance = 1e-4; // 模型单位，1 格 = 16。
    const angularError = radius * Math.max(1, Math.abs(angle) * Math.PI / 180) * 2 ** -23;
    if (!Number.isSafeInteger(turns) || nearSnap || angularError > tolerance ||
        lo.some((v, i) => Math.fround(v) >= Math.fround(hi[i])) ||
        [...origin, ...from, ...to, ...lo, ...hi].some(v => Math.abs(Math.fround(v) - v) > tolerance)) {
      skipped.precision++;
      continue;
    }
    const residual: Vec3 = [0, 0, 0];
    residual[axis] = remainder;
    Object.assign(cube, { from: lo, to: hi, rotation: residual, faces: remap(faces) });
    stats.folded++;
    if (remainder === 0) stats.axisAligned++;
  }
  return { model, stats };
}
