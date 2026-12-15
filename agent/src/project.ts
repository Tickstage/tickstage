/**
 * 作品项目：清单 studio.project.json + 数据文件（默认）或可信 TS 脚本。
 * 负责：加载与校验清单、把「内容 + 变体 + 机位」合成 v1 场景、维护合成后 pointer → 源文件字段的映射。
 */
import { existsSync, readFileSync, readdirSync } from 'node:fs';
import path from 'node:path';
import Ajv from 'ajv';
import type { ErrorObject } from 'ajv';
import { JsonSyntaxError, joinPointer, locate, parseWithPositions, splitPointer } from './jsonpos.ts';
import type { Pos } from './jsonpos.ts';
import { EXIT, ToolError, isDir, isFile, isInside, realish, rel, sha256 } from './util.ts';

export const MANIFEST = 'studio.project.json';
export const STATE_DIR = '.studio-agent';
export const OUT_DIR = 'out';
export const EXPORT_TARGET = 'minecraft-java-1.21.11+paper';

const NAME = '^[a-z0-9][a-z0-9-]{0,31}$';
const REL_PATH = '^(?![/\\\\])(?!.*(^|[/\\\\])\\.\\.([/\\\\]|$)).+$';

/** 清单的 JSON Schema（schema 工具原样返回给调用方）。 */
export const PROJECT_SCHEMA = {
  $id: 'studio-agent-project.v1',
  type: 'object',
  additionalProperties: false,
  required: ['format', 'formatVersion', 'id', 'title', 'source', 'variants', 'shots', 'outputs'],
  properties: {
    format: { const: 'studio-agent-project' },
    formatVersion: { const: 1 },
    id: { type: 'string', pattern: '^[a-z][a-z0-9-]{0,47}$', description: '项目 id，场景 id = <id>.<variant>' },
    title: { type: 'string', minLength: 1 },
    note: { type: 'string' },
    source: {
      description: '内容来源。data（默认、安全）：JSON 数据文件；ts：可信脚本，仅在宿主显式授信的目录内运行',
      oneOf: [
        {
          type: 'object', additionalProperties: false, required: ['kind', 'base'],
          properties: {
            kind: { const: 'data' },
            base: { type: 'string', pattern: REL_PATH, description: '基础场景片段：seed、durationTicks、environment，可含 blocks/emitters/displays' },
            include: { type: 'array', items: { type: 'string', pattern: REL_PATH }, description: '追加的片段文件，每个只能含 blocks/emitters/displays/x-layers 数组' },
          },
        },
        {
          type: 'object', additionalProperties: false, required: ['kind', 'script'],
          properties: {
            kind: { const: 'ts' },
            script: { type: 'string', pattern: REL_PATH, description: 'defineEffect 脚本（项目内）' },
            deps: { type: 'array', items: { type: 'string', pattern: REL_PATH }, description: '脚本额外导入的项目内文件/目录，进入缓存键' },
          },
        },
      ],
    },
    variants: {
      type: 'object', minProperties: 1,
      propertyNames: { pattern: NAME },
      additionalProperties: {
        type: 'object', additionalProperties: false,
        properties: {
          note: { type: 'string' },
          seed: { type: 'integer', minimum: 0 },
          durationTicks: { type: 'integer', minimum: 1 },
          include: { type: 'array', items: { type: 'string', pattern: REL_PATH }, description: '仅本变体追加的片段文件（data）' },
          set: { type: 'object', description: '合成后场景上的字段覆盖：{"/emitters/@spark/count": 12}，段 @id 按元素 id 匹配' },
          remove: { type: 'array', items: { type: 'string' }, description: '删除的 pointer（同样支持 @id）' },
          params: { type: 'object', description: 'ts：传给 SDK 的参数' },
          sdkVariant: { type: 'string', description: 'ts：SDK 变体名' },
        },
      },
    },
    shots: {
      type: 'object', minProperties: 1,
      propertyNames: { pattern: NAME },
      description: '机位：相机 JSON 文件路径、{"camera":{…}} 内联，或 "source"（使用内容里自带的 camera）',
      additionalProperties: {
        oneOf: [
          { type: 'string', pattern: REL_PATH },
          { type: 'object', additionalProperties: false, required: ['camera'], properties: { camera: { type: 'object' }, note: { type: 'string' } } },
        ],
      },
    },
    outputs: {
      type: 'object', minProperties: 1,
      propertyNames: { pattern: NAME },
      additionalProperties: {
        type: 'object', additionalProperties: false,
        properties: {
          size: { type: 'string', pattern: '^[0-9]+x[0-9]+$' },
          fps: { type: 'integer', minimum: 1, maximum: 240 },
          msaa: { enum: [1, 4] },
          codec: { enum: ['libx264', 'videotoolbox', 'mpeg4', 'auto'] },
          bitrate: { type: 'integer', minimum: 100 },
          particles: { type: 'boolean' },
          particleBlend: { enum: ['alpha', 'additive'] },
          cover: { type: ['string', 'number'] },
          stripCount: { type: 'integer', minimum: 1, maximum: 24 },
        },
      },
    },
    defaults: {
      type: 'object', additionalProperties: false,
      properties: { variant: { type: 'string' }, shot: { type: 'string' }, output: { type: 'string' } },
    },
    export: {
      type: 'object', additionalProperties: false, required: ['target', 'namespace'],
      properties: {
        target: { const: EXPORT_TARGET },
        namespace: { type: 'string', pattern: '^[a-z][a-z0-9_]{0,31}$' },
        accept: {
          type: 'array',
          items: {
            type: 'object', additionalProperties: false, required: ['feature', 'action', 'reason'],
            properties: {
              feature: { type: 'string', pattern: '^[a-z_]+\\.[a-z_]+$', description: '打包器能力名（export 返回的 blocked[].feature），或 layer.<kind>（x-layers 分层，只能 omit）' },
              action: { enum: ['approximate', 'omit'] },
              reason: { type: 'string', minLength: 1, pattern: '^[^<]', description: '为什么可以接受这个降级（必须是真实理由，不能是占位符）' },
            },
          },
        },
      },
    },
  },
} as const;

const ajv = new Ajv({ allErrors: true, strict: false });
const validateManifest = ajv.compile(PROJECT_SCHEMA);

export interface Manifest {
  format: string;
  formatVersion: number;
  id: string;
  title: string;
  note?: string;
  source: { kind: 'data'; base: string; include?: string[] } | { kind: 'ts'; script: string; deps?: string[] };
  variants: Record<string, Variant>;
  shots: Record<string, string | { camera: Record<string, unknown> }>;
  outputs: Record<string, Output>;
  defaults?: { variant?: string; shot?: string; output?: string };
  export?: { target: string; namespace: string; accept?: { feature: string; action: string; reason: string }[] };
}

export interface Variant {
  note?: string;
  seed?: number;
  durationTicks?: number;
  include?: string[];
  set?: Record<string, unknown>;
  remove?: string[];
  params?: Record<string, unknown>;
  sdkVariant?: string;
}

export interface Output {
  size?: string;
  fps?: number;
  msaa?: number;
  codec?: string;
  bitrate?: number;
  particles?: boolean;
  particleBlend?: string;
  cover?: string | number;
  stripCount?: number;
}

/** 一条诊断（尚未富化）。 */
export interface Issue {
  code: string;
  message: string;
  severity?: 'error' | 'warning' | 'info';
  file?: string;
  pointer?: string;
  line?: number;
  column?: number;
  hint?: string;
  [k: string]: unknown;
}

export interface LoadedFile {
  rel: string;
  abs: string;
  text: string;
  sha256: string;
  value?: unknown;
  positions?: Map<string, Pos>;
  syntax?: Issue;
}

export interface Workspace {
  /** 允许创建/读写项目的根目录（realpath）。 */
  roots: string[];
  /** 宿主显式授信、允许运行 TS 的目录（realpath）。工具调用无法修改。 */
  trustedScriptRoots: string[];
}

export class Project {
  root: string;
  ws: Workspace;
  manifest!: Manifest;
  files = new Map<string, LoadedFile>();

  constructor(root: string, ws: Workspace) {
    this.root = root;
    this.ws = ws;
  }

  /** 只做路径与工作区检查、不校验清单：供文件读写工具使用（清单写坏了也要能修）。 */
  static openRaw(dir: string, ws: Workspace): Project {
    const root = realish(dir);
    if (!ws.roots.some((r) => isInside(root, r))) {
      throw new ToolError('outside_workspace', `项目目录 ${dir} 不在允许的工作区内（${ws.roots.join(', ')}）`, EXIT.USAGE, { hint: '启动 CLI/MCP 时用 --root 指定工作区' });
    }
    if (!isFile(path.join(root, MANIFEST))) {
      throw new ToolError('not_a_project', `${dir} 下没有 ${MANIFEST}`, EXIT.USAGE, { hint: '先用 create_project 创建，或传入正确的 project 目录' });
    }
    return new Project(root, ws);
  }

  static open(dir: string, ws: Workspace): Project {
    const root = realish(dir);
    if (!ws.roots.some((r) => isInside(root, r))) {
      throw new ToolError('outside_workspace', `项目目录 ${dir} 不在允许的工作区内（${ws.roots.join(', ')}）`, EXIT.USAGE, { hint: '启动 CLI/MCP 时用 --root 指定工作区' });
    }
    if (!isFile(path.join(root, MANIFEST))) {
      throw new ToolError('not_a_project', `${dir} 下没有 ${MANIFEST}`, EXIT.USAGE, { hint: '先用 create_project 创建，或传入正确的 project 目录' });
    }
    const p = new Project(root, ws);
    p.loadManifest();
    return p;
  }

  get trusted(): boolean {
    return this.ws.trustedScriptRoots.some((r) => isInside(this.root, r));
  }

  /** 解析项目内相对路径；越界（.. 或符号链接逃逸）即报错。 */
  resolve(relPath: string, forWrite = false): string {
    if (path.isAbsolute(relPath)) throw new ToolError('path_outside_project', `必须是项目内相对路径：${relPath}`);
    const abs = path.resolve(this.root, relPath);
    const real = realish(abs);
    if (!isInside(real, this.root)) throw new ToolError('path_outside_project', `路径越出项目目录：${relPath}`);
    if (forWrite) {
      const r = rel(this.root, real);
      if (r === '' || r.split('/')[0] === OUT_DIR || r.split('/')[0] === STATE_DIR) {
        throw new ToolError('path_reserved', `${relPath} 是工具产物目录，源文件写不进去（产物不改源文件、源文件也不混入产物）`);
      }
    }
    return real;
  }

  load(relPath: string): LoadedFile {
    const key = relPath.split(path.sep).join('/');
    const hit = this.files.get(key);
    if (hit) return hit;
    const abs = this.resolve(key);
    if (!isFile(abs)) {
      throw new ToolError('file_missing', `找不到项目文件 ${key}`, EXIT.INVALID, { file: key });
    }
    const text = readFileSync(abs, 'utf8');
    const f: LoadedFile = { rel: key, abs, text, sha256: sha256(text) };
    if (/\.json$/i.test(key)) {
      try {
        const p = parseWithPositions(text);
        f.value = p.value;
        f.positions = p.positions;
      } catch (e) {
        if (e instanceof JsonSyntaxError) {
          f.syntax = { code: 'json_syntax', severity: 'error', message: e.message, file: key, line: e.line, column: e.column, hint: '修正 JSON 语法（注意多余的逗号、缺少引号或括号）' };
        } else throw e;
      }
    }
    this.files.set(key, f);
    return f;
  }

  /** 源文件位置：pointer → 行列（不存在时回退到最近祖先）。 */
  where(file: string, pointer: string): Issue {
    const out: Issue = { code: '', message: '', file, pointer };
    try {
      const f = this.load(file);
      if (f.positions) {
        const l = locate(f.positions, pointer);
        if (l.pos) {
          out.line = l.pos.line;
          out.column = l.pos.column;
        }
        if (l.missing) out.nearestPointer = l.pointer;
      }
    } catch {
      /* 文件读不到时只给 pointer */
    }
    delete (out as Partial<Issue>).code;
    delete (out as Partial<Issue>).message;
    return out;
  }

  private loadManifest(): void {
    const f = this.load(MANIFEST);
    if (f.syntax) throw new ToolError('manifest_invalid', `${MANIFEST} 不是合法 JSON`, EXIT.INVALID, { errors: [f.syntax] });
    if (!validateManifest(f.value)) {
      const errors = (validateManifest.errors ?? []).map((e) => this.ajvIssue(e));
      throw new ToolError('manifest_invalid', `${MANIFEST} 不符合项目 schema（schema 工具 topic=project 可查看）`, EXIT.INVALID, { errors });
    }
    this.manifest = f.value as Manifest;
    const m = this.manifest;
    const errs: Issue[] = [];
    const d = m.defaults ?? {};
    for (const [k, table] of [['variant', m.variants], ['shot', m.shots], ['output', m.outputs]] as const) {
      const v = d[k];
      if (v && !(v in table)) errs.push({ code: 'unknown_reference', severity: 'error', message: `defaults.${k} = "${v}" 不存在，可选：${Object.keys(table).join(', ')}`, ...this.where(MANIFEST, `/defaults/${k}`) });
    }
    for (const [name, o] of Object.entries(m.outputs)) {
      if (o.size) {
        const [w, h] = o.size.split('x').map(Number);
        if (w % 2 || h % 2 || w < 16 || h < 16 || w > 7680 || h > 4320) {
          errs.push({ code: 'out_of_range', severity: 'error', message: `outputs.${name}.size 宽高需为 16..7680 × 16..4320 的偶数，得到 ${o.size}`, ...this.where(MANIFEST, `/outputs/${name}/size`) });
        }
      }
    }
    if (m.source.kind === 'ts') {
      for (const [name, v] of Object.entries(m.variants)) {
        if (v.include?.length) errs.push({ code: 'invalid_value', severity: 'error', message: `ts 项目的变体不能用 include（片段只用于 data 项目）`, ...this.where(MANIFEST, `/variants/${name}/include`) });
      }
    } else {
      for (const [name, v] of Object.entries(m.variants)) {
        for (const k of ['params', 'sdkVariant'] as const) {
          if (v[k] !== undefined) errs.push({ code: 'invalid_value', severity: 'error', message: `data 项目的变体不支持 ${k}（用 set/include/seed）`, ...this.where(MANIFEST, `/variants/${name}/${k}`) });
        }
      }
    }
    if (errs.length) throw new ToolError('manifest_invalid', `${MANIFEST} 有 ${errs.length} 处问题`, EXIT.INVALID, { errors: errs });
  }

  private ajvIssue(e: ErrorObject): Issue {
    const ptr = e.instancePath;
    let msg = `${ptr || '/'} ${e.message ?? ''}`;
    let hint: string | undefined;
    if (e.keyword === 'additionalProperties') {
      const extra = (e.params as { additionalProperty: string }).additionalProperty;
      msg = `${ptr || '/'} 不认识的字段 "${extra}"`;
      const allowed = Object.keys(subSchemaProps(ptr));
      hint = allowed.length ? `可用字段：${allowed.join(', ')}` : undefined;
      return { code: 'unknown_field', severity: 'error', message: msg, hint, ...this.where(MANIFEST, `${ptr}/${extra}`) };
    }
    if (e.keyword === 'required') msg = `${ptr || '/'} 缺少必填字段 "${(e.params as { missingProperty: string }).missingProperty}"`;
    if (e.keyword === 'enum' || e.keyword === 'const') msg += `：${JSON.stringify((e.params as any).allowedValues ?? (e.params as any).allowedValue)}`;
    return { code: e.keyword === 'required' ? 'missing_field' : 'invalid_value', severity: 'error', message: msg, hint, ...this.where(MANIFEST, ptr) };
  }

  pick(kind: 'variant' | 'shot' | 'output', requested?: string[] | string): string[] {
    const table = kind === 'variant' ? this.manifest.variants : kind === 'shot' ? this.manifest.shots : this.manifest.outputs;
    const names = Object.keys(table);
    let req = requested === undefined ? undefined : Array.isArray(requested) ? requested : [requested];
    if (!req || req.length === 0) {
      const d = this.manifest.defaults?.[kind];
      req = [d ?? names[0]];
    }
    if (req.length === 1 && req[0] === '*') return names;
    for (const r of req) {
      if (!(r in table)) throw new ToolError('unknown_reference', `${kind} "${r}" 不存在，可选：${names.join(', ')}`, EXIT.USAGE);
    }
    return req;
  }

  stateDir(...p: string[]): string {
    return path.join(this.root, STATE_DIR, ...p);
  }

  outDir(...p: string[]): string {
    return path.join(this.root, OUT_DIR, ...p);
  }

  /** 项目内源文件清单（不含产物目录），用于 status / 只读浏览。 */
  sourceFiles(): string[] {
    const out: string[] = [];
    const walk = (d: string) => {
      for (const e of readdirSync(d, { withFileTypes: true })) {
        if (e.name.startsWith('.') || e.name === OUT_DIR || e.name === 'node_modules') continue;
        const p = path.join(d, e.name);
        if (e.isDirectory()) walk(p);
        else if (e.isFile()) out.push(rel(this.root, p));
      }
    };
    walk(this.root);
    return out.sort();
  }
}

function subSchemaProps(ptr: string): Record<string, unknown> {
  const segs = ptr ? splitPointer(ptr) : [];
  let s: any = PROJECT_SCHEMA;
  for (const seg of segs) {
    if (s?.properties?.[seg]) s = s.properties[seg];
    else if (s?.additionalProperties && typeof s.additionalProperties === 'object') s = s.additionalProperties;
    else return {};
    if (s.oneOf) s = s.oneOf.find((o: any) => o.type === 'object') ?? s;
  }
  if (s?.oneOf) s = s.oneOf[0];
  return s?.properties ?? {};
}

// ---------------- 合成 ----------------

/** 合成后场景 pointer → 源文件位置。按最长前缀匹配。 */
export interface SourceRef { scene: string; file: string; pointer: string; via: string }

export class SourceMap {
  entries: SourceRef[] = [];
  add(scene: string, file: string, pointer: string, via: string): void {
    this.entries.push({ scene, file, pointer, via });
  }
  /** 合成场景中的 pointer 映射到源文件 pointer。 */
  map(scenePtr: string): SourceRef | undefined {
    let best: SourceRef | undefined;
    for (const e of this.entries) {
      if (scenePtr === e.scene || scenePtr.startsWith(e.scene + '/') || e.scene === '') {
        if (!best || e.scene.length >= best.scene.length) best = e;
      }
    }
    if (!best) return undefined;
    return { ...best, pointer: best.pointer + scenePtr.slice(best.scene.length) };
  }
  toJSON(): SourceRef[] {
    return this.entries;
  }
  static from(entries: SourceRef[]): SourceMap {
    const m = new SourceMap();
    m.entries = entries;
    return m;
  }
}

const ARRAY_KEYS = ['blocks', 'emitters', 'displays', 'x-layers'] as const;
const BASE_KEYS = ['version', 'seed', 'durationTicks', 'environment', 'camera', 'meta', ...ARRAY_KEYS];

export interface Content {
  /** 不含 camera 的场景内容。 */
  scene: Record<string, any>;
  /** 内容自带的 camera（data 的 base.camera 或 ts 脚本生成的 camera）。 */
  camera?: Record<string, unknown>;
  map: SourceMap;
  issues: Issue[];
  inputs: { file: string; sha256: string }[];
}

/** 解析带 @id 段的 pointer 到实际数组下标。 */
export function resolveIdPointer(scene: unknown, ptr: string): string | { error: string } {
  const segs = splitPointer(ptr);
  const out: (string | number)[] = [];
  let cur: any = scene;
  for (const seg of segs) {
    if (seg.startsWith('@') && Array.isArray(cur)) {
      const id = seg.slice(1);
      const idx = cur.findIndex((x: any) => x && x.id === id);
      if (idx < 0) {
        const ids = cur.map((x: any) => x?.id).filter(Boolean);
        return { error: `找不到 id 为 "${id}" 的元素（已有：${ids.slice(0, 12).join(', ') || '无'}）` };
      }
      out.push(idx);
      cur = cur[idx];
    } else {
      out.push(seg);
      cur = cur?.[seg];
    }
  }
  return joinPointer(out);
}

function setAt(root: any, ptr: string, value: unknown): string | undefined {
  const segs = splitPointer(ptr);
  if (!segs.length) return '不能覆盖整个场景';
  let cur = root;
  for (const s of segs.slice(0, -1)) {
    if (cur == null || typeof cur !== 'object' || !(s in cur)) return `路径 ${ptr} 的中间节点 ${s} 不存在`;
    cur = cur[s];
  }
  const last = segs[segs.length - 1];
  if (Array.isArray(cur)) {
    if (last === '-') cur.push(value);
    else if (/^\d+$/.test(last) && Number(last) < cur.length) cur[Number(last)] = value;
    else return `数组下标 ${last} 越界`;
  } else if (cur && typeof cur === 'object') cur[last] = value;
  else return `路径 ${ptr} 的父节点不是对象`;
  return undefined;
}

function removeAt(root: any, ptr: string): string | undefined {
  const segs = splitPointer(ptr);
  let cur = root;
  for (const s of segs.slice(0, -1)) {
    if (cur == null || typeof cur !== 'object') return `路径 ${ptr} 不存在`;
    cur = cur[s];
  }
  const last = segs[segs.length - 1];
  if (Array.isArray(cur) && /^\d+$/.test(last) && Number(last) < cur.length) cur.splice(Number(last), 1);
  else if (cur && typeof cur === 'object' && last in cur) delete cur[last];
  else return `路径 ${ptr} 不存在`;
  return undefined;
}

/**
 * data 项目：base + include（项目级 + 变体级）→ 应用 seed/durationTicks/remove/set。
 * x-layers 里指向项目内文件的相对路径会改写为相对合成场景目录（.studio-agent/scenes）。
 */
export function compileData(p: Project, variantName: string): Content {
  const m = p.manifest;
  if (m.source.kind !== 'data') throw new Error('not data');
  const v = m.variants[variantName];
  const map = new SourceMap();
  const issues: Issue[] = [];
  const inputs: { file: string; sha256: string }[] = [];
  const scene: Record<string, any> = { version: 1, id: `${m.id}.${variantName}` };
  let camera: Record<string, unknown> | undefined;
  for (const k of ARRAY_KEYS) scene[k] = [];

  const sceneDir = p.stateDir('scenes');
  const loadFragment = (file: string, via: string, isBase: boolean, viaPtr: string) => {
    let f: LoadedFile;
    try {
      f = p.load(file);
    } catch (e) {
      if (e instanceof ToolError) {
        issues.push({ code: 'file_missing', severity: 'error', message: e.message, hint: '创建该文件或从 include 中去掉', ...p.where(MANIFEST, viaPtr) });
        return;
      }
      throw e;
    }
    inputs.push({ file: f.rel, sha256: f.sha256 });
    if (f.syntax) {
      issues.push(f.syntax);
      return;
    }
    const val = structuredClone(f.value);
    if (!val || typeof val !== 'object' || Array.isArray(val)) {
      issues.push({ code: 'wrong_type', severity: 'error', message: `${file} 顶层应为对象`, file, pointer: '', line: 1, column: 1 });
      return;
    }
    const obj = val as Record<string, unknown>;
    const allowed: readonly string[] = isBase ? BASE_KEYS : ARRAY_KEYS;
    for (const [k, x] of Object.entries(obj)) {
      if (k === 'id' && isBase) {
        issues.push({ code: 'ignored_field', severity: 'warning', message: `场景 id 由项目决定（${m.id}.<variant>），${file} 中的 id 被忽略`, ...p.where(file, '/id') });
        continue;
      }
      if (k.startsWith('$') || k === 'note') continue;
      if (!allowed.includes(k)) {
        if (isBase && !k.startsWith('x-')) {
          // 未知顶层字段原样交给后端，由 core 报 unknown_field/unrendered_field
          scene[k] = x;
          map.add(`/${k}`, file, `/${k}`, via);
          continue;
        }
        if (isBase) {
          scene[k] = x;
          map.add(`/${k}`, file, `/${k}`, via);
          continue;
        }
        issues.push({ code: 'fragment_unknown_key', severity: 'error', message: `片段文件只能含 ${ARRAY_KEYS.join('/')}，不认识 "${k}"`, hint: 'seed/durationTicks/environment 写在 base 文件；相机写在 shots', ...p.where(file, `/${k}`) });
        continue;
      }
      if ((ARRAY_KEYS as readonly string[]).includes(k)) {
        if (!Array.isArray(x)) {
          issues.push({ code: 'wrong_type', severity: 'error', message: `${k} 应为数组`, ...p.where(file, `/${k}`) });
          continue;
        }
        x.forEach((el, j) => {
          const idx = scene[k].length;
          scene[k].push(k === 'x-layers' ? rewriteLayerRefs(p, el, path.dirname(f.abs), sceneDir, file, `/${k}/${j}`, issues) : el);
          map.add(`/${k}/${idx}`, file, `/${k}/${j}`, via);
        });
      } else if (k === 'camera') {
        camera = x as Record<string, unknown>;
        map.add('/camera', file, '/camera', via);
      } else {
        scene[k] = x;
        map.add(`/${k}`, file, `/${k}`, via);
      }
    }
  };

  loadFragment(m.source.base, 'base', true, '/source/base');
  (m.source.include ?? []).forEach((f, i) => loadFragment(f, 'include', false, `/source/include/${i}`));
  (v.include ?? []).forEach((f, i) => loadFragment(f, `variant:${variantName}`, false, `/variants/${variantName}/include/${i}`));
  map.add('', m.source.base, '', 'base');
  for (const k of ARRAY_KEYS) if (!scene[k].length && k !== 'blocks' && k !== 'emitters') delete scene[k];

  applyVariantOps(p, scene, map, variantName, issues);
  return { scene, camera, map, issues, inputs };
}

export function applyVariantOps(p: Project, scene: Record<string, any>, map: SourceMap, variantName: string, issues: Issue[]): void {
  const v = p.manifest.variants[variantName];
  const vp = `/variants/${variantName}`;
  if (v.seed !== undefined) {
    scene.seed = v.seed;
    map.add('/seed', MANIFEST, `${vp}/seed`, `variant:${variantName}`);
  }
  if (v.durationTicks !== undefined) {
    scene.durationTicks = v.durationTicks;
    map.add('/durationTicks', MANIFEST, `${vp}/durationTicks`, `variant:${variantName}`);
  }
  (v.remove ?? []).forEach((ptr, i) => {
    const r = safeResolve(scene, ptr);
    const err = typeof r === 'string' ? removeAt(scene, r) : r.error;
    if (err) issues.push({ code: 'patch_failed', severity: 'error', message: `remove ${ptr}：${err}`, ...p.where(MANIFEST, `${vp}/remove/${i}`) });
  });
  for (const [ptr, value] of Object.entries(v.set ?? {})) {
    const at = `${vp}/set/${ptr.replace(/~/g, '~0').replace(/\//g, '~1')}`;
    const r = safeResolve(scene, ptr);
    if (typeof r !== 'string') {
      issues.push({ code: 'patch_failed', severity: 'error', message: `set ${ptr}：${r.error}`, hint: 'pointer 形如 /emitters/@<id>/count 或 /environment/sky', ...p.where(MANIFEST, at) });
      continue;
    }
    const err = setAt(scene, r, value);
    if (err) issues.push({ code: 'patch_failed', severity: 'error', message: `set ${ptr}：${err}`, ...p.where(MANIFEST, at) });
    else map.add(r, MANIFEST, at, `variant:${variantName}`);
  }
}

function safeResolve(scene: unknown, ptr: string): string | { error: string } {
  try {
    return resolveIdPointer(scene, ptr);
  } catch (e) {
    return { error: (e as Error).message };
  }
}

function rewriteLayerRefs(p: Project, layer: unknown, srcDir: string, sceneDir: string, file: string, ptr: string, issues: Issue[]): unknown {
  const walk = (x: unknown, at: string): unknown => {
    if (typeof x === 'string') {
      if (!/[./\\]/.test(x) || x.includes('://') || path.isAbsolute(x)) return x;
      const abs = path.resolve(srcDir, x);
      if (!existsSync(abs)) return x;
      const real = realish(abs);
      if (!isInside(real, p.root)) {
        issues.push({ code: 'layer_ref_outside_project', severity: 'error', message: `x-layers 引用了项目外的文件 ${x}`, hint: '把资源复制进项目目录', ...p.where(file, at) });
        return x;
      }
      return rel(sceneDir, real);
    }
    if (Array.isArray(x)) return x.map((y, i) => walk(y, `${at}/${i}`));
    if (x && typeof x === 'object') {
      const o: Record<string, unknown> = {};
      for (const [k, y] of Object.entries(x)) o[k] = k === 'kind' || k === 'id' ? y : walk(y, `${at}/${k}`);
      return o;
    }
    return x;
  };
  return walk(layer, ptr);
}

/** 机位：返回 camera 对象与其源位置。 */
export function shotCamera(p: Project, shot: string, content: Content): { camera?: Record<string, unknown>; ref?: { file: string; pointer: string }; issues: Issue[]; input?: { file: string; sha256: string } } {
  const s = p.manifest.shots[shot];
  if (typeof s === 'object') return { camera: s.camera, ref: { file: MANIFEST, pointer: `/shots/${shot}/camera` }, issues: [] };
  if (s === 'source') {
    if (!content.camera) return { issues: [{ code: 'missing_field', severity: 'error', message: `机位 ${shot} = "source"，但内容里没有 camera`, hint: '在 base 文件写 camera，或把机位改为相机文件', ...p.where(MANIFEST, `/shots/${shot}`) }] };
    return { camera: content.camera, ref: undefined, issues: [] };
  }
  let f: LoadedFile;
  try {
    f = p.load(s);
  } catch (e) {
    return { issues: [{ code: 'file_missing', severity: 'error', message: (e as Error).message, hint: '创建相机文件或修改 shots', ...p.where(MANIFEST, `/shots/${shot}`) }] };
  }
  if (f.syntax) return { issues: [f.syntax], input: { file: f.rel, sha256: f.sha256 } };
  return { camera: f.value as Record<string, unknown>, ref: { file: f.rel, pointer: '' }, issues: [], input: { file: f.rel, sha256: f.sha256 } };
}

/** 固定键序输出场景，保证同内容同字节。 */
export function serializeScene(content: Record<string, any>, camera: unknown): string {
  const order = ['version', 'id', 'seed', 'durationTicks', 'meta', 'camera', 'environment', 'blocks', 'emitters', 'displays', 'x-layers'];
  const out: Record<string, unknown> = {};
  const all = { ...content, camera };
  for (const k of order) if (all[k] !== undefined) out[k] = all[k];
  for (const k of Object.keys(all)) if (!(k in out) && all[k] !== undefined) out[k] = all[k];
  return JSON.stringify(out, null, 2) + '\n';
}

export function isProjectDir(dir: string): boolean {
  return isDir(dir) && isFile(path.join(dir, MANIFEST));
}
