// 最小 PNG 读写：只支持 8 位、非隔行的 RGB/RGBA（studio-fx-preview 输出的就是 8 位 RGBA），用于把关键帧拼成单行胶片条。
import zlib from 'node:zlib';

const SIG = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);

export class PngError extends Error {}

export function decodePng(buf) {
  if (buf.length < 8 || !buf.subarray(0, 8).equals(SIG)) throw new PngError('不是 PNG 文件');
  let pos = 8;
  let ihdr = null;
  const idat = [];
  while (pos + 12 <= buf.length) {
    const len = buf.readUInt32BE(pos);
    const type = buf.toString('latin1', pos + 4, pos + 8);
    if (pos + 12 + len > buf.length) throw new PngError(`块 ${type} 越界`);
    const data = buf.subarray(pos + 8, pos + 8 + len);
    if ((zlib.crc32(buf.subarray(pos + 4, pos + 8 + len)) >>> 0) !== buf.readUInt32BE(pos + 8 + len)) throw new PngError(`块 ${type} CRC 校验失败`);
    if (type === 'IHDR') ihdr = { width: data.readUInt32BE(0), height: data.readUInt32BE(4), depth: data[8], color: data[9], interlace: data[12] };
    else if (type === 'IDAT') idat.push(data);
    else if (type === 'IEND') break;
    pos += 12 + len;
  }
  if (!ihdr) throw new PngError('缺少 IHDR');
  const { width, height, depth, color, interlace } = ihdr;
  if (depth !== 8 || (color !== 6 && color !== 2) || interlace !== 0) throw new PngError(`只支持 8 位非隔行 RGB/RGBA（当前 depth=${depth} color=${color} interlace=${interlace}）`);
  if (!width || !height || width * height > 64 * 1024 * 1024) throw new PngError('图像尺寸无效');
  const bpp = color === 6 ? 4 : 3;
  const stride = width * bpp;
  const raw = zlib.inflateSync(Buffer.concat(idat), { maxOutputLength: (stride + 1) * height });
  if (raw.length !== (stride + 1) * height) throw new PngError('像素数据长度不符');
  const out = Buffer.alloc(width * height * 4);
  let prev = Buffer.alloc(stride);
  for (let y = 0; y < height; y++) {
    const f = raw[y * (stride + 1)];
    const line = Buffer.from(raw.subarray(y * (stride + 1) + 1, (y + 1) * (stride + 1)));
    for (let i = 0; i < stride; i++) {
      const a = i >= bpp ? line[i - bpp] : 0;
      const b = prev[i];
      const c = i >= bpp ? prev[i - bpp] : 0;
      let add;
      if (f === 0) add = 0;
      else if (f === 1) add = a;
      else if (f === 2) add = b;
      else if (f === 3) add = (a + b) >> 1;
      else if (f === 4) { const p = a + b - c; const pa = Math.abs(p - a); const pb = Math.abs(p - b); const pc = Math.abs(p - c); add = pa <= pb && pa <= pc ? a : pb <= pc ? b : c; }
      else throw new PngError(`未知的行过滤类型 ${f}`);
      line[i] = (line[i] + add) & 0xff;
    }
    for (let x = 0; x < width; x++) {
      const o = (y * width + x) * 4;
      out[o] = line[x * bpp]; out[o + 1] = line[x * bpp + 1]; out[o + 2] = line[x * bpp + 2]; out[o + 3] = bpp === 4 ? line[x * bpp + 3] : 255;
    }
    prev = line;
  }
  return { width, height, data: out };
}

function chunk(type, data) {
  const head = Buffer.alloc(8);
  head.writeUInt32BE(data.length, 0);
  head.write(type, 4, 'latin1');
  const crc = Buffer.alloc(4);
  crc.writeUInt32BE(zlib.crc32(Buffer.concat([head.subarray(4), data])) >>> 0, 0);
  return Buffer.concat([head, data, crc]);
}

// 写出 8 位 RGB（不透明，alpha 按黑底合成），每行用 Up 过滤；不写时间等可变块，相同像素得到相同字节。
export function encodePngRgb({ width, height, data }) {
  const stride = width * 3;
  const raw = Buffer.alloc((stride + 1) * height);
  let prev = Buffer.alloc(stride);
  for (let y = 0; y < height; y++) {
    const line = Buffer.alloc(stride);
    for (let x = 0; x < width; x++) {
      const i = (y * width + x) * 4;
      const a = data[i + 3];
      for (let k = 0; k < 3; k++) line[x * 3 + k] = Math.round((data[i + k] * a) / 255);
    }
    const o = y * (stride + 1);
    raw[o] = 2;
    for (let i = 0; i < stride; i++) raw[o + 1 + i] = (line[i] - prev[i]) & 0xff;
    prev = line;
  }
  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(width, 0);
  ihdr.writeUInt32BE(height, 4);
  ihdr[8] = 8; ihdr[9] = 2; ihdr[10] = 0; ihdr[11] = 0; ihdr[12] = 0;
  return Buffer.concat([SIG, chunk('IHDR', ihdr), chunk('IDAT', zlib.deflateSync(raw, { level: 9 })), chunk('IEND', Buffer.alloc(0))]);
}

// 单行胶片条：每帧按整数倍盒式缩小，横向等宽拼接，无间隔（作品库按 ticks 个数等分成可点击的格子）。
export function filmstrip(images, factor) {
  const w = Math.floor(images[0].width / factor);
  const h = Math.floor(images[0].height / factor);
  const out = { width: w * images.length, height: h, data: Buffer.alloc(w * images.length * h * 4) };
  const n = factor * factor;
  images.forEach((img, idx) => {
    if (img.width !== images[0].width || img.height !== images[0].height) throw new PngError('关键帧尺寸不一致');
    for (let y = 0; y < h; y++) {
      for (let x = 0; x < w; x++) {
        const acc = [0, 0, 0, 0];
        for (let dy = 0; dy < factor; dy++) {
          for (let dx = 0; dx < factor; dx++) {
            const i = ((y * factor + dy) * img.width + x * factor + dx) * 4;
            for (let k = 0; k < 4; k++) acc[k] += img.data[i + k];
          }
        }
        const o = (y * out.width + idx * w + x) * 4;
        for (let k = 0; k < 4; k++) out.data[o + k] = Math.round(acc[k] / n);
      }
    }
  });
  return out;
}
