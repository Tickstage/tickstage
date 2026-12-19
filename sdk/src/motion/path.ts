import { unwrapEuler } from '../display.ts';
import { add, clamp, len, lerp3, sub } from '../math.ts';
import type { Vec3 } from '../types.ts';
import { LIMITS } from '../validate.ts';
import { finite, invalid, sample, vector } from './check.ts';

export interface PathPose {
  position: Vec3;
  tangent: Vec3;
  rotation: Vec3;
}

function unit(v: Vec3): Vec3 {
  const n = len(v);
  return [v[0] / n, v[1] / n, v[2] / n];
}

function facing([x, y, z]: Vec3, prev?: Vec3): Vec3 {
  const degrees = 180 / Math.PI;
  const horizontal = Math.hypot(x, z);
  const pitch = -Math.atan2(y, horizontal) * degrees;
  const yaw = horizontal < 1e-12 ? prev?.[1] ?? 0 : Math.atan2(x, z) * degrees;
  if (!prev) return [pitch, yaw, 0];
  const a = unwrapEuler(prev, [pitch, yaw, 0]);
  const b = unwrapEuler(prev, [180 - pitch, yaw + 180, 0]);
  const prevHorizontal = Math.cos(prev[0] / degrees);
  if (horizontal >= 1e-12 && Math.abs(prevHorizontal) >= 1e-12) {
    const delta = (yaw - prev[1]) / degrees;
    const crossesPole = Math.abs(Math.sin(delta)) < 1e-12 && Math.cos(delta) * prevHorizontal < 0;
    return (prevHorizontal > 0) !== crossesPole ? a : b;
  }
  return len(sub(a, prev)) <= len(sub(b, prev)) ? a : b;
}

export function arcPath(point: (u: number) => Vec3, segments = 256) {
  if (!Number.isSafeInteger(segments) || segments < 1 || segments > LIMITS.maxKeyframesTotal) {
    invalid('arcPath.segments', `需要 1..${LIMITS.maxKeyframesTotal} 的整数`);
  }
  const points: Vec3[] = [];
  const distances: number[] = [];
  const directions: Vec3[] = [];
  let length = 0;
  for (let i = 0; i <= segments; i++) {
    const u = i / segments;
    const p = vector(`arcPath(${u})`, sample('arcPath', point, u));
    if (i) {
      const delta = sub(p, points.at(-1)!);
      const next = finite('arcPath.length', length + len(delta));
      if (next === length) continue;
      length = next;
      directions.push(unit(delta));
    }
    points.push(p);
    distances.push(length);
  }

  const closed = length > 0 && len(sub(points[0], points.at(-1)!)) <= length * 1e-12;
  const tangents = points.map((_, i) => {
    if (!closed && (!i || i === directions.length)) return directions[i] ?? directions[i - 1];
    const sum = add(directions.at(i - 1)!, directions[i] ?? directions[0]);
    return len(sum) < 1e-10 ? undefined : unit(sum);
  });
  const heading = directions.find(([x, , z]) => Math.hypot(x, z) >= 1e-12);
  const rotations: Vec3[] = [];
  for (let i = 0; i < directions.length; i++) {
    const tangent = tangents[i] ?? directions[i];
    const verticalStart = i === 0 && Math.hypot(tangent[0], tangent[2]) < 1e-12;
    rotations.push(facing(tangent, verticalStart && heading ? facing(heading) : rotations.at(-1)));
  }

  function at(fraction: number): PathPose {
    const distance = clamp(finite('arcPath.at', fraction)) * length;
    if (!length) return { position: [...points[0]], tangent: [0, 0, 1], rotation: [0, 0, 0] };
    let lo = 0, hi = points.length - 1;
    while (hi - lo > 1) {
      const mid = Math.floor((lo + hi) / 2);
      if (distances[mid] <= distance) lo = mid;
      else hi = mid;
    }
    const u = (distance - distances[lo]) / (distances[hi] - distances[lo]);
    const position: Vec3 = u === 1 ? [...points[hi]] : lerp3(points[lo], points[hi], u);
    if (distance === length && closed && !tangents[0]) {
      return { position, tangent: [...directions[0]], rotation: facing(directions[0], rotations[0]) };
    }
    const tangent = unit(lerp3(tangents[lo] ?? directions[lo], tangents[hi] ?? directions[lo], u));
    return { position, tangent, rotation: facing(tangent, rotations[lo]) };
  }
  return { length, at };
}
