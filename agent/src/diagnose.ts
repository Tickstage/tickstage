/**
 * 诊断富化：后端（SDK / core / 分层 / 渲染 / 打包器）报出的 {code, path|pointer, message}
 * → 合成场景 pointer → 源文件 + 字段 pointer + 行列 + 相关 tick + 修复建议（可能附带可直接调用的 patch_json）。
 */
import path from 'node:path';
import { EXPORT_TARGET, MANIFEST } from './project.ts';
import type { Issue, Project, SourceMap } from './project.ts';
import { splitPointer } from './jsonpos.ts';
import { nearest } from './util.ts';
import { deliveryBudget, deliveryCaps, entityOptions, groupBySource, locate } from './export-budget.ts';
import type { Where, WhereFn } from './export-budget.ts';

export interface Diagnostic {
  code: string;
  severity: 'error' | 'warning' | 'info';
  stage: string;
  message: string;
  /** 合成场景中的位置（后端报的）。 */
  scene?: { pointer: string };
  /** 源文件中的位置。 */
  source?: { file: string; pointer?: string; line?: number; column?: number; via?: string; nearestPointer?: string };
  tick?: number;
  ticks?: [number, number];
  hint?: string;
  suggestion?: string;
  /** 可直接调用的修复：tool + args。只在修复方式唯一且安全时给出。 */
  fix?: { tool: string; args: Record<string, unknown>; effect: string };
  [k: string]: unknown;
}

/** 后端 path（emitters[0].gravty）→ JSON pointer（/emitters/0/gravty）。 */
export function pathToPointer(p: string): string {
  if (!p) return '';
  if (p.startsWith('/')) return p;
  const segs: string[] = [];
  for (const part of p.split('.')) {
    const m = /^([^[\]]*)((\[\d+\])*)$/.exec(part);
    if (!m) {
      segs.push(part);
      continue;
    }
    if (m[1]) segs.push(m[1]);
    for (const idx of m[2].matchAll(/\[(\d+)\]/g)) segs.push(idx[1]);
  }
  return segs.map((s) => '/' + s.replace(/~/g, '~0').replace(/\//g, '~1')).join('');
}

function getAt(root: unknown, ptr: string): unknown {
  let cur: any = root;
  for (const s of splitPointer(ptr)) {
    if (cur == null) return undefined;
    cur = cur[s];
  }
  return cur;
}

/** 场景字段名表（unknown_field 的就近建议）。 */
export const SCENE_FIELDS: Record<string, string[]> = {
  '': ['version', 'id', 'seed', 'durationTicks', 'camera', 'environment', 'blocks', 'emitters', 'displays', 'meta'],
  camera: ['eye', 'target', 'fov', 'keyframes'],
  environment: ['sky', 'ground', 'groundY'],
  blocks: ['position', 'size', 'color', 'id', 'collide'],
  emitters: ['kind', 'start', 'end', 'position', 'color', 'count', 'radius', 'speed', 'lifetime', 'size', 'gravity', 'id', 'drag', 'collide', 'bounce', 'friction', 'axis', 'spin', 'rise', 'arms', 'colorEnd', 'sizeEnd', 'alphaEnd', 'attach', 'motion'],
  displays: ['id', 'color', 'size', 'keyframes'],
};

/** 字段缺省值（missing_field 的修复建议）。 */
const DEFAULTS: Record<string, unknown> = {
  lifetime: 30, size: 0.15, gravity: 0, speed: 0.1, radius: 0.5, count: 2, color: [1, 1, 1], position: [0, 0, 0],
  fov: 60, sky: [0.5, 0.65, 0.9], ground: [0.3, 0.45, 0.25],
};

/** 导出能力 → 场景里可能用到它的字段（只用于提示「可能来源」，非权威）。 */
export const FEATURE_FIELDS: Record<string, string[]> = {
  'particle.alpha_fade': ['alphaEnd'],
  'particle.size_curve': ['sizeEnd'],
  'particle.color_end': ['colorEnd'],
  'particle.collision': ['bounce', 'friction', 'collide'],
  'particle.motion': ['gravity', 'drag', 'rise', 'speed'],
  'particle.emitter_motion': ['motion'],
  'particle.lifetime': ['lifetime'],
  'particle.rate': ['count'],
  'particle.attach_frame': ['attach'],
  'camera.control': ['camera.keyframes'],
  'scene.blocks': ['blocks'],
};

export interface DiagContext {
  project: Project;
  /** 调用方传入的 project 参数原文（fix.args 原样回填，避免泄露绝对路径）。 */
  projectArg?: string;
  stage: string;
  map?: SourceMap;
  scene?: Record<string, any>;
  /** 当前目标的变体与机位，用于生成修复。 */
  variant?: string;
  shot?: string;
  /** 导出：from-scene 报告的各分层实体实例数（分层 id → 数量），用于核对实体总额的来源。 */
  layerEntities?: Record<string, number>;
}

const TICK_FIELDS = new Set(['start', 'end', 'tick', 'durationTicks', 'lifetime']);

export function enrich(raw: Record<string, any>, ctx: DiagContext): Diagnostic {
  const sev = (raw.severity as Diagnostic['severity']) ?? (ctx.stage === 'render' || ctx.stage === 'validate:warning' ? 'warning' : 'error');
  const d: Diagnostic = { code: String(raw.code ?? 'error'), severity: sev, stage: ctx.stage.replace(':warning', ''), message: String(raw.message ?? '') };
  for (const k of ['hint', 'value', 'more', 'stderr']) if (raw[k] !== undefined) d[k] = raw[k];

  // 已经是源文件定位（清单/片段语法等工具层自己的诊断）
  if (raw.file) {
    d.source = { file: raw.file, pointer: raw.pointer, line: raw.line, column: raw.column };
    if (raw.nearestPointer) d.source.nearestPointer = raw.nearestPointer;
  } else if (typeof raw.source === 'string' && /:\d+:\d+$/.test(raw.source)) {
    // SDK 脚本行：path:line:col（相对 studio 根或 cwd）
    const m = /^(.*):(\d+):(\d+)$/.exec(raw.source)!;
    const abs = path.resolve(ctx.project.root, m[1]);
    const r = path.relative(ctx.project.root, abs);
    d.source = { file: r.startsWith('..') ? path.basename(m[1]) : r, line: Number(m[2]), column: Number(m[3]), via: 'script' };
  }

  const ptr = raw.pointer && String(raw.pointer).startsWith('/') && !raw.file ? String(raw.pointer) : raw.path !== undefined && !raw.file ? pathToPointer(String(raw.path)) : undefined;
  if (ptr !== undefined && ctx.stage !== 'export') {
    d.scene = { pointer: ptr };
    const ref = ctx.map?.map(ptr);
    if (ref && !d.source) {
      d.source = { ...ctx.project.where(ref.file, ref.pointer), via: ref.via } as Diagnostic['source'];
    }
    if (ctx.scene) {
      const leaf = splitPointer(ptr).at(-1) ?? '';
      const v = getAt(ctx.scene, ptr);
      if (TICK_FIELDS.has(leaf) && typeof v === 'number') d.tick = v;
      if (d.tick === undefined) {
        // 落在某个发射器 / 关键帧上时，给出它的时间窗口
        const em = /^\/emitters\/(\d+)/.exec(ptr);
        const e = em ? ctx.scene.emitters?.[Number(em[1])] : undefined;
        if (e && typeof e.start === 'number' && typeof e.end === 'number') d.ticks = [e.start, e.end];
      }
    }
  }
  suggest(d, raw, ctx);
  return d;
}

function patchFix(ctx: DiagContext, file: string, pointer: string, value: unknown, effect: string): Diagnostic['fix'] {
  if (!file.endsWith('.json')) return undefined;
  return { tool: 'patch_json', args: { project: ctx.projectArg ?? ctx.project.root, file, ops: [{ op: 'set', pointer, value }] }, effect };
}

function suggest(d: Diagnostic, raw: Record<string, any>, ctx: DiagContext): void {
  const src = d.source;
  const editable = src?.file && src.pointer !== undefined && !src.nearestPointer && src.file.endsWith('.json');
  const scenePtr = d.scene?.pointer ?? '';
  const leaf = scenePtr ? splitPointer(scenePtr).at(-1) ?? '' : '';
  const msg = d.message;
  switch (d.code) {
    case 'out_of_range': {
      if (ctx.stage === 'export') {
        exportOutOfRange(d, raw, ctx);
        break;
      }
      const m = /(-?[\d.e+]+) is outside \[(-?[\d.e+]+), (-?[\d.e+]+)\]/.exec(msg);
      if (m) {
        const [v, lo, hi] = [Number(m[1]), Number(m[2]), Number(m[3])];
        let to = Math.min(Math.max(v, lo), hi);
        if (Number.isInteger(lo) && Number.isInteger(hi) && Number.isInteger(v)) to = Math.round(to);
        d.suggestion = `把 ${leaf || scenePtr} 改到 [${lo}, ${hi}] 内（当前 ${v}，最接近的合法值 ${to}）`;
        if (editable) d.fix = patchFix(ctx, src!.file, src!.pointer!, to, `${leaf} ${v} → ${to}`);
      } else if (/end|durationTicks/.test(msg) && ctx.scene) {
        const dur = ctx.scene.durationTicks;
        d.suggestion = `发射器 end 不能超过 durationTicks=${dur}：提前结束，或在 base/变体里加大 durationTicks`;
        if (editable && typeof dur === 'number' && leaf === 'end') d.fix = patchFix(ctx, src!.file, src!.pointer!, dur, `end → ${dur}`);
      } else d.suggestion = '把该值改到合法范围内（schema 工具 topic=scene 有各字段范围）';
      break;
    }
    case 'invalid_order': {
      const m = /end (\d+) must be greater than start (\d+)/.exec(msg);
      if (m) {
        const start = Number(m[2]);
        d.suggestion = `end 是开区间，必须大于 start=${start}；例如改为 ${start + 20}`;
        if (editable) d.fix = patchFix(ctx, src!.file, src!.pointer!, start + 20, `end → ${start + 20}`);
      } else d.suggestion = '关键帧 tick 必须严格递增：调整顺序或删掉重复的 tick';
      break;
    }
    case 'not_integer': {
      const v = getAt(ctx.scene, scenePtr);
      if (typeof v === 'number') {
        d.suggestion = `${leaf} 必须是整数，建议 ${Math.round(v)}`;
        if (editable) d.fix = patchFix(ctx, src!.file, src!.pointer!, Math.round(v), `${v} → ${Math.round(v)}`);
      }
      break;
    }
    case 'missing_field': {
      const fm = /field `([^`]+)`/.exec(msg);
      const field = fm?.[1] ?? leaf;
      if (field === 'camera') d.suggestion = '相机来自机位：在 tickstage.project.json 的 preview.shots 里给一个相机文件或内联 {"camera":{…}}';
      else if (field in DEFAULTS) {
        d.suggestion = `补上必填字段 ${field}（常用值 ${JSON.stringify(DEFAULTS[field])}）`;
        const parent = src?.nearestPointer ?? src?.pointer?.slice(0, src.pointer.lastIndexOf('/'));
        if (src?.file && parent !== undefined && src.file.endsWith('.json')) {
          d.fix = { tool: 'patch_json', args: { project: ctx.projectArg ?? ctx.project.root, file: src.file, ops: [{ op: 'set', pointer: `${parent}/${field}`, value: DEFAULTS[field] }] }, effect: `补 ${field}` };
        }
      } else d.suggestion = `补上必填字段 ${field}（schema 工具 topic=scene）`;
      break;
    }
    case 'wrong_type':
      d.suggestion = `类型不对：${msg}。颜色/向量写成 3 个数的数组，tick 写整数`;
      break;
    case 'invalid_value':
      if (/kind/.test(msg)) d.suggestion = 'kind 只能是 ring / burst / spiral / trail';
      break;
    case 'unknown_field':
    case 'unrendered_field': {
      const parentKey = splitPointer(scenePtr).filter((s) => !/^\d+$/.test(s)).slice(0, -1).join('/');
      const cands = SCENE_FIELDS[parentKey] ?? [];
      const near = nearest(leaf, cands);
      if (near) {
        d.suggestion = `字段名 "${leaf}" 可能是 "${near}" 的笔误；若是有意的扩展字段请加 x- 前缀`;
        if (src?.file && src.pointer && src.file.endsWith('.json')) {
          const val = getAt(ctx.scene, scenePtr);
          d.fix = { tool: 'patch_json', args: { project: ctx.projectArg ?? ctx.project.root, file: src.file, ops: [{ op: 'remove', pointer: src.pointer }, { op: 'set', pointer: src.pointer.replace(/[^/]+$/, near), value: val }] }, effect: `${leaf} → ${near}` };
        }
      } else d.suggestion = '该字段不会被渲染：删掉它，或加 x- 前缀表明是扩展';
      break;
    }
    case 'unrendered_extension':
      d.suggestion = 'x- 扩展字段没有渲染层接入：预览里看不到它。若想要可见效果，改用 capabilities 列出的已接通能力';
      break;
    case 'unrendered_layer':
      d.suggestion = '该轨道类型在当前后端未接通（capabilities.modules 有可用列表），本项不会渲染';
      break;
    case 'duplicate_id': {
      const v = getAt(ctx.scene, scenePtr);
      if (typeof v === 'string') {
        d.suggestion = `id "${v}" 重复，改成唯一值，如 "${v}-2"`;
        if (editable) d.fix = patchFix(ctx, src!.file, src!.pointer!, `${v}-2`, `id → ${v}-2`);
      }
      break;
    }
    case 'unknown_reference': {
      const ids = (ctx.scene?.displays ?? []).map((x: any) => x?.id).filter(Boolean);
      const v = getAt(ctx.scene, scenePtr);
      const near = typeof v === 'string' ? nearest(v, ids) : undefined;
      d.suggestion = ids.length ? `attach 必须是已有展示体 id：${ids.join(', ')}` : '场景里没有 displays：先添加展示体或去掉 attach';
      if (near && editable) d.fix = patchFix(ctx, src!.file, src!.pointer!, near, `attach → ${near}`);
      break;
    }
    case 'degenerate':
      d.suggestion = '相机 eye 与 target 重合：把 eye 移开（例如 eye.z + 10）';
      break;
    case 'limit_exceeded':
      limitExceeded(d, raw, ctx);
      break;
    case 'patch_failed':
      d.suggestion = '检查 set/remove 的 pointer：段 @<id> 匹配元素 id，数字段是下标；先用 read_file 看合成前的片段';
      break;
    case 'file_missing':
      d.suggestion = d.suggestion ?? '创建该文件（write_file），或修改引用它的字段';
      break;
    case 'json_syntax':
      d.suggestion = `在 ${src?.file}:${src?.line}:${src?.column} 附近修正 JSON 语法`;
      break;
    case 'cover_without_effects':
    case 'no_visible_particles': {
      const c = centroid(ctx.scene);
      d.suggestion = c ? `画面里几乎看不到特效：把机位 target 对准内容中心 ${JSON.stringify(c)}，或检查发射时间窗` : '画面里几乎看不到特效：检查机位 target 与发射时间窗';
      const ref = ctx.shot ? ctx.map?.map('/camera/target') : undefined;
      if (c && ref && ref.file.endsWith('.json')) d.fix = patchFix(ctx, ref.file, ref.pointer, c, `camera.target → ${JSON.stringify(c)}`);
      break;
    }
    case 'blank_frames':
      d.suggestion = '有整帧单色的空画面：多半是相机在地面以下或被方块挡住，检查 camera.eye 与 environment.groundY';
      break;
    case 'capability_blocked': {
      const fm = /`([a-z_]+\.[a-z_]+)`/.exec(msg);
      const feature = fm?.[1];
      if (feature) {
        d.feature = feature;
        const am = /"action":"(\w+)"/.exec(msg);
        const action = am?.[1] ?? 'omit';
        d.suggestion = `导出目标不支持 ${feature}：要么在 tickstage.project.json 的 targets.vanillaFx.accept 中显式确认 {"feature":"${feature}","action":"${action}","reason":"<为什么可以接受>"}，要么去掉场景里用到它的字段（可能是 ${(FEATURE_FIELDS[feature] ?? ['?']).join('/')}）`;
        d.acceptEntry = { feature, action, reason: '<填写为什么可以接受>' };
        d.likelySceneFields = FEATURE_FIELDS[feature] ?? [];
      }
      break;
    }
    case 'portable_hidden_path': {
      const hidden = ctx.project.root.split(path.sep).filter((x) => x.startsWith('.'));
      d.suggestion = hidden.length
        ? `项目本身位于隐藏目录（${hidden.join('、')}）之下，后端的便携包拒绝经过隐藏目录的分层引用：把项目移到不经过 . 开头目录的位置`
        : '分层引用的文件位于 . 开头的目录或本身是隐藏文件：改放到项目内的普通子目录';
      break;
    }
    case 'unavailable':
      break;
    default:
      if (!d.suggestion && d.hint) d.suggestion = String(d.hint);
  }
  if (!d.suggestion && raw.hint) d.suggestion = String(raw.hint);
}

type CostFn = (e: any) => number;
const peakCost: CostFn = (e) => (Number(e.count) || 0) * (Number(e.lifetime) || 0);
const stepCost: CostFn = (e) => (Number(e.count) || 0) * Math.max(0, (Number(e.end) || 0) - (Number(e.start) || 0)) * (Number(e.lifetime) || 0);

function topEmitters(ctx: DiagContext, cost: CostFn = peakCost, filter: (e: any) => boolean = () => true): unknown[] {
  const em = (ctx.scene?.emitters ?? []) as any[];
  return em
    .map((e, i) => ({ i, cost: cost(e), e }))
    .filter((x) => filter(x.e) && x.cost > 0)
    .sort((a, b) => b.cost - a.cost)
    .slice(0, 3)
    .map(({ i, cost, e }) => ({ scene: `/emitters/${i}`, id: e.id, count: e.count, lifetime: e.lifetime, start: e.start, end: e.end, collide: e.collide || undefined, cost, source: locate(`/emitters/${i}`, ctx.map, whereOf(ctx)) }));
}

const whereOf = (ctx: DiagContext): WhereFn => (file, pointer) => ctx.project.where(file, pointer) as Where;

/**
 * 打包器的 out_of_range：pointer 在交付源草稿里（/durationTicks、/entities/i/…、/particles/i/…、/layers/i/…），
 * 范围是交付限制（时长 ≤12000、相对锚点 ±64），不是预览范围。按 pointer 分类映回场景，数值只从 message 读。
 */
function exportOutOfRange(d: Diagnostic, raw: Record<string, any>, ctx: DiagContext): void {
  const ptr = String(raw.pointer ?? '');
  const m = /(-?[\d.e+]+) (?:超出范围|is outside) \[(-?[\d.e+]+), (-?[\d.e+]+)\]/.exec(d.message);
  const [v, lo, hi] = m ? [Number(m[1]), Number(m[2]), Number(m[3])] : [undefined, undefined, undefined];
  const where = whereOf(ctx);
  const at = (scenePointer: string) => {
    d.scene = { pointer: scenePointer };
    const src = locate(scenePointer, ctx.map, where);
    if (src) d.source = { ...src, via: 'from-scene' };
  };
  const set = (kind: string, scenePointer?: string) => {
    d.limit = { kind, scope: 'export', exportPointer: ptr, scenePointer, used: v, min: lo, max: hi };
  };
  const dur = Number(ctx.scene?.durationTicks);
  let k: RegExpExecArray | null;
  if (ptr === '/durationTicks') {
    set('export.duration', '/durationTicks');
    at('/durationTicks');
    d.suggestion = `作品时长 ${v ?? dur} tick 超过交付上限 ${hi ?? '?'}（预览上限更宽，预览合法不代表能导出）：缩短作品，或拆成多段分别交付`;
    if (hi !== undefined && d.source?.file?.endsWith('.json') && d.source.pointer !== undefined) d.fix = patchFix(ctx, d.source.file, d.source.pointer, hi, `durationTicks → ${hi}`);
    return;
  }
  const durMax = deliveryBudget(EXPORT_TARGET, deliveryCaps()).limits.find((l) => l.key === 'durationTicks')?.max;
  if (/(Tick|\/tick|\/start|\/end)$/.test(ptr) && durMax !== undefined && Number.isFinite(dur) && dur > durMax) {
    // 时长超限时打包器给实体/粒子时间字段套用的是失效的时长：连带错误
    set('export.duration_consequence');
    d.consequenceOf = '/durationTicks';
    d.suggestion = '这是作品时长超出交付上限的连带错误：先修 /durationTicks（见同一次 export 的 export.duration 诊断）';
    return;
  }
  const local = (scenePointer: string, what: string) => {
    set('export.local_offset', scenePointer);
    at(scenePointer);
    d.suggestion = `${what} 的分量 ${v ?? '?'} 超出交付范围 [${lo ?? '?'}, ${hi ?? '?'}]（导出以施法者为锚点，相对偏移不能超过 ±${hi ?? 64} 格；这是交付限制，不是预览限制）：整体平移到锚点附近，或缩小位移`;
  };
  if ((k = /^\/entities\/(\d+)\/keyframes\/(\d+)\/translation(\/\d+)?$/.exec(ptr))) {
    return local(`/displays/${k[1]}/keyframes/${k[2]}/translation`, `展示体 ${ctx.scene?.displays?.[Number(k[1])]?.id ?? k[1]} 的关键帧平移`);
  }
  if ((k = /^\/particles\/(\d+)\/position(\/\d+)?$/.exec(ptr))) {
    return local(`/emitters/${k[1]}/position`, `发射器 ${ctx.scene?.emitters?.[Number(k[1])]?.id ?? k[1]} 的位置`);
  }
  if ((k = /^\/particles\/(\d+)\/motion\/(\d+)\/offset(\/\d+)?$/.exec(ptr))) {
    return local(`/emitters/${k[1]}/motion/${k[2]}/offset`, `发射器 ${ctx.scene?.emitters?.[Number(k[1])]?.id ?? k[1]} 的 motion 偏移`);
  }
  if ((k = /^\/layers\/(\d+)\/(\w+)(\/\d+)?$/.exec(ptr))) {
    const layer = ctx.scene?.['x-layers']?.[Number(k[1])];
    const sp = `/x-layers/${k[1]}/${k[2]}`;
    if (k[2] === 'offset' || k[2] === 'scale' || k[2] === 'timeline') {
      set('export.layer_range', sp);
      at(layer && k[2] in layer ? sp : `/x-layers/${k[1]}`);
      d.suggestion = `分层 ${layer?.id ?? k[1]} 导出后的实体${k[2] === 'scale' ? '缩放' : '平移'}超出交付范围 [${lo ?? '?'}, ${hi ?? '?'}]（交付限制，不是预览限制）：减小该层的 offset/scale，或时间线里的位移`;
      return;
    }
  }
  set('export.range');
  d.suggestion = `打包器交付范围检查未通过（${ptr || '未给出位置'}，允许 [${lo ?? '?'}, ${hi ?? '?'}]）：这是导出目标的限制，不是预览范围；按 message 调整对应字段`;
}

/** 从后端 message 取「用量 / 上限」（core 英文、SDK 与打包器中文三种写法）。 */
function usedMax(msg: string): { used?: number; max?: number } {
  const pats = [
    /(\d+) items, limit is (\d+)/,
    /(\d+) keyframes in total, limit is (\d+)/,
    /数组长度 (\d+) 超过上限 (\d+)/,
    /共 (\d+) 个实体实例，超过插件上限 (\d+)/,
    /指令总数 (\d+) 超过上限 (\d+)/,
    /(\d+) 超过 core 上限 (\d+)/,
    /estimated peak live particles ([\d.]+) exceeds ([\d.e+]+)/,
    /同屏粒子 ([\d.]+) 超过 ([\d.e+]+)/,
    /particle steps ([\d.e+-]+) exceeds ([\d.e+]+)/,
    /粒子步数 ([\d.e+-]+) 超过 ([\d.e+]+)/,
    /collision work ([\d.e+-]+) .*exceeds ([\d.e+]+)/,
    /碰撞[^\d]*([\d.e+-]+).*超过 ([\d.e+]+)/,
  ];
  for (const p of pats) {
    const m = p.exec(msg);
    if (m) return { used: Number(m[1]), max: Number(m[2]) };
  }
  return {};
}

/**
 * 播放指令估算（规则同 delivery/packer 的 scene_import.rs + playback.rs）：
 * 粒子：每次发射 ring/spiral 出 points 条（ring 取 round(count)、spiral 取 arms，夹到 1..256），burst/trail 出 1 条；
 * 发射间隔 every = count≥1 ? 1 : round(1/count)。实体：生成 1 条 + 至少 (关键帧数−1) 个插值段。
 */
function opsEstimate(scene?: Record<string, any>) {
  if (!scene) return undefined;
  const emitters = ((scene.emitters ?? []) as any[]).map((e, i) => {
    const c = Number(e.count) || 0;
    const per = c >= 1 ? Math.max(1, Math.round(c)) : 1;
    const every = c >= 1 ? 1 : Math.min(1200, Math.round(1 / Math.max(c, 1e-3)));
    const points = e.kind === 'ring' ? Math.min(256, Math.max(1, per)) : e.kind === 'spiral' ? Math.min(256, Math.max(1, Number(e.arms) || 1)) : 1;
    const emissions = Math.max(0, Math.ceil(((Number(e.end) || 0) - (Number(e.start) || 0)) / every));
    return { scene: `/emitters/${i}`, id: e.id, kind: e.kind, points, emissions, ops: points * emissions };
  });
  const entityOpsAtLeast = ((scene.displays ?? []) as any[]).reduce((s, d) => s + 1 + Math.max(0, (d?.keyframes?.length ?? 0) - 1), 0);
  return { particleOps: emitters.reduce((s, e) => s + e.ops, 0), entityOpsAtLeast, emitters: emitters.sort((a, b) => b.ops - a.ops) };
}

/** 某个元素的关键帧轨道计数（camera / displays[i] / emitters[i].motion）。 */
function trackCounts(scene?: Record<string, any>): { scene: string; id?: unknown; count: number }[] {
  const out: { scene: string; id?: unknown; count: number }[] = [];
  const kc = scene?.camera?.keyframes;
  if (Array.isArray(kc)) out.push({ scene: '/camera/keyframes', count: kc.length });
  (scene?.displays ?? []).forEach((d: any, i: number) => Array.isArray(d?.keyframes) && out.push({ scene: `/displays/${i}/keyframes`, id: d.id, count: d.keyframes.length }));
  (scene?.emitters ?? []).forEach((e: any, i: number) => Array.isArray(e?.motion) && out.push({ scene: `/emitters/${i}/motion`, id: e.id, count: e.motion.length }));
  return out.sort((a, b) => b.count - a.count);
}

/**
 * limit_exceeded 按「阶段 + pointer」分类，再用 message 兜底；分不出来时不附 contributors、不猜原因。
 * 导出阶段的 pointer 是打包器源文件里的（/entities、/particles…）：from-scene 与场景 1:1 同序，映回 displays/emitters。
 */
function limitExceeded(d: Diagnostic, raw: Record<string, any>, ctx: DiagContext): void {
  const msg = d.message;
  const { used, max } = usedMax(msg);
  const where = whereOf(ctx);
  const exportStage = ctx.stage === 'export';
  const ptr = exportStage ? String(raw.pointer ?? pathToPointer(String(raw.path ?? ''))) : (d.scene?.pointer ?? '');
  const scope = exportStage ? 'export' : 'preview';
  const base = { scope, used, max, over: used !== undefined && max !== undefined ? used - max : undefined };
  const setLimit = (kind: string, scenePointer?: string, extra: Record<string, unknown> = {}) => {
    d.limit = { kind, ...base, ...(exportStage ? { exportPointer: ptr } : {}), scenePointer, ...extra };
  };
  const elementSource = (scenePointer: string) => {
    if (!exportStage) return;
    d.scene = { pointer: scenePointer };
    const src = locate(scenePointer, ctx.map, where);
    if (src) d.source = { ...src, via: 'from-scene' };
  };
  const nDisplays = (ctx.scene?.displays ?? []).length;
  const hasLayers = Array.isArray(ctx.scene?.['x-layers']) && ctx.scene!['x-layers'].length > 0;
  const arrayLen = /items, limit is|超过 core 上限|数组长度/.test(msg);
  let m: RegExpExecArray | null;

  if (exportStage && (ptr === '/entities' || ptr === '/models')) {
    const kind = ptr === '/entities' ? 'export.entities' : 'export.models';
    const what = kind === 'export.entities' ? '实体' : '模型';
    const layerTotal = ctx.layerEntities ? Object.values(ctx.layerEntities).reduce((a, b) => a + b, 0) : undefined;
    if (kind === 'export.entities' && ctx.scene && used !== undefined && layerTotal && used === nDisplays + layerTotal) {
      setLimit(kind, undefined, { displays: nDisplays, layerInstances: ctx.layerEntities, mapping: 'from-scene 报告：displays 各 1 个实体 + 已导出分层的实体实例' });
      d.contributors = [...groupBySource(ctx.scene, 'displays', ctx.map, where), ...Object.entries(ctx.layerEntities!).map(([id, count]) => ({ layer: id, count }))];
      d.suggestion = `导出实体 ${used} 个 = 展示体 ${nDisplays} + 分层实例 ${layerTotal}（from-scene 报告），超过上限 ${max ?? '?'}：减少展示体，或减少分层的亮度变化/循环轮次，或对分层 layer.<kind>:omit（交付里就没有它）`;
      return;
    }
    if (!ctx.scene || used === undefined || used !== nDisplays) {
      // 用量与展示体数对不上（或没有场景）：不把差额归到任何来源
      setLimit(kind, undefined, ctx.scene ? { displays: nDisplays } : {});
      d.suggestion = `导出${what}数 ${used ?? '?'} 超过打包器上限 ${max ?? '?'}${ctx.scene ? `；场景只有 ${nDisplays} 个 displays，其余 ${used !== undefined ? used - nDisplays : '?'} 个来源未知${hasLayers ? '（场景有 x-layers，打包器可能把分层烘焙为实体）' : ''}` : ''}`;
      return;
    }
    const byFile = groupBySource(ctx.scene, 'displays', ctx.map, where);
    setLimit(kind, '/displays', { displays: nDisplays, mapping: 'from-scene：每个 displays 元素 → 1 个实体 + 1 个模型' });
    d.contributors = byFile;
    if (max !== undefined) d.options = entityOptions(ctx.scene, used, max, byFile);
    d.suggestion = `导出${what}超限：场景 ${nDisplays} 个 displays 各成为 1 个${what}，打包器上限 ${max ?? '?'}。${max !== undefined ? `至少减少 ${used - max} 个展示体` : '减少展示体'}（见 contributors 按源文件的计数与 options）；预览可继续渲染。与粒子 count/lifetime 无关`;
    return;
  }
  if (exportStage && ptr === '/layers') {
    setLimit('export.entity_instances', '/x-layers', { displays: nDisplays });
    d.contributors = groupBySource(ctx.scene, 'displays', ctx.map, where);
    d.suggestion = `展示体与分层导出的实体实例合计超过插件上限 ${max ?? '?'}（分层的每个亮度段/循环轮次各占 1 个）：减少展示体，或减少分层的亮度变化与循环轮次`;
    return;
  }
  if (exportStage && ptr === '/particles') {
    setLimit('export.particle_specs', '/emitters');
    d.contributors = groupBySource(ctx.scene, 'emitters', ctx.map, where);
    d.suggestion = `发射器条数超过打包器上限 ${max ?? '?'}（这是发射规格条数，不是同屏粒子数）：合并同类发射器，用 motion 关键帧代替分段`;
    return;
  }
  if (exportStage && (m = /^\/entities\/(\d+)\/keyframes$/.exec(ptr))) {
    const sp = `/displays/${m[1]}/keyframes`;
    setLimit('export.entity_keyframes', sp, { id: ctx.scene?.displays?.[Number(m[1])]?.id });
    elementSource(sp);
    d.suggestion = `展示体 ${ctx.scene?.displays?.[Number(m[1])]?.id ?? m[1]} 的关键帧超过打包器单实体上限 ${max ?? '?'}：降低采样密度`;
    return;
  }
  if (exportStage && (m = /^\/particles\/(\d+)\/motion$/.exec(ptr))) {
    const sp = `/emitters/${m[1]}/motion`;
    setLimit('export.emitter_motion_keyframes', sp, { id: ctx.scene?.emitters?.[Number(m[1])]?.id });
    elementSource(sp);
    d.suggestion = `发射器 ${ctx.scene?.emitters?.[Number(m[1])]?.id ?? m[1]} 的 motion 关键帧超过上限 ${max ?? '?'}：降低采样密度`;
    return;
  }
  if (exportStage && /^\/timeline(\/\d+\/ops)?$/.test(ptr)) {
    const est = opsEstimate(ctx.scene);
    setLimit('export.playback_ops', undefined, est ? { estimate: { particleOps: est.particleOps, entityOpsAtLeast: est.entityOpsAtLeast, note: '粒子指令按 from-scene 规则精确计算；实体指令是下限（缓动/大角度旋转会烘焙出更多插值段）' } } : {});
    if (est) d.contributors = est.emitters.slice(0, 5).map((e) => ({ ...e, source: locate(e.scene, ctx.map, where) }));
    d.suggestion = `播放文件指令数超过上限 ${max ?? '?'}：指令来自粒子发射（ring/spiral 每个点每次 1 条，burst/trail 每次 1 条）与实体生成/插值段；对照 limit.estimate 减少 ring 的 points、缩短发射窗口或拉长间隔，或减少关键帧`;
    return;
  }
  if (exportStage) {
    setLimit('export.other');
    d.suggestion = `打包器上限超出（${ptr || '未给出位置'}）：按 message 调整对应字段`;
    return;
  }

  // ---- core / SDK（预览与 validate）----
  // 数组级/全场景诊断：enrich 的通用映射会回落到 base 文件，改由 contributors 按元素给出源文件
  const arrayLevel = ['', '/', '/displays', '/emitters', '/blocks'].includes(ptr);
  if (arrayLevel && d.source && !raw.file) delete d.source;
  if (ptr === '/displays' && arrayLen) {
    setLimit('displays', '/displays');
    d.contributors = groupBySource(ctx.scene, 'displays', ctx.map, where);
    d.suggestion = `展示体数超过预览上限 ${max ?? '?'}（导出上限更低，见 capabilities）：合并一起运动的部件，减少展示体`;
  } else if (ptr === '/emitters' && /peak|同屏/.test(msg)) {
    setLimit('particles.peak', '/emitters');
    d.contributors = topEmitters(ctx, peakCost);
    d.suggestion = '同屏粒子峰值超限：降低 count 或 lifetime（成本 ≈ count × lifetime），或缩短发射窗口；stats 可看峰值所在 tick';
  } else if (ptr === '/emitters' && /steps|步数/.test(msg)) {
    setLimit('particles.steps', '/emitters');
    d.contributors = topEmitters(ctx, stepCost);
    d.suggestion = '粒子仿真步数超限：成本 ≈ count × (end − start) × lifetime，降低最大的几个发射器';
  } else if (ptr === '/emitters' && arrayLen) {
    setLimit('emitters', '/emitters');
    d.contributors = groupBySource(ctx.scene, 'emitters', ctx.map, where);
    d.suggestion = `发射器条数超过上限 ${max ?? '?'}：合并同类发射器`;
  } else if (ptr === '/blocks' && /collision|碰撞/.test(msg)) {
    setLimit('collision', '/blocks', { blocks: (ctx.scene?.blocks ?? []).length });
    d.contributors = topEmitters(ctx, stepCost, (e) => !!e.collide);
    d.suggestion = '碰撞工作量超限（碰撞粒子步数 × 重叠/大方块密度）：对次要发射器设 collide=false，或拆分大方块、减少重叠';
  } else if (ptr === '/blocks' && arrayLen) {
    setLimit('blocks', '/blocks');
    d.contributors = groupBySource(ctx.scene, 'blocks', ctx.map, where);
    d.suggestion = `方块数超过上限 ${max ?? '?'}：合并相邻方块`;
  } else if ((ptr === '' || ptr === '/') && /keyframes in total|全场景关键帧/.test(msg)) {
    setLimit('keyframes.total');
    d.contributors = trackCounts(ctx.scene).slice(0, 5).map((t) => ({ ...t, source: locate(t.scene, ctx.map, where) }));
    d.suggestion = '全场景关键帧（相机 + 展示体 + motion）超限：降低关键帧最多的几条轨道的采样密度';
  } else if (/\/(keyframes|motion)$/.test(ptr) && arrayLen) {
    setLimit('keyframes.track', ptr);
    d.suggestion = `单轨关键帧超过上限 ${max ?? '?'}：降低这条轨道的采样密度`;
  } else {
    setLimit('other', ptr || undefined);
    d.suggestion = d.hint ? String(d.hint) : '超过上限：按 message 调整对应字段';
  }
}

export function centroid(scene?: Record<string, any>): [number, number, number] | undefined {
  const pts: number[][] = [];
  for (const e of scene?.emitters ?? []) if (Array.isArray(e?.position) && !e.attach) pts.push(e.position);
  for (const dsp of scene?.displays ?? []) {
    const k = dsp?.keyframes?.[0]?.translation;
    if (Array.isArray(k)) pts.push(k);
  }
  if (!pts.length) return undefined;
  const c = [0, 1, 2].map((a) => Math.round((pts.reduce((s, p) => s + Number(p[a] || 0), 0) / pts.length) * 100) / 100);
  return c as [number, number, number];
}

/** 工具层自身的 Issue（清单、片段、语法）直接富化。 */
export function fromIssues(issues: Issue[], ctx: DiagContext): Diagnostic[] {
  return issues.map((i) => enrich(i as Record<string, any>, ctx));
}

export function summarize(ds: Diagnostic[]): { errors: number; warnings: number; info: number } {
  return {
    errors: ds.filter((d) => d.severity === 'error').length,
    warnings: ds.filter((d) => d.severity === 'warning').length,
    info: ds.filter((d) => d.severity === 'info').length,
  };
}

/** 错误码 → 含义/建议，供 schema 工具 topic=errors 自描述。 */
export const ERROR_CATALOG: Record<string, string> = {
  json_syntax: '项目内 JSON 文件语法错误：source 给出行列',
  manifest_invalid: 'tickstage.project.json 不符合 schema：errors[] 逐条给出 pointer 与行列',
  file_missing: '清单引用的文件不存在',
  fragment_unknown_key: '片段文件出现了 blocks/emitters/displays/x-layers 以外的键',
  patch_failed: '变体 set/remove 的 pointer 无法解析',
  out_of_range: 'core：数值超出范围；fix 给出钳制后的值',
  invalid_order: 'core：end ≤ start 或关键帧 tick 未递增',
  not_integer: 'core：需要整数',
  missing_field: 'core：缺少必填字段；fix 给出常用默认值',
  wrong_type: 'core：类型不对',
  invalid_value: 'core：取值不在枚举内',
  duplicate_id: 'core：id 重复',
  unknown_reference: 'core：attach 指向不存在的展示体',
  degenerate: 'core：相机 eye 与 target 重合',
  limit_exceeded: 'core 或打包器上限超出；limit.kind 区分 displays/emitters/blocks/particles.peak/particles.steps/collision/keyframes.*（预览）与 export.entities/models/particle_specs/entity_keyframes/emitter_motion_keyframes/entity_instances/playback_ops（导出），limit.used/max 取自后端 message；contributors 按类别给源文件计数或成本最高的元素',
  export_budget_exceeded: 'validate 导出预检：预览合法，但超出导出目标的交付预算（exportPreflight 给出用量/上限/来源与方案），直接 export 会失败',
  unknown_field: 'core 警告：不认识的字段（可能是笔误）',
  unrendered_field: '渲染警告：字段不会被渲染（多为笔误）；fix 给出就近字段名',
  unrendered_extension: '渲染警告：x- 扩展没有渲染层接入',
  unrendered_layer: '渲染警告：x-layers 轨道类型未接通',
  cover_without_effects: '渲染警告：封面几乎看不到特效（机位没对准）；fix 改机位 target',
  blank_frames: '渲染警告：整帧单色',
  silent_window: '仿真洞察：一段时间内没有可见粒子（ticks 给出区间）',
  tail_silence: '仿真洞察：结尾长时间空白，可缩短 durationTicks',
  capability_blocked: '导出：目标平台不支持该能力，需在 targets.vanillaFx.accept 显式确认或去掉相关字段',
  export_no_model: '导出：没有任何模型（无 displays，也没有导出的 item-fx 分层），打包器至少需要一个',
  portable_hidden_path: '渲染（便携包）：x-layers 引用经过隐藏目录（含项目本身位于隐藏目录下）；把项目放到不经过 . 开头目录的位置',
  portable_outside_root: '渲染（便携包）：x-layers 引用解析到受控目录外；引用放在项目内',
  cache_damaged: '缓存命中前核对失败：产物被改动或缺失，旧目录已改名为 .damaged-<时间戳> 保留，并重新生成',
  stale_dependencies: '旧版本渲染后其 x-layers 引用的文件已修改：不能再按该版本补帧/比较帧，只能读已有产物',
  layer_not_exportable: '导出：studio-fx 报告该种类分层不能导出（capabilities.layers.kinds[].exported=false 或旧版打包器）；需在 targets.vanillaFx.accept 用 layer.<kind>:omit 显式确认交付里没有它',
  layer_capability_unknown: '导出：studio-fx 没有报告（或无法读取）该分层种类能否导出；默认阻断，不按猜测导出',
  layer_accept_invalid: '导出：targets.vanillaFx.accept 对 layer.* 用了 omit 以外的动作；分层只能整类省略',
  layer_accept_unused: '导出警告：targets.vanillaFx.accept 确认省略的分层种类在场景里不存在',
  layer_omit_ignored: '导出：targets.vanillaFx.accept 要求省略分层，但后端仍把它导出进包；拒绝交付（删掉该 omit 让它进包，或更新后端）',
  layer_report_mismatch: '导出：from-scene 的分层报告与场景或能力报告对不上（缺条目、未知 decision、未确认却被省略等）；拒绝交付',
  layer_export_mismatch: '导出/复核：包内实际实体或模型与「展示体 + 已导出分层实例」对不上；拒绝交付',
  export_contents: '导出成功时的 info：包内实体（展示体/各分层）、模型与各层结论，与 delivery.json 同源',
  accept_unknown_to_backend: '导出警告：旧版打包器不认识这条 targets.vanillaFx.accept 能力名，不转交给它',
  accept_unused: '导出警告：targets.vanillaFx.accept 里的确认在这次交付里没有用上（后端 degrade_unused）；交付说明的 degrade.unused 单独列出，不记为已降级',
  delivery_claim_mismatch: 'verify_package：delivery.json 的说明（如「已省略」）与包内实际内容不一致',
  delivery_format_legacy: 'report 绑定：包的 delivery.json 为 formatVersion 1（旧版 studio-agent），没有逐层记录与导出视图，无法确认它对应哪个版本',
  delivery_key_mismatch: 'report 绑定：包目录名与用它自己的 delivery.json 复算的导出键不符（被复制/改名、delivery.json 被改或来自其他版本的工具）',
  content_mismatch: 'report 绑定：包的导出视图与该版本不同（别的内容版本；只改机位的版本共用同一视图）',
  target_mismatch: 'report 绑定：包的 target/namespace 与当前 export 配置不同',
  intent_mismatch: 'report 绑定：包的 targets.vanillaFx.accept（含 layer.*:omit、原因与顺序）或逐层请求与当前意图不同',
  toolchain_mismatch: 'report 绑定：包由另一份 studio-fx 构建或分层能力模式不同，现在 export 会得到另一个包',
  layer_record_mismatch: 'report 绑定：包的逐层记录与该版本场景的 x-layers 对不上，或与按当前意图重新计算的结论不同',
  dependency_mismatch: 'report 绑定：包里分层的资源/输入哈希与该版本渲染时（或依赖未变时重新计算）的不同',
  dependencies_unknown: 'report 绑定：版本没有可信的渲染时依赖记录，无法核对已导出分层的依赖',
  dependencies_unverifiable: 'report 绑定：版本渲染后依赖已改（或无法确认），省略/空层只有后端 inputSha256，无法复算当时的值',
  script_untrusted: 'ts 项目所在目录未被宿主授信，脚本不会运行',
  unavailable: '能力或后端不可用（未接入 / 二进制缺失）',
  backend_error: '后端进程异常（无 JSON 输出或崩溃），stderr 附后',
};

export { MANIFEST };
