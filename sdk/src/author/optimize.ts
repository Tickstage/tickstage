import type { Vec3 } from '../types.ts';
import type { AtlasFace, Side } from './atlas.ts';
import type { ModelAsset } from './model.ts';

type Data = Record<string, unknown>;
type Faces = Record<Side, AtlasFace>;

export interface OptimizationStats {
  cubes: number;
  folded: number;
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
    const radius = Math.hypot(...p) + Math.hypot(...q);
    const nearSnap = [0, 22.5, 45].some(a => Math.abs(remainder) !== a && Math.abs(Math.abs(remainder) - a) < 0.02);
    const tolerance = 1e-4;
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
