import { isUtf8 } from 'node:buffer';
import fs from 'node:fs';
import path from 'node:path';
import { EXIT, ToolError, sha256, stableStringify } from './util.ts';

export interface NativePackResult {
  files: Record<string, string>;
  digest: string;
  directory?: string;
  /** Only true after reading the delivered files back from disk. */
  verified: boolean;
  verificationScope: 'file-bytes-only';
  semanticsVerified: false;
  inGameVerified: false;
}

const categories = new Set(['Mobs', 'Skills', 'DropTables', 'Items']);

function invalid(code: string, message: string): never {
  throw new ToolError(code, message, EXIT.INVALID);
}

function absolute(dir: string): string {
  if (typeof dir !== 'string' || !path.isAbsolute(dir) || dir.includes('\0') ||
      (path.sep === '/' && dir.includes('\\')) || dir.split(/[\\/]/).some(p => p === '.' || p === '..')) {
    invalid('native_path', `需要规范的绝对目录路径 ${dir}`);
  }
  return path.resolve(dir);
}

// Check each existing ancestor, including dangling links, before creating anything.
function directoryExists(dir: string): boolean {
  let current = path.parse(dir).root;
  for (const part of dir.slice(current.length).split(path.sep)) {
    current = path.join(current, part);
    const stat = fs.lstatSync(current, { throwIfNoEntry: false });
    if (!stat) return false;
    if (stat.isSymbolicLink()) invalid('native_link', `拒绝链接 ${current}`);
    if (!stat.isDirectory()) invalid('native_directory', `需要目录 ${current}`);
  }
  return true;
}

function folded(name: string): string {
  return name.normalize('NFC').toUpperCase();
}

function manifest(root: string, contents?: Map<string, Buffer>): Record<string, string> {
  const files: Record<string, string> = {};
  function visit(dir: string, prefix: string) {
    const names = fs.readdirSync(dir, { encoding: 'buffer' }).map(raw => {
      if (!isUtf8(raw)) invalid('native_path', `文件名不是 UTF-8，所在目录 ${dir}`);
      return raw.toString();
    }).sort();
    if (!names.length) invalid('native_empty', `原生包包含空目录 ${dir}`);
    const seen = new Set<string>();
    for (const name of names) {
      const key = prefix + name;
      if (/^\.|[\\/:*?"<>|\x00-\x1f\x7f]|[. ]$/.test(name) || /^(con|prn|aux|nul|com[1-9]|lpt[1-9])(\.|$)/i.test(name)) {
        invalid('native_path', `不支持的原生包路径 ${key}`);
      }
      const alias = folded(name);
      if (seen.has(alias)) invalid('native_collision', `原生包路径大小写或规范化冲突 ${key}`);
      seen.add(alias);
      const file = path.join(dir, name);
      const stat = fs.lstatSync(file);
      if (stat.isSymbolicLink() || (stat.isFile() && stat.nlink !== 1)) invalid('native_link', `拒绝链接 ${key}`);
      if (!prefix && (!categories.has(name) || !stat.isDirectory())) {
        invalid('native_category', `原生包顶层只支持 Mobs、Skills、DropTables、Items 目录，收到 ${key}`);
      }
      if (stat.isDirectory()) {
        visit(file, key + '/');
        continue;
      }
      if (!stat.isFile() || !/\.ya?ml$/.test(name)) invalid('native_file', `只支持普通 .yml 或 .yaml 文件 ${key}`);
      const bytes = fs.readFileSync(file);
      if (!bytes.length || !isUtf8(bytes) || bytes.includes(0)) invalid('native_encoding', `需要非空 UTF-8 文本 ${key}`);
      files[key] = sha256(bytes);
      contents?.set(key, bytes);
    }
  }
  visit(root, '');
  return files;
}

/** Independent native MM delivery. Never interpret YAML or certify an engine target. */
export function nativePack(root: string, out: string, emit: boolean): NativePackResult {
  if (typeof emit !== 'boolean') invalid('native_emit', '需要显式指定是否交付原生包');
  root = absolute(root);
  out = absolute(out);
  const a = folded(path.join(root, path.sep));
  const b = folded(path.join(out, path.sep));
  if (a.startsWith(b) || b.startsWith(a)) invalid('native_overlap', '原生包源目录与输出目录不能重叠');
  if (!directoryExists(root)) invalid('native_directory', `原生包源目录不存在 ${root}`);
  if (directoryExists(out)) invalid('native_exists', `拒绝覆盖已有目录 ${out}`);

  // Keep the exact bytes hashed at preflight. Never reopen author paths for copying.
  const contents = emit ? new Map<string, Buffer>() : undefined;
  const files = manifest(root, contents);
  const result: NativePackResult = {
    files, digest: sha256(stableStringify(files)), verified: false,
    verificationScope: 'file-bytes-only', semanticsVerified: false, inGameVerified: false,
  };
  if (!contents) return result;

  fs.mkdirSync(path.dirname(out), { recursive: true });
  fs.mkdirSync(out); // Exclusive claim. Never clean up an existing destination.
  try {
    const created = new Set([out]);
    function createDirectory(dir: string) {
      if (created.has(dir)) return;
      createDirectory(path.dirname(dir));
      fs.mkdirSync(dir);
      created.add(dir);
    }
    for (const [key, bytes] of contents) {
      const file = path.join(out, key);
      createDirectory(path.dirname(file));
      fs.writeFileSync(file, bytes, { flag: 'wx' });
    }
    contents.clear();
    const delivered = manifest(out);
    for (const key of new Set([...Object.keys(files), ...Object.keys(delivered)])) {
      if (files[key] !== delivered[key]) invalid('native_mismatch', `交付文件回读不一致 ${key}`);
    }
    return { ...result, directory: out, verified: true };
  } catch (error) {
    fs.rmSync(out, { recursive: true, force: true });
    throw error;
  }
}
