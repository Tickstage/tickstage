import { unwrapEuler } from '../display.ts';
import { add, clamp, len, lerp3, sub } from '../math.ts';
import type { Vec3 } from '../types.ts';
import { LIMITS } from '../validate.ts';
import { finite, invalid, sample, vector } from './check.ts';

export interface PathPose {
  position: Vec3;
  /** 单位切向量。 */
  tangent: Vec3;
  /** 将局部 +Z 转到 tangent 的展开欧拉角，单位为度。 */
  rotation: Vec3;
}

function unit(v: Vec3): Vec3 {
  const n = len(v);
  return [v[0] / n, v[1] / n, v[2] / n];
}

// R = Ry(yaw) Rx(pitch)。过竖直方向时，选择继续俯仰的等价解，避免偏航瞬间掉头。
function facing([x, y, z]: Vec3, prev?: Vec3): Vec3 {
  const degrees = 180 / Math.PI;
  const horizontal = Math.hypot(x, z);
  const pitch = -Math.atan2(y, horizontal) * degrees;
  const yaw = horizontal < 1e-12 ? prev?.[1] ?? 0 : Math.atan2(x, z) * degrees;
  if (!prev) return [pitch, yaw, 0];
  const a = unwrapEuler(prev, [pitch, yaw, 0]);
  const b = unwrapEuler(prev, [180 - pitch, yaw + 180, 0]);
  // 一段内切向的水平投影沿直线变化。只有投影经过原点才可换解。
  // 仅按角差选最近解会在擦过极点时切换分支，造成约 180 度的跳变。
  const prevHorizontal = Math.cos(prev[0] / degrees);
  if (horizontal >= 1e-12 && Math.abs(prevHorizontal) >= 1e-12) {
    const delta = (yaw - prev[1]) / degrees;
    const crossesPole = Math.abs(Math.sin(delta)) < 1e-12 && Math.cos(delta) * prevHorizontal < 0;
    return (prevHorizontal > 0) !== crossesPole ? a : b;
  }
  return len(sub(a, prev)) <= len(sub(b, prev)) ? a : b;
}

/**
 * 按弧长比例取样。只在构造时等参数取 segments + 1 个点，折线近似弧长；
 * 高频曲线请增加 segments。重复点合并，完全静止时朝 +Z。at(u) 夹到 [0,1]。
 * 切向在相邻弦的角平分线之间插值，闭合曲线首尾共用切向，折返点取出发方向。
 */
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

  // 预展开角度，与 at() 的调用顺序无关。折返尖点两侧各用本段切向。
  const closed = length > 0 && len(sub(points[0], points.at(-1)!)) <= length * 1e-12;
  const tangents = points.map((_, i) => {
    if (!closed && (!i || i === directions.length)) return directions[i] ?? directions[i - 1];
    const sum = add(directions.at(i - 1)!, directions[i] ?? directions[0]);
    return len(sum) < 1e-10 ? undefined : unit(sum);
  });
  // 竖直起步时预取第一个非竖直方向，避免刚离开极点就突转。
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
