import { buildEffect } from '../effect.ts';
import type { Effect, BuildOptions } from '../effect.ts';
import type { ParamSchema } from '../params.ts';

export interface ProjectModel {
  id: string;
  bbmodel: string | Record<string, unknown>;
  actions?: Record<string, unknown>;
  forward?: '+z' | '-z';
  scale?: number;
  hitbox?: Record<string, unknown>;
  effectOnly?: boolean;
}

type Definition = { id: string; [field: string]: unknown };
type Table = 'statuses' | 'skills' | 'mobs' | 'drops' | 'encounters';
type DataFx = { kind: 'model'; bbmodel: string; durationTicks: number; [field: string]: unknown }
  | { kind: 'scene'; base: string; [field: string]: unknown }
  | { kind: 'source'; source: string; [field: string]: unknown }
  | { kind: 'vanilla'; [field: string]: unknown };

interface EffectSource {
  kind: 'generated';
  bake(seed?: number): unknown;
}

export interface ProjectOptions {
  id: string;
  namespace?: string;
  title?: string;
  seed?: number;
  models?: ProjectModel[];
  fx?: Record<string, DataFx | EffectSource>;
  combat?: Partial<Record<Table, Definition[]>>;
  targets?: Record<string, unknown>;
  stage?: Record<string, unknown>;
  visuals?: Record<string, unknown>;
  shots?: Record<string, unknown>;
  preview?: Record<string, unknown>;
  files?: Record<string, unknown>;
}

export function scene<P extends ParamSchema>(effect: Effect<P>, options: BuildOptions = {}): EffectSource {
  return {
    kind: 'generated',
    bake(seed) {
      const result = buildEffect(effect, { ...options, seed: options.seed ?? seed });
      if (!result.ok || !result.json) {
        throw Object.assign(new Error(result.errors[0]?.message ?? 'Invalid scene'), {
          code: 'invalid_scene', details: { errors: result.errors },
        });
      }
      return JSON.parse(result.json);
    },
  };
}

export function project(input: ProjectOptions) {
  const { seed, fx = {}, files = {}, ...rest } = input;
  const output = { ...files };
  const effects: Record<string, DataFx> = Object.create(null);
  for (const [id, value] of Object.entries(fx)) {
    if (value.kind === 'generated') {
      const base = 'fx/' + id + '.json';
      if (Object.hasOwn(output, base)) {
        throw Object.assign(new Error('Duplicate scene file ' + base), { code: 'duplicate_file' });
      }
      output[base] = value.bake(seed);
      effects[id] = { kind: 'scene', base };
    } else {
      effects[id] = value;
    }
  }
  return { ...rest, fx: effects, files: output };
}
