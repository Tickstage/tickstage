import { add, clamp, lerp3, scale, sub, TAU } from '../math.ts';
import type { Vec3 } from '../types.ts';
import { LIMITS } from '../validate.ts';
import { finite, invalid, sample, vector } from './check.ts';

/**
 * 将任意纯采样函数展开为从头到尾的拖影。间隔可为小数 tick，早于 0 的部分保持首帧。
 * 例如 trail(t => path.at(t / 40), 6, 1.5)(tick)。
 */
export function trail<T>(source: (tick: number) => T, count: number, spacing = 1): (tick: number) => T[] {
  if (!Number.isSafeInteger(count) || count < 1 || count > LIMITS.maxKeyframesTotal) {
    invalid('trail.count', `需要 1..${LIMITS.maxKeyframesTotal} 的整数`);
  }
  if (finite('trail.spacing', spacing) <= 0) invalid('trail.spacing', '间隔必须为正');
  return tick => {
    finite('trail.tick', tick);
    return Array.from({ length: count }, (_, i) => sample('trail', source, Math.max(0, tick - spacing * i)));
  };
}

export interface FollowOptions {
  /** 无阻尼固有周期（tick），越大跟随越慢，默认 10。 */
  period?: number;
  /** 阻尼比 (0,1]，1 为临界阻尼，减小会增加回弹，默认 0.75。 */
  damping?: number;
}

/**
 * 惯性跟随标量或 Vec3（例如骨骼局部位移、已展开的角度）。
 * 从首帧静止开始，预烘焙 0..durationTicks 的整刻响应。区间外保持，刻间线性插值。
 */
export function follow(target: (tick: number) => Vec3, durationTicks: number, options?: FollowOptions): (tick: number) => Vec3;
export function follow(target: (tick: number) => number, durationTicks: number, options?: FollowOptions): (tick: number) => number;
export function follow(target: (tick: number) => number | Vec3, durationTicks: number, options: FollowOptions = {}) {
  const { period = 10, damping = 0.75 } = options;
  if (!Number.isInteger(durationTicks) || durationTicks < 1 || durationTicks > LIMITS.maxDurationTicks) {
    invalid('follow.durationTicks', `需要 1..${LIMITS.maxDurationTicks} 的整 tick`);
  }
  if (finite('follow.period', period) < 2) invalid('follow.period', '周期至少为 2 tick');
  if (!(damping > 0 && damping <= 1) || !Number.isFinite(damping)) invalid('follow.damping', '需要 (0,1] 的阻尼比');

  // x'' + 2a x' + w²(x - target) = 0。每刻对新目标积分一步，使用解析解，避免显式欧拉发散。
  const w = TAU / period, a = w * damping, b = w * Math.sqrt(1 - damping * damping);
  const decay = Math.exp(-a);
  const c = decay * Math.cos(b), s = decay * (b === 0 ? 1 : Math.sin(b) / b);
  const frames: Vec3[] = [];
  let velocity: Vec3 = [0, 0, 0];
  let scalar = false;
  for (let t = 0; t <= durationTicks; t++) {
    const value = sample('follow', target, t);
    const path = `follow(${t})`;
    if (!t) scalar = typeof value === 'number';
    if (scalar !== (typeof value === 'number')) invalid(path, '采样值类型必须一致');
    const goal: Vec3 = typeof value === 'number' ? [finite(path, value), 0, 0] : vector(path, value);
    if (!t) {
      frames.push(goal);
      continue;
    }
    const delta = sub(goal, frames[t - 1]);
    const offset = add(scale(delta, 1 - c - a * s), scale(velocity, s));
    velocity = add(scale(delta, w * w * s), scale(velocity, c - a * s));
    frames.push(vector(path, add(frames[t - 1], offset)));
  }
  return (tick: number) => {
    const t = clamp(finite('follow.tick', tick), 0, durationTicks);
    const value = lerp3(frames[Math.floor(t)], frames[Math.ceil(t)], t % 1);
    return scalar ? value[0] : value;
  };
}
