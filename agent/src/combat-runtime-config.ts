/**
 * studio.combat.ai.runtime v1 配置的依赖枚举（纯函数，不读文件、不调后端）。
 * 配置里的路径都相对配置文件所在目录；这里把它们换算成项目内相对路径，越出项目或写绝对路径的报错。
 * 字段以 docs/ai-runtime.md「运行时配置」为准：encounter、teams.*.coordinator、actors/templates 的 profile 与 phases。
 */
import path from 'node:path';
import { joinPointer } from './jsonpos.ts';

export const RUNTIME_FORMAT = 'studio.combat.ai.runtime';

export interface RuntimeRef {
  role: 'encounter' | 'coordinator' | 'profile';
  /** 配置文件里的 JSON pointer。 */
  pointer: string;
  /** 配置里原样写的路径。 */
  raw: string;
  /** 项目内相对路径（/ 分隔）；越界或绝对路径时为 undefined。 */
  rel?: string;
  error?: { code: 'absolute_path' | 'path_outside_project' | 'bad_path'; message: string };
}

/** 把配置里的相对路径换算成项目内路径。configRel 是配置文件的项目内相对路径。 */
export function resolveRuntimeRef(configRel: string, raw: string): Pick<RuntimeRef, 'rel' | 'error'> {
  if (typeof raw !== 'string' || !raw) return { error: { code: 'bad_path', message: '路径必须是非空字符串' } };
  if (path.isAbsolute(raw) || /^[a-z]:[\\/]/i.test(raw)) return { error: { code: 'absolute_path', message: `配置里不能写绝对路径：${raw}（相对配置文件所在目录）` } };
  if (raw.includes('\\') || raw.includes('\0')) return { error: { code: 'bad_path', message: `路径必须用 / 分隔：${raw}` } };
  const joined = path.posix.normalize(path.posix.join(path.posix.dirname(configRel), raw));
  if (joined === '..' || joined.startsWith('../') || path.posix.isAbsolute(joined)) {
    return { error: { code: 'path_outside_project', message: `${raw} 相对配置目录解析到项目外（${joined}）；runtime 配置的依赖必须都在项目内` } };
  }
  return { rel: joined };
}

/** 枚举配置引用的文件（内联的协调器对象不算文件）。 */
export function runtimeRefs(config: any, configRel: string): RuntimeRef[] {
  const out: RuntimeRef[] = [];
  const add = (role: RuntimeRef['role'], ptr: (string | number)[], raw: unknown) => {
    if (typeof raw !== 'string') return;
    out.push({ role, pointer: joinPointer(ptr), raw, ...resolveRuntimeRef(configRel, raw) });
  };
  if (!config || typeof config !== 'object') return out;
  const enc = config.encounter;
  if (typeof enc === 'string') add('encounter', ['encounter'], enc);
  else if (enc && typeof enc === 'object') add('encounter', ['encounter', 'path'], enc.path);
  for (const [team, spec] of Object.entries<any>(config.teams ?? {})) {
    if (spec && typeof spec === 'object') add('coordinator', ['teams', team, 'coordinator'], spec.coordinator);
  }
  for (const section of ['actors', 'templates'] as const) {
    for (const [id, b] of Object.entries<any>(config[section] ?? {})) {
      if (!b || typeof b !== 'object') continue;
      add('profile', [section, id, 'profile'], b.profile);
      for (const [ph, v] of Object.entries<any>(b.phases ?? {})) if (v !== 'core') add('profile', [section, id, 'phases', ph], v);
    }
  }
  return out;
}

/** 配置的 encounter 引用（项目内路径），供与清单 encounter 比对。 */
export function runtimeEncounterRef(config: any, configRel: string): RuntimeRef | undefined {
  return runtimeRefs(config, configRel).find((r) => r.role === 'encounter');
}
