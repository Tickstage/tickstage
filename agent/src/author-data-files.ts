/** 在全新的候选目录中先排好全部路径，再独占创建文件。 */
import { lstatSync, mkdirSync, readFileSync, readdirSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import { sourcePath } from './author-project.ts';
import { BBMODEL_LIMITS, checkBbmodelText } from './combat-direct-actors.ts';
import { EXIT, ToolError } from './util.ts';

function checkedModel(file: string, text: string) {
  const { issues } = checkBbmodelText(text);
  if (issues.length) throw new ToolError('bbmodel_invalid', file, EXIT.INVALID, { file, issues });
  return text;
}

/** 原始文件只读，连同 assets 自身逐段检查，禁止经目录链接读到工程外。 */
export function rawModel(assets: string, file: string): string {
  const target = sourcePath(assets, file);
  if (!/\.bbmodel$/i.test(file)) throw new ToolError('bbmodel_invalid', '需要 .bbmodel 文件 ' + file);
  let current = path.resolve(assets);
  for (const part of ['', ...file.split('/')]) {
    if (part) current = path.join(current, part);
    const info = lstatSync(current, { throwIfNoEntry: false });
    if (!info) throw new ToolError('file_missing', 'assets 中缺少 ' + file, EXIT.INVALID, { file });
    if (info.isSymbolicLink()) throw new ToolError('unsafe_source', '不跟随 assets 中的符号链接 ' + file);
    if (current === target) {
      if (!info.isFile() || info.size > BBMODEL_LIMITS.maxBytes) throw new ToolError('bbmodel_invalid', '需要尺寸合规的普通文件 ' + file);
    } else if (!info.isDirectory()) throw new ToolError('unsafe_source', 'assets 路径经过非目录 ' + file);
  }
  const bytes = readFileSync(current);
  let text: string;
  try { text = new TextDecoder('utf-8', { fatal: true, ignoreBOM: true }).decode(bytes); }
  catch { throw new ToolError('bbmodel_invalid', '模型不是 UTF-8 ' + file, EXIT.INVALID); }
  return checkedModel(file, text);
}

export function planFiles(dir: string) {
  if (!lstatSync(path.resolve(dir)).isDirectory() || readdirSync(dir).length) {
    throw new ToolError('dir_not_empty', '需要预先创建的空目录，不能使用符号链接');
  }
  const files = new Map<string, string>();
  // 在区分大小写的系统上也不能生成复制到默认 macOS 卷后互相覆盖的文件。
  const names = new Map<string, string>();
  function add(file: string, data: unknown, raw = false) {
    sourcePath(dir, file);
    if (!/\.(json|bbmodel)$/i.test(file) || /[\u0000-\u001f]/.test(file)) throw new ToolError('write_denied', '只写 JSON 和 bbmodel 数据 ' + file);
    let prefix = '';
    for (const part of file.split('/')) {
      prefix = prefix ? prefix + '/' + part : part;
      const key = prefix.normalize('NFC').toLowerCase();
      const previous = names.get(key);
      if (previous && (previous !== prefix || files.has(previous) || prefix === file)) {
        throw new ToolError('path_conflict', file + ' 与 ' + previous + ' 冲突', EXIT.INVALID, { file, previous });
      }
      names.set(key, prefix);
    }
    const text = raw ? data as string : JSON.stringify(data, null, 2) + '\n';
    if (!raw && /\.bbmodel$/i.test(file)) checkedModel(file, text);
    files.set(file, text);
  }
  function write() {
    for (const [file, text] of files) {
      const dest = sourcePath(dir, file);
      mkdirSync(path.dirname(dest), { recursive: true });
      writeFileSync(dest, text, { flag: 'wx' });
    }
  }
  return { add, write };
}
