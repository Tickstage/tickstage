// 输入根由宿主指定。只打开明确列出的独立文件，绝不遍历作者的缓存或用户目录。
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
export function png(bytes) {
  return bytes.length > 32 && bytes.subarray(0, 16).toString('hex') === '89504e470d0a1a0a0000000d49484452';
}
