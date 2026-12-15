/** FNV-1a 32 位哈希，用于把字符串派生成种子。 */
export function hashString(s: string): number {
  let h = 0x811c9dc5;
  for (let i = 0; i < s.length; i++) {
    h ^= s.charCodeAt(i);
    h = Math.imul(h, 0x01000193);
  }
  return h >>> 0;
}

/** 由基础种子与标签派生出新的 u32 种子；变体、子随机流都用它。 */
export function deriveSeed(seed: number, label: string): number {
  return hashString(`${seed}:${label}`);
}

/** 可重现的随机数流（mulberry32）。效果脚本中禁止使用 Math.random。 */
export class Rng {
  readonly seed: number;
  private state: number;

  constructor(seed: number) {
    this.seed = seed >>> 0;
    this.state = this.seed;
  }

  /** [0,1) */
  next(): number {
    let t = (this.state = (this.state + 0x6d2b79f5) >>> 0);
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  }

  /** [min,max) */
  range(min: number, max: number): number {
    return min + (max - min) * this.next();
  }

  /** [min,max] 整数 */
  int(min: number, max: number): number {
    return Math.floor(this.range(min, max + 1));
  }

  /** center ± spread */
  jitter(center: number, spread: number): number {
    return center + (this.next() * 2 - 1) * spread;
  }

  chance(p: number): boolean {
    return this.next() < p;
  }

  pick<T>(items: readonly T[]): T {
    if (items.length === 0) throw new Error('rng.pick: 空数组');
    return items[Math.floor(this.next() * items.length)];
  }

  shuffle<T>(items: readonly T[]): T[] {
    const out = items.slice();
    for (let i = out.length - 1; i > 0; i--) {
      const j = Math.floor(this.next() * (i + 1));
      [out[i], out[j]] = [out[j], out[i]];
    }
    return out;
  }

  /** 单位球内均匀点 */
  inSphere(radius = 1): [number, number, number] {
    for (;;) {
      const x = this.next() * 2 - 1;
      const y = this.next() * 2 - 1;
      const z = this.next() * 2 - 1;
      if (x * x + y * y + z * z <= 1) return [x * radius, y * radius, z * radius];
    }
  }

  /** 独立子流：同一标签总得到同一序列，不受主流消耗次数影响。 */
  fork(label: string): Rng {
    return new Rng(deriveSeed(this.seed, label));
  }
}
