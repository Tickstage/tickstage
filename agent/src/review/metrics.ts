import type { Image } from '../png.ts';

const DELTA_THRESHOLD = 24;
const BORDER_BAND = 0.03;

const r6 = (x: number) => Math.round(x * 1e6) / 1e6;

export function foreground(full: Image, bg: Image) {
  if (full.width !== bg.width || full.height !== bg.height) throw new Error('度量用的两张帧尺寸不同');
  const { width: w, height: h } = full;
  const bw = Math.max(1, Math.round(w * BORDER_BAND));
  const bh = Math.max(1, Math.round(h * BORDER_BAND));
  let cov = 0, border = 0, borderTotal = 0;
  let x0 = w, y0 = h, x1 = -1, y1 = -1;
  const F = full.rgba, B = bg.rgba;
  for (let y = 0; y < h; y++) {
    for (let x = 0; x < w; x++) {
      const o = (y * w + x) * 4;
      const d = Math.max(Math.abs(F[o] - B[o]), Math.abs(F[o + 1] - B[o + 1]), Math.abs(F[o + 2] - B[o + 2]));
      const inBorder = x < bw || x >= w - bw || y < bh || y >= h - bh;
      if (inBorder) borderTotal++;
      if (d <= DELTA_THRESHOLD) continue;
      cov++;
      if (x < x0) x0 = x;
      if (x > x1) x1 = x;
      if (y < y0) y0 = y;
      if (y > y1) y1 = y;
      if (inBorder) border++;
    }
  }
  const n = w * h;
  return {
    coverage: r6(cov / n),
    border: r6(border / Math.max(1, borderTotal)),
    bbox: cov ? [r6(x0 / w), r6(y0 / h), r6((x1 + 1) / w), r6((y1 + 1) / h)] : undefined,
  };
}
