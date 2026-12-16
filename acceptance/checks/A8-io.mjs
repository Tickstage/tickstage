// 输入根由宿主指定。只打开明确列出的独立文件，绝不遍历作者的缓存或用户目录。
import { spawnSync } from 'node:child_process';
import { closeSync, constants, fstatSync, lstatSync, openSync, readFileSync, realpathSync } from 'node:fs';
import path from 'node:path';
import { sha256 } from '../../agent/src/util.ts';

export const repo = path.resolve(import.meta.dirname, '../..');
export const relative = file => path.relative(repo, file);

export class CheckFailure extends Error {}

export function requireThat(condition, message) {
  if (!condition) throw new CheckFailure(message);
}

export function directory(dir) {
  requireThat(dir && path.isAbsolute(dir) && realpathSync(dir) === dir && lstatSync(dir).isDirectory(),
    '需要真实目录的绝对路径，不能包含符号链接');
  return dir;
}

export function inside(root, name) {
  requireThat(typeof name === 'string' && !/[\\:\0]/.test(name)
    && name.split('/').every(c => c && c !== '.' && c !== '..'), '文件路径无效或越界');
  const file = path.join(root, name);
  directory(path.dirname(file));
  return file;
}

export function read(root, name) {
  const file = inside(root, name);
  const fd = openSync(file, constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK);
  try {
    const stat = fstatSync(fd);
    requireThat(stat.isFile() && stat.nlink === 1 && stat.size > 0 && stat.size <= 256 * 1024 ** 2,
      '证据必须是独立的非空普通文件，单文件最多 256 MiB');
    return readFileSync(fd);
  } finally {
    closeSync(fd);
  }
}

export const json = (root, name) => JSON.parse(read(root, name));
export const digest = (root, name) => sha256(read(root, name));
// 解码已安全打开的字节。按可见像素去重，不受压缩方式、元数据或透明区 RGB 影响。
export function png(bytes, expected) {
  requireThat(bytes.length >= 57 && bytes.subarray(0, 16).toString('hex') === '89504e470d0a1a0a0000000d49484452'
    && bytes.subarray(-12).toString('hex') === '0000000049454e44ae426082', '缺少完整 PNG');
  const width = bytes.readUInt32BE(16), height = bytes.readUInt32BE(20);
  requireThat(width >= 16 && height >= 16 && width * height <= 3840 * 2160 * 4
    && (!expected || expected.width === width && expected.height === height), 'PNG 尺寸无效或与镜头不符');
  const size = width * height * 4;
  const { status, stdout } = spawnSync('ffmpeg', ['-v', 'error', '-xerror', '-err_detect', 'crccheck+explode',
    '-f', 'image2pipe', '-c:v', 'png', '-i', 'pipe:0', '-frames:v', '1', '-pix_fmt', 'rgba', '-f', 'rawvideo', 'pipe:1'],
    { input: bytes, maxBuffer: size + 65536, timeout: 30000 });
  requireThat(status === 0 && stdout.length === size, 'FFmpeg 解码 PNG 失败');
  let sum = 0, squares = 0;
  for (let i = 0; i < size; i += 4) {
    const alpha = stdout[i + 3] / 255;
    for (let k = i; k < i + 3; k++) stdout[k] = Math.round(stdout[k] * alpha);
    const y = (54 * stdout[i] + 183 * stdout[i + 1] + 19 * stdout[i + 2]) / 256;
    sum += y;
    squares += y * y;
  }
  const pixels = width * height;
  requireThat(Math.sqrt(squares / pixels - (sum / pixels) ** 2) > (expected ? 2 : 0), 'PNG 像素为空白');
  return sha256(stdout);
}
