import type { RGB, Vec3 } from './types.ts';

export const TAU = Math.PI * 2;

export const clamp = (x: number, lo = 0, hi = 1): number => Math.min(hi, Math.max(lo, x));
export const lerp = (a: number, b: number, t: number): number => a + (b - a) * t;
export const invLerp = (a: number, b: number, x: number): number => (b === a ? 0 : (x - a) / (b - a));
export const remap = (x: number, a0: number, a1: number, b0: number, b1: number): number =>
  lerp(b0, b1, invLerp(a0, a1, x));

/** 缓动函数，输入输出都在 0..1 */
export const ease = {
  linear: (t: number) => t,
  inQuad: (t: number) => t * t,
  outQuad: (t: number) => 1 - (1 - t) * (1 - t),
  inOutQuad: (t: number) => (t < 0.5 ? 2 * t * t : 1 - (-2 * t + 2) ** 2 / 2),
  inCubic: (t: number) => t * t * t,
  outCubic: (t: number) => 1 - (1 - t) ** 3,
  inOutSine: (t: number) => -(Math.cos(Math.PI * t) - 1) / 2,
  outExpo: (t: number) => (t >= 1 ? 1 : 1 - 2 ** (-10 * t)),
  outBack: (t: number) => 1 + 2.70158 * (t - 1) ** 3 + 1.70158 * (t - 1) ** 2,
  /** 0→1→0 的钟形，用于渐强渐弱 */
  bell: (t: number) => Math.sin(Math.PI * clamp(t)),
};
export type Easing = (t: number) => number;

// ---------- 向量 ----------
export const v3 = (x: number, y: number, z: number): Vec3 => [x, y, z];
export const add = (a: Vec3, b: Vec3): Vec3 => [a[0] + b[0], a[1] + b[1], a[2] + b[2]];
export const sub = (a: Vec3, b: Vec3): Vec3 => [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
export const scale = (a: Vec3, k: number): Vec3 => [a[0] * k, a[1] * k, a[2] * k];
export const len = (a: Vec3): number => Math.hypot(a[0], a[1], a[2]);
export const lerp3 = (a: Vec3, b: Vec3, t: number): Vec3 => [lerp(a[0], b[0], t), lerp(a[1], b[1], t), lerp(a[2], b[2], t)];

/** 水平极坐标：绕 Y 轴角度 angle（弧度）、半径 r、高度 y，可加中心 */
export const polar = (r: number, angle: number, y = 0, center: Vec3 = [0, 0, 0]): Vec3 => [
  center[0] + Math.cos(angle) * r,
  center[1] + y,
  center[2] + Math.sin(angle) * r,
];

/** 二次贝塞尔 */
export const bezier2 = (a: Vec3, c: Vec3, b: Vec3, t: number): Vec3 => lerp3(lerp3(a, c, t), lerp3(c, b, t), t);

// ---------- 颜色（sRGB 编码值 0..1，与 scene.md 一致） ----------
export function hex(code: string): RGB {
  const m = /^#?([0-9a-f]{6})$/i.exec(code.trim());
  if (!m) throw new Error(`hex(): 非法颜色 "${code}"，应为 #rrggbb`);
  const n = parseInt(m[1], 16);
  return [((n >> 16) & 255) / 255, ((n >> 8) & 255) / 255, (n & 255) / 255];
}

/** h 为 0..360，s/l 为 0..1 */
export function hsl(h: number, s: number, l: number): RGB {
  const hh = (((h % 360) + 360) % 360) / 60;
  const c = (1 - Math.abs(2 * l - 1)) * s;
  const x = c * (1 - Math.abs((hh % 2) - 1));
  const m = l - c / 2;
  const [r, g, b] =
    hh < 1 ? [c, x, 0] : hh < 2 ? [x, c, 0] : hh < 3 ? [0, c, x] : hh < 4 ? [0, x, c] : hh < 5 ? [x, 0, c] : [c, 0, x];
  return [clamp(r + m), clamp(g + m), clamp(b + m)];
}

export const mix = (a: RGB, b: RGB, t: number): RGB => [lerp(a[0], b[0], t), lerp(a[1], b[1], t), lerp(a[2], b[2], t)];
export const brighten = (c: RGB, k: number): RGB => [clamp(c[0] * k), clamp(c[1] * k), clamp(c[2] * k)];
/** 向白色靠拢 */
export const tint = (c: RGB, t: number): RGB => mix(c, [1, 1, 1], t);
/** 向黑色靠拢 */
export const shade = (c: RGB, t: number): RGB => mix(c, [0, 0, 0], t);

/** 多段渐变：gradient([c0,c1,c2])(t) */
export function gradient(stops: readonly RGB[]): (t: number) => RGB {
  if (stops.length === 0) throw new Error('gradient(): 至少需要一个颜色');
  return (t: number) => {
    if (stops.length === 1) return stops[0];
    const x = clamp(t) * (stops.length - 1);
    const i = Math.min(Math.floor(x), stops.length - 2);
    return mix(stops[i], stops[i + 1], x - i);
  };
}

/** 色相整体偏移，用于参数化变体 */
export function hueShift(c: RGB, degrees: number): RGB {
  const [r, g, b] = c;
  const max = Math.max(r, g, b);
  const min = Math.min(r, g, b);
  const l = (max + min) / 2;
  if (max === min) return c;
  const d = max - min;
  const s = l > 0.5 ? d / (2 - max - min) : d / (max + min);
  let h = max === r ? (g - b) / d + (g < b ? 6 : 0) : max === g ? (b - r) / d + 2 : (r - g) / d + 4;
  h *= 60;
  return hsl(h + degrees, s, l);
}
