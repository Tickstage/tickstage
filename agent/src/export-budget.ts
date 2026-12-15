/**
 * 预览预算与交付预算分开报告，并在 validate 阶段对导出目标做静态预检。
 *
 * 预览上限来自 SDK 的 LIMITS（sdk/test/limits-sync.test.ts 与 crates/core 逐项同步）。
 * 交付上限：studio-fx capabilities 目前只公开 target 与 features；若将来公开 limits 会优先使用，
 * 否则用按 target 键控的版本化缺省值，由 agent/test/export-budget.test.ts 与打包器 Rust 常量逐项比对、
 * 并用真实 export 在 64/65 边界核对。
 */
import * as be from './backend.ts';
import { EXPORT_TARGET } from './project.ts';
import { kindStatus, layerSupport, sceneLayerGroups } from './export-layers.ts';
import type { LayerSupport } from './export-layers.ts';
import type { SourceMap } from './project.ts';

export interface LimitSource {
  kind: 'backend' | 'versioned-default' | 'sdk';
  ref: string;
}

export interface DeliveryLimitDef {
  key: string;
  max: number;
  /** 打包器源码中的常量（文件:常量名），同步测试逐项比对。 */
  consts: string[];
  scope: string;
  appliesTo: string;
  /** 能否由场景静态算出用量。 */
  static: boolean;
}

/** 版本化缺省值：studio-fx-source v1 打包器（delivery/packer）。 */
export const DELIVERY_DEFAULTS: Record<string, { basis: string; sourceFormat: string; sourceVersion: number; limits: DeliveryLimitDef[] }> = {
  [EXPORT_TARGET]: {
    basis: 'delivery/packer（studio-fx-source v1）的 source.rs / playback.rs 常量',
    sourceFormat: 'studio-fx-source',
    sourceVersion: 1,
    limits: [
      { key: 'entities', max: 64, consts: ['source.rs:MAX_ENTITIES', 'playback.rs:MAX_PLAYBACK_ENTITIES'], scope: '导出包里的展示实体实例总数（源文件 entities 与插件播放文件都受此限）', appliesTo: 'from-scene：每个 displays 元素 1 个实体；后端导出的 x-layers 分层（capabilities.layers.kinds[].exported=true 且未 omit）每个亮度段/循环轮次再各占 1 个', static: true },
      { key: 'models', max: 128, consts: ['source.rs:MAX_MODELS'], scope: 'item_model 模型数', appliesTo: 'from-scene：每个 displays 元素生成 1 个纯色立方体模型', static: true },
      { key: 'particleSpecs', max: 1024, consts: ['source.rs:MAX_PARTICLE_SPECS'], scope: '粒子发射规格条数（不是同屏粒子数）', appliesTo: 'from-scene：每个 emitters 元素 1 条', static: true },
      { key: 'keyframesPerEntity', max: 1024, consts: ['source.rs:MAX_KEYFRAMES'], scope: '单个实体的关键帧数', appliesTo: 'displays[i].keyframes', static: true },
      { key: 'motionKeyframesPerEmitter', max: 1024, consts: ['source.rs:MAX_KEYFRAMES'], scope: '单个发射器的 motion 关键帧数（取整去重后）', appliesTo: 'emitters[i].motion', static: true },
      { key: 'durationTicks', max: 12000, consts: ['source.rs:MAX_DURATION'], scope: '作品时长（tick）', appliesTo: 'durationTicks', static: true },
      { key: 'localOffset', max: 64, consts: ['source.rs:MAX_LOCAL'], scope: '相对锚点的平移/偏移各分量绝对值（out_of_range，不是 limit_exceeded）', appliesTo: 'displays[i].keyframes[k].translation、emitters[i].position、emitters[i].motion[k].offset', static: true },
      { key: 'playbackOps', max: 200000, consts: ['playback.rs:MAX_OPS'], scope: '播放文件指令总数', appliesTo: '实体生成/烘焙插值段 + 逐 tick 粒子指令；烘焙分段数取决于缓动与旋转拆分，静态算不准', static: false },
      { key: 'playbackOpsPerTick', max: 1024, consts: ['playback.rs:MAX_OPS_PER_TICK'], scope: '单 tick 指令数', appliesTo: '同上', static: false },
    ],
  },
};

const PREVIEW_KEYS: [string, string, string][] = [
  ['displays', 'maxDisplays', '展示体数'],
  ['emitters', 'maxEmitters', '发射器条数'],
  ['blocks', 'maxBlocks', '方块数'],
  ['durationTicks', 'maxDurationTicks', '时长（tick）'],
  ['keyframesPerTrack', 'maxKeyframesPerTrack', '单轨关键帧'],
  ['keyframesTotal', 'maxKeyframesTotal', '全场景关键帧'],
  ['peakParticles', 'maxPeakEstimate', '估算同屏粒子峰值'],
  ['particleSteps', 'maxParticleSteps', '粒子步数'],
  ['collisionWork', 'maxCollisionWork', '碰撞工作量'],
  ['coord', 'maxCoord', '坐标绝对值'],
];

export function previewBudget(limits: unknown = be.sdkLimits()): Record<string, any> {
  const l = limits as Record<string, number> | undefined;
  if (!l || typeof l !== 'object') return { target: 'preview', status: 'unknown', reason: 'SDK LIMITS 不可用，不推测预览上限' };
  return {
    target: 'preview',
    status: 'known',
    scope: 'validate 与离线 GPU 预览（studio-core）；预览合法不代表能导出',
    source: { kind: 'sdk', ref: 'sdk/src/validate.ts LIMITS（sdk/test/limits-sync.test.ts 与 crates/core/src/scene.rs limits 逐项同步）' } satisfies LimitSource,
    limits: Object.fromEntries(PREVIEW_KEYS.filter(([, k]) => typeof l[k] === 'number').map(([key, k, what]) => [key, { max: l[k], what }])),
  };
}

let capsMemo: { sha?: string; caps: any } | undefined;

/** studio-fx capabilities（按二进制哈希记忆；不可用时 undefined）。 */
export function deliveryCaps(): any {
  const fp = be.toolchain().studioFx;
  if (!fp.available) return undefined;
  if (capsMemo && capsMemo.sha === fp.sha256) return capsMemo.caps;
  const r = be.studioFx(['capabilities']);
  capsMemo = { sha: fp.sha256, caps: r.ok ? r.json : undefined };
  return capsMemo.caps;
}

export interface DeliveryLimit extends Omit<DeliveryLimitDef, 'consts'> { source: LimitSource }

export interface DeliveryBudget {
  target: string;
  status: 'known' | 'unknown';
  reason?: string;
  scope?: string;
  limits: DeliveryLimit[];
  notes: string[];
  /** x-layers 能力（来自 studio-fx capabilities；未传 caps 时为 unknown）。 */
  layers: LayerSupport;
}

/**
 * caps：studio-fx capabilities 的 JSON（undefined 表示后端不可用或未探测）。
 * caps.limits 若存在，按 key 或 Rust 常量名取值，标 source.kind=backend；其余用版本化缺省值。
 */
export function deliveryBudget(target: string = EXPORT_TARGET, caps?: any): DeliveryBudget {
  const notes: string[] = [];
  const layers = layerSupport(caps);
  if (caps?.target && caps.target !== target) {
    return { target, status: 'unknown', reason: `已安装的 studio-fx 目标是 ${caps.target}，与 ${target} 不同：不套用缺省值`, limits: [], notes, layers };
  }
  const def = DELIVERY_DEFAULTS[target];
  const backend = caps?.limits && typeof caps.limits === 'object' ? (caps.limits as Record<string, unknown>) : undefined;
  if (!def && !backend) return { target, status: 'unknown', reason: `没有 ${target} 的交付上限：后端未公开、也无版本化缺省值`, limits: [], notes, layers };
  if (!backend) notes.push('studio-fx capabilities 未公开 limits：以下为版本化缺省值，测试与打包器源码常量逐项同步，并用真实 export 在 64/65 边界核对');
  const limits: DeliveryLimit[] = (def?.limits ?? []).map(({ consts, ...d }) => {
    const names = [d.key, ...consts.map((c) => c.split(':')[1])];
    const hit = backend ? names.find((n) => typeof backend[n] === 'number') : undefined;
    return hit
      ? { ...d, max: backend![hit] as number, source: { kind: 'backend', ref: `studio-fx capabilities.limits.${hit}` } }
      : { ...d, source: { kind: 'versioned-default', ref: `${def!.basis}：${consts.join('、')}` } };
  });
  notes.push(`x-layers（能力来源：${layers.source}${layers.mode === 'reported' ? '' : `，${layers.mode}`}）：后端导出的分层每个亮度段/循环轮次各占 1 个实体，计入同一实体总额，数量取决于时间线，无法从场景静态得知，预检对这类分层只给 unknown 或 blocked；layer.<kind>:omit 表示交付包里没有该类分层（实体、模型、资源都没有），export 会核对实际产物`);
  notes.push('playbackOps / playbackOpsPerTick 取决于烘焙分段，validate 预检不估算，只在 export 时由打包器判定');
  return { target, status: 'known', scope: '交付包（studio-fx from-scene → build → verify）', limits, notes, layers };
}

// ---------------- 场景 → 源文件 ----------------

export interface Where { file: string; pointer?: string; line?: number; column?: number }
export type WhereFn = (file: string, pointer: string) => Where;

/** 数组元素逐个映射回源文件后按文件聚合（不对整个数组 pointer 映射，避免回落到 base 文件）。 */
export function groupBySource(scene: Record<string, any> | undefined, key: 'displays' | 'emitters' | 'blocks', map?: SourceMap, where?: WhereFn) {
  const arr: any[] = Array.isArray(scene?.[key]) ? scene![key] : [];
  const groups = new Map<string, { file: string; count: number; ids: string[]; first?: Where; scenePointers: string[]; prefixes: Map<string, number> }>();
  arr.forEach((el, i) => {
    const ref = map?.map(`/${key}/${i}`);
    const file = ref?.file ?? '?';
    let g = groups.get(file);
    if (!g) {
      g = { file, count: 0, ids: [], scenePointers: [], prefixes: new Map(), first: ref ? pickWhere(where ? where(ref.file, ref.pointer) : { file: ref.file, pointer: ref.pointer }) : undefined };
      groups.set(file, g);
    }
    g.count++;
    if (g.ids.length < 8 && el?.id !== undefined) g.ids.push(String(el.id));
    if (el?.id !== undefined) {
      const pre = idPrefix(String(el.id));
      g.prefixes.set(pre, (g.prefixes.get(pre) ?? 0) + 1);
    }
    g.scenePointers.push(`/${key}/${i}`);
  });
  return [...groups.values()]
    .sort((a, b) => b.count - a.count)
    .map((g) => {
      const byIdPrefix = [...g.prefixes].filter(([, n]) => n > 1).sort((a, b) => b[1] - a[1]).map(([prefix, count]) => ({ prefix, count }));
      return { file: g.file, count: g.count, ids: g.ids, moreIds: Math.max(0, g.count - g.ids.length), firstSource: g.first, sceneRange: range(g.scenePointers), ...(byIdPrefix.length > 1 ? { byIdPrefix } : {}) };
    });
}

/** id 去掉末尾的序号段与单字母段（calm-outer-0-a → calm-outer），只用于按命名分组计数。 */
function idPrefix(id: string): string {
  let s = id;
  for (let m = /[-_.](\d+|[a-z])$/i.exec(s); m && m.index > 0; m = /[-_.](\d+|[a-z])$/i.exec(s)) s = s.slice(0, m.index);
  return s;
}

function range(ptrs: string[]): string {
  if (ptrs.length <= 2) return ptrs.join(', ');
  return `${ptrs[0]} … ${ptrs.at(-1)}（${ptrs.length} 项）`;
}

function pickWhere(w: Where): Where {
  const out: Where = { file: w.file };
  if (w.pointer !== undefined) out.pointer = w.pointer;
  if (w.line !== undefined) out.line = w.line;
  if (w.column !== undefined) out.column = w.column;
  return out;
}

export function locate(ptr: string, map?: SourceMap, where?: WhereFn): Where | undefined {
  const ref = map?.map(ptr);
  if (!ref) return undefined;
  return pickWhere(where ? where(ref.file, ref.pointer) : { file: ref.file, pointer: ref.pointer });
}

const same3 = (a: unknown, b: unknown) => JSON.stringify(a ?? null) === JSON.stringify(b ?? null);

/** 全程不动的展示体（≤1 个关键帧，或各关键帧变换完全相同）。 */
export function staticDisplays(scene?: Record<string, any>): string[] {
  const out: string[] = [];
  (Array.isArray(scene?.displays) ? scene!.displays : []).forEach((d: any, i: number) => {
    const ks: any[] = Array.isArray(d?.keyframes) ? d.keyframes : [];
    const k0 = ks[0] ?? {};
    if (ks.every((k) => same3(k.translation, k0.translation) && same3(k.rotation, k0.rotation) && same3(k.scale, k0.scale))) out.push(String(d?.id ?? `/displays/${i}`));
  });
  return out;
}

/** 展示体实体超限时的结构化方案（validate 预检与 export 诊断共用）。 */
export function entityOptions(scene: Record<string, any> | undefined, used: number, max: number, byFile: ReturnType<typeof groupBySource>) {
  const over = used - max;
  const stat = staticDisplays(scene);
  const opts: Record<string, unknown>[] = [
    { action: 'reduce_displays', detail: `displays 共 ${used} 个，导出上限 ${max}：至少减少 ${over} 个（合并一起运动的部件、减少分段）`, byFile: byFile.map((g) => ({ file: g.file, count: g.count })) },
    { action: 'separate_delivery_variant', detail: `预览本身合法可继续渲染；另建一个 ≤${max} 个展示体的变体专门用于 export，预览变体保持不变` },
  ];
  if (stat.length) {
    opts.push({ action: 'static_to_blocks', detail: `${stat.length} 个展示体全程不动，可改成 blocks 释放实体名额`, ids: stat.slice(0, 16), tradeoff: '导出目标 scene.blocks=unsupported：blocks 只在预览出现，交付包里没有它们' });
  }
  return { need: `至少减少 ${over} 个展示体（${used} → ≤${max}）`, options: opts, notRelevant: '粒子 count / lifetime / 发射窗口与实体上限无关' };
}

// ---------------- validate 预检 ----------------

export type CheckStatus = 'within' | 'exceeded' | 'unknown';

export interface PreflightCheck {
  key: string;
  status: CheckStatus;
  used?: number;
  max?: number;
  over?: number;
  scope: string;
  source: LimitSource;
  scenePointer?: string;
  detail?: string;
  contributors?: unknown[];
  layers?: { kind: string; ids: string[]; state: string }[];
}

export interface PreflightInput {
  variant: string;
  scene: Record<string, any>;
  budget: DeliveryBudget;
  configured: boolean;
  accept?: { feature: string; action: string }[];
  map?: SourceMap;
  where?: WhereFn;
}

/** from-scene 对 motion 的处理：tick 取整、截到 duration、只保留严格递增。 */
function motionCount(e: any, duration: number): number {
  let last: number | undefined;
  let n = 0;
  for (const m of Array.isArray(e?.motion) ? e.motion : []) {
    const t = Math.min(Math.max(Math.round(Number(m?.tick) || 0), 0), duration);
    if (last !== undefined && t <= last) continue;
    last = t;
    n++;
  }
  return n;
}

export function preflight(inp: PreflightInput) {
  const { scene, budget, map, where } = inp;
  const base = { variant: inp.variant, target: budget.target, configured: inp.configured };
  if (budget.status !== 'known') {
    return { ...base, verdict: 'unknown' as const, reason: budget.reason, checks: [] as PreflightCheck[], suggestions: [] as Record<string, unknown>[], notChecked: [] as unknown[], note: '交付上限未知：不做导出预检，以 export 结果为准' };
  }
  const lim = Object.fromEntries(budget.limits.map((l) => [l.key, l]));
  const checks: PreflightCheck[] = [];
  const suggestions: Record<string, unknown>[] = [];
  const displays: any[] = Array.isArray(scene.displays) ? scene.displays : [];
  const emitters: any[] = Array.isArray(scene.emitters) ? scene.emitters : [];
  const duration = Number(scene.durationTicks) || 0;
  const accept = inp.accept ?? [];
  const groups = sceneLayerGroups(scene);
  const omitted = (f: string) => accept.some((a) => a.feature === f && a.action === 'omit');
  const support = budget.layers ?? layerSupport(undefined);

  const push = (key: string, used: number, extra: Partial<PreflightCheck> = {}): PreflightCheck | undefined => {
    const l = lim[key];
    if (!l) return undefined;
    const c: PreflightCheck = { key, status: used > l.max ? 'exceeded' : 'within', used, max: l.max, scope: l.scope, source: l.source, ...extra };
    if (c.status === 'exceeded') c.over = used - l.max;
    checks.push(c);
    return c;
  };

  // 实体：展示体 + （未知的）分层实体
  const byFile = groupBySource(scene, 'displays', map, where);
  const ent = push('entities', displays.length, { scenePointer: '/displays', contributors: byFile });
  if (ent) {
    if (groups.length) {
      const parts = groups.map((g) => {
        if (omitted(g.feature)) return { g, state: support.mode === 'unknown' ? 'unknown' : 'omitted', text: `${g.kind} 已确认 omit（交付里没有它${support.mode === 'unknown' ? '；但后端能力未知，export 会阻断' : ''}）` };
        const st = kindStatus(support, g.kind);
        if (st.status === 'exportable') return { g, state: 'exported', text: `${g.kind} 会由后端导出为实体（${st.source}），实例数取决于时间线（每个亮度段/循环轮次各占 1 个）` };
        if (st.status === 'not_exportable') return { g, state: 'blocked', text: `${g.kind} 不能导出（${st.source}），尚未在 targets.vanillaFx.accept 确认 omit，export 会先以 layer_not_exportable 拦下` };
        return { g, state: 'unknown', text: `${g.kind} 能否导出未知（${st.source}），尚未在 targets.vanillaFx.accept 确认，export 会阻断` };
      });
      const extraUnknown = parts.some((x) => x.state !== 'omitted');
      ent.detail = `场景有 x-layers：${parts.map((x) => x.text).join('；')}。${extraUnknown ? '分层实体会与展示体共用实体总额（亮度段/循环轮次各占 1 个），数量无法从场景静态得知，这里只计入展示体' : '全部分层已省略：实体数只来自展示体'}`;
      ent.layers = parts.map((x) => ({ kind: x.g.kind, ids: x.g.ids, state: x.state }));
      if (ent.status === 'within' && extraUnknown) ent.status = 'unknown';
    }
    if (ent.status === 'exceeded') suggestions.push({ check: 'entities', ...entityOptions(scene, displays.length, ent.max!, byFile) });
  }
  const mod = push('models', displays.length, { scenePointer: '/displays' });
  if (mod?.status === 'exceeded') suggestions.push({ check: 'models', need: `至少减少 ${mod.over} 个展示体`, options: [{ action: 'reduce_displays', byFile: byFile.map((g) => ({ file: g.file, count: g.count })) }] });

  const ps = push('particleSpecs', emitters.length, { scenePointer: '/emitters' });
  if (ps?.status === 'exceeded') {
    const ef = groupBySource(scene, 'emitters', map, where);
    ps.contributors = ef;
    suggestions.push({ check: 'particleSpecs', need: `至少减少 ${ps.over} 个发射器`, options: [{ action: 'merge_emitters', detail: '把分段的同类发射器合并成一个，用 motion 关键帧代替分段', byFile: ef.map((g) => ({ file: g.file, count: g.count })) }], notRelevant: '这是发射器条数，不是同屏粒子数：降低 count/lifetime 无效' });
  }

  const kfOver = displays.map((d, i) => ({ i, id: d?.id, n: Array.isArray(d?.keyframes) ? d.keyframes.length : 0 })).filter((x) => lim.keyframesPerEntity && x.n > lim.keyframesPerEntity.max);
  const kfMax = Math.max(0, ...displays.map((d) => (Array.isArray(d?.keyframes) ? d.keyframes.length : 0)));
  const kf = push('keyframesPerEntity', kfMax);
  if (kf?.status === 'exceeded') {
    kf.contributors = kfOver.map((x) => ({ scene: `/displays/${x.i}/keyframes`, id: x.id, count: x.n, source: locate(`/displays/${x.i}/keyframes`, map, where) }));
    suggestions.push({ check: 'keyframesPerEntity', need: `超限展示体各自降到 ≤${kf.max} 个关键帧`, options: [{ action: 'reduce_keyframe_density', detail: '降低采样密度，或把动画拆给多个展示体（注意实体总额）' }] });
  }

  const mcounts = emitters.map((e, i) => ({ i, id: e?.id, n: motionCount(e, duration) }));
  const mm = push('motionKeyframesPerEmitter', Math.max(0, ...mcounts.map((x) => x.n)));
  if (mm?.status === 'exceeded') {
    mm.contributors = mcounts.filter((x) => x.n > mm.max!).map((x) => ({ scene: `/emitters/${x.i}/motion`, id: x.id, count: x.n, source: locate(`/emitters/${x.i}/motion`, map, where) }));
    suggestions.push({ check: 'motionKeyframesPerEmitter', need: `motion 关键帧降到 ≤${mm.max}`, options: [{ action: 'reduce_motion_density' }] });
  }

  const dur = push('durationTicks', duration, { scenePointer: '/durationTicks' });
  if (dur?.status === 'exceeded') {
    dur.contributors = [{ scene: '/durationTicks', source: locate('/durationTicks', map, where) }];
    suggestions.push({ check: 'durationTicks', need: `durationTicks ≤ ${dur.max}`, options: [{ action: 'shorten', detail: '缩短作品或拆成多段交付' }] });
  }

  if (lim.localOffset) {
    const all: { scene: string; id?: unknown; value: number }[] = [];
    const big = (v: unknown) => (Array.isArray(v) ? Math.max(0, ...v.map((x) => Math.abs(Number(x) || 0))) : 0);
    displays.forEach((d, i) => (Array.isArray(d?.keyframes) ? d.keyframes : []).forEach((k: any, j: number) => all.push({ scene: `/displays/${i}/keyframes/${j}/translation`, id: d?.id, value: big(k?.translation) })));
    emitters.forEach((e, i) => {
      all.push({ scene: `/emitters/${i}/position`, id: e?.id, value: big(e?.position) });
      (Array.isArray(e?.motion) ? e.motion : []).forEach((m: any, j: number) => all.push({ scene: `/emitters/${i}/motion/${j}/offset`, id: e?.id, value: big(m?.offset) }));
    });
    const lo = push('localOffset', Math.max(0, ...all.map((f) => f.value)));
    if (lo?.status === 'exceeded') {
      const far = all.filter((f) => f.value > lo.max!).sort((a, b) => b.value - a.value);
      lo.contributors = far.slice(0, 10).map((f) => ({ ...f, source: locate(f.scene, map, where) }));
      if (far.length > 10) lo.detail = `共 ${far.length} 处超出，只列前 10`;
      suggestions.push({ check: 'localOffset', need: `各分量绝对值 ≤ ${lo.max}`, options: [{ action: 'recenter', detail: '整体平移到锚点附近（导出以施法者为锚点）' }] });
    }
  }

  const notChecked = budget.limits.filter((l) => !l.static).map((l) => ({ key: l.key, max: l.max, source: l.source, reason: l.appliesTo }));
  const blocked = checks.some((c) => c.status === 'exceeded');
  const unknown = checks.some((c) => c.status === 'unknown');
  const verdict = !inp.configured ? ('not_configured' as const) : blocked ? ('blocked' as const) : unknown ? ('unknown' as const) : ('no_known_blocker' as const);
  const note = !inp.configured
    ? '项目未配置 export：按默认目标列出预算，仅供参考'
    : blocked
      ? '预览仍可渲染；但直接 export 会因上述交付预算失败'
      : unknown
        ? '有无法静态确定的项（见 checks[].detail）：不能据此判断能否导出'
        : '静态可查的交付预算都没超；能力确认（targets.vanillaFx.accept）、播放指令数、build 与 verify 仍以 export 结果为准';
  return { ...base, verdict, checks, suggestions, notChecked, note };
}
