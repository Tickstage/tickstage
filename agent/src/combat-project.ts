/** 战斗工具与编译器共用 tickstage-project 的物化结果。TS 仅负责缓存、源码定位和修订。 */
import { native, toolchain } from './backend.ts';
import { randomUUID } from 'node:crypto';
import { appendFileSync, existsSync, readFileSync, rmSync } from 'node:fs';
import path from 'node:path';
import Ajv from 'ajv';
import { runtimeRefs } from './combat-runtime-config.ts';
import { JsonSyntaxError, joinPointer, locate, parseWithPositions } from './jsonpos.ts';
import type { Pos } from './jsonpos.ts';
import { MANIFEST, PROJECT_SCHEMA, type Workspace } from './project.ts';
import { EXIT, ToolError, ensureDir, nearest, isFile, isInside, readJson, realish, rel, sha256, stableStringify, writeAtomic } from './util.ts';

export const COMBAT_MANIFEST = MANIFEST;
export const COMBAT_STATE = '.studio-agent/encounter';
export const COMBAT_OUT = 'out/encounter';

export const COMBAT_PROJECT_SCHEMA = PROJECT_SCHEMA;

const ajv = new Ajv({ allErrors: true, strict: false });
const validateManifest = ajv.compile(COMBAT_PROJECT_SCHEMA);

export type Policy =
  | { kind: 'builtin'; note?: string }
  | { kind: 'utility'; profiles: Record<string, string>; teams?: Record<string, string>; note?: string }
  | { kind: 'studio-ai'; config?: string; note?: string };

export interface CombatManifest {
  format: string;
  version: number;
  id: string;
  title: string;
  encounter: string;
  encounterId: string;
  encounterPointer: string;
  combat: Record<string, string[]>;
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
  registry = new Map<string, { file: string; pointer: string; value: any }>();
  private hashes?: Record<string, string>;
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

  static open(dir: string, ws: Workspace, encounter?: string): CombatProject {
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
    const doc = m.value as any;
    const preview = doc.preview ?? {};
    for (const [kind, files] of Object.entries<string[]>(doc.combat ?? {})) {
      for (const file of files) {
        const value = p.loadJson(file).value;
        const list = Array.isArray(value) ? value : [value];
        list.forEach((v: any, i) => p.registry.set(`${kind}/${v?.id}`, { file, pointer: Array.isArray(value) ? `/${i}` : '', value: v }));
      }
    }
    const selected = encounter ? p.registry.get('encounters/' + encounter) :
      [...p.registry].find(([key]) => key.startsWith('encounters/'))?.[1];
    if (!selected?.value?.id) throw new ToolError('unknown_encounter', '请指定 combat.encounters 中的遭遇 id', EXIT.USAGE);
    const policies = Object.keys(preview.policies ?? {}).length ? preview.policies : { builtin: { kind: 'builtin' } };
    p.manifest = {
      format: doc.format, version: doc.version, id: doc.id, title: doc.title ?? doc.id,
      combat: doc.combat, encounter: selected.file, encounterId: selected.value.id, encounterPointer: selected.pointer,
      inputs: preview.inputs, policies, variants: preview.encounterVariants, director: preview.director,
      defaults: { seed: selected.value.seed, ...preview.defaults,
        variant: preview.encounterVariants?.[preview.defaults?.variant] ? preview.defaults.variant : 'base' },
    };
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
    const s = new Set<string>([COMBAT_MANIFEST, ...Object.values(m.combat).flat(), ...(m.inputs ?? [])]);
    const doc = this.loadJson(COMBAT_MANIFEST).value as any;
    for (const spec of [...Object.values<any>(doc.models ?? {}), ...Object.values<any>(doc.fx ?? {})]) {
      for (const key of ['bbmodel', 'materialTracks', 'source', 'base', 'script']) if (spec[key]) s.add(spec[key]);
      for (const name of [...(spec.deps ?? []), ...(spec.include ?? [])]) s.add(name);
    }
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
    // 使用工程加载器的全量输入哈希（包括嵌套素材和二进制贴图）。坏稿仍可读写并记录能找到的源文件。
    if (!this.hashes && toolchain().project.available) this.hashes = native('project', ['describe', this.root]).inputHashes;
    if (this.hashes) return { sha256: sha256(stableStringify(this.hashes)), files: this.hashes };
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

  predictionScope() {
    const live = this.registry.get('encounters/' + this.manifest.encounterId)!.value.live;
    const parity = (live?.damageMode ?? 'core') === 'core';
    return { target: 'studio-combat', mode: parity ? 'authoritative_parity' : 'no_parity_guarantee',
      a4ParityGuaranteed: parity, activeApproximations: [], requires: 'same_recorded_inputs_and_core', inGameVerified: false };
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

export function projectDiagnostics(p: CombatProject, errors: any[]): Diag[] {
  return errors.map((d) => {
    const source = { file: d.file, pointer: d.pointer, ...d.source };
    if (source.file) {
      try {
        const loc = locate(p.loadJson(source.file).positions!, source.pointer ?? '');
        source.line = loc.pos?.line;
        source.column = loc.pos?.column;
      } catch (e) {
        if (e instanceof ToolError && e.code === 'json_syntax') return (e.details.diagnostics as Diag[])[0];
      }
    }
    let hint = d.hint;
    if (d.code === 'unknown_field' && source.pointer) {
      const unknown = source.pointer.split('/').at(-1);
      const sibling = source.pointer.slice(0, source.pointer.lastIndexOf('/'));
      const keys = [...p.loadJson(source.file).positions!.keys()].filter((k) => k.slice(0, k.lastIndexOf('/')) === sibling).map((k) => k.split('/').at(-1)!).filter((k) => k !== unknown);
      const match = nearest(unknown, keys);
      if (match) hint = '是否指 ' + match + '？';
    }
    return { severity: 'error', stage: 'project', ...d, hint, source };
  });
}

export function materialize(p: CombatProject, variant: string, applyVariant = true): Materialized {
  const m = p.manifest;
  const selected = p.registry.get('encounters/' + m.encounterId)!;
  const v = applyVariant ? m.variants?.[variant] : undefined;
  const baseInputs = selected.value.inputs?.length ?? 0;
  const sets: Materialized['sets'] = [];
  const inputRanges: Materialized['inputRanges'] = [];
  const tmp = p.stateDir('materialized', randomUUID() + '.tmp');
  const sources = [...new Set([COMBAT_MANIFEST, ...Object.values(m.combat).flat(), ...(m.inputs ?? []), ...(v?.inputs ?? [])])];
  try {
    const result = native('project', ['materialize', p.root, '--encounter', m.encounterId, ...(v ? ['--variant', variant] : []), '--out', tmp]);
    if (!result.ok) return { variant, file: '', sha256: '', encounter: selected.value, sets, inputRanges, baseInputs, sources, diagnostics: projectDiagnostics(p, result.errors) };
    const text = readFileSync(tmp, 'utf8');
    const tree = JSON.parse(text);
    let from = baseInputs;
    for (const file of [...(m.inputs ?? []), ...(v?.inputs ?? [])]) {
      const to = from + (p.loadJson(file).value as any[]).length;
      inputRanges.push({ from, to, file });
      from = to;
    }
    for (const k of Object.keys(v?.set ?? {})) {
      // Resolve selectors for diagnostics only. Never reapply a patch after Rust lowered FX references.
      const segs = splitPath(k.trim().replace(/^\$\./, ''));
      let at = tree;
      const ptr = segs.map((s) => {
        const key = s.startsWith('[') ? indexOf(at, s, k) : s;
        at = at[key];
        return key;
      });
      sets.push({ pointer: joinPointer(ptr), path: k, manifestPointer: joinPointer(['preview', 'encounterVariants', variant, 'set', k]) });
    }
    const sha = sha256(text);
    const file = p.stateDir('materialized', sha.slice(0, 16) + '.encounter.json');
    if (!existsSync(file) || sha256(readFileSync(file)) !== sha) writeAtomic(file, text);
    return { variant, file, sha256: sha, encounter: tree, sets, inputRanges, baseInputs, sources, diagnostics: [] };
  } finally {
    rmSync(tmp, { force: true });
  }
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
  const m = p.manifest;
  let file = m.encounter;
  let pointer = m.encounterPointer + ptr;
  const match = /^\/(abilities|statuses|templates|actors)\/(\d+)(.*)$/.exec(ptr);
  if (match) {
    const [, key, i, tail] = match;
    const raw = p.registry.get('encounters/' + m.encounterId)!.value[key]?.[i];
    const ref = mat.encounter[key]?.[i];
    const table = key === 'abilities' ? 'skills' : key === 'statuses' ? key : 'mobs';
    const def = p.registry.get(table + '/' + (raw?.mobRef ?? ref?.id));
    const field = tail.split('/')[1];
    if (raw?.overrides && Object.hasOwn(raw.overrides, field)) {
      pointer = m.encounterPointer + '/' + key + '/' + i + '/overrides' + tail;
    } else if (def && (!raw || typeof raw === 'string' || (raw.mobRef && !Object.hasOwn(raw, field)))) {
      file = def.file;
      pointer = def.pointer + tail;
    }
  }
  const loc = locate(p.loadJson(file).positions!, pointer);
  return { file, pointer: loc.pointer, line: loc.pos?.line, column: loc.pos?.column, via: loc.missing ? 'nearest' : 'combat' };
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
