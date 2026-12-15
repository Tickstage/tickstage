import { hex } from './math.ts';
import type { RGB, SceneIssue } from './types.ts';

export type ParamSpec =
  | { type: 'number'; default: number; min?: number; max?: number; doc?: string }
  | { type: 'int'; default: number; min?: number; max?: number; doc?: string }
  | { type: 'bool'; default: boolean; doc?: string }
  | { type: 'choice'; default: string; options: readonly string[]; doc?: string }
  | { type: 'color'; default: string; doc?: string };

export type ParamSchema = Record<string, ParamSpec>;

type ValueOf<S extends ParamSpec> = S extends { type: 'bool' }
  ? boolean
  : S extends { type: 'choice' }
    ? string
    : S extends { type: 'color' }
      ? RGB
      : number;

/** build() 收到的已解析参数：color 已转为 RGB */
export type ParamValues<P extends ParamSchema> = { [K in keyof P]: ValueOf<P[K]> };
/** 变体 / 命令行覆盖时的原始输入：color 用 "#rrggbb" */
export type ParamInput = Record<string, number | boolean | string>;

type Spec<T extends ParamSpec['type']> = Extract<ParamSpec, { type: T }>;

/** 参数声明辅助：param.number(默认, 最小, 最大, 说明) 等 */
export const param = {
  number: (def: number, min?: number, max?: number, doc?: string): Spec<'number'> => ({ type: 'number', default: def, min, max, doc }),
  int: (def: number, min?: number, max?: number, doc?: string): Spec<'int'> => ({ type: 'int', default: def, min, max, doc }),
  bool: (def: boolean, doc?: string): Spec<'bool'> => ({ type: 'bool', default: def, doc }),
  choice: (options: readonly string[], def: string, doc?: string): Spec<'choice'> => ({ type: 'choice', default: def, options, doc }),
  color: (def: string, doc?: string): Spec<'color'> => ({ type: 'color', default: def, doc }),
};

/** 把命令行字符串 "k=v" 里的 v 按参数类型解析 */
export function parseParamString(spec: ParamSpec, raw: string): number | boolean | string {
  switch (spec.type) {
    case 'number':
    case 'int':
      return raw.trim() === '' ? NaN : Number(raw);
    case 'bool':
      return raw === 'true' || raw === '1' ? true : raw === 'false' || raw === '0' ? false : raw;
    default:
      return raw;
  }
}

export function resolveParams(
  schema: ParamSchema,
  layers: { label: string; values: ParamInput | undefined }[],
): { values: Record<string, unknown>; raw: ParamInput; errors: SceneIssue[] } {
  const errors: SceneIssue[] = [];
  const raw: ParamInput = {};
  for (const [k, spec] of Object.entries(schema)) raw[k] = spec.default;
  for (const layer of layers) {
    for (const [k, v] of Object.entries(layer.values ?? {})) {
      if (!(k in schema)) {
        errors.push({
          code: 'param_unknown',
          severity: 'error',
          path: `params.${k}`,
          message: `${layer.label}: 未知参数 "${k}"`,
          hint: `可用参数: ${Object.keys(schema).join(', ') || '(无)'}`,
        });
        continue;
      }
      raw[k] = v;
    }
  }
  const values: Record<string, unknown> = {};
  for (const [k, spec] of Object.entries(schema)) {
    const v = raw[k];
    const path = `params.${k}`;
    const bad = (message: string, hint?: string) =>
      errors.push({ code: 'param_invalid', severity: 'error', path, message, value: v, hint });
    switch (spec.type) {
      case 'number':
      case 'int': {
        if (typeof v !== 'number' || !Number.isFinite(v)) {
          bad(`参数 ${k} 应为数值`);
          break;
        }
        if (spec.type === 'int' && !Number.isInteger(v)) {
          bad(`参数 ${k} 应为整数`);
          break;
        }
        if ((spec.min !== undefined && v < spec.min) || (spec.max !== undefined && v > spec.max)) {
          bad(`参数 ${k} 超出范围`, `允许 ${spec.min ?? '-∞'}..${spec.max ?? '+∞'}`);
          break;
        }
        values[k] = v;
        break;
      }
      case 'bool':
        if (typeof v !== 'boolean') bad(`参数 ${k} 应为 true/false`);
        else values[k] = v;
        break;
      case 'choice':
        if (typeof v !== 'string' || !spec.options.includes(v)) bad(`参数 ${k} 取值无效`, `可选: ${spec.options.join(', ')}`);
        else values[k] = v;
        break;
      case 'color':
        try {
          values[k] = hex(String(v));
        } catch {
          bad(`参数 ${k} 应为 #rrggbb 颜色`);
        }
        break;
    }
  }
  return { values, raw, errors };
}

export function describeSchema(schema: ParamSchema): Record<string, unknown> {
  const out: Record<string, unknown> = {};
  for (const [k, spec] of Object.entries(schema)) {
    out[k] = Object.fromEntries(Object.entries(spec).filter(([, v]) => v !== undefined));
  }
  return out;
}
