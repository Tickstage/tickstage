import { pngSource } from './atlas-png.ts';

interface Rect {
  x: number;
  y: number;
  width: number;
  height: number;
}

/** x/y 指向内容左上角，宽高均不含四边的 1px 外扩。 */
export interface Region extends Rect {
  pixels: Buffer;
  digest: string;
  key: string;
  path: string;
}

// MaxRects：空矩形可重叠。切掉本次占用的部分，删去被其他空矩形完全包含的碎片。
function occupy(free: Rect[], used: Rect): Rect[] {
  const right = used.x + used.width;
  const bottom = used.y + used.height;
  const next: Rect[] = [];
  const split: Rect[] = [];
  for (const r of free) {
    const x1 = r.x + r.width;
    const y1 = r.y + r.height;
    if (r.x >= right || r.y >= bottom || x1 <= used.x || y1 <= used.y) {
      next.push(r);
      continue;
    }
    if (r.x < used.x) split.push({ ...r, width: used.x - r.x });
    if (r.y < used.y) split.push({ ...r, height: used.y - r.y });
    if (x1 > right) split.push({ ...r, x: right, width: x1 - right });
    if (y1 > bottom) split.push({ ...r, y: bottom, height: y1 - bottom });
  }
  for (const r of split) {
    if (!next.some(other => contains(other, r))) {
      for (let i = next.length - 1; i >= 0; i--) {
        if (contains(r, next[i])) next.splice(i, 1);
      }
      next.push(r);
    }
  }
  return next;
}

function contains(a: Rect, b: Rect): boolean {
  return a.x <= b.x && a.y <= b.y && a.x + a.width >= b.x + b.width && a.y + a.height >= b.y + b.height;
}

// 不旋转素材。优先剩余短边最小的空位，再比长边；相等时保留固定切分顺序。
function place(regions: Region[], size: number): Region | undefined {
  let free: Rect[] = [{ x: 0, y: 0, width: size, height: size }];
  for (const region of regions) {
    const width = region.width + 2;
    const height = region.height + 2;
    let best: Rect | undefined;
    let short = Infinity, long = Infinity;
    for (const r of free) {
      const dx = r.width - width, dy = r.height - height;
      if (dx < 0 || dy < 0) continue;
      const a = Math.min(dx, dy), b = Math.max(dx, dy);
      if (a < short || (a === short && b < long)) {
        best = r;
        short = a;
        long = b;
      }
    }
    if (!best) return region;
    region.x = best.x + 1;
    region.y = best.y + 1;
    free = occupy(free, { x: best.x, y: best.y, width, height });
  }
}

function compare(a: Region, b: Region): number {
  return Math.max(b.width, b.height) - Math.max(a.width, a.height)
    || b.width * b.height - a.width * a.height
    || b.height - a.height
    || (a.digest < b.digest ? -1 : a.digest > b.digest ? 1 : 0);
}

/** 从面积下限起逐级尝试。最大边长处仍失败时返回无法排入的素材。 */
export function pack(regions: Region[], area: number, limit: number): number | Region {
  regions.sort(compare);
  let size = 1;
  while (size < limit && size * size < area) size *= 2;
  for (;;) {
    const failed = place(regions, size);
    if (!failed) return size;
    if (size === limit) return failed;
    size *= 2;
  }
}

export function encode(regions: Region[], size: number): string {
  // 直接写 PNG 扫描行，首字节始终为 filter 0。未使用的像素保持透明黑。
  const stride = size * 4 + 1;
  const rows = Buffer.alloc(size * stride);
  for (const { pixels, x, y, width, height } of regions) {
    for (let j = -1; j <= height; j++) {
      const offset = Math.min(height - 1, Math.max(0, j)) * width * 4;
      const end = offset + width * 4;
      const dest = (y + j) * stride + 1 + x * 4;
      pixels.copy(rows, dest - 4, offset, offset + 4);
      pixels.copy(rows, dest, offset, end);
      pixels.copy(rows, dest + width * 4, end - 4, end);
    }
  }
  return pngSource(size, rows);
}
