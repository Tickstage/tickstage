/**
 * 战斗项目（encounter.project.json）：一份 studio.encounter v1 + 外挂输入 + 变体覆盖 + 决策档案 + 导演配置。
 * 负责：清单校验、把「遭遇 + 变体 set + 外挂 inputs」物化成一份内容寻址的遭遇文件（core 与 BridgeMain 吃同一份）、
 * 把后端报的 $.path 映射回 源文件:行:列、记录写入修订。
 * 覆盖语法与 combat/core 的 Overrides 一致（key、[n]、[id=x]），在 TS 里应用，所以调用方字符串不会进入后端 argv。
 */
import { appendFileSync, existsSync, readFileSync } from 'node:fs';
import path from 'node:path';
import Ajv from 'ajv';
import { runtimeRefs } from './combat-runtime-config.ts';
import { JsonSyntaxError, joinPointer, locate, parseWithPositions } from './jsonpos.ts';
import type { Pos } from './jsonpos.ts';
import type { Workspace } from './project.ts';
import { EXIT, ToolError, ensureDir, isFile, isInside, readJson, realish, rel, sha256, stableStringify, writeAtomic } from './util.ts';

export const COMBAT_MANIFEST = 'encounter.project.json';
export const COMBAT_STATE = '.studio-agent/encounter';
export const COMBAT_OUT = 'out/encounter';

const NAME = '^[a-z0-9][a-z0-9-]{0,31}$';
const REL_PATH = '^(?![/\\\\])(?!.*(^|[/\\\\])\\.\\.([/\\\\]|$)).+\\.json$';

export const COMBAT_PROJECT_SCHEMA = {
  $id: 'studio-agent-encounter-project.v1',
  type: 'object',
  additionalProperties: false,
  required: ['format', 'formatVersion', 'id', 'title', 'encounter', 'policies'],
  properties: {
    format: { const: 'studio-agent-encounter-project' },
    formatVersion: { const: 1 },
    id: { type: 'string', pattern: '^[a-z][a-z0-9-]{0,47}$' },
    title: { type: 'string', minLength: 1 },
    note: { type: 'string' },
    encounter: { type: 'string', pattern: REL_PATH, description: 'studio.encounter v1 文件（schema 见 encounter_schema {"topic":"encounter"}）' },
    inputs: { type: 'array', items: { type: 'string', pattern: REL_PATH }, description: '所有变体共用的外挂输入文件（每个是 Input 数组），按顺序追加到遭遇的 inputs 之后' },
    policies: {
      type: 'object', minProperties: 1,
      propertyNames: { pattern: NAME },
      additionalProperties: {
        oneOf: [
          { type: 'object', additionalProperties: false, required: ['kind'], properties: { kind: { const: 'builtin' }, note: { type: 'string' } }, description: 'core 内置数据驱动策略（遭遇里的 brain）' },
          {
            type: 'object', additionalProperties: false, required: ['kind', 'profiles'],
            description: 'combat-ai 档案经 bridge-core 的 BridgeMain 驱动真实 core 规则（外部 DecisionPolicy）；未列出的角色仍由 core 内置策略驱动',
            properties: {
              kind: { const: 'utility' },
              profiles: { type: 'object', minProperties: 1, additionalProperties: { type: 'string', pattern: REL_PATH }, description: 'actor id → studio.combat.ai.profile 文件' },
              teams: { type: 'object', additionalProperties: { type: 'string', pattern: REL_PATH }, description: 'team → 队伍协调文件；省略时 BridgeMain 用默认 party 职责' },
              note: { type: 'string' },
            },
          },
          {
            type: 'object', additionalProperties: false, required: ['kind'],
            description: 'studio-ai 运行时（combat-ai 档案挂在 core Simulation 上，core 唯一结算）：config 指向项目内的 studio.combat.ai.runtime v1 配置（与 Paper 插件 ai:<名> 用的是同一种文件），按配置绑定小队、Boss 各阶段与召唤模板。省略 config 的旧占位写法报 unavailable',
            properties: {
              kind: { const: 'studio-ai' },
              config: { type: 'string', pattern: REL_PATH, description: '项目内 *.runtime.json；它引用的 encounter / 档案 / 协调器相对它所在目录解析，必须都在项目内，encounter 必须与清单 encounter 是同一份' },
              note: { type: 'string' },
            },
          },
        ],
      },
    },
    variants: {
      type: 'object', propertyNames: { pattern: NAME },
      additionalProperties: {
        type: 'object', additionalProperties: false,
        properties: {
          set: { type: 'object', additionalProperties: true, description: 'core 覆盖路径 → JSON 值，例如 {"abilities[id=facet_cleave].effects[0].warnTicks": 18}' },
          inputs: { type: 'array', items: { type: 'string', pattern: REL_PATH }, description: '本变体额外追加的输入文件' },
          note: { type: 'string' },
        },
      },
    },
    director: {
      type: 'object', additionalProperties: false, required: ['visuals', 'stage', 'shots'],
      properties: {
        visuals: { type: 'string', pattern: REL_PATH },
        stage: { type: 'string', pattern: REL_PATH },
        shots: { type: 'object', minProperties: 1, propertyNames: { pattern: NAME }, additionalProperties: { type: 'string', pattern: REL_PATH } },
      },
    },
    defaults: {
      type: 'object', additionalProperties: false,
      properties: { variant: { type: 'string' }, policy: { type: 'string' }, seed: { type: 'integer', minimum: 0 }, shot: { type: 'string' } },
    },
  },
} as const;

const ajv = new Ajv({ allErrors: true, strict: false });
const validateManifest = ajv.compile(COMBAT_PROJECT_SCHEMA);

export type Policy =
  | { kind: 'builtin'; note?: string }
  | { kind: 'utility'; profiles: Record<string, string>; teams?: Record<string, string>; note?: string }
  | { kind: 'studio-ai'; config?: string; note?: string };

export interface CombatManifest {
  format: string;
  formatVersion: number;
  id: string;
  title: string;
  encounter: string;
  inputs?: string[];
  policies: Record<string, Policy>;
  variants?: Record<string, { set?: Record<string, unknown>; inputs?: string[]; note?: string }>;
  director?: { visuals: string; stage: string; shots: Record<string, string> };
  defaults?: { variant?: string; policy?: string; seed?: number; shot?: string };
}

export interface Diag {
  code: string;
  severity: 'error' | 'warning' | 'info';
  stage: string;
  message: string;
  hint?: string;
  /** 后端报的路径（物化后的遭遇里），保持后端原样。 */
  path?: string;
  source?: { file: string; pointer: string; line?: number; column?: number; via?: string };
  tick?: number | null;
  actor?: string | null;
  [k: string]: unknown;
}

interface Loaded { rel: string; abs: string; text: string; sha256: string; value?: unknown; positions?: Map<string, Pos> }

export class CombatProject {
  root: string;
  manifest!: CombatManifest;
  private files = new Map<string, Loaded>();

  private constructor(root: string) {
    this.root = root;
  }

  static locate(dir: string, ws: Workspace): string {
    const root = realish(dir);
    if (!ws.roots.some((r) => isInside(root, r))) {
      throw new ToolError('outside_workspace', `项目目录 ${dir} 不在允许的工作区内`, EXIT.USAGE, { hint: '启动 CLI/MCP 时用 --root 指定工作区' });
    }
    return root;
  }

  /** 只做路径检查（清单坏了也能读写修复）。 */
  static openRaw(dir: string, ws: Workspace): CombatProject {
    const root = CombatProject.locate(dir, ws);
    if (!isFile(path.join(root, COMBAT_MANIFEST))) {
      throw new ToolError('not_an_encounter_project', `${dir} 下没有 ${COMBAT_MANIFEST}`, EXIT.USAGE, { hint: '先用 encounter_create 创建' });
    }
    return new CombatProject(root);
  }

  static open(dir: string, ws: Workspace): CombatProject {
    const p = CombatProject.openRaw(dir, ws);
    const m = p.loadJson(COMBAT_MANIFEST);
    if (!validateManifest(m.value)) {
      const diags: Diag[] = (validateManifest.errors ?? []).map((e) => {
        const ptr = e.instancePath;
        const loc = locate(m.positions!, ptr);
        const extra = e.params && 'additionalProperty' in e.params ? `：${(e.params as any).additionalProperty}` : '';
        return { code: 'manifest_invalid', severity: 'error', stage: 'manifest', message: `${ptr || '/'} ${e.message}${extra}`, source: { file: COMBAT_MANIFEST, pointer: loc.pointer, line: loc.pos?.line, column: loc.pos?.column } };
      });
      throw new ToolError('manifest_invalid', `${COMBAT_MANIFEST} 不符合 schema（encounter_schema {"topic":"project"}）`, EXIT.INVALID, { diagnostics: diags });
    }
    p.manifest = m.value as CombatManifest;
    return p;
  }

  resolve(relPath: string, forWrite = false): string {
    if (path.isAbsolute(relPath)) throw new ToolError('path_outside_project', `必须是项目内相对路径：${relPath}`);
    const real = realish(path.resolve(this.root, relPath));
    if (!isInside(real, this.root)) throw new ToolError('path_outside_project', `路径越出项目目录：${relPath}`);
    if (forWrite) {
      const r = rel(this.root, real);
      const top = r.split('/')[0];
      if (r === '' || top === 'out' || top === '.studio-agent') throw new ToolError('path_reserved', `${relPath} 是工具产物目录，源文件写不进去`);
    }
    return real;
  }

  read(relPath: string): Loaded {
    const key = relPath.split(path.sep).join('/');
    const hit = this.files.get(key);
    if (hit) return hit;
    const abs = this.resolve(key);
    if (!isFile(abs)) throw new ToolError('file_missing', `找不到项目文件 ${key}`, EXIT.INVALID, { file: key });
    const text = readFileSync(abs, 'utf8');
    const f: Loaded = { rel: key, abs, text, sha256: sha256(text) };
    this.files.set(key, f);
    return f;
  }

  loadJson(relPath: string): Loaded {
    const f = this.read(relPath);
    if (f.positions) return f;
    try {
      const r = parseWithPositions(f.text);
      f.value = r.value;
      f.positions = r.positions;
    } catch (e) {
      if (e instanceof JsonSyntaxError) {
        throw new ToolError('json_syntax', `${f.rel}:${e.line}:${e.column} ${e.message}`, EXIT.INVALID, {
          diagnostics: [{ code: 'json_syntax', severity: 'error', stage: 'parse', message: e.message, source: { file: f.rel, pointer: '', line: e.line, column: e.column } }],
        });
      }
      throw e;
    }
    return f;
  }

  stateDir(...p: string[]): string {
    return path.join(this.root, COMBAT_STATE, ...p);
  }

  outDir(...p: string[]): string {
    return path.join(this.root, COMBAT_OUT, ...p);
  }

  /** 全部源文件的哈希表（清单引用到的 + 清单本身），用作「源版本」。 */
  sourceFiles(): string[] {
    const m = this.manifest;
    const s = new Set<string>([COMBAT_MANIFEST, m.encounter, ...(m.inputs ?? [])]);
    for (const v of Object.values(m.variants ?? {})) (v.inputs ?? []).forEach((f) => s.add(f));
    for (const p of Object.values(m.policies)) if (p.kind === 'utility') [...Object.values(p.profiles), ...Object.values(p.teams ?? {})].forEach((f) => s.add(f));
    for (const p of Object.values(m.policies)) if (p.kind === 'studio-ai' && p.config) this.runtimeFiles(p.config).forEach((f) => s.add(f));
    if (m.director) [m.director.visuals, m.director.stage, ...Object.values(m.director.shots)].forEach((f) => s.add(f));
    return [...s].sort();
  }

  /** studio-ai 配置本身 + 它引用的项目内文件（配置读不了或依赖越界时只含能确定的部分；错误由策略检查报告）。 */
  runtimeFiles(configRel: string): string[] {
    const out = [configRel];
    try {
      for (const r of runtimeRefs(this.loadJson(configRel).value, configRel)) if (r.rel) out.push(r.rel);
    } catch {
      // 配置缺失或语法错误：只记配置本身
    }
    return out;
  }

  sourcesSha(): { sha256: string; files: Record<string, string | null> } {
    const files: Record<string, string | null> = {};
    for (const f of this.sourceFiles()) {
      try {
        files[f] = this.read(f).sha256;
      } catch {
        files[f] = null;
      }
    }
    return { sha256: sha256(stableStringify(files)), files };
  }

  revisionCount(): number {
    const f = this.stateDir('revisions.jsonl');
    if (!existsSync(f)) return 0;
    return readFileSync(f, 'utf8').split('\n').filter(Boolean).length;
  }

  recordRevision(entry: Record<string, unknown>): number {
    const f = this.stateDir('revisions.jsonl');
    ensureDir(path.dirname(f));
    const rev = this.revisionCount() + 1;
    appendFileSync(f, JSON.stringify({ rev, at: new Date().toISOString(), ...entry }) + '\n');
    return rev;
  }

  pick(kind: 'variant' | 'policy', name?: string): string {
    const m = this.manifest;
    if (kind === 'variant') {
      const names = ['base', ...Object.keys(m.variants ?? {}).filter((n) => n !== 'base')];
      const v = name ?? m.defaults?.variant ?? 'base';
      if (!names.includes(v)) throw new ToolError('unknown_variant', `没有变体 "${v}"，可选：${names.join(', ')}`, EXIT.USAGE);
      return v;
    }
    const names = Object.keys(m.policies);
    const p = name ?? m.defaults?.policy ?? names[0];
    if (!names.includes(p)) throw new ToolError('unknown_policy', `没有策略 "${p}"，可选：${names.join(', ')}`, EXIT.USAGE);
    return p;
  }
}

// ---------------- 覆盖（与 core Overrides 同语义） ----------------

/** 拒绝会触及原型链的键（服务器常驻，污染会影响之后所有调用）。 */
export const FORBIDDEN_KEYS = new Set(['__proto__', 'constructor', 'prototype']);

function splitPath(p: string): string[] {
  const out: string[] = [];
  let b = '';
  for (let k = 0; k < p.length; k++) {
    const c = p[k];
    if (c === '.') {
      if (b) out.push(b);
      b = '';
    } else if (c === '[') {
      if (b) out.push(b);
      b = '';
      const end = p.indexOf(']', k);
      if (end < 0) throw new Error(`unclosed [ in ${p}`);
      out.push(p.slice(k, end + 1));
      k = end;
    } else b += c;
  }
  if (b) out.push(b);
  if (!out.length) throw new Error('empty path');
  return out;
}

function indexOf(l: unknown[], seg: string, p: string): number {
  const inner = seg.slice(1, -1);
  if (inner.startsWith('id=')) {
    const id = inner.slice(3);
    const k = l.findIndex((x) => x && typeof x === 'object' && (x as any).id === id);
    if (k < 0) throw new Error(`no element with id "${id}" in ${p}`);
    return k;
  }
  if (!/^\d+$/.test(inner)) throw new Error(`bad index ${seg} in ${p}`);
  const k = Number(inner);
  if (k >= l.length) throw new Error(`index ${k} out of range in ${p}`);
  return k;
}

/** 应用一条覆盖，返回被改位置的 JSON pointer（[id=x] 已解析成下标）。 */
export function applyOverride(tree: any, rawPath: string, value: unknown): string {
  const p = rawPath.trim().replace(/^\$\./, '');
  const segs = splitPath(p);
  const ptr: (string | number)[] = [];
  let cur = tree;
  for (let k = 0; k < segs.length - 1; k++) {
    const s = segs[k];
    if (s.startsWith('[')) {
      if (!Array.isArray(cur)) throw new Error(`not an array at ${s} in ${p}`);
      const i = indexOf(cur, s, p);
      ptr.push(i);
      cur = cur[i];
    } else {
      if (FORBIDDEN_KEYS.has(s) || !cur || typeof cur !== 'object' || Array.isArray(cur) || !Object.hasOwn(cur, s)) throw new Error(`no field "${s}" in ${p}`);
      ptr.push(s);
      cur = cur[s];
    }
  }
  const last = segs[segs.length - 1];
  if (last.startsWith('[')) {
    if (!Array.isArray(cur)) throw new Error(`not an array at ${last} in ${p}`);
    const i = indexOf(cur, last, p);
    cur[i] = value;
    ptr.push(i);
  } else {
    if (!cur || typeof cur !== 'object' || Array.isArray(cur)) throw new Error(`not an object before .${last} in ${p}`);
    if (FORBIDDEN_KEYS.has(last)) throw new Error(`forbidden key "${last}" in ${p}`);
    cur[last] = value;
    ptr.push(last);
  }
  return joinPointer(ptr);
}

/** core 的 $.a[1].b → JSON pointer /a/1/b。 */
export function corePathToPointer(p: string): string {
  if (!p || p === '$') return '';
  const segs: string[] = [];
  for (const s of splitPath(p.replace(/^\$\.?/, ''))) segs.push(s.startsWith('[') ? s.slice(1, -1) : s);
  return joinPointer(segs);
}

// ---------------- 物化 ----------------

export interface Materialized {
  variant: string;
  file: string;
  sha256: string;
  encounter: any;
  /** 覆盖：物化后 pointer → 清单里的那条 set。 */
  sets: { pointer: string; path: string; manifestPointer: string }[];
  /** 外挂输入在物化 inputs 中的下标区间。 */
  inputRanges: { from: number; to: number; file: string }[];
  baseInputs: number;
  sources: string[];
  diagnostics: Diag[];
}

/**
 * 把 遭遇 + 外挂输入 + 变体 set 物化成一份文件（内容寻址，写在 .studio-agent/encounter/materialized/）。
 * 有覆盖或输入文件错误时返回 diagnostics 且不写文件。
 */
export function materialize(p: CombatProject, variant: string): Materialized {
  const m = p.manifest;
  const enc = p.loadJson(m.encounter);
  const tree = structuredClone(enc.value) as any;
  const diagnostics: Diag[] = [];
  const v = m.variants?.[variant] ?? {};
  const inputFiles = [...(m.inputs ?? []), ...(v.inputs ?? [])];
  const baseInputs = Array.isArray(tree?.inputs) ? tree.inputs.length : 0;
  const inputRanges: Materialized['inputRanges'] = [];
  for (const f of inputFiles) {
    let lf: Loaded;
    try {
      lf = p.loadJson(f);
    } catch (e) {
      if (e instanceof ToolError) {
        diagnostics.push(...(((e.details.diagnostics as Diag[]) ?? [{ code: e.code, severity: 'error', stage: 'inputs', message: e.message, source: { file: f, pointer: '' } }])));
        continue;
      }
      throw e;
    }
    if (!Array.isArray(lf.value)) {
      diagnostics.push({ code: 'bad_inputs_file', severity: 'error', stage: 'inputs', message: `${f} 必须是 Input 数组（与 core --inputs 相同）`, source: { file: f, pointer: '', line: 1, column: 1 } });
      continue;
    }
    if (tree && typeof tree === 'object' && !Array.isArray(tree.inputs)) tree.inputs = [];
    const from = tree.inputs.length;
    tree.inputs.push(...structuredClone(lf.value as unknown[]));
    inputRanges.push({ from, to: tree.inputs.length, file: f });
  }
  const sets: Materialized['sets'] = [];
  for (const [k, val] of Object.entries(v.set ?? {})) {
    const manifestPointer = joinPointer(['variants', variant, 'set', k]);
    try {
      sets.push({ pointer: applyOverride(tree, k, structuredClone(val)), path: k, manifestPointer });
    } catch (e) {
      const loc = locate(p.loadJson(COMBAT_MANIFEST).positions!, manifestPointer);
      diagnostics.push({ code: 'bad_override', severity: 'error', stage: 'materialize', message: (e as Error).message, hint: '路径语法 key.key[n].key 或 [id=x]，与 core --set 相同；路径必须已存在（只能改值，不能新建字段）', source: { file: COMBAT_MANIFEST, pointer: manifestPointer, line: loc.pos?.line, column: loc.pos?.column, via: `variant ${variant}` } });
    }
  }
  const text = JSON.stringify(tree, null, 1) + '\n';
  const sha = sha256(text);
  const file = p.stateDir('materialized', `${sha.slice(0, 16)}.encounter.json`);
  if (!diagnostics.length && !existsSync(file)) writeAtomic(file, text);
  return { variant, file, sha256: sha, encounter: tree, sets, inputRanges, baseInputs, sources: [m.encounter, ...inputFiles, ...(v.set && Object.keys(v.set).length ? [COMBAT_MANIFEST] : [])], diagnostics };
}

/** 把后端报的路径映射回源文件位置：外挂输入 → 输入文件；被覆盖的字段 → 清单里的 set；其余 → 遭遇文件。 */
export function mapToSource(p: CombatProject, mat: Materialized, backendPath: string | undefined): Diag['source'] | undefined {
  if (backendPath === undefined || backendPath === null) return undefined;
  let ptr: string;
  try {
    ptr = corePathToPointer(String(backendPath));
  } catch {
    return undefined;
  }
  const inp = /^\/inputs\/(\d+)(.*)$/.exec(ptr);
  if (inp) {
    const k = Number(inp[1]);
    const r = mat.inputRanges.find((x) => k >= x.from && k < x.to);
    if (r) {
      const local = `/${k - r.from}${inp[2]}`;
      const loc = locate(p.loadJson(r.file).positions!, local);
      return { file: r.file, pointer: loc.pointer, line: loc.pos?.line, column: loc.pos?.column, via: 'inputs' };
    }
  }
  const s = mat.sets.find((x) => ptr === x.pointer || ptr.startsWith(x.pointer + '/'));
  if (s) {
    const loc = locate(p.loadJson(COMBAT_MANIFEST).positions!, s.manifestPointer);
    return { file: COMBAT_MANIFEST, pointer: s.manifestPointer, line: loc.pos?.line, column: loc.pos?.column, via: `variant set ${s.path}` };
  }
  const loc = locate(p.loadJson(p.manifest.encounter).positions!, ptr);
  return { file: p.manifest.encounter, pointer: loc.pointer, line: loc.pos?.line, column: loc.pos?.column, via: loc.missing ? 'nearest' : 'encounter' };
}

/** core 诊断 → 统一形状并映射源位置。 */
export function coreDiag(p: CombatProject, mat: Materialized, e: any, stage: string): Diag {
  return {
    code: String(e.code ?? 'backend_error'),
    severity: e.severity === 'warning' ? 'warning' : e.severity === 'info' ? 'info' : 'error',
    stage,
    message: String(e.message ?? ''),
    hint: e.hint ?? undefined,
    path: e.path,
    source: mapToSource(p, mat, e.path),
    tick: e.tick ?? null,
    actor: e.actor ?? null,
  };
}

export function readJsonSafe(file: string): any {
  try {
    return readJson(file);
  } catch {
    return undefined;
  }
}
