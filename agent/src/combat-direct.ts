/**
 * encounter_direct 的导演层：把某一局的同一份 studio.replay 交给 combat/director 的 validate / plan / still / render。
 * - 导演依赖：visuals 里 kind=model|choreography 的 path 相对 visuals 文件解析，静态核对（存在、在项目内、大小写精确、
 *   无隐藏段、非产物目录、贴图内嵌、动画存在）。director 只在画到那一帧时才加载这些文件、失败只记一条 gpu 提示，
 *   still 甚至不输出提示，所以出片前必须先过这一关，不能让缺失资产静默变成没画。
 * - 出片请求：以清单里的镜头文件为底，按参数合成（区间 / 聚焦某 tick / 相机 / 多机位 / 慢放 / 关粒子 / 分辨率），
 *   每个机位一个 take，各自按内容寻址缓存；只读回放，不重算战斗。
 * - 产物：<project>/out/encounter/director/<runId>/<mode>.<take>@<key>/；render 另生成 web 作品目录 work/
 *   （report.json、preview.mp4、cover.png、单行 filmstrip.png、replay.json、director.report.json），可发布到 outDir。
 */
import { copyFileSync, cpSync, existsSync, readFileSync, readdirSync, realpathSync, renameSync, rmdirSync, statSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import { STUDIO_ROOT } from './backend.ts';
import * as cb from './combat-backend.ts';
import { readJsonSafe } from './combat-project.ts';
import type { CombatProject, Diag } from './combat-project.ts';
import type { ReplayIndex } from './combat-replay.ts';
import { readPng, writePng } from './png.ts';
import type { Image } from './png.ts';
import type { ToolEnv, ToolOutput } from './tools.ts';
import { bindingSource, lookSources, replayActors, rigAnimationNames, verifyActors } from './combat-direct-actors.ts';
import { isSoundDirDamaged, probeSound, readSoundResult, renderSound, resolveSound, soundDir, soundKey, SOUND_VERSION } from './combat-direct-sound.ts';
import type { SoundArg, SoundProbe, SoundSpec } from './combat-direct-sound.ts';
import type { ActorCheck, ActorDepInfo } from './combat-direct-actors.ts';
import { EXIT, ToolError, ensureDir, fileSha256, isDir, isFile, isInside, keyOf, nearest, realish, rel, writeJson } from './util.ts';

/** 导演层缓存版本：只进 director 键（run 键用 COMBAT_ADAPTER_VERSION，不动它，战斗缓存不受影响）。 */
export const DIRECT_VERSION = 'direct-1';
/**
 * render 作品说明（work/report.json，有声作品由它派生）的生成规则版本：只进 render 键。
 * work-2：回放来源按 policyKind 逐一说明（此前 studio-ai 局被写成内置策略）；旧 render / 配音缓存因此不再命中。
 */
export const DIRECT_WORK_VERSION = 'work-2';

export const DIRECT_LIMITS = {
  maxTakes: 6,
  maxFramesPerTake: 6000,
  maxWidth: 1920,
  maxHeight: 1080,
  maxFps: 60,
  filmstripMaxCells: 8,
  filmstripCellHeight: 144,
  renderTimeoutMs: 20 * 60 * 1000,
  /** 聚焦某 tick 时的缺省提前量 / 停留（与 director keyMoment 的 28/40 tick 窗口对齐并留余量）。 */
  focusLead: 40,
  focusHold: 48,
};

export const CAMERA_MODES = ['auto', 'overview', 'follow', 'third_person', 'first_person', 'orbit', 'fixed'] as const;
const ACTOR_MODES = new Set(['follow', 'third_person', 'first_person']);
const TICKS_PER_SECOND = 20;

type Mode = 'validate' | 'plan' | 'still' | 'render';

interface CameraArg {
  label?: string;
  mode: string;
  actor?: string;
  distance?: number;
  height?: number;
  side?: number;
  fov?: number;
  orbitSpeed?: number;
  yaw?: number;
  eye?: number[];
  target?: number[];
  stiffness?: number;
  fpIntrusion?: string;
  keyMoments?: boolean;
}

export interface DirectArgs {
  project: string;
  run: string;
  mode?: Mode;
  shot?: string;
  dryRun?: boolean;
  outDir?: string;
  tick?: number;
  focus?: { tick: number; lead?: number; hold?: number };
  range?: { fromTick: number; toTick: number };
  camera?: CameraArg;
  cameras?: CameraArg[];
  slowmo?: { fromTick: number; toTick: number; rate: number }[];
  autoSlowmo?: boolean;
  particles?: boolean;
  hud?: boolean;
  output?: { width?: number; height?: number; fps?: number };
  segments?: { fromTick: number; toTick: number; camera: CameraArg }[];
  keyframes?: number[];
  cover?: number;
  /** render 可选配音（studio-combat-sound，原创合成音色）；缺省无声，行为与旧版一致。 */
  sound?: SoundArg | boolean;
}

export interface RunCtx {
  runId: string;
  dir: string;
  rec: any;
}

// ---------------- 依赖 ----------------

export interface DepFile { path: string; kind: string; sha256: string; bytes: number; refs: string[] }
/** actors：visuals 里 archetype=model 的演员绑定（核对通过的才在列，带 model/sidecar 的项目内路径与哈希）。 */
export interface DepReport { ok: boolean; files: DepFile[]; diagnostics: Diag[]; actors: ActorDepInfo[] }

/** model / choreography：事件级基元的 path；actor-model / actor-sidecar：演员绑定 archetype=model 的 model / sidecar。 */
const ASSET_EXT: Record<string, string> = { model: '.bbmodel', choreography: '.json', 'actor-model': '.bbmodel', 'actor-sidecar': '.json' };
const KIND_LABEL: Record<string, string> = { model: 'model', choreography: 'choreography', 'actor-model': '演员模型', 'actor-sidecar': '演员 sidecar' };
const FILE_LIKE = /\.(bbmodel|png|jpe?g|gif|ogg|wav|mp3|json|obj|gltf|glb)$/i;

function listProjectFiles(root: string): string[] {
  const out: string[] = [];
  const w = (d: string, depth: number) => {
    if (depth > 8) return;
    let es;
    try {
      es = readdirSync(d, { withFileTypes: true });
    } catch {
      return;
    }
    for (const e of es) {
      if (e.name.startsWith('.') || (d === root && e.name === 'out')) continue;
      const p = path.join(d, e.name);
      if (e.isDirectory()) w(p, depth + 1);
      else if (e.isFile()) out.push(rel(root, p));
    }
  };
  w(root, 0);
  return out;
}

/** 按段精确核对大小写（macOS/Windows 文件系统不区分大小写，Linux 区分；错名在别处会变成丢失）。 */
function caseMismatch(root: string, relPath: string): { segment: string; actual: string } | undefined {
  let cur = root;
  for (const seg of relPath.split('/')) {
    let names: string[];
    try {
      names = readdirSync(cur);
    } catch {
      return undefined;
    }
    if (!names.includes(seg)) {
      const actual = names.find((n) => n.toLowerCase() === seg.toLowerCase());
      if (actual) return { segment: seg, actual };
      return undefined;
    }
    cur = path.join(cur, seg);
  }
  return undefined;
}

/**
 * 读取项目导演配置的全部明确依赖：visuals、stage、各镜头文件，以及 visuals 里 kind=model|choreography 的 path。
 * 只认这些 director 真会去读的引用；其他像文件名的字符串给 warning（director 不会加载它们）。
 */
export function directorDeps(p: CombatProject): DepReport {
  const d = p.manifest.director;
  const ds: Diag[] = [];
  if (!d) return { ok: true, files: [], diagnostics: [], actors: [] };
  for (const f of [d.visuals, d.stage, ...Object.values(d.shots)]) {
    try {
      const doc = p.loadJson(f);
      if (f === d.stage) {
        const stage = doc.value as any;
        const i32 = (n: unknown) => typeof n === 'number' && Number.isInteger(n) && n >= -2147483648 && n <= 2147483647;
        const invalid = ['baseY', 'floorDepth'].filter(k => stage?.[k] !== undefined && !i32(stage[k]));
        if (!Array.isArray(stage?.bounds) || stage.bounds.length !== 4 || !stage.bounds.every(i32)) invalid.push('bounds');
        for (const key of invalid) ds.push({ code: 'stage_type', severity: 'error', stage: 'director-deps',
          message: key === 'bounds' ? 'bounds 应为四个 32 位整数' : key + ' 应为 32 位整数', source: { file: f, pointer: '/' + key } });
      }
    } catch (e) {
      if (e instanceof ToolError) ds.push(...((e.details.diagnostics as Diag[]) ?? [{ code: e.code, severity: 'error', stage: 'director-deps', message: e.message, source: { file: f, pointer: '' } }]));
      else throw e;
    }
  }
  let vis;
  try {
    vis = p.loadJson(d.visuals);
  } catch {
    return { ok: false, files: [], diagnostics: ds, actors: [] };
  }
  const visDir = path.dirname(vis.abs);
  const at = (ptr: string) => {
    const pos = vis.positions?.get(ptr);
    return { file: d.visuals, pointer: ptr, line: pos?.line, column: pos?.column };
  };
  const refs: { kind: string; raw: string; ptr: string; animation?: string; binding?: string; rig?: any }[] = [];
  const bindings: { ptr: string; model?: string; sidecar?: string }[] = [];
  const walkV = (v: any, ptr: string, key: string) => {
    if (Array.isArray(v)) v.forEach((x, i) => walkV(x, `${ptr}/${i}`, String(i)));
    else if (v && typeof v === 'object') {
      if (typeof v.path === 'string') refs.push({ kind: typeof v.kind === 'string' ? v.kind : '', raw: v.path, ptr: `${ptr}/path`, animation: typeof v.animation === 'string' ? v.animation : undefined });
      const actorModel = v.archetype === 'model';
      if (actorModel) {
        const b = { ptr, model: typeof v.model === 'string' ? v.model : undefined, sidecar: typeof v.sidecar === 'string' ? v.sidecar : undefined };
        bindings.push(b);
        if (!bindingSource(ptr)) ds.push({ code: 'dep_actor_binding_unused', severity: 'warning', stage: 'director-deps', message: `archetype=model 的绑定不在 actors.byId/byModel/byRole/byTeam/default 下，director 不会用它画任何演员`, source: at(ptr) });
        if (b.model === undefined) ds.push({ code: 'dep_actor_model_missing', severity: 'error', stage: 'director-deps', message: `archetype=model 的绑定缺少 model（.bbmodel 路径，相对 visuals 文件）；director 会改画回退外观`, source: at(ptr) });
        else refs.push({ kind: 'actor-model', raw: b.model, ptr: `${ptr}/model`, binding: ptr, rig: v.rig });
        if (v.sidecar !== undefined && b.sidecar === undefined) ds.push({ code: 'dep_bad_path', severity: 'error', stage: 'director-deps', message: 'sidecar 必须是字符串路径', source: at(`${ptr}/sidecar`) });
        if (b.sidecar !== undefined) refs.push({ kind: 'actor-sidecar', raw: b.sidecar, ptr: `${ptr}/sidecar`, binding: ptr });
        if (v.fallback?.archetype === 'model') ds.push({ code: 'dep_actor_fallback_model', severity: 'error', stage: 'director-deps', message: 'fallback 不能再是 archetype=model（director 回退时不加载模型）；写一个内建原型（humanoid / colossus / sentinel / wisp / totem）', source: at(`${ptr}/fallback/archetype`) });
      }
      for (const [k, x] of Object.entries(v)) if (k !== 'path' && !(actorModel && (k === 'model' || k === 'sidecar' || (k === 'fallback' && v.fallback?.archetype === 'model')))) walkV(x, `${ptr}/${k.replace(/~/g, '~0').replace(/\//g, '~1')}`, k);
    } else if (typeof v === 'string' && FILE_LIKE.test(v) && key !== 'path') {
      ds.push({ code: 'dep_unrecognized_ref', severity: 'warning', stage: 'director-deps', message: `字段 ${key} 的值 "${v}" 像文件名，但 director 只加载 kind=model|choreography 的 path 与 archetype=model 绑定的 model/sidecar；这个值不会被读取`, source: at(ptr) });
    }
  };
  walkV(vis.value, '', '');
  const resolved = new Map<string, { path: string; sha256: string }>();
  const byPath = new Map<string, DepFile>();
  let projectFiles: string[] | undefined;
  for (const r of refs) {
    const src = at(r.ptr);
    const err = (code: string, message: string, extra: Record<string, unknown> = {}) => ds.push({ code, severity: 'error', stage: 'director-deps', message, source: src, ...extra });
    if (!r.binding && r.kind !== 'model' && r.kind !== 'choreography') {
      ds.push({ code: 'dep_unknown_kind', severity: 'warning', stage: 'director-deps', message: `kind="${r.kind}" 的基元带 path，但 director 只为 model / choreography 加载文件`, source: src });
      continue;
    }
    const raw = r.raw;
    const K = KIND_LABEL[r.kind];
    if (!raw || path.isAbsolute(raw) || /^[a-z][a-z0-9+.-]*:/i.test(raw) || raw.includes('\\') || raw.includes('\0')) {
      err('dep_bad_path', `${K} 的 path "${raw}" 必须是相对 visuals 文件的 / 分隔路径（不能是绝对路径、URL 或反斜杠）`);
      continue;
    }
    const abs = path.resolve(visDir, raw);
    const lexRel = path.relative(p.root, abs).split(path.sep).join('/');
    if (lexRel.startsWith('..') || path.isAbsolute(lexRel)) {
      err('dep_outside_project', `${K} 的 path "${raw}" 解析到项目外（${lexRel}）；把资产复制进项目后改为项目内相对路径`);
      continue;
    }
    if (lexRel.split('/').some((s) => s.startsWith('.'))) {
      err('dep_hidden', `${K} 的 path "${raw}" 经过隐藏目录或隐藏文件（${lexRel}）；不允许作为导演依赖`);
      continue;
    }
    if (lexRel.split('/')[0] === 'out') {
      err('dep_reserved', `${K} 的 path "${raw}" 指向工具产物目录 out/；产物会被缓存替换，不能作为源依赖`);
      continue;
    }
    const want = ASSET_EXT[r.kind];
    if (!lexRel.toLowerCase().endsWith(want)) {
      err('dep_bad_kind', `${K} 需要 ${want} 文件，得到 "${raw}"`);
      continue;
    }
    if (!existsSync(abs)) {
      projectFiles ??= listProjectFiles(p.root);
      const sameExt = projectFiles.filter((f) => f.toLowerCase().endsWith(want));
      const base = path.basename(lexRel);
      const sameBase = sameExt.filter((f) => path.basename(f).toLowerCase() === base.toLowerCase());
      const near = sameBase[0] ?? nearest(lexRel, sameExt, 6);
      const original = ['examples/models', 'examples/choreography', 'examples/director/actors'].map((x) => `${x}/${base}`).find((x) => isFile(path.join(STUDIO_ROOT, x)));
      const how = want === '.bbmodel' ? 'encounter_write 可写 .bbmodel（严格 JSON、贴图内嵌 PNG、有大小上限）' : 'encounter_write 写入';
      err('dep_missing', `${K} 文件不存在：${lexRel}（visuals 里写的是 "${raw}"）`, {
        hint: near ? `项目里有 ${near}；改 path 为 "${rel(visDir, path.join(p.root, near))}"` : original ? `仓库原件在仓库根的 ${original}；把它的内容写到项目的 ${lexRel}（${how}；不要用占位文件代替）` : `把真实资产写进项目后再出片（${how}）`,
      });
      continue;
    }
    let real: string;
    try {
      real = realpathSync(abs);
    } catch (e) {
      err('dep_unreadable', `无法解析 ${lexRel}：${(e as Error).message}`);
      continue;
    }
    if (!isInside(real, p.root)) {
      err('dep_outside_project', `${lexRel} 是指向项目外的符号链接（${real}）；复制真实文件进项目`);
      continue;
    }
    const cm = caseMismatch(p.root, lexRel);
    if (cm) {
      err('dep_case_mismatch', `${lexRel} 的大小写与磁盘上不一致："${cm.segment}" 实际是 "${cm.actual}"（本机文件系统不区分大小写才找得到，换到区分大小写的系统会丢失）`, { hint: `把 path 里的 ${cm.segment} 改成 ${cm.actual}` });
      continue;
    }
    if (!isFile(real)) {
      err('dep_not_file', `${lexRel} 不是普通文件`);
      continue;
    }
    let buf: Buffer;
    try {
      buf = readFileSync(real);
    } catch (e) {
      err('dep_unreadable', `无法读取 ${lexRel}：${(e as Error).message}`);
      continue;
    }
    let doc: any;
    try {
      // studio-model 按严格 UTF-8 读取模型（非法字节直接载入失败、改画回退外观），这里同样严格
      doc = JSON.parse(new TextDecoder('utf-8', { fatal: true }).decode(buf));
    } catch (e) {
      err('dep_invalid', `${lexRel} 不是合法的 UTF-8 JSON：${(e as Error).message}`);
      continue;
    }
    if (r.kind === 'model' || r.kind === 'actor-model') {
      const textures = Array.isArray(doc?.textures) ? doc.textures : [];
      for (const [i, t] of textures.entries()) {
        if (!(typeof t?.source === 'string' && t.source.startsWith('data:'))) {
          err('dep_texture_not_embedded', `${lexRel} 的贴图 #${i}「${t?.name ?? '?'}」没有内嵌 PNG；studio-model 不读外部贴图路径${t?.path || t?.relative_path ? `（${t.path || t.relative_path}）` : ''}，这一槽会画成无像素`, { hint: '在 Blockbench 里把贴图嵌入 .bbmodel 后重新保存' });
        }
      }
      if (!Array.isArray(doc?.elements) || !doc.elements.length) err('dep_invalid', `${lexRel} 没有任何 elements，不是可绘制的模型`);
      const anims = (Array.isArray(doc?.animations) ? doc.animations : []).map((a: any) => a?.name).filter(Boolean);
      if (r.animation && !anims.includes(r.animation)) {
        ds.push({ code: 'dep_animation_missing', severity: 'warning', stage: 'director-deps', message: `${lexRel} 没有动画 "${r.animation}"，模型会静止显示`, hint: anims.length ? `可选：${anims.slice(0, 12).join(', ')}` : undefined, source: src });
      }
      if (r.kind === 'actor-model') {
        const missing = rigAnimationNames(r.rig).filter((x) => !anims.includes(x.name));
        for (const x of missing.slice(0, 12)) {
          ds.push({ code: 'dep_actor_anim_missing', severity: 'warning', stage: 'director-deps', message: `${lexRel} 没有动画 "${x.name}"（${x.where}）；该映射不生效，director 按回退链继续`, hint: anims.length ? `可选：${anims.slice(0, 12).join(', ')}` : undefined, source: at(`${r.binding}/${x.where.split('.').join('/')}`) });
        }
      }
    } else if (r.kind === 'actor-sidecar') {
      if (doc?.format !== 'studio-model/material-tracks') err('dep_invalid', `${lexRel} 的 format 是 ${JSON.stringify(doc?.format ?? null)}，不是 studio-model/material-tracks`);
      else if (!doc.animations || typeof doc.animations !== 'object' || Array.isArray(doc.animations)) err('dep_invalid', `${lexRel} 缺少 animations 对象（动画名 → 骨骼 → 材质轨道）`);
    } else if (doc?.format !== 'studio.choreography') {
      err('dep_invalid', `${lexRel} 的 format 是 ${JSON.stringify(doc?.format ?? null)}，不是 studio.choreography`);
    }
    const key = rel(p.root, real);
    const f = byPath.get(key) ?? { path: key, kind: r.kind, sha256: fileSha256(real), bytes: buf.length, refs: [] };
    f.refs.push(r.ptr);
    byPath.set(key, f);
    resolved.set(r.ptr, { path: key, sha256: f.sha256 });
  }
  const actors: ActorDepInfo[] = [];
  for (const b of bindings) {
    const source = bindingSource(b.ptr);
    const model = resolved.get(`${b.ptr}/model`);
    const sidecar = b.sidecar !== undefined ? resolved.get(`${b.ptr}/sidecar`) : undefined;
    if (!source || !model || !b.model || (b.sidecar !== undefined && !sidecar)) continue;
    actors.push({ source, ptr: b.ptr, model, sidecar, modelRaw: b.model, sidecarRaw: b.sidecar });
  }
  const files = [...byPath.values()].sort((a, b) => a.path.localeCompare(b.path));
  return { ok: !ds.some((x) => x.severity === 'error'), files, diagnostics: ds, actors };
}

/** 模型演员核对结果的摘要（哈希截短）。 */
export function actorView(a: ActorCheck) {
  return {
    ok: a.ok, evidence: a.evidence, procedural: a.procedural,
    models: a.actors.map((r) => ({ ...r, sha256: r.sha256.slice(0, 16), sidecarSha256: r.sidecarSha256?.slice(0, 16) ?? null })),
    errors: a.errors.length ? a.errors : undefined,
  };
}

/** 结果里的依赖摘要（不带 refs 全表）。 */
export function depsView(dep: DepReport) {
  return {
    ok: dep.ok,
    files: dep.files.map((f) => ({ path: f.path, kind: f.kind, sha256: f.sha256.slice(0, 16), bytes: f.bytes, refs: f.refs.length })),
    actorBindings: dep.actors.length ? dep.actors.map((a) => ({ binding: a.source, model: a.model.path, sidecar: a.sidecar?.path ?? null })) : undefined,
    diagnostics: dep.diagnostics.slice(0, 30),
    counts: { errors: dep.diagnostics.filter((x) => x.severity === 'error').length, warnings: dep.diagnostics.filter((x) => x.severity === 'warning').length },
  };
}

// ---------------- 请求合成 ----------------

interface Take {
  name: string;
  camera: Record<string, unknown>;
  doc: Record<string, any>;
  key: string;
  id: string;
  dir: string;
  shotFile: string;
  tick?: number;
}

function usage(code: string, message: string, extra: Record<string, unknown> = {}): never {
  throw new ToolError(code, message, EXIT.USAGE, extra);
}

function finite(v: unknown): boolean {
  return typeof v === 'number' && Number.isFinite(v);
}

function slug(s: string): string {
  return s.toLowerCase().replace(/[^a-z0-9_-]+/g, '-').replace(/^-+|-+$/g, '').slice(0, 40) || 'take';
}

function checkCamera(c: CameraArg, actors: string[], where: string): Record<string, unknown> {
  if (!(CAMERA_MODES as readonly string[]).includes(c.mode)) usage('bad_camera', `${where}.mode "${c.mode}" 不认识，可选：${CAMERA_MODES.join(', ')}`);
  if (c.actor !== undefined && !actors.includes(c.actor)) {
    const near = nearest(c.actor, actors);
    usage('unknown_actor', `${where}.actor "${c.actor}" 不在这局回放里${near ? `（是不是 "${near}"？）` : ''}`, { actors: actors.slice(0, 40) });
  }
  if (ACTOR_MODES.has(c.mode) && !c.actor) usage('bad_camera', `${where}: mode=${c.mode} 需要 actor`);
  if (c.mode === 'orbit' && !c.actor && !c.target) usage('bad_camera', `${where}: orbit 需要 actor 或 target`);
  if (c.mode === 'fixed' && (!c.eye || (!c.target && !c.actor))) usage('bad_camera', `${where}: fixed 需要 eye，以及 target 或 actor`);
  for (const k of ['distance', 'height', 'side', 'fov', 'orbitSpeed', 'yaw', 'stiffness'] as const) {
    if (c[k] !== undefined && !finite(c[k])) usage('bad_camera', `${where}.${k} 必须是有限数`);
  }
  if (c.fov !== undefined && (c.fov < 20 || c.fov > 140)) usage('bad_camera', `${where}.fov 应在 20–140`);
  const { label: _l, ...spec } = c;
  return spec;
}

function checkSpan(fromTick: number, toTick: number, max: number, where: string) {
  if (!finite(fromTick) || !finite(toTick) || fromTick < 0 || toTick <= fromTick) usage('bad_range', `${where}: 需要 0 ≤ fromTick < toTick`);
  if (toTick > max) usage('bad_range', `${where}: toTick ${toTick} 超出回放（${max}，含片尾留白）`);
}

/** 以清单镜头文件为底合成每个 take 的出片请求（studio.director.shot v1）。 */
export function composeTakes(p: CombatProject, idx: ReplayIndex, args: DirectArgs, mode: Mode): { shotName: string; base: Record<string, any>; takes: Omit<Take, 'key' | 'id' | 'dir' | 'shotFile'>[] } {
  const d = p.manifest.director!;
  const shotName = args.shot ?? p.manifest.defaults?.shot ?? Object.keys(d.shots)[0];
  if (!d.shots[shotName]) usage('usage', `没有镜头 "${shotName}"，可选：${Object.keys(d.shots).join(', ')}`);
  const base = structuredClone(p.loadJson(d.shots[shotName]).value) as Record<string, any>;
  if (base?.format !== 'studio.director.shot' || base?.version !== 1) {
    throw new ToolError('bad_shot', `${d.shots[shotName]} 不是 studio.director.shot v1`, EXIT.INVALID, { diagnostics: [{ code: 'bad_shot', severity: 'error', stage: 'director', message: 'format 应为 studio.director.shot、version 为 1', source: { file: d.shots[shotName], pointer: '/format' } }] });
  }
  const actors = idx.actors.map((a: any) => String(a.id));
  const dur = idx.durationTicks;
  const maxTick = dur + 48;
  const doc: Record<string, any> = { ...base };
  delete doc.id;
  if (args.output) {
    const o = { ...(doc.output ?? {}), ...args.output };
    if (o.width !== undefined && (o.width < 64 || o.width > DIRECT_LIMITS.maxWidth || o.width % 2)) usage('bad_output', `output.width 需为 64–${DIRECT_LIMITS.maxWidth} 的偶数（H.264 yuv420p）`);
    if (o.height !== undefined && (o.height < 64 || o.height > DIRECT_LIMITS.maxHeight || o.height % 2)) usage('bad_output', `output.height 需为 64–${DIRECT_LIMITS.maxHeight} 的偶数`);
    if (o.fps !== undefined && (o.fps < 1 || o.fps > DIRECT_LIMITS.maxFps)) usage('bad_output', `output.fps 需在 1–${DIRECT_LIMITS.maxFps}`);
    doc.output = o;
  }
  if (args.focus && args.range) usage('usage', 'focus 与 range 二选一');
  const extraKeys: number[] = [...(Array.isArray(doc.keyframes) ? doc.keyframes : [])];
  if (args.focus) {
    const { tick } = args.focus;
    const lead = args.focus.lead ?? DIRECT_LIMITS.focusLead;
    const hold = args.focus.hold ?? DIRECT_LIMITS.focusHold;
    if (!finite(tick) || tick < 0 || tick > dur) usage('bad_range', `focus.tick ${tick} 不在回放 0–${dur} 内`);
    doc.range = { fromTick: Math.max(0, tick - lead), toTick: Math.min(maxTick, tick + hold) };
    extraKeys.push(tick);
    doc.cover = args.cover ?? tick;
  } else if (args.range) {
    checkSpan(args.range.fromTick, args.range.toTick, maxTick, 'range');
    doc.range = { ...args.range };
  }
  if (args.slowmo) {
    args.slowmo.forEach((s, i) => {
      checkSpan(s.fromTick, s.toTick, maxTick, `slowmo[${i}]`);
      if (!finite(s.rate) || s.rate < 0.05 || s.rate > 4) usage('bad_slowmo', `slowmo[${i}].rate 需在 0.05–4（0.25 = 四分之一速）`);
    });
    doc.speed = args.slowmo.map((s) => ({ ...s }));
  }
  if (args.autoSlowmo !== undefined) doc.autoSlowmo = args.autoSlowmo;
  if (args.particles !== undefined) doc.particles = args.particles;
  if (args.hud !== undefined) doc.hud = args.hud;
  if (args.keyframes) {
    for (const t of args.keyframes) if (!finite(t) || t < 0 || t > maxTick) usage('bad_range', `keyframes 里的 ${t} 不在回放内`);
    extraKeys.push(...args.keyframes);
  }
  if (extraKeys.length) doc.keyframes = [...new Set(extraKeys)].sort((a, b) => a - b);
  if (args.cover !== undefined) {
    if (!finite(args.cover) || args.cover < 0 || args.cover > maxTick) usage('bad_range', `cover ${args.cover} 不在回放内`);
    doc.cover = args.cover;
  }
  if (args.segments) {
    doc.segments = args.segments.map((s, i) => {
      checkSpan(s.fromTick, s.toTick, maxTick, `segments[${i}]`);
      return { fromTick: s.fromTick, toTick: s.toTick, camera: checkCamera(s.camera, actors, `segments[${i}].camera`) };
    });
  }
  if (args.camera && args.cameras) usage('usage', 'camera 与 cameras 二选一（cameras 为多机位）');
  const cams: (CameraArg | undefined)[] = args.cameras ?? [args.camera];
  if (cams.length > DIRECT_LIMITS.maxTakes) usage('too_many_takes', `单次最多 ${DIRECT_LIMITS.maxTakes} 个机位`);
  let tick: number | undefined;
  if (mode === 'still') {
    tick = args.tick ?? args.focus?.tick;
    if (tick === undefined) usage('usage', 'mode=still 需要 tick（或 focus.tick）');
    if (!finite(tick) || tick < 0 || tick > maxTick) usage('bad_range', `tick ${tick} 不在回放 0–${maxTick} 内`);
  } else if (args.tick !== undefined) usage('usage', 'tick 只用于 mode=still；render 用 focus / range');
  const used = new Set<string>();
  const takes = cams.map((c, i) => {
    const camera = c ? checkCamera(c, actors, args.cameras ? `cameras[${i}]` : 'camera') : (doc.camera ?? { mode: 'auto' });
    const label = c ? (c.label ?? `${c.mode}${c.actor ? `-${c.actor}` : ''}`) : '';
    let name = slug(label && label !== shotName ? `${shotName}-${label}` : shotName);
    for (let k = 2; used.has(name); k++) name = slug(`${shotName}-${label}-${k}`);
    used.add(name);
    return { name, camera, doc: { ...doc, camera }, tick };
  });
  return { shotName, base, takes };
}

// ---------------- 产物核对 ----------------

interface Artifact { file: string; sha256: string; bytes: number }

function art(dir: string, relFile: string): Artifact {
  const abs = path.join(dir, relFile);
  return { file: relFile, sha256: fileSha256(abs), bytes: statSync(abs).size };
}

function verifyArtifacts(dir: string, arts: Record<string, Artifact | undefined>): boolean {
  for (const a of Object.values(arts)) {
    if (!a) continue;
    const f = path.join(dir, a.file);
    if (!isFile(f) || statSync(f).size !== a.bytes || fileSha256(f) !== a.sha256) return false;
  }
  return true;
}

/** 把 director 报告里的本机绝对路径换成占位符（作品目录要能交给别人看）。 */
function scrub(v: unknown, roots: [string, string][]): unknown {
  if (typeof v === 'string') {
    let s = v;
    for (const [abs, tag] of roots) s = s.split(abs).join(tag);
    return s;
  }
  if (Array.isArray(v)) return v.map((x) => scrub(x, roots));
  if (v && typeof v === 'object') return Object.fromEntries(Object.entries(v).map(([k, x]) => [k, scrub(x, roots)]));
  return v;
}

function downscale(img: Image, h: number): Image {
  const w = Math.max(1, Math.round((img.width * h) / img.height));
  const out = new Uint8Array(w * h * 4);
  const sx = img.width / w;
  const sy = img.height / h;
  for (let y = 0; y < h; y++) {
    const y0 = Math.floor(y * sy);
    const y1 = Math.max(y0 + 1, Math.floor((y + 1) * sy));
    for (let x = 0; x < w; x++) {
      const x0 = Math.floor(x * sx);
      const x1 = Math.max(x0 + 1, Math.floor((x + 1) * sx));
      const acc = [0, 0, 0, 0];
      let n = 0;
      for (let yy = y0; yy < y1 && yy < img.height; yy++) {
        for (let xx = x0; xx < x1 && xx < img.width; xx++) {
          const o = (yy * img.width + xx) * 4;
          acc[0] += img.rgba[o];
          acc[1] += img.rgba[o + 1];
          acc[2] += img.rgba[o + 2];
          acc[3] += img.rgba[o + 3];
          n++;
        }
      }
      const o = (y * w + x) * 4;
      for (let c = 0; c < 4; c++) out[o + c] = Math.round(acc[c] / Math.max(1, n));
    }
  }
  return { width: w, height: h, rgba: out };
}

/** 关键帧选格：请求的 tick 必选，其余按帧号均匀补齐。 */
function pickKeyframes(kfs: any[], max: number): any[] {
  const sorted = [...kfs].sort((a, b) => a.frame - b.frame);
  if (sorted.length <= max) return sorted;
  const must = sorted.filter((k) => k.label === 'req');
  const rest = sorted.filter((k) => k.label !== 'req');
  const want = Math.max(0, max - must.length);
  const picked = want ? Array.from({ length: want }, (_, i) => rest[Math.floor((i * rest.length) / want)]) : [];
  return [...new Set([...must.slice(0, max), ...picked])].sort((a, b) => a.frame - b.frame);
}

function filmstrip(takeDir: string, kfs: any[], out: string): Image | undefined {
  const cells = kfs.map((k) => downscale(readPng(path.join(takeDir, k.file)), DIRECT_LIMITS.filmstripCellHeight));
  if (!cells.length) return undefined;
  const cw = cells[0].width;
  const h = DIRECT_LIMITS.filmstripCellHeight;
  const strip: Image = { width: cw * cells.length, height: h, rgba: new Uint8Array(cw * cells.length * h * 4) };
  cells.forEach((c, i) => {
    for (let y = 0; y < h; y++) {
      for (let x = 0; x < cw; x++) {
        const s = (y * c.width + Math.min(x, c.width - 1)) * 4;
        const t = (y * strip.width + i * cw + x) * 4;
        strip.rgba.set(c.rgba.subarray(s, s + 4), t);
      }
    }
  });
  writePng(out, strip);
  return strip;
}

const r2 = (x: number) => Math.round(x * 100) / 100;

function compactKeyMoments(rep: any): any[] {
  return (rep.keyMoments ?? []).map((k: any) => ({
    tick: k.tick,
    victims: (k.falls ?? []).map((f: any) => `${f.victim}←${f.by}`),
    pass: k.pass,
    atEvent: (k.atEvent ?? []).map((e: any) => ({ victim: e.victim, status: e.status, missing: e.missing?.length ? e.missing : undefined })),
    castVisible: k.allCastVisible,
    truncated: k.truncated && (k.truncated.lead || k.truncated.hold) ? k.truncated : undefined,
  }));
}

/** 片段里用到项目资产（model / choreography 基元）的事件数与事件帧上已激活的数量；为 0 说明这段没有验证到资产。 */
function assetCoverage(rep: any): Record<string, { events: number; active: number }> {
  const out: Record<string, { events: number; active: number }> = {};
  for (const e of rep.events ?? []) {
    for (const k of new Set<string>((e.prims ?? []).filter((x: string) => x === 'model' || x === 'choreography'))) {
      out[k] ??= { events: 0, active: 0 };
      out[k].events++;
      if (e.sync === 'active') out[k].active++;
    }
  }
  return out;
}

function nonInfo(rep: any): any[] {
  return (Array.isArray(rep.diagnostics) ? rep.diagnostics : []).filter((x: any) => x.level !== 'info');
}

// ---------------- 作品目录（web 约定） ----------------

interface WorkCtx { p: CombatProject; run: RunCtx; take: Take; rep: any; replayKind: 'simulation' | 'director-fixture'; actors: ActorCheck }

export interface ReplaySource { policyKind: string; backend: string; note: string; runtime?: Record<string, unknown> }

/** 回放来源按运行记录的 policyKind 逐一说明；不认识或缺失的种类如实写未核实，不兜底成内置策略。 */
export function replaySource(rec: any): ReplaySource {
  switch (rec?.policyKind) {
    case 'builtin':
      return { policyKind: 'builtin', backend: 'combat/core simulate', note: '真实模拟回放：combat/core simulate（内置数据驱动策略），不是手写夹具' };
    case 'utility':
      return { policyKind: 'utility', backend: 'bridge-core BridgeMain run', note: '真实模拟回放：combat-ai 档案经 bridge-core BridgeMain 驱动 combat/core 规则，不是手写夹具' };
    case 'studio-ai': {
      const v = rec.versions ?? {};
      const config = rec.runtime?.config ?? null;
      return {
        policyKind: 'studio-ai',
        backend: 'StudioAi run',
        note: `真实模拟回放：studio-ai 运行时（StudioAi run${config ? `，配置 ${config}` : ''}）按配置逐项绑定：绑到档案的角色 / Boss 阶段 / 召唤模板由 combat-ai 档案决策，绑为 core 的仍由 core 内置策略驱动（见 runtime.bindings）；combat/core 唯一结算，不是手写夹具`,
        runtime: {
          config,
          bindings: rec.runtime?.bindings ?? null,
          fingerprint: v.fingerprint ?? null,
          backendSha256: v.aiRuntime ?? null,
          backendSource: v.aiRuntimeSource ?? null,
          set: Array.isArray(rec.runtime?.set) && rec.runtime.set.length ? rec.runtime.set : undefined,
          ledger: rec.artifacts?.ledger ? { file: rec.artifacts.ledger.file, sha256: String(rec.artifacts.ledger.sha256).slice(0, 16), note: '决策账本留在运行目录，不随作品复制；encounter_query source=decisions 可查' } : null,
        },
      };
    }
    default:
      return { policyKind: String(rec?.policyKind ?? 'unknown'), backend: 'unknown', note: `模拟回放，但运行记录的策略种类「${rec?.policyKind ?? '缺失'}」本工具不认识：来源未核实（不按内置策略标注）` };
  }
}

/** 作品外观说明按本片实际核对结果生成（模型演员的路径/哈希来自依赖核对 + director 诊断），不写死。 */
function appearance(a: ActorCheck): string {
  if (!a.actors.length) return `${a.procedural} 个演员由 visuals 绑定的程序化原型绘制（本局没有演员走 archetype=model 绑定）；事件级 model/choreography 基元加载项目内的真实资产`;
  const models = [...new Set(a.actors.map((r) => r.model))];
  return `${a.actors.length} 个演员由项目内 .bbmodel 模型绘制（${models.join('、')}；${a.evidence} 确认载入、哈希与依赖核对一致、无 actor.model.fallback），${a.procedural} 个由程序化原型绘制；事件级 model/choreography 基元加载项目内的真实资产`;
}

/** director 报告 notConnected 里与本片实际不符的固定旧文案（原样保留在 director.report.json，不改副本；在 work/report.json 里显式说明）。 */
function supersededNotes(rep: any, a: ActorCheck): string[] {
  const nc: string[] = Array.isArray(rep.notConnected) ? rep.notConnected.map(String) : [];
  const out: string[] = [];
  const stale = nc.find((x) => /程序化原型/.test(x) && /未加载/.test(x));
  if (stale && a.actors.length) out.push(`director.report.json 的 notConnected 写着「${stale}」，这是 director 的固定旧文案；本片有 ${a.actors.length} 个演员实际加载了模型（见 render.actors）`);
  return out;
}

function buildWork(takeDir: string, ctx: WorkCtx): { dir: string; report: any; artifacts: Record<string, Artifact> } {
  const { p, run, take, rep } = ctx;
  const id = take.id;
  const work = path.join(takeDir, 'work');
  ensureDir(work);
  copyFileSync(path.join(takeDir, `${id}.mp4`), path.join(work, 'preview.mp4'));
  if (isFile(path.join(takeDir, `${id}_cover.png`))) copyFileSync(path.join(takeDir, `${id}_cover.png`), path.join(work, 'cover.png'));
  copyFileSync(path.join(run.dir, 'replay.json'), path.join(work, 'replay.json'));
  const fps = rep.timeMap.fps as number;
  const kfs = pickKeyframes(rep.keyframes ?? [], DIRECT_LIMITS.filmstripMaxCells);
  const strip = filmstrip(takeDir, kfs, path.join(work, 'filmstrip.png'));
  const roots: [string, string][] = [[p.root, '<project>'], [STUDIO_ROOT, '<studio>']];
  writeFileSync(path.join(work, 'director.report.json'), JSON.stringify(scrub(rep, roots), null, 2) + '\n');
  const rec = run.rec;
  const seconds = rep.video.frames / rep.video.fps;
  const cam = take.camera as any;
  const speed = (take.doc.speed ?? []) as any[];
  const title = `${p.manifest.title} · ${rec.variant}/${rec.policy} s${rec.seed} · ${take.name}`;
  const src = replaySource(rec);
  const files: Record<string, string> = { preview: 'preview.mp4', filmstrip: 'filmstrip.png', replay: 'replay.json', directorReport: 'director.report.json' };
  if (isFile(path.join(work, 'cover.png'))) files.cover = 'cover.png';
  if (!strip) delete files.filmstrip;
  const report = {
    version: 1,
    id: slug(`${p.manifest.id}-${rec.variant}-${rec.policy}-s${rec.seed}-${take.name}`).slice(0, 64) + `-${take.key.slice(0, 8)}`,
    title,
    work: `${p.manifest.id} ${rec.variant}.${rec.policy}.s${rec.seed}`,
    status: 'preview',
    seed: rec.seed,
    fps,
    width: rep.video.width,
    height: rep.video.height,
    durationTicks: r2(seconds * TICKS_PER_SECOND),
    createdAt: new Date().toISOString(),
    timeline: {
      unit: 'video',
      note: 'durationTicks 与 stats.filmstrip.ticks 按「视频秒 × 20」记（查看器按 tick/20 秒跳转）；有区间或慢放时它们不等于回放 tick，回放 tick 见 source.replayRange 与 stats.filmstrip.replayTicks',
    },
    source: {
      kind: 'studio.replay',
      replayKind: ctx.replayKind,
      replayKindNote: ctx.replayKind === 'simulation' ? src.note : '导演夹具（手写脚本轨迹），不是战斗模拟或 AI 的输出',
      policyKind: src.policyKind,
      backend: src.backend,
      runtime: src.runtime,
      project: p.manifest.id,
      variant: rec.variant,
      effect: 'encounter_direct render',
      run: run.runId,
      replay: { file: 'replay.json', sha256: rec.artifacts.replay.sha256, digest: rec.outcome.digest, winner: rec.outcome.winner, reason: rec.outcome.reason, durationTicks: rec.outcome.durationTicks },
      replayRange: rep.range,
      reproduce: Array.isArray(rec.reproduce?.argv) ? scrub(rec.reproduce.argv.map((a: string) => a.split(rel(STUDIO_ROOT, p.root)).join('<project>')), roots) : undefined,
      // studio-ai 的复现命令在暂存目录里跑（<project>/…），不是 studio/
      reproduceCwd: typeof rec.reproduce?.cwd === 'string' ? rec.reproduce.cwd : 'studio/',
      params: {
        seed: rec.seed, policy: rec.policy, variant: rec.variant, take: take.name, camera: cam.mode, actor: cam.actor ?? null,
        fromTick: rep.range.fromTick, toTick: rep.range.toTick,
        slowmo: speed.length ? speed.map((s) => `${s.fromTick}-${s.toTick}@${s.rate}`).join(',') : null,
        autoSlowmo: !!take.doc.autoSlowmo, particles: take.doc.particles !== false, hud: take.doc.hud !== false,
      },
    },
    render: {
      backend: 'studio-director render',
      adapter: rep.perf?.adapter ?? null,
      codec: rep.video.codec,
      director: String(cb.combatToolchain().director.sha256 ?? '').slice(0, 16),
      appearance: appearance(ctx.actors),
      actors: ctx.actors.actors.length ? ctx.actors.actors.map((r) => ({ ...r, sha256: r.sha256.slice(0, 16), sidecarSha256: r.sidecarSha256?.slice(0, 16) ?? null })) : undefined,
      directorNotesSuperseded: supersededNotes(rep, ctx.actors).length ? supersededNotes(rep, ctx.actors) : undefined,
      videoSha256: { file: 'preview.mp4', sha256: fileSha256(path.join(work, 'preview.mp4')), recordedByDirector: typeof rep.video?.sha256 === 'string' ? rep.video.sha256 === fileSha256(path.join(work, 'preview.mp4')) : null },
      offline: true,
      exported: false,
      inGame: false,
      note: '离线渲染预览：没有导出安装包，没有在游戏内实机验证',
    },
    stats: {
      frames: rep.video.frames,
      ffprobeFrames: Number(rep.video.ffprobe?.nb_read_frames ?? NaN) || null,
      seconds: r2(seconds),
      shots: (rep.shots ?? []).length,
      visibility: r2(rep.visibility?.ratio ?? 0),
      blankFrames: rep.visibility?.blankFrames ?? null,
      eventSync: `${rep.eventSync?.visualActiveOnEventFrame}/${rep.eventSync?.checked}`,
      keyMoments: compactKeyMoments(rep).map((k) => `T${k.tick} ${k.victims.join(' + ')}：${k.pass ? '同框通过' : '同框不足'}${k.truncated ? '（区间截断）' : ''}`).join('；') || null,
      filmstrip: strip ? {
        ticks: kfs.map((k) => r2((k.frame / fps) * TICKS_PER_SECOND)),
        replayTicks: kfs.map((k) => r2(k.tick)),
        labels: kfs.map((k) => k.label),
        sha256: fileSha256(path.join(work, 'filmstrip.png')),
      } : undefined,
      cover: rep.cover?.file ? { tick: rep.cover.tick, frame: rep.cover.frame } : undefined,
    },
    artifacts: files,
    warnings: nonInfo(rep).slice(0, 30).map((x: any) => ({ code: x.code, message: `${x.path ? `${x.path} ` : ''}${x.message}` })),
  };
  writeJson(path.join(work, 'report.json'), report);
  const arts: Record<string, Artifact> = {};
  for (const [k, f] of Object.entries({ ...files, report: 'report.json' })) arts[`work.${k}`] = art(takeDir, `work/${f}`);
  return { dir: work, report, artifacts: arts };
}

// ---------------- 主流程 ----------------

function relArgv(argv: string[], p: CombatProject, run: RunCtx): string[] {
  return argv.map((a) => (a.startsWith(run.dir) ? `<runDir>${a.slice(run.dir.length)}` : a.startsWith(p.root) ? `<project>${a.slice(p.root.length)}` : a.startsWith(STUDIO_ROOT) ? rel(STUDIO_ROOT, a) : a));
}

function gpuUnavailable(stderr: string): boolean {
  return /GPU 初始化失败|No suitable (GPU )?adapter|adapter.*not found/i.test(stderr);
}

function planFrames(p: CombatProject, run: RunCtx, vis: string, stage: string, take: Take): { frames: number; shots: number; segments: unknown } {
  const r = cb.director('plan', ['--replay', path.join(run.dir, 'replay.json'), '--visuals', vis, '--stage', stage, '--shot', take.shotFile]);
  if (r.exitCode !== 0 || !r.json) throw new ToolError('director_error', `director plan 失败（${take.name}）：${(r.stderr || r.stdout).trim().slice(-800)}`, EXIT.INVALID);
  return { frames: r.json.frames, shots: (r.json.shots ?? []).length, segments: r.json.segments };
}

/**
 * still / render。返回 ToolOutput；validate/plan 仍由 combat-tools.ts 的 directTool 处理（它也复用 composeTakes / directorDeps）。
 */
export function renderOrStill(p: CombatProject, env: ToolEnv, run: RunCtx, idx: ReplayIndex, args: DirectArgs, mode: 'still' | 'render'): ToolOutput {
  const t0 = Date.now();
  const d = p.manifest.director!;
  const probe = cb.probeDirector();
  if (!probe.available || !probe.renderAvailable) {
    return { exitCode: EXIT.RUNTIME, data: { ok: false, status: 'unavailable', errors: [{ code: 'unavailable', backend: 'director', message: String(probe.reason ?? 'director 二进制没有 render/still 子命令'), hint: probe.hint }] } };
  }
  const tc = cb.combatToolchain();
  const replayAbs = path.join(run.dir, 'replay.json');
  const replaySha = fileSha256(replayAbs);
  if (replaySha !== run.rec.artifacts.replay.sha256) {
    return { exitCode: EXIT.INVALID, data: { ok: false, status: 'invalid', errors: [{ code: 'replay_tampered', message: `run ${run.runId} 的 replay.json 与运行记录的 sha256 不一致，拒绝出片`, hint: `重新 encounter_simulate 同一参数（缓存会识别损坏并重跑）` }] } };
  }
  // 发布目录先校验，免得出完片才发现写不进去
  let publishDir: string | undefined;
  const publishNotes: string[] = [];
  if (args.outDir !== undefined) {
    if (mode !== 'render') usage('usage', 'outDir 只用于 mode=render（发布 web 作品目录）');
    publishDir = realish(path.resolve(env.cwd, args.outDir));
    const root = env.ws.roots.find((r) => isInside(publishDir!, r));
    if (!root) usage('outside_workspace', `outDir ${args.outDir} 不在工作区内`);
    if (isInside(publishDir, p.root) && !isInside(publishDir, p.outDir('gallery'))) usage('path_reserved', `outDir 在项目内但不在 ${rel(env.cwd, p.outDir('gallery'))} 之下；项目源文件区与运行/缓存目录都不接受发布`);
    if (existsSync(publishDir) && (!isDir(publishDir) || readdirSync(publishDir).length)) usage('dir_not_empty', `outDir ${args.outDir} 已存在且非空；不覆盖任何文件，换一个新目录`);
    if (rel(root, publishDir).split('/').some((s) => s.startsWith('.'))) publishNotes.push('outDir 经过隐藏目录：作品库查看器（web）扫描时跳过隐藏目录，需要把它作为扫描根直接传给 serve.mjs');
  }
  let soundSpec: SoundSpec | undefined;
  let soundProbe: SoundProbe | undefined;
  if (args.sound !== undefined && args.sound !== false) {
    if (mode !== 'render') usage('usage', 'sound 只用于 mode=render（给成片配音）');
    soundProbe = probeSound();
    if (!soundProbe.available) {
      return { exitCode: EXIT.RUNTIME, data: { ok: false, status: 'unavailable', mode, run: run.runId, errors: [{ code: 'sound_unavailable', backend: 'studio-combat-sound', message: String(soundProbe.reason), hint: soundProbe.hint }], note: '请求了配音但声音工具不可用：没有出片，也不会把无声片当作有声作品交付；去掉 sound 参数可只出无声片' } };
    }
    soundSpec = resolveSound(p, args.sound);
  }
  const deps = directorDeps(p);
  if (!deps.ok) {
    return { exitCode: EXIT.INVALID, data: { ok: false, status: 'invalid', mode, run: run.runId, deps: depsView(deps), errors: [{ code: 'director_deps', message: '导演依赖有误，没有出片（不会用占位物代替缺失资产，也不会让模型演员静默回退成原型）' }], next: ['按 deps.diagnostics[].source / hint 修好 visuals 或补齐资产后重试'] } };
  }
  const looks = lookSources(p.loadJson(d.visuals).value, replayActors(replayAbs));
  const depsUnchanged = () => deps.files.every((f) => isFile(path.join(p.root, f.path)) && fileSha256(path.join(p.root, f.path)) === f.sha256);
  const visAbs = p.resolve(d.visuals);
  const stageAbs = p.resolve(d.stage);
  const visSha = p.read(d.visuals).sha256;
  const stageSha = p.read(d.stage).sha256;
  const composed = composeTakes(p, idx, args, mode);
  const backendId = { platform: process.platform, arch: process.arch, director: tc.director.sha256 };
  const takes: Take[] = composed.takes.map((t) => {
    const key = keyOf({ stage: 'encounter-direct', direct: DIRECT_VERSION, work: mode === 'render' ? DIRECT_WORK_VERSION : undefined, mode, replay: replaySha, visuals: visSha, stage: stageSha, deps: deps.files.map((f) => [f.path, f.sha256]), shot: t.doc, tick: t.tick ?? null, backend: backendId });
    const id = `${t.name}-${key.slice(0, 10)}`;
    const shotFile = p.stateDir('director-shots', `${t.name}-${key.slice(0, 20)}.json`);
    const dir = p.outDir('director', run.runId, `${mode}.${t.name}@${key.slice(0, 10)}`);
    return { ...t, key, id, shotFile, dir, doc: { ...t.doc, id } };
  });
  for (const t of takes) if (JSON.stringify(readJsonSafe(t.shotFile)) !== JSON.stringify(t.doc)) writeJson(t.shotFile, t.doc);
  const cached = new Map<string, any>();
  const damaged: string[] = [];
  for (const t of takes) {
    const res = readJsonSafe(path.join(t.dir, 'result.json'));
    if (!res) continue;
    if (res.ok && verifyArtifacts(t.dir, res.artifacts ?? {})) cached.set(t.name, res);
    else {
      renameSync(t.dir, `${t.dir}.damaged-${Date.now()}`);
      damaged.push(t.name);
    }
  }
  const misses = takes.filter((t) => !cached.has(t.name));
  const plans = new Map<string, { frames: number; shots: number; segments: unknown }>();
  if (mode === 'render') {
    for (const t of misses) {
      const pl = planFrames(p, run, visAbs, stageAbs, t);
      if (pl.frames > DIRECT_LIMITS.maxFramesPerTake) usage('too_long', `${t.name} 计划 ${pl.frames} 帧，超过单个 take 上限 ${DIRECT_LIMITS.maxFramesPerTake}；用 range/focus 截短或降低 fps`, { frames: pl.frames });
      plans.set(t.name, pl);
    }
  }
  const baseArgv = ['--replay', replayAbs, '--visuals', visAbs, '--stage', stageAbs];
  // 模型演员闸门：still 不出报告、render 画完才有报告，所以先用 director validate 的诊断确认每个模型演员都真的载入了核对过的资产
  let gate: ActorCheck | undefined;
  if (deps.actors.length && (misses.length || args.dryRun)) {
    const v = cb.director('validate', baseArgv);
    if (v.exitCode !== 0 || !v.json) throw new ToolError('director_error', `director validate 失败：${(v.stderr || v.stdout).trim().slice(-800)}`, EXIT.INVALID);
    gate = verifyActors(v.json.diagnostics ?? [], looks, deps.actors, 'director validate');
    if (!gate.ok) {
      return { exitCode: EXIT.INVALID, data: { ok: false, status: 'invalid', mode, run: run.runId, deps: depsView(deps), actors: actorView(gate), errors: [{ code: 'actor_assets', message: '模型演员没有按依赖核对的资产载入（director 会改画回退外观），拒绝出片', details: gate.errors.slice(0, 12) }], next: ['按 actors.errors 修好模型 / sidecar 后重试'] } };
    }
  }
  const versions = {
    direct: DIRECT_VERSION, work: mode === 'render' ? DIRECT_WORK_VERSION : undefined, director: tc.director.sha256?.slice(0, 16), directorStale: tc.director.stale || undefined,
    backend: { platform: process.platform, arch: process.arch },
    replay: replaySha.slice(0, 16), visuals: visSha.slice(0, 16), stage: stageSha.slice(0, 16),
    sound: soundProbe ? { version: SOUND_VERSION, combatSound: soundProbe.fingerprint?.combatSound.slice(0, 16), studioAudio: soundProbe.fingerprint?.studioAudio.slice(0, 16), ffmpeg: soundProbe.fingerprint?.ffmpeg, map: soundSpec?.mapSha.slice(0, 16) } : undefined,
  };
  const src = replaySource(run.rec);
  const common = {
    mode, run: run.runId,
    simulation: { recomputed: false, runId: run.runId, replaySha256: replaySha.slice(0, 16), policyKind: src.policyKind, backend: src.backend, source: src.note, note: '导演只读同一份回放；相机、绑定（含骨骼/外观）、资产、镜头参数只进 director 键，战斗不重算' },
    deps: depsView(deps),
    versions,
    sound: soundSpec ? { requested: true, map: soundSpec.mapLabel, listener: soundSpec.listener, tool: soundProbe?.binary } : undefined,
  };
  const commands = mode === 'render'
    ? [['render', ...baseArgv, ...takes.flatMap(t => ['--shot', t.shotFile]), '--out', '<output>']]
    : takes.map(t => ['still', ...baseArgv, '--shot', t.shotFile, '--tick', String(t.tick), '--out', `<output>/${t.name}.png`]);
  const reproduce = { cwd: '<STUDIO_ROOT>', binary: rel(STUDIO_ROOT, tc.director.path),
    argv: relArgv(commands[0], p, run), commands: commands.map(args => relArgv(args, p, run)) };
  if (args.dryRun) {
    const items = takes.map((t) => {
      const pl = plans.get(t.name) ?? (cached.has(t.name) ? undefined : planFrames(p, run, visAbs, stageAbs, t));
      const c = cached.get(t.name);
      return {
        take: t.name, key: t.key.slice(0, 16), cache: c ? 'hit' : 'miss', camera: t.camera, range: t.doc.range ?? null, slowmo: t.doc.speed ?? [], particles: t.doc.particles !== false, tick: t.tick,
        frames: c?.frames ?? pl?.frames, seconds: c?.seconds ?? (pl ? r2(pl.frames / (t.doc.output?.fps ?? 30)) : undefined), shots: c?.shots ?? pl?.shots,
        shotRequest: rel(p.root, t.shotFile),
        sound: soundSpec && soundProbe ? (c ? (() => {
          const k = soundKey({ name: t.name, key: t.key, id: t.id, dir: t.dir, res: c }, soundSpec!, soundProbe!, replaySha);
          return { key: k.slice(0, 16), cache: readSoundResult(soundDir(p, run.runId, t.name, k)) ? 'hit' : 'miss' };
        })() : { cache: 'pending', note: '画面未渲染：声音键依赖无声视频的哈希，出片后才确定' }) : undefined,
      };
    });
    return {
      exitCode: EXIT.OK,
      data: { ok: true, status: 'planned', dryRun: true, ...common, actors: actorView(gate ?? verifyActors([], looks, [], 'visuals 绑定')), takes: items, wouldRender: misses.map((t) => t.name), reproduce, note: '只计划：没有调用 GPU，没有写出片产物（只写了合成后的镜头请求）', perf: { ms: Date.now() - t0 } },
    };
  }
  const errors: any[] = [];
  const fresh = new Map<string, any>();
  let renderMs = 0;

  if (misses.length && mode === 'render') {
    const tmp = p.outDir('director', run.runId, `.render-${process.pid}-${Date.now()}`);
    ensureDir(tmp);
    const argv = [...baseArgv, ...misses.flatMap((t) => ['--shot', t.shotFile]), '--out', tmp];
    const r = cb.director('render', argv, { timeoutMs: DIRECT_LIMITS.renderTimeoutMs });
    renderMs = r.ms;
    if (r.exitCode !== 0) {
      const failed = `${tmp.replace(/\.render-/, 'failed-')}`;
      renameSync(tmp, failed);
      const unavailable = gpuUnavailable(r.stderr);
      return {
        exitCode: EXIT.RUNTIME,
        data: { ok: false, status: unavailable ? 'unavailable' : 'error', ...common, errors: [{ code: unavailable ? 'gpu_unavailable' : 'director_error', message: (r.stderr || r.stdout).trim().slice(-1500), exitCode: r.exitCode, evidenceDir: rel(p.root, failed) }], reproduce: { cwd: 'studio/', argv: relArgv(r.argv, p, run) } },
      };
    }
    for (const t of misses) {
      const res = commitRender(p, run, t, tmp, plans.get(t.name), { looks, infos: deps.actors, depsUnchanged });
      if (res.ok) fresh.set(t.name, res);
      else errors.push(...res.errors);
    }
    try {
      rmdirSync(tmp);
    } catch {
      // 只在空目录时移除；有残留说明某个 take 没有收走，保留作证据
    }
  } else if (misses.length) {
    for (const t of misses) {
      const tmpDir = `${t.dir}.tmp-${process.pid}-${Date.now()}`;
      ensureDir(tmpDir);
      const png = path.join(tmpDir, 'still.png');
      const argv = [...baseArgv, '--shot', t.shotFile, '--tick', String(t.tick), '--out', png];
      const r = cb.director('still', argv, { timeoutMs: DIRECT_LIMITS.renderTimeoutMs });
      renderMs += r.ms;
      if (r.exitCode !== 0 || !isFile(png)) {
        const failed = tmpDir.replace(/\.tmp-/, '.failed-');
        renameSync(tmpDir, failed);
        const unavailable = gpuUnavailable(r.stderr);
        return { exitCode: EXIT.RUNTIME, data: { ok: false, status: unavailable ? 'unavailable' : 'error', ...common, errors: [{ code: unavailable ? 'gpu_unavailable' : 'director_error', message: (r.stderr || r.stdout).trim().slice(-1500), exitCode: r.exitCode, take: t.name, evidenceDir: rel(p.root, failed) }] } };
      }
      const m = /主体可见\s*(\d+)\/(\d+)[，,]\s*lumaStd\s*([\d.]+)/.exec(r.stdout);
      const img = readPng(png);
      const out = t.doc.output ?? {};
      const sizeOk = img.width === (out.width ?? 1280) && img.height === (out.height ?? 720);
      const res = {
        ok: sizeOk, mode, take: t.name, key: t.key, tick: t.tick, camera: t.camera, createdAt: new Date().toISOString(),
        visibility: m ? { visible: Number(m[1]), subjects: Number(m[2]), lumaStd: Number(m[3]), blank: Number(m[3]) < 0.025 } : null,
        width: img.width, height: img.height, ms: r.ms,
        actors: actorView(gate ?? verifyActors([], looks, [], 'visuals 绑定')),
        artifacts: { still: art(tmpDir, 'still.png') },
        argv: relArgv(r.argv, p, run),
        stdout: r.stdout.trim().slice(-300),
      };
      writeJson(path.join(tmpDir, 'result.json'), res);
      if (!sizeOk) {
        renameSync(tmpDir, tmpDir.replace(/\.tmp-/, '.failed-'));
        errors.push({ code: 'still_size_mismatch', take: t.name, message: `PNG 尺寸 ${img.width}×${img.height} 与请求不一致` });
        continue;
      }
      if (!depsUnchanged()) {
        renameSync(tmpDir, tmpDir.replace(/\.tmp-/, '.failed-'));
        errors.push({ code: 'deps_changed', take: t.name, message: '出图期间导演依赖（模型 / sidecar / 编排）被改动，这张图不对应任何一版资产，不提交；重新请求即可' });
        continue;
      }
      renameSync(tmpDir, t.dir);
      fresh.set(t.name, res);
    }
  }
  // 配音：只对已提交（新画或命中）的无声 take；画面不重画，声音按自己的键缓存
  const sounds = new Map<string, { cache: string; dir: string; res: any } | { cache: 'failed'; errors: any[] }>();
  let soundMs = 0;
  if (soundSpec && soundProbe && mode === 'render') {
    for (const t of takes) {
      const res = fresh.get(t.name) ?? cached.get(t.name);
      if (!res) continue;
      const pic = { name: t.name, key: t.key, id: t.id, dir: t.dir, res };
      const sk = soundKey(pic, soundSpec, soundProbe, replaySha);
      const sdir = soundDir(p, run.runId, t.name, sk);
      const hit = readSoundResult(sdir);
      if (hit) {
        sounds.set(t.name, { cache: 'hit', dir: sdir, res: hit });
        continue;
      }
      let state = 'miss';
      if (isSoundDirDamaged(sdir)) {
        renameSync(sdir, `${sdir}.damaged-${Date.now()}`);
        state = 'damaged-remix';
      }
      const t1 = Date.now();
      const out = renderSound(p, run.dir, run.runId, pic, soundSpec, soundProbe, sk, replaySha);
      soundMs += Date.now() - t1;
      if (out.ok) sounds.set(t.name, { cache: state, dir: sdir, res: out.res });
      else {
        sounds.set(t.name, { cache: 'failed', errors: out.errors });
        errors.push(...out.errors);
      }
    }
  }
  const soundView = (t: Take) => {
    if (!soundSpec) return undefined;
    const s = sounds.get(t.name);
    if (!s) return { ok: false, note: '画面 take 没有成功，未配音' };
    if (s.cache === 'failed') return { ok: false, errors: (s as any).errors, note: '配音失败：无声画面已缓存，但没有作为有声作品交付' };
    const { dir, res } = s as { cache: string; dir: string; res: any };
    const r = (f: string) => rel(p.root, path.join(dir, f));
    return {
      ok: true, cache: s.cache, key: String(res.key).slice(0, 16), dir: r('.').replace(/\/\.$/, ''), work: r('work'),
      video: { file: r('work/preview.mp4'), sha256: res.video.voicedSha256.slice(0, 16), silentSha256: res.video.silentSha256.slice(0, 16), frames: res.video.frames, videoCopy: res.video.videoCopy?.ok === true, audio: res.video.audio, binding: res.video.binding },
      wav: r('work/preview.wav'), diagnostics: r('work/preview.combat-sound.json'), alignment: res.alignment, plan: res.plan, unknownEvents: res.unknownEvents,
      map: res.map, listener: res.listener, distribution: res.distribution,
    };
  };
  const takeView = (t: Take) => {
    const res = fresh.get(t.name) ?? cached.get(t.name);
    if (!res) return { take: t.name, ok: false };
    const cache = fresh.has(t.name) ? (damaged.includes(t.name) ? 'damaged-rerender' : 'miss') : 'hit';
    const r = (f: string) => rel(p.root, path.join(t.dir, f));
    if (mode === 'still') {
      return { take: t.name, cache, key: t.key.slice(0, 16), camera: t.camera, tick: t.tick, particles: t.doc.particles !== false, image: r('still.png'), width: res.width, height: res.height, visibility: res.visibility, actors: res.actors ?? undefined };
    }
    return {
      take: t.name, cache, key: t.key.slice(0, 16), camera: t.camera, range: res.range, slowmo: t.doc.speed ?? [], particles: t.doc.particles !== false,
      video: { file: r(`${t.id}.mp4`), frames: res.video.frames, ffprobeFrames: res.video.ffprobeFrames, verified: res.video.verified, seconds: res.video.seconds, codec: res.video.codec, bytes: res.artifacts.video.bytes },
      cover: res.artifacts.cover ? r(res.artifacts.cover.file) : null,
      work: r('work'),
      filmstrip: res.artifacts['work.filmstrip'] ? r('work/filmstrip.png') : null,
      shots: res.shots,
      visibility: res.visibility,
      eventSync: res.eventSync,
      keyMoments: res.keyMoments,
      assets: res.assets,
      diagnostics: { warnings: res.warnings.length, top: res.warnings.slice(0, 6) },
      evidence: { report: r(`${t.id}.report.json`), keyframes: r(`${t.id}_keyframes`), contact: res.artifacts.contact ? r(res.artifacts.contact.file) : null },
      actors: res.actors ?? undefined,
      videoSha256: { recordedByDirector: res.video.sha256Recorded ? true : res.video.sha256Recorded === null ? false : 'unknown（缓存来自旧版本工具）', file: res.artifacts.video.sha256.slice(0, 16) },
      sound: soundView(t),
    };
  };
  const views = takes.map(takeView);
  const allOk = !errors.length && takes.every((t) => fresh.has(t.name) || cached.has(t.name)) && (!soundSpec || takes.every((t) => sounds.get(t.name)?.cache !== 'failed' && sounds.has(t.name)));
  let publish: any;
  if (publishDir && mode === 'render' && !allOk) publish = { dir: rel(env.cwd, publishDir) || '.', works: [], skipped: soundSpec ? '有 take 的画面或配音失败，整批不发布（不会用无声片顶替有声作品；成功的部分已缓存，修好后同参重试会命中并一次发布）' : '有 take 失败，整批不发布（成功的 take 已缓存，修好后同参重试会命中并一次发布）' };
  else if (publishDir && mode === 'render') {
    const works: any[] = [];
    for (const t of takes) {
      const snd = sounds.get(t.name) as { dir: string } | undefined;
      const src = soundSpec ? path.join(snd!.dir, 'work') : path.join(t.dir, 'work');
      if (!isDir(src) || !(fresh.has(t.name) || cached.has(t.name))) continue;
      const dst = path.join(publishDir, t.name);
      cpSync(src, dst, { recursive: true, force: false, errorOnExist: true });
      works.push({ take: t.name, dir: rel(env.cwd, dst) || '.', report: rel(env.cwd, path.join(dst, 'report.json')), sound: soundSpec ? 'original' : 'none' });
    }
    publish = { dir: rel(env.cwd, publishDir) || '.', works, notes: publishNotes.length ? publishNotes : undefined, viewer: `node web/serve.mjs <dir>（作品库只读查看：有预览${soundSpec ? '，有声（原创合成，report.audio 可由查看器复核）' : ''}；未导出；未实机验证）` };
  }
  const ok = allOk;
  const stale = tc.director.stale ? [{ code: 'director_stale', severity: 'warning', message: 'director 二进制比 combat/director/src 旧（并行开发中可能落后于源码）；出片用的是二进制，本工具不替它构建', hint: cb.COMBAT_BUILD_HINTS.director }] : [];
  return {
    exitCode: ok ? EXIT.OK : EXIT.RUNTIME,
    images: ok && mode === 'still' ? views.flatMap((v) => v.image ? [v.image] : []) : undefined,
    data: {
      ok, status: ok ? 'directed' : 'error', ...common,
      cache: { hit: takes.filter((t) => cached.has(t.name)).length, rendered: fresh.size, ...(damaged.length ? { damaged: damaged.length } : {}) },
      takes: views,
      publish,
      errors: errors.length ? errors : undefined,
      warnings: stale.length ? stale : undefined,
      sound: soundSpec ? { ...common.sound, hit: [...sounds.values()].filter((x) => x.cache === 'hit').length, mixed: [...sounds.values()].filter((x) => x.cache === 'miss' || x.cache === 'damaged-remix').length, failed: [...sounds.values()].filter((x) => x.cache === 'failed').length } : undefined,
      perf: { ms: Date.now() - t0, directorMs: renderMs || undefined, soundMs: soundMs || undefined },
      reproduce,
      notes: mode === 'render' ? [`离线渲染预览（studio-director + GPU），不是游戏内画面；没有导出安装包，没有实机验证；${soundSpec ? '声音由 studio-combat-sound 原创合成并经 studio-audio 混音核对（视频流原样复制）' : '无声（未请求 sound）'}`] : ['单帧离线渲染，不是游戏内画面'],
      next: mode === 'render' && ok && !publish ? [`encounter_direct {"project":"${args.project}","run":"${run.runId}","mode":"render", …同样参数…, "outDir":"<新目录>"}  # 发布 web 作品目录（命中缓存，不重画）`] : undefined,
    },
  };
}

/** 从共享渲染目录收走一个 take 的文件，核对视频，生成作品目录，最后改名提交（result.json 是提交标记）。 */
function commitRender(p: CombatProject, run: RunCtx, t: Take, tmp: string, plan: { frames: number } | undefined, actx: { looks: Map<string, string>; infos: ActorDepInfo[]; depsUnchanged: () => boolean }): { ok: true; [k: string]: any } | { ok: false; errors: any[] } {
  const id = t.id;
  const takeTmp = `${t.dir}.tmp-${process.pid}-${Date.now()}`;
  ensureDir(takeTmp);
  for (const n of readdirSync(tmp)) {
    if (n === `${id}.mp4` || n === `${id}.report.json` || n === `${id}_cover.png` || n === `${id}_contact.png` || n === `${id}_keyframes`) renameSync(path.join(tmp, n), path.join(takeTmp, n));
  }
  const fail = (code: string, message: string, extra: Record<string, unknown> = {}) => {
    const failed = takeTmp.replace(/\.tmp-/, '.failed-');
    renameSync(takeTmp, failed);
    return { ok: false as const, errors: [{ code, take: t.name, message, evidenceDir: rel(p.root, failed), ...extra }] };
  };
  const rep = readJsonSafe(path.join(takeTmp, `${id}.report.json`));
  if (!rep) return fail('director_report_missing', 'director 退出码 0 但没有报告');
  const mp4 = path.join(takeTmp, `${id}.mp4`);
  if (!isFile(mp4) || statSync(mp4).size === 0 || !rep.video) return fail('video_missing', 'director 没有写出视频（或视频为空）');
  const probeFrames = Number(rep.video.ffprobe?.nb_read_frames);
  const verified = Number.isFinite(probeFrames) ? probeFrames === rep.video.frames : 'unverified';
  if (verified === false) return fail('video_mismatch', `编码帧数 ${rep.video.frames} 与 ffprobe 读到的 ${probeFrames} 不一致`);
  const gpuNotes = nonInfo(rep).filter((x: any) => x.code === 'gpu');
  if (gpuNotes.length) return fail('asset_load_failed', `渲染时有资产没加载上（画面缺了对应基元），不提交为成功：${gpuNotes.map((x: any) => x.message).join('；').slice(0, 600)}`);
  if (rep.replay?.isDirectorFixture) return fail('fixture_replay', 'director 把这份回放识别为导演夹具；encounter_direct 只接真实模拟回放');
  // 新版 director 报告记录视频 sha256：有就必须与实际文件一致（旧版没有该字段，按帧数核对，结果里如实标注）
  const videoSha = fileSha256(mp4);
  const recorded = typeof rep.video.sha256 === 'string' ? rep.video.sha256 : null;
  if (recorded && recorded !== videoSha) return fail('video_mismatch', `director 报告记录的视频 sha256 ${recorded.slice(0, 16)} 与实际文件 ${videoSha.slice(0, 16)} 不一致`);
  const actors = verifyActors(rep.diagnostics ?? [], actx.looks, actx.infos, 'director render 报告', rep.replay?.actors);
  if (!actors.ok) return fail('actor_assets', `模型演员没有按核对过的资产画出（回退外观不当作模型作品交付）：${actors.errors.map((e) => `${e.code} ${e.binding ?? e.actor ?? ''} ${e.message}`).join('；').slice(0, 800)}`, { actorErrors: actors.errors.slice(0, 12) });
  if (!actx.depsUnchanged()) return fail('deps_changed', '出片期间导演依赖（模型 / sidecar / 编排）被改动，这段视频不对应任何一版资产，不提交；重新请求即可');
  const arts: Record<string, Artifact | undefined> = {
    video: art(takeTmp, `${id}.mp4`),
    report: art(takeTmp, `${id}.report.json`),
    cover: isFile(path.join(takeTmp, `${id}_cover.png`)) ? art(takeTmp, `${id}_cover.png`) : undefined,
    contact: isFile(path.join(takeTmp, `${id}_contact.png`)) ? art(takeTmp, `${id}_contact.png`) : undefined,
  };
  const work = buildWork(takeTmp, { p, run, take: t, rep, replayKind: 'simulation', actors });
  Object.assign(arts, work.artifacts);
  const warnings = nonInfo(rep).map((x: any) => ({ code: x.code, at: x.path || undefined, message: x.message }));
  const res = {
    ok: true as const, mode: 'render', take: t.name, key: t.key, id, camera: t.camera, createdAt: new Date().toISOString(),
    range: rep.range, plannedFrames: plan?.frames,
    video: { frames: rep.video.frames, ffprobeFrames: Number.isFinite(probeFrames) ? probeFrames : null, verified, seconds: r2(rep.video.frames / rep.video.fps), codec: rep.video.codec, width: rep.video.width, height: rep.video.height, sha256Recorded: recorded, sha256Note: recorded ? 'director 报告记录的视频 sha256 与文件一致' : '旧版 director 报告不记录视频 sha256（只核对帧数）；文件哈希见 artifacts.video' },
    actors: actorView(actors),
    frames: rep.timeMap.frames, seconds: r2(rep.timeMap.seconds), shots: (rep.shots ?? []).length,
    visibility: { ratio: r2(rep.visibility?.ratio ?? 0), blankFrames: rep.visibility?.blankFrames, subjectChecks: rep.visibility?.subjectChecks },
    eventSync: { checked: rep.eventSync?.checked, active: rep.eventSync?.visualActiveOnEventFrame, inactive: rep.eventSync?.inactive, unsampled: rep.eventSync?.unsampled },
    keyMoments: compactKeyMoments(rep),
    assets: assetCoverage(rep),
    adapter: rep.perf?.adapter, renderMsPerFrame: r2(rep.perf?.renderMsPerFrame ?? 0),
    warnings,
    artifacts: Object.fromEntries(Object.entries(arts).filter(([, v]) => v)),
  };
  writeJson(path.join(takeTmp, 'result.json'), res);
  if (existsSync(t.dir)) {
    // 并发的另一个进程已提交同一个键：以它为准，本次结果留作证据
    renameSync(takeTmp, takeTmp.replace(/\.tmp-/, '.dup-'));
    return readJsonSafe(path.join(t.dir, 'result.json')) ?? res;
  }
  renameSync(takeTmp, t.dir);
  return res;
}
