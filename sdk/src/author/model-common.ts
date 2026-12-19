import { createHash } from 'node:crypto';
import type { Vec3 } from '../types.ts';

export function invalid(path: string, message: string, cause?: unknown): never {
  throw Object.assign(new Error(`${path}: ${message}`, { cause }), {
    code: 'model_invalid',
    details: { path },
  });
}

export function uuid(path: string): string {
  const h = createHash('sha256').update(path).digest('hex');
  return `${h.slice(0, 8)}-${h.slice(8, 12)}-4${h.slice(13, 16)}-8${h.slice(17, 20)}-${h.slice(20, 32)}`;
}

export function checkId(path: string, id: string): void {
  if (typeof id !== 'string' || !/^[a-z0-9][a-z0-9_.-]{0,63}$/.test(id)) {
    invalid(path, 'ID 长度应为 1..64，以小写字母或数字开头，仅允许小写字母、数字、_、.、-');
  }
}

export function checkObject(path: string, value: unknown): void {
  if (!value || typeof value !== 'object' || Array.isArray(value)) invalid(path, '需要对象');
}

export function vec(path: string, value: Vec3): Vec3 {
  if (!Array.isArray(value) || value.length !== 3) invalid(path, '需要三维向量');
  const result: Vec3 = [0, 0, 0];
  for (let i = 0; i < 3; i++) {
    const n = value[i];
    if (!Number.isFinite(n) || !Number.isFinite(Math.fround(n))) invalid(`${path}[${i}]`, '需要有限的模型数值');
    result[i] = n === 0 ? 0 : n;
  }
  return result;
}

export function rotation(path: string, value?: Vec3): Vec3 {
  return value === undefined ? [0, 0, 0] : vec(path + '/rotation', value);
}
