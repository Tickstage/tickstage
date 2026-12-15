/**
 * 迭代用的画面度量：只看真实渲染出的像素。
 * 每个采样 tick 有三张同机位同尺寸的帧：full（成片）、bg（去掉发射器）、env（只剩天空与地面）。
 * 粒子像素 = full 与 bg 的差；主体像素 = bg 与 env 的差（方块 + 展示体）。
 */
import type { Image } from './png.ts';

export const DELTA_THRESHOLD = 24;
const BORDER_BAND = 0.03;
const ACTIVE_COVERAGE = 0.002;

export interface TickMetrics {
  tick: number;
  /** 多变体采样或逐 tick 复核时标明这一帧属于哪个变体 */
  variant?: string;
  particles?: number;
  coverage: number;
  border: number;
  occlusion: number;
  clipped: number;
  contrast: number;
  centroid?: [number, number];
  centerOffset: number;
  bbox?: [number, number, number, number];
  subjectPixels: number;
}

/**
 * agg：度量怎么由逐帧值汇总。max = 各帧最大值（任何一帧超上限即可判定违反，与其余帧无关）；
 * mean / ratio = 全体帧上的平均或比例（只有扫完整段才能下结论）。
 */
export const METRICS: Record<string, { unit: string; meaning: string; perTick?: keyof TickMetrics; agg: 'max' | 'mean' | 'ratio' }> = {
  'coverage.peak': { unit: '0..1', meaning: '各采样帧里粒子像素占画面比例的最大值（粒子像素 = 成片与去粒子帧任一通道差 > 24）', perTick: 'coverage', agg: 'max' },
  'coverage.mean': { unit: '0..1', meaning: '粒子像素占比在各采样帧上的平均', perTick: 'coverage', agg: 'mean' },
  'border.peak': { unit: '0..1', meaning: '画面四周 3% 边带里粒子像素占比的最大值；高 = 冲出画框', perTick: 'border', agg: 'max' },
  'occlusion.peak': { unit: '0..1', meaning: '主体（方块+展示体）像素被粒子盖住的比例最大值；高 = 主体被淹没', perTick: 'occlusion', agg: 'max' },
  'clipped.peak': { unit: '0..1', meaning: '粒子像素里接近纯白（三通道 ≥ 250）的像素占画面比例最大值；高 = 过曝', perTick: 'clipped', agg: 'max' },
  'contrast.mean': { unit: '0..1', meaning: '粒子像素与其背后画面的平均差（/255），只在有粒子的帧上平均；低 = 粒子与背景糊在一起', perTick: 'contrast', agg: 'mean' },
  'active.ratio': { unit: '0..1', meaning: '粒子像素占比 ≥ 0.002 的采样帧比例；低 = 大段时间看不到效果', perTick: 'coverage', agg: 'ratio' },
  'center.offset': { unit: '0..0.71', meaning: '粒子像素重心离画面中心的最大归一化距离；高 = 构图偏', perTick: 'centerOffset', agg: 'max' },
  'particles.peak': { unit: '个', meaning: '采样帧上的可见粒子数最大值（后端仿真计数，不是像素）', perTick: 'particles', agg: 'max' },
};

export const PRESETS: Record<string, { metric: string; min?: number; max?: number; weight?: number }[]> = {
  readable: [
    { metric: 'coverage.peak', min: 0.02, max: 0.3 },
    { metric: 'border.peak', max: 0.08 },
    { metric: 'occlusion.peak', max: 0.4 },
    { metric: 'clipped.peak', max: 0.02 },
    { metric: 'contrast.mean', min: 0.12 },
    { metric: 'active.ratio', min: 0.6 },
  ],
};

const r6 = (x: number) => Math.round(x * 1e6) / 1e6;

export function measureTick(tick: number, full: Image, bg: Image, env: Image, particles?: number): TickMetrics {
  if (full.width !== bg.width || full.height !== bg.height || env.width !== full.width || env.height !== full.height) throw new Error('度量用的三张帧尺寸不同');
  const { width: w, height: h } = full;
  const bw = Math.max(1, Math.round(w * BORDER_BAND));
  const bh = Math.max(1, Math.round(h * BORDER_BAND));
  let cov = 0, border = 0, borderTotal = 0, subject = 0, occluded = 0, clipped = 0, deltaSum = 0, sx = 0, sy = 0;
  let x0 = w, y0 = h, x1 = -1, y1 = -1;
  const F = full.rgba, B = bg.rgba, E = env.rgba;
  for (let y = 0; y < h; y++) {
    for (let x = 0; x < w; x++) {
      const o = (y * w + x) * 4;
      const d = Math.max(Math.abs(F[o] - B[o]), Math.abs(F[o + 1] - B[o + 1]), Math.abs(F[o + 2] - B[o + 2]));
      const subj = Math.max(Math.abs(B[o] - E[o]), Math.abs(B[o + 1] - E[o + 1]), Math.abs(B[o + 2] - E[o + 2])) > DELTA_THRESHOLD;
      const inBorder = x < bw || x >= w - bw || y < bh || y >= h - bh;
      if (inBorder) borderTotal++;
      if (subj) subject++;
      if (d <= DELTA_THRESHOLD) continue;
      cov++;
      deltaSum += d;
      sx += x;
      sy += y;
      if (x < x0) x0 = x;
      if (x > x1) x1 = x;
      if (y < y0) y0 = y;
      if (y > y1) y1 = y;
      if (inBorder) border++;
      if (subj) occluded++;
      if (F[o] >= 250 && F[o + 1] >= 250 && F[o + 2] >= 250) clipped++;
    }
  }
  const n = w * h;
  const centroid: [number, number] | undefined = cov ? [r6(sx / cov / w - 0.5), r6(sy / cov / h - 0.5)] : undefined;
  return {
    tick, particles,
    coverage: r6(cov / n),
    border: r6(border / Math.max(1, borderTotal)),
    occlusion: r6(subject ? occluded / subject : 0),
    clipped: r6(clipped / n),
    contrast: r6(cov ? deltaSum / cov / 255 : 0),
    centroid,
    centerOffset: centroid ? r6(Math.hypot(centroid[0], centroid[1])) : 0,
    bbox: cov ? [r6(x0 / w), r6(y0 / h), r6((x1 + 1) / w), r6((y1 + 1) / h)] : undefined,
    subjectPixels: r6(subject / n),
  };
}

export function aggregate(ticks: TickMetrics[]): Record<string, number> {
  const max = (k: keyof TickMetrics) => Math.max(0, ...ticks.map((t) => Number(t[k] ?? 0)));
  const active = ticks.filter((t) => t.coverage >= ACTIVE_COVERAGE);
  const withP = ticks.filter((t) => t.coverage > 0);
  return {
    'coverage.peak': max('coverage'),
    'coverage.mean': r6(ticks.reduce((a, t) => a + t.coverage, 0) / Math.max(1, ticks.length)),
    'border.peak': max('border'),
    'occlusion.peak': max('occlusion'),
    'clipped.peak': max('clipped'),
    'contrast.mean': r6(withP.reduce((a, t) => a + t.contrast, 0) / Math.max(1, withP.length)),
    'active.ratio': r6(active.length / Math.max(1, ticks.length)),
    'center.offset': max('centerOffset'),
    'particles.peak': max('particles'),
  };
}

export interface Objective { metric: string; min?: number; max?: number; weight?: number; scale?: number }

/**
 * 多变体：每个变体单独汇总，再对每个目标取该目标下最差的那个变体的值（任一变体不满足即违反），
 * 不把各变体的帧混在一起平均（否则一个变体的不足会被另一个变体摊平）。目标以外的度量取全体帧汇总。
 */
export function combineVariants(objectives: Objective[], byVariant: Record<string, TickMetrics[]>): { metrics: Record<string, number>; perVariant: Record<string, Record<string, number>>; from: Record<string, string> } {
  const names = Object.keys(byVariant).filter((v) => byVariant[v].length);
  const perVariant = Object.fromEntries(names.map((v) => [v, aggregate(byVariant[v])]));
  const metrics = aggregate(names.flatMap((v) => byVariant[v]));
  const from: Record<string, string> = {};
  if (names.length < 2) return { metrics: names.length ? perVariant[names[0]] : metrics, perVariant, from: Object.fromEntries(objectives.map((o) => [o.metric, names[0]])) };
  for (const o of objectives) {
    const margin = (v: number) => {
      const p = penaltyOf(o, v);
      if (p > 0) return -p;
      const s = scaleOf(o);
      return Math.min(o.max !== undefined ? (o.max - v) / s : Infinity, o.min !== undefined ? (v - o.min) / s : Infinity);
    };
    const worst = names.reduce((a, b) => (margin(perVariant[b][o.metric]) < margin(perVariant[a][o.metric]) ? b : a));
    metrics[o.metric] = perVariant[worst][o.metric];
    from[o.metric] = worst;
  }
  return { metrics, perVariant, from };
}

export interface Violation { metric: string; value: number; bound: 'min' | 'max'; limit: number; excess: number; penalty: number; variant?: string }

export function scaleOf(o: Objective): number {
  if (o.scale) return o.scale;
  const ref = Math.max(Math.abs(o.max ?? 0), Math.abs(o.min ?? 0));
  return Math.max(ref, 0.01);
}

/** 单个目标在度量值 v 下的加权惩罚（0 = 满足）。 */
export function penaltyOf(o: Objective, v: number): number {
  const w = o.weight ?? 1;
  const s = scaleOf(o);
  if (o.max !== undefined && v > o.max) return (w * (v - o.max)) / s;
  if (o.min !== undefined && v < o.min) return (w * (o.min - v)) / s;
  return 0;
}

export function evaluate(objectives: Objective[], metrics: Record<string, number>): { score: number; violations: Violation[]; satisfied: string[] } {
  const violations: Violation[] = [];
  const satisfied: string[] = [];
  let score = 0;
  for (const o of objectives) {
    const v = metrics[o.metric] ?? 0;
    const p = penaltyOf(o, v);
    score += p;
    if (p > 0) {
      const bound = o.max !== undefined && v > o.max ? 'max' : 'min';
      const limit = bound === 'max' ? o.max! : o.min!;
      violations.push({ metric: o.metric, value: v, bound, limit, excess: r6(Math.abs(v - limit)), penalty: r6(p) });
    } else satisfied.push(o.metric);
  }
  violations.sort((a, b) => b.penalty - a.penalty);
  return { score: r6(score), violations, satisfied };
}

/** 盒式缩小到 ≤ maxW 宽（整数倍）。 */
function shrink(img: Image, maxW: number): Image {
  const f = Math.max(1, Math.ceil(img.width / maxW));
  if (f === 1) return img;
  const w = Math.floor(img.width / f);
  const h = Math.floor(img.height / f);
  const out = new Uint8Array(w * h * 4);
  for (let y = 0; y < h; y++) {
    for (let x = 0; x < w; x++) {
      const acc = [0, 0, 0];
      for (let dy = 0; dy < f; dy++) {
        for (let dx = 0; dx < f; dx++) {
          const o = ((y * f + dy) * img.width + x * f + dx) * 4;
          acc[0] += img.rgba[o];
          acc[1] += img.rgba[o + 1];
          acc[2] += img.rgba[o + 2];
        }
      }
      const o = (y * w + x) * 4;
      out[o] = acc[0] / (f * f);
      out[o + 1] = acc[1] / (f * f);
      out[o + 2] = acc[2] / (f * f);
      out[o + 3] = 255;
    }
  }
  return { width: w, height: h, rgba: out };
}

/** 诊断图：粒子像素着橙、盖住主体处着红、过曝处着品红、其余为暗化灰度；四周边带画浅线。 */
export function maskImage(full: Image, bg: Image, env: Image): Image {
  const { width: w, height: h } = full;
  const out = new Uint8Array(w * h * 4);
  const bw = Math.max(1, Math.round(w * BORDER_BAND));
  const bh = Math.max(1, Math.round(h * BORDER_BAND));
  const F = full.rgba, B = bg.rgba, E = env.rgba;
  for (let y = 0; y < h; y++) {
    for (let x = 0; x < w; x++) {
      const o = (y * w + x) * 4;
      const d = Math.max(Math.abs(F[o] - B[o]), Math.abs(F[o + 1] - B[o + 1]), Math.abs(F[o + 2] - B[o + 2]));
      const subj = Math.max(Math.abs(B[o] - E[o]), Math.abs(B[o + 1] - E[o + 1]), Math.abs(B[o + 2] - E[o + 2])) > DELTA_THRESHOLD;
      let c: [number, number, number];
      if (d > DELTA_THRESHOLD) {
        if (F[o] >= 250 && F[o + 1] >= 250 && F[o + 2] >= 250) c = [255, 0, 255];
        else if (subj) c = [230, 40, 40];
        else c = [255, 170, 40];
      } else {
        const g = ((B[o] + B[o + 1] + B[o + 2]) / 3) * (subj ? 0.6 : 0.3);
        c = [g, g, subj ? g + 40 : g];
      }
      if ((x === bw || x === w - bw - 1) && y >= bh && y < h - bh) c = [90, 200, 255];
      if ((y === bh || y === h - bh - 1) && x >= bw && x < w - bw) c = [90, 200, 255];
      out[o] = c[0];
      out[o + 1] = c[1];
      out[o + 2] = c[2];
      out[o + 3] = 255;
    }
  }
  return { width: w, height: h, rgba: out };
}

/** 联系表：上排成片帧，下排诊断图，左到右为采样 tick。 */
export function contactSheet(cols: { full: Image; mask: Image }[], maxWidth = 1440): Image {
  const tw = Math.max(16, Math.floor(maxWidth / Math.max(1, cols.length)));
  const tiles = cols.map((c) => ({ a: shrink(c.full, tw), b: shrink(c.mask, tw) }));
  const cw = Math.max(...tiles.map((t) => t.a.width));
  const ch = Math.max(...tiles.map((t) => t.a.height));
  const gap = 2;
  const W = cols.length * cw + (cols.length - 1) * gap;
  const H = ch * 2 + gap;
  const out = new Uint8Array(W * H * 4);
  for (let i = 3; i < out.length; i += 4) out[i] = 255;
  tiles.forEach((t, i) => {
    for (const [img, oy] of [[t.a, 0], [t.b, ch + gap]] as [Image, number][]) {
      for (let y = 0; y < img.height; y++) {
        out.set(img.rgba.subarray(y * img.width * 4, (y + 1) * img.width * 4), ((oy + y) * W + i * (cw + gap)) * 4);
      }
    }
  });
  return { width: W, height: H, rgba: out };
}
