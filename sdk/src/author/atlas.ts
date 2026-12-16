import { synchronous } from '../synchronous.ts';
import { createHash } from 'node:crypto';
import { deriveSeed, Rng } from '../rng.ts';
import { encode, pack, type Region } from './atlas-pack.ts';

const SIDES = ['north', 'east', 'south', 'west', 'up', 'down'] as const;
export type Side = typeof SIDES[number];
type UV = [number, number, number, number];
type Pixel = (x: number, y: number, rng: Rng) => string | [number, number, number, number];

export interface Tile {
  readonly id: string;
  readonly size: readonly [number, number];
  readonly pixel: Pixel;
}

export type Paint = string | Tile;
/** uv 是贴图内的像素边界，左上为 (0,0)。先沿贴图轴翻转，再从面外看顺时针旋转。 */
export type Face = Paint | null | {
  tile: Tile;
  uv?: UV;
  rotate?: 0 | 90 | 180 | 270;
  flipU?: boolean;
  flipV?: boolean;
};
export interface AtlasBox {
  paint: Paint;
  faces?: Partial<Record<Side, Face>>;
}
export interface AtlasOptions {
  seed?: number;
  /** 含每侧 1px 外扩。默认 1024，模型加载器最多接受 4096。 */
  maxSize?: number;
}
export interface AtlasFace {
  texture: number | null;
  uv: UV;
  rotation?: number;
}
export interface Atlas {
  size: number;
  source: string;
  faces: Record<Side, AtlasFace>[];
}

function fail(code: string, path: string, message: string, details: Record<string, unknown> = {}, cause?: unknown): never {
  throw Object.assign(new Error(`${path}: ${message}`, { cause }), { code, details: { path, ...details } });
}

function positive(n: number): boolean {
  return Number.isSafeInteger(n) && n > 0;
}

function checkTile(t: Tile, path: string): void {
  if (!t || typeof t !== 'object' || typeof t.id !== 'string' || !t.id.trim()) {
    fail('invalid_tile', path, '贴图需要非空 id');
  }
  if (!Array.isArray(t.size) || t.size.length !== 2 || !positive(t.size[0]) || !positive(t.size[1])) {
    fail('invalid_tile_size', path, `贴图 ${t.id} 的宽高必须为正整数`, { id: t.id });
  }
  if (typeof t.pixel !== 'function') fail('invalid_tile', path, `贴图 ${t.id} 需要 pixel 函数`, { id: t.id });
}

/** 只创建定义。每次构建图集时，以 seed、id 和局部坐标为每个像素派生独立随机流。 */
export function tile(id: string, size: [number, number], pixel: Pixel): Tile {
  checkTile({ id, size, pixel }, 'tile');
  return Object.freeze({ id, size: Object.freeze([size[0], size[1]] as const), pixel });
}

function hex(value: string): number | undefined {
  if (!/^#[\da-f]{6}([\da-f]{2})?$/i.test(value)) return;
  const n = Number.parseInt(value.slice(1), 16);
  return value.length === 7 ? n * 256 + 255 : n;
}

function channel(n: number): boolean {
  return Number.isInteger(n) && n >= 0 && n <= 255;
}

function raster(t: Tile, path: string, seed: number): Buffer {
  const [w, h] = t.size;
  const base = deriveSeed(seed, t.id);
  const pixels = Buffer.alloc(w * h * 4);
  for (let y = 0; y < h; y++) {
    for (let x = 0; x < w; x++) {
      const offset = (y * w + x) * 4;
      let value;
      try {
        value = synchronous('tile.pixel', t.pixel(x, y, new Rng(deriveSeed(base, `${x},${y}`))));
      } catch (cause) {
        fail('tile_pixel_failed', path, `贴图 ${t.id} 像素 (${x},${y}) 回调失败`, { id: t.id, x, y }, cause);
      }
      if (typeof value === 'string') {
        const n = hex(value);
        if (n !== undefined) {
          pixels.writeUInt32BE(n, offset);
          continue;
        }
      } else if (Array.isArray(value) && value.length === 4 &&
                 channel(value[0]) && channel(value[1]) && channel(value[2]) && channel(value[3])) {
        pixels.set(value, offset);
        continue;
      }
      fail('invalid_pixel', path, `贴图 ${t.id} 像素 (${x},${y}) 应为 #rrggbb、#rrggbbaa 或四个 0..255 整数`, { id: t.id, x, y });
    }
  }
  return pixels;
}

interface Pending {
  paint: Paint;
  path: string;
  face: AtlasFace;
}

function checkPaint(paint: Paint, path: string): void {
  if (typeof paint !== 'string') checkTile(paint, path);
  else if (hex(paint) === undefined) fail('invalid_paint', path, '纯色应为 #rrggbb 或 #rrggbbaa');
}

function prepare(input: Face, path: string, pending: Pending[]): AtlasFace {
  if (input === null) return { texture: null, uv: [0, 0, 0, 0] };
  const spec = typeof input === 'object' && 'tile' in input ? input : undefined;
  const paint = typeof input === 'object' && 'tile' in input ? input.tile : input;
  if (spec) {
    checkTile(spec.tile, path);
    for (const key of Object.keys(spec)) {
      if (!['tile', 'uv', 'rotate', 'flipU', 'flipV'].includes(key)) fail('invalid_face', path, `未知面属性 ${key}`);
    }
    if (spec.rotate !== undefined && ![0, 90, 180, 270].includes(spec.rotate)) {
      fail('invalid_face', path, 'rotate 应为 0、90、180 或 270');
    }
    for (const flag of ['flipU', 'flipV'] as const) {
      if (spec[flag] !== undefined && typeof spec[flag] !== 'boolean') fail('invalid_face', path, `${flag} 应为布尔值`);
    }
  } else checkPaint(paint, path);
  const [w, h] = typeof paint === 'string' ? [1, 1] : paint.size;
  const uv = spec?.uv === undefined ? [0, 0, w, h] : spec.uv;
  if (!Array.isArray(uv) || uv.length !== 4 ||
      ![0, 1, 2, 3].every(i => Number.isFinite(uv[i]) && uv[i] >= 0 && uv[i] <= (i % 2 ? h : w)) ||
      uv[0] === uv[2] || uv[1] === uv[3]) {
    fail('invalid_uv', path, `uv 必须是 ${w}×${h} 贴图内的非空矩形`);
  }
  let [u0, v0, u1, v1] = uv;
  if (spec?.flipU) [u0, u1] = [u1, u0];
  if (spec?.flipV) [v0, v1] = [v1, v0];
  const face: AtlasFace = { texture: 0, uv: [u0, v0, u1, v1] };
  if (spec?.rotate) face.rotation = spec.rotate;
  pending.push({ paint, path, face });
  return face;
}

function collect(boxes: AtlasBox[], pending: Pending[]): Atlas['faces'] {
  if (!Array.isArray(boxes)) fail('invalid_box', 'boxes', '需要方块数组');
  return Array.from(boxes, (box, i) => {
    const path = `boxes[${i}]`;
    if (!box || typeof box !== 'object') fail('invalid_box', path, '需要方块对象');
    checkPaint(box.paint, path + '.paint');
    const overrides = box.faces;
    if (overrides !== undefined) {
      if (!overrides || typeof overrides !== 'object' || Array.isArray(overrides)) fail('invalid_face', path + '.faces', '需要逐面配置');
      for (const key of Object.keys(overrides)) {
        if (!SIDES.includes(key as Side)) fail('invalid_face', `${path}.faces.${key}`, '未知面方向');
      }
    }
    const faces = {} as Record<Side, AtlasFace>;
    for (const side of SIDES) {
      const input = overrides?.[side];
      faces[side] = input === undefined
        ? prepare(box.paint, path + '.paint', pending)
        : prepare(input, `${path}.faces.${side}`, pending);
    }
    return faces;
  });
}

/** 烘焙单张方形 PNG。相同 id 必须产生相同尺寸和像素，不同 id 也可共享同一块内容。 */
export function buildAtlas(boxes: AtlasBox[], options: AtlasOptions = {}): Atlas {
  if (!options || typeof options !== 'object' || Array.isArray(options)) fail('invalid_atlas_options', 'options', '需要图集选项对象');
  const { seed = 1, maxSize = 1024 } = options;
  if (!Number.isSafeInteger(seed) || seed < 0) fail('invalid_seed', 'seed', '需要非负安全整数');
  if (!positive(maxSize)) fail('invalid_atlas_size', 'maxSize', '需要正整数');
  const limit = 2 ** Math.floor(Math.log2(Math.min(4096, maxSize)));
  const pending: Pending[] = [];
  const faces = collect(boxes, pending);
  const byPaint = new Map<Paint, Region>();
  const byId = new Map<string, { path: string; region: Region }>();
  const byContent = new Map<string, Region>();
  let area = 0;
  function overflow(path: string, key: string, width: number, height: number): never {
    fail('atlas_overflow', path, `${key} (${width}×${height}，每侧另加 1px) 无法排入 ${limit}×${limit} 图集`,
      { key, width, height, maxSize, limit });
  }
  for (const { paint, path } of pending) {
    if (byPaint.has(paint)) continue;
    const solid = typeof paint === 'string';
    const [width, height] = solid ? [1, 1] : paint.size;
    const key = solid ? paint : paint.id;
    if (width + 2 > limit || height + 2 > limit) overflow(path, key, width, height);
    const pixels = solid ? Buffer.alloc(4) : raster(paint, path, seed);
    if (solid) pixels.writeUInt32BE(hex(paint)!);
    const digest = createHash('sha256').update(pixels).digest('hex');
    const content = `${width}x${height}:${digest}`;
    let region = byContent.get(content);
    const first = solid ? undefined : byId.get(paint.id);
    if (first && first.region !== region) {
      fail('tile_conflict', path, `贴图 ${key} 与 ${first.path} 的定义冲突`, { id: key, firstPath: first.path });
    }
    if (!region) {
      area += (width + 2) * (height + 2);
      if (area > limit * limit) overflow(path, key, width, height);
      region = { x: 0, y: 0, width, height, key, digest, pixels, path };
      byContent.set(content, region);
    }
    byPaint.set(paint, region);
    if (!solid && !first) byId.set(paint.id, { path, region });
  }
  const regions = Array.from(byContent.values());
  const size = pack(regions, area, limit);
  if (typeof size !== 'number') overflow(size.path, size.key, size.width, size.height);
  for (const { paint, face: { uv } } of pending) {
    const { x, y } = byPaint.get(paint)!;
    uv[0] += x;
    uv[2] += x;
    uv[1] += y;
    uv[3] += y;
  }
  return { size, source: encode(regions, size), faces };
}
