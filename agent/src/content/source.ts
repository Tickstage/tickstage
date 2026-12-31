import { lstatSync, readFileSync, realpathSync } from 'node:fs';
import path from 'node:path';
import { isInside } from '../util.ts';

export type Where = { file: string; line: number; column: number; node?: string };
export type Source = Where & { text: string };
export interface Diagnostic extends Where {
  code: string;
  symbol?: string;
  severity: 'error' | 'warning';
  message: string;
  hint?: string;
}

export function at(origin: Where, pos: { line: number; column: number }, node?: string): Where {
  return { file: origin.file, line: origin.line + pos.line - 1,
    column: pos.line === 1 ? origin.column + pos.column - 1 : pos.column,
    ...(node ? { node } : {}) };
}

export class CompileError extends Error {
  diagnostic: Diagnostic;
  constructor(loc: Where, code: string, message: string, hint?: string, symbol?:string) {
    super(message);
    this.diagnostic = { ...at(loc, {line: 1, column: 1}, loc.node), severity: 'error', code, message, ...(symbol?{symbol}:{}), hint:hint ?? '检查此处的节点属性和 content_schema' };
  }
}

export function fail(loc: Where, code: string, message: string, hint?: string, symbol?:string): never {
  throw new CompileError(loc, code, message, hint, symbol);
}

export function projectReader(project: string) {
  const root = realpathSync(project);
  const cache = new Map<string, Source>();
  let bytes = 0;
  return (name: string, from: Where): Source => {
    const resolved = path.resolve(root, path.dirname(from.file), name);
    if (!name || path.isAbsolute(name) || !isInside(resolved, root))
      fail(from, 'CONTENT_PATH', '引用必须是项目内的相对路径');
    const file = path.relative(root, resolved);
    const cached = cache.get(file);
    if (cached) return cached;
    try {
      let current = root;
      for (const part of file.split(path.sep)) {
        current = path.join(current, part);
        if (lstatSync(current).isSymbolicLink()) fail(from, 'CONTENT_PATH', '不支持符号链接：' + file);
      }
      const stat = lstatSync(resolved);
      if (!stat.isFile()) fail(from, 'CONTENT_PATH', '引用必须是普通文件：' + file);
      bytes += stat.size;
      if (cache.size >= 128 || stat.size > 512 * 1024 || bytes > 2 * 1024 * 1024)
        fail(from, 'CONTENT_LIMIT', '单文件上限 512 KiB，单屏最多 128 个文件、2 MiB');
      const source = { file, line: 1, column: 1, text: readFileSync(resolved, 'utf8') };
      cache.set(file, source);
      return source;
    } catch (error) {
      if (error instanceof CompileError) throw error;
      fail(from, 'CONTENT_READ', '无法读取 ' + file, '检查项目目录、文件名和大小写');
    }
  };
}

export type Reader = ReturnType<typeof projectReader>;

export function scriptPosition(source:Where,pos:{line:number;column:number}) {
  return at(source,{line:pos.line,column:pos.column+1},source.node);
}

// Recovery boundaries are opt-in. Parsing, filesystem and budget failures always unwind.
export class DiagnosticBag {
  errors: Diagnostic[] = [];
  private seen = new Set<string>();
  recover<T>(work:()=>T):T|undefined {
    try { return work(); }
    catch (e) {
      if (!(e instanceof CompileError) || !/^(UI_|CSS_)/.test(e.diagnostic.code) ||
          ['CSS_PARSE','UI_LIMIT'].includes(e.diagnostic.code)) throw e;
      const {file,line,column,code,message}=e.diagnostic;
      const key=JSON.stringify([file,line,column,code,message]);
      if (!this.seen.has(key)) {
        this.seen.add(key);
        this.errors.push(e.diagnostic);
        if (this.errors.length>=64) throw e;
      }
    }
  }
}
