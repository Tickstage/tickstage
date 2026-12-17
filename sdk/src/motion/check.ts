import { synchronous } from '../synchronous.ts';
import type { Vec3 } from '../types.ts';

export function invalid(path: string, message: string, cause?: unknown): never {
  throw Object.assign(new Error(`${path}: ${message}`, { cause }), { code: 'motion_invalid', details: { path } });
}

export function finite(path: string, value: number): number {
  if (!Number.isFinite(value)) invalid(path, '需要有限数值');
  return value;
}

export function vector(path: string, value: Vec3): Vec3 {
  if (!Array.isArray(value) || value.length !== 3) invalid(path, '需要三维向量');
  return [finite(path, value[0]), finite(path, value[1]), finite(path, value[2])];
}

export function sample<T>(label: string, fn: (t: number) => T, t: number): T {
  const path = `${label}(${t})`;
  try {
    return synchronous(path, fn(t));
  } catch (cause) {
    invalid(path, `采样失败：${String(cause)}`, cause);
  }
}
