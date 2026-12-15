import { existsSync, readdirSync, statSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { isEffect, stackSource } from './effect.ts';
import type { Effect } from './effect.ts';
import type { SceneIssue } from './types.ts';

export const STUDIO_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
export const EXAMPLES_DIR = path.join(STUDIO_ROOT, 'examples/effects');

/** 接受文件路径或示例 id（如 frost-bloom） */
export function resolveEffectPath(ref: string): string | undefined {
  const candidates = [ref, `${ref}.ts`, path.join(EXAMPLES_DIR, ref), path.join(EXAMPLES_DIR, `${ref}.ts`)];
  for (const c of candidates) {
    const abs = path.resolve(c);
    if (existsSync(abs) && statSync(abs).isFile()) return abs;
  }
  return undefined;
}

export function listEffectFiles(dir = EXAMPLES_DIR): string[] {
  if (!existsSync(dir)) return [];
  return readdirSync(dir)
    .filter((f) => /\.[cm]?ts$/.test(f) && !f.startsWith('_') && !f.endsWith('.test.ts'))
    .sort()
    .map((f) => path.join(dir, f));
}

/**
 * 以 import() 执行效果脚本——脚本拥有完整 Node 权限，没有沙箱。
 * 每个 CLI 进程只加载一次；热改由 watch 每次起新进程实现，避免 ESM 缓存。
 */
export async function loadEffect(ref: string): Promise<{ effect?: Effect; file?: string; error?: SceneIssue }> {
  const file = resolveEffectPath(ref);
  if (!file) {
    return { error: { code: 'effect_not_found', severity: 'error', path: '', message: `找不到效果 "${ref}"`, hint: '传文件路径，或 examples/effects 下的 id；用 list 查看' } };
  }
  const rel = path.relative(process.cwd(), file);
  const stable = path.relative(STUDIO_ROOT, file);
  let mod: Record<string, unknown>;
  try {
    mod = await import(pathToFileURL(file).href);
  } catch (err) {
    const msg = err instanceof Error ? err.message : String(err);
    const code = (err as { code?: string }).code;
    return {
      file: stable,
      error: {
        code: 'script_load',
        severity: 'error',
        path: '',
        message: msg,
        source: stackSource(err) ?? rel,
        hint:
          code === 'ERR_UNSUPPORTED_TYPESCRIPT_SYNTAX'
            ? 'Node 只做类型擦除：不能用 enum/namespace/参数属性，导入需写 .ts 扩展名'
            : '检查语法错误与 import 路径（需带 .ts 扩展名）',
      },
    };
  }
  const effect = mod.default;
  if (!isEffect(effect)) {
    return { file: stable, error: { code: 'not_an_effect', severity: 'error', path: '', message: `${rel} 的默认导出不是 defineEffect(...)`, source: rel } };
  }
  // manifest 里的路径相对 studio 根目录，保证不同 cwd 下输出一致
  return { effect, file: stable };
}
