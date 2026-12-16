import path from 'node:path';
import { readPng, writePng } from '../png.ts';
import type { ReviewResult } from './shared.ts';

// 五列七行点阵，按列从低位向高位读。联系表无需系统字体或 ffmpeg 的 drawtext 扩展。
const alphabet = '0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ-_.+ ';
const glyphs = [
  '3e5149453e','00427f4000','4261514946','2141454b31','1814127f10',
  '2745454539','3c4a494930','0171090503','3649494936','064949291e',
  '7e1111117e','7f49494936','3e41414122','7f4141221c','7f49494941','7f09090901',
  '3e4149497a','7f0808087f','00417f4100','2040413f01','7f08142241','7f40404040',
  '7f020c027f','7f0408107f','3e4141413e','7f09090906','3e4151215e','7f09192946',
  '4649494931','01017f0101','3f4040403f','1f2040201f','3f4038403f','6314081463',
  '0708700807','6151494543','0808080808','4040404040','0060600000','08083e0808','0000000000',
].map(hex => Buffer.from(hex, 'hex'));

export function makeSheet(dir: string, frames: ReviewResult['frames'], w: number, h: number): string {
  const views = [...new Set(frames.map(f => f.view))];
  const ticks = frames.length / views.length;
  const cols = Math.min(ticks, 5);
  const rows = Math.ceil(ticks / cols) * views.length;
  const scale = Math.min(1, 352 / w, 256 / h, Math.sqrt(12_000_000 / (cols * rows * w * h)));
  const tw = Math.max(1, Math.round(w * scale)), th = Math.max(1, Math.round(h * scale));
  const cw = Math.max(196, tw) + 8, ch = th + 34;
  const width = cols * cw, height = rows * ch;
  const pixels = new Uint32Array(width * height);
  const color = (r: number, g: number, b: number) => new Uint32Array(Uint8Array.of(r, g, b, 255).buffer)[0];
  pixels.fill(color(19, 25, 37));
  const label = (s: string, x: number, y: number, ink: number) => {
    for (const c of s.toUpperCase()) {
      const bits = glyphs[alphabet.indexOf(c)];
      for (let i = 0; i < 5; i++) for (let j = 0; j < 7; j++) {
        if (!(bits[i] & (1 << j))) continue;
        const at = (y + j * 2) * width + x + i * 2;
        pixels[at] = pixels[at + 1] = pixels[at + width] = pixels[at + width + 1] = ink;
      }
      x += 12;
    }
  };
  frames.forEach(({ path: file, tick, view }, i) => {
    const img = readPng(file);
    const src = new Uint32Array(img.rgba.buffer);
    const x = i % ticks % cols * cw, y = (Math.floor(i / ticks) * Math.ceil(ticks / cols) + Math.floor(i % ticks / cols)) * ch;
    const t = 'T' + tick;
    const space = Math.floor((cw - 12) / 12) - t.length - 1;
    const name = view.length <= space ? view : view.slice(0, space - 3) + '..' + (views.indexOf(view) + 1);
    label(name, x + 6, y + 9, color(125, 222, 220));
    label(t, x + cw - 6 - t.length * 12, y + 9, color(248, 224, 166));
    for (let j = 0; j < th; j++) for (let k = 0; k < tw; k++) {
      pixels[(y + 29 + j) * width + x + Math.floor((cw - tw) / 2) + k] =
        src[Math.floor((j + .5) * h / th) * w + Math.floor((k + .5) * w / tw)];
    }
  });
  const file = path.join(dir, 'sheet.png');
  writePng(file, { width, height, rgba: new Uint8Array(pixels.buffer) });
  return file;
}
