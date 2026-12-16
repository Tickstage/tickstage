/**
 * 最小 PNG 读写（8 位 RGB/RGBA、非隔行，正是渲染器输出的格式），用于版本间逐像素比较与差异图。
 */
import { readFileSync, writeFileSync } from 'node:fs';
import { crc32, deflateSync, inflateSync } from 'node:zlib';

export interface Image { width: number; height: number; rgba: Uint8Array }

export function readPng(file: string): Image {
  const buf = readFileSync(file);
  if (buf.readUInt32BE(0) !== 0x89504e47) throw new Error(`${file} 不是 PNG`);
  let off = 8;
  let width = 0;
  let height = 0;
  let colorType = 0;
  let depth = 0;
  let interlace = 0;
  const idat: Buffer[] = [];
  while (off < buf.length) {
    const len = buf.readUInt32BE(off);
    const type = buf.toString('ascii', off + 4, off + 8);
    const data = buf.subarray(off + 8, off + 8 + len);
    if (type === 'IHDR') {
      width = data.readUInt32BE(0);
      height = data.readUInt32BE(4);
      depth = data[8];
      colorType = data[9];
      interlace = data[12];
    } else if (type === 'IDAT') idat.push(data);
    else if (type === 'IEND') break;
    off += 12 + len;
  }
  if (depth !== 8 || interlace !== 0 || (colorType !== 6 && colorType !== 2)) {
    throw new Error(`${file}: 只支持 8 位非隔行 RGB/RGBA（得到 depth=${depth} color=${colorType} interlace=${interlace}）`);
  }
  const bpp = colorType === 6 ? 4 : 3;
  const raw = inflateSync(Buffer.concat(idat));
  const stride = width * bpp;
  const out = new Uint8Array(width * height * 4);
  let prev = new Uint8Array(stride);
  for (let y = 0; y < height; y++) {
    const ft = raw[y * (stride + 1)];
    const line = raw.subarray(y * (stride + 1) + 1, (y + 1) * (stride + 1));
    const cur = new Uint8Array(stride);
    for (let x = 0; x < stride; x++) {
      const a = x >= bpp ? cur[x - bpp] : 0;
      const b = prev[x];
      const c = x >= bpp ? prev[x - bpp] : 0;
      let v = line[x];
      if (ft === 1) v += a;
      else if (ft === 2) v += b;
      else if (ft === 3) v += (a + b) >> 1;
      else if (ft === 4) {
        const p = a + b - c;
        const pa = Math.abs(p - a);
        const pb = Math.abs(p - b);
        const pc = Math.abs(p - c);
        v += pa <= pb && pa <= pc ? a : pb <= pc ? b : c;
      }
      cur[x] = v & 255;
    }
    for (let x = 0; x < width; x++) {
      const o = (y * width + x) * 4;
      out[o] = cur[x * bpp];
      out[o + 1] = cur[x * bpp + 1];
      out[o + 2] = cur[x * bpp + 2];
      out[o + 3] = bpp === 4 ? cur[x * bpp + 3] : 255;
    }
    prev = cur;
  }
  return { width, height, rgba: out };
}

function chunk(type: string, data: Buffer): Buffer {
  const len = Buffer.alloc(4);
  len.writeUInt32BE(data.length);
  const td = Buffer.concat([Buffer.from(type, 'ascii'), data]);
  const crc = Buffer.alloc(4);
  crc.writeUInt32BE(crc32(td) >>> 0);
  return Buffer.concat([len, td, crc]);
}

export function writePng(file: string, img: Image): void {
  writeFileSync(file, encodePng(img));
}

export function encodePng(img: Image): Buffer {
  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(img.width, 0);
  ihdr.writeUInt32BE(img.height, 4);
  ihdr[8] = 8;
  ihdr[9] = 6;
  const raw = Buffer.alloc((img.width * 4 + 1) * img.height);
  for (let y = 0; y < img.height; y++) {
    raw[y * (img.width * 4 + 1)] = 0;
    Buffer.from(img.rgba.buffer, img.rgba.byteOffset + y * img.width * 4, img.width * 4).copy(raw, y * (img.width * 4 + 1) + 1);
  }
  return Buffer.concat([Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]), chunk('IHDR', ihdr), chunk('IDAT', deflateSync(raw)), chunk('IEND', Buffer.alloc(0))]);
}

export interface DiffStats {
  width: number;
  height: number;
  /** 平均每通道绝对差（0..255）。 */
  meanAbsDiff: number;
  /** 任一通道差 > threshold 的像素占比。 */
  changedRatio: number;
  threshold: number;
  identical: boolean;
}

/** a、b 同尺寸；返回统计与差异热图（变化处按差值亮度着色，未变处为 a 的暗化灰度）。 */
export function diffImages(a: Image, b: Image, threshold = 8): { stats: DiffStats; heat: Image; side: Image } {
  if (a.width !== b.width || a.height !== b.height) throw new Error('尺寸不同');
  const n = a.width * a.height;
  const heat = new Uint8Array(n * 4);
  let sum = 0;
  let changed = 0;
  for (let i = 0; i < n; i++) {
    const o = i * 4;
    const dr = Math.abs(a.rgba[o] - b.rgba[o]);
    const dg = Math.abs(a.rgba[o + 1] - b.rgba[o + 1]);
    const db = Math.abs(a.rgba[o + 2] - b.rgba[o + 2]);
    sum += dr + dg + db;
    const m = Math.max(dr, dg, db);
    if (m > threshold) {
      changed++;
      const s = Math.min(255, 64 + m * 2);
      heat[o] = s;
      heat[o + 1] = Math.max(0, s - 160);
      heat[o + 2] = 255 - s;
    } else {
      const g = ((a.rgba[o] + a.rgba[o + 1] + a.rgba[o + 2]) / 3) * 0.35;
      heat[o] = heat[o + 1] = heat[o + 2] = g;
    }
    heat[o + 3] = 255;
  }
  const side = new Uint8Array(n * 8);
  for (let y = 0; y < a.height; y++) {
    side.set(a.rgba.subarray(y * a.width * 4, (y + 1) * a.width * 4), y * a.width * 8);
    side.set(b.rgba.subarray(y * a.width * 4, (y + 1) * a.width * 4), y * a.width * 8 + a.width * 4);
  }
  return {
    stats: {
      width: a.width,
      height: a.height,
      meanAbsDiff: Math.round((sum / (n * 3)) * 1000) / 1000,
      changedRatio: Math.round((changed / n) * 1e6) / 1e6,
      threshold,
      identical: sum === 0,
    },
    heat: { width: a.width, height: a.height, rgba: heat },
    side: { width: a.width * 2, height: a.height, rgba: side },
  };
}
