/**
 * x-layers 导出：能力来自 studio-fx 自报（capabilities.layers 与 from-scene 的 layers[] 报告），不按提示文字或种类名猜。
 *
 * 三种模式：
 *   reported  capabilities.layers.kinds[] 逐种给出 exported；from-scene 返回逐层 decision / inputSha256 / stats
 *   legacy    capabilities 只有 target/features、没有 layers 字段：旧版二进制，from-scene 只读 core 场景、不带出分层
 *   unknown   capabilities 不可用或 layers 结构不认识：含 x-layers 的场景一律阻断
 *
 * targets.vanillaFx.accept 里的 layer.<kind>:omit 的含义（与后端约定一致）：交付包里不含该类分层的任何实体、模型与资源。
 * reported 模式原样转交后端并核对它确实省略；legacy 模式后端本来就不带出分层，同样核对包内没有多出的实体。
 */
import { readdirSync } from 'node:fs';
import path from 'node:path';
import { isDir, tryReadJson } from './util.ts';

export type LayerMode = 'reported' | 'legacy' | 'unknown';

export interface KindSupport {
  kind: string;
  feature: string;
  exported: boolean;
  level?: string;
}

export interface LayerSupport {
  mode: LayerMode;
  source: string;
  reason?: string;
  kinds: KindSupport[];
  /** capabilities.layers.kinds 里的「<其他>」通配项（只认 exported=false）。 */
  other?: KindSupport;
  doc?: string;
  /** legacy：后端 capabilities.features 列出的能力名（旧版拒绝不认识的 accept）。 */
  features?: string[];
}

export const layerFeature = (kind: string) => `layer.${kind.replace(/[^a-z_]/g, '_')}`;

const DECISIONS = new Set(['exported', 'approximated', 'omitted', 'blocked', 'empty']);
const EXPORTED = new Set(['exported', 'approximated']);

export function layerSupport(caps: unknown): LayerSupport {
  const c = caps as Record<string, any> | undefined;
  if (!c || typeof c !== 'object') return { mode: 'unknown', source: 'studio-fx capabilities', reason: 'studio-fx capabilities 不可用（后端缺失或输出不是 JSON）', kinds: [] };
  if (c.layers === undefined) {
    if (!Array.isArray(c.features)) return { mode: 'unknown', source: 'studio-fx capabilities', reason: 'capabilities 既没有 layers 也没有 features：不认识的后端', kinds: [] };
    return {
      mode: 'legacy', kinds: [], features: c.features.map((f: any) => String(f?.feature)),
      source: 'studio-fx capabilities（无 layers 字段：旧版二进制，from-scene 只读 core 场景）',
      reason: '旧版打包器不读取 x-layers：任何分层都不会进包，需要 layer.<kind>:omit 显式确认',
    };
  }
  const L = c.layers;
  if (!L || typeof L !== 'object' || !Array.isArray(L.kinds)) return { mode: 'unknown', source: 'studio-fx capabilities.layers', reason: 'capabilities.layers 结构不认识（缺 kinds 数组）', kinds: [] };
  const kinds: KindSupport[] = [];
  let other: KindSupport | undefined;
  for (const k of L.kinds) {
    if (!k || typeof k.kind !== 'string' || typeof k.feature !== 'string' || typeof k.exported !== 'boolean') {
      return { mode: 'unknown', source: 'studio-fx capabilities.layers', reason: `capabilities.layers.kinds 有不认识的条目：${JSON.stringify(k).slice(0, 120)}`, kinds: [] };
    }
    const e: KindSupport = { kind: k.kind, feature: k.feature, exported: k.exported, level: typeof k.level === 'string' ? k.level : undefined };
    if (k.kind.includes('<')) {
      // 通配项只用来确认「其他种类不导出」；声称其他种类可导出时无法知道它会怎样导出，不采信
      if (!k.exported) other = e;
    } else kinds.push(e);
  }
  return { mode: 'reported', source: 'studio-fx capabilities.layers', kinds, other, doc: typeof L.doc === 'string' ? L.doc : undefined };
}

/** 后端对该种类的结论：exportable / not_exportable / unknown（没有报告）。 */
export function kindStatus(s: LayerSupport, kind: string): { status: 'exportable' | 'not_exportable' | 'unknown'; source: string } {
  if (s.mode === 'legacy') return { status: 'not_exportable', source: s.source };
  if (s.mode !== 'reported') return { status: 'unknown', source: s.source };
  const f = layerFeature(kind);
  const hit = s.kinds.find((k) => k.kind === kind || k.feature === f);
  if (hit) return { status: hit.exported ? 'exportable' : 'not_exportable', source: `studio-fx capabilities.layers.kinds[${hit.kind}].exported=${hit.exported}` };
  if (s.other) return { status: 'not_exportable', source: `studio-fx capabilities.layers.kinds[${s.other.kind}]（未列出的种类）` };
  return { status: 'unknown', source: 'studio-fx capabilities.layers 没有列出该种类，也没有通配项' };
}

export interface SceneLayerGroup { kind: string; feature: string; ids: string[]; pointers: string[] }

export function sceneLayerGroups(scene: Record<string, any>): SceneLayerGroup[] {
  const out = new Map<string, SceneLayerGroup>();
  (Array.isArray(scene['x-layers']) ? scene['x-layers'] : []).forEach((l: any, i: number) => {
    const kind = String(l?.kind ?? 'unknown');
    const feature = layerFeature(kind);
    const e = out.get(feature) ?? { kind, feature, ids: [], pointers: [] };
    e.ids.push(String(l?.id ?? i));
    e.pointers.push(`/x-layers/${i}`);
    out.set(feature, e);
  });
  return [...out.values()];
}

export interface AcceptEntry { feature: string; action: string; reason?: string }

export interface LayerProblem {
  code: string;
  severity: 'error' | 'warning';
  pointer?: string;
  feature?: string;
  message: string;
  hint: string;
  /** 阻断类问题：可粘贴的 accept 条目。 */
  acceptEntry?: AcceptEntry;
  /** blocked：确认/改内容即可；invalid：请求本身与后端矛盾或不合法。 */
  kind: 'blocked' | 'invalid' | 'warning';
}

export interface LayerPlanItem extends SceneLayerGroup {
  request: 'omit' | 'export';
  reason?: string;
  support: ReturnType<typeof kindStatus>;
}

export interface LayerPlan {
  support: LayerSupport;
  items: LayerPlanItem[];
  problems: LayerProblem[];
  /** 转交给后端的 accept（legacy 去掉 layer.*；reported 带上原因）。 */
  forward: string[];
}

/** 原因里的逗号会被后端当成下一条 accept 的分隔：换成全角。 */
const cleanReason = (r: string) => r.replace(/[,\r\n]+/g, '，').trim();

export function planLayers(scene: Record<string, any>, accept: AcceptEntry[], support: LayerSupport): LayerPlan {
  const groups = sceneLayerGroups(scene);
  const problems: LayerProblem[] = [];
  const layerAccepts = accept.filter((a) => a.feature.startsWith('layer.'));
  for (const a of layerAccepts) {
    if (a.action !== 'omit') {
      problems.push({ code: 'layer_accept_invalid', severity: 'error', kind: 'invalid', feature: a.feature, message: `targets.vanillaFx.accept 的 ${a.feature}:${a.action} 不成立：分层只能整类省略（omit），不能 ${a.action}`, hint: `想让该分层进包就删掉这条确认；想不进包就改成 {"feature":"${a.feature}","action":"omit","reason":"…"}` });
    } else if (!groups.some((g) => g.feature === a.feature)) {
      problems.push({ code: 'layer_accept_unused', severity: 'warning', kind: 'warning', feature: a.feature, message: `targets.vanillaFx.accept 确认省略 ${a.feature}，但场景里没有这类分层：该确认不起作用`, hint: '删掉这条确认，免得以后加入该分层时被静默省略' });
    }
  }
  const items: LayerPlanItem[] = groups.map((g) => {
    const omit = layerAccepts.find((a) => a.feature === g.feature && a.action === 'omit');
    return { ...g, request: omit ? 'omit' : 'export', reason: omit?.reason, support: kindStatus(support, g.kind) };
  });
  if (items.length && support.mode === 'unknown') {
    for (const it of items) {
      problems.push({ code: 'layer_capability_unknown', severity: 'error', kind: 'blocked', pointer: it.pointers[0], feature: it.feature, message: `无法确认 studio-fx 怎样处理分层 ${it.kind}（${it.ids.join(', ')}）：${support.reason}`, hint: '重建或更新 studio-fx（BUILD_HINTS.studioFx），用 capabilities 工具确认 targets 的 layers 报告后再 export；不按猜测导出' });
    }
  } else {
    for (const it of items) {
      if (it.request === 'omit') continue;
      if (it.support.status === 'not_exportable') {
        problems.push({
          code: 'layer_not_exportable', severity: 'error', kind: 'blocked', pointer: it.pointers[0], feature: it.feature,
          message: `分层 ${it.kind}（${it.ids.join(', ')}）不能进入导出包（来源：${it.support.source}）：它只在预览渲染里出现`,
          hint: `如果可以接受交付物里缺这一层，在 targets.vanillaFx.accept 加入 {"feature":"${it.feature}","action":"omit","reason":"…"}；否则换用后端能导出的分层种类（capabilities 的 targets 导出 layers）`,
          acceptEntry: { feature: it.feature, action: 'omit', reason: '<填写为什么可以接受>' },
        });
      } else if (it.support.status === 'unknown') {
        problems.push({ code: 'layer_capability_unknown', severity: 'error', kind: 'blocked', pointer: it.pointers[0], feature: it.feature, message: `studio-fx 没有报告分层种类 ${it.kind} 能否导出（${it.support.source}）：默认阻断`, hint: `更新 studio-fx；或在 targets.vanillaFx.accept 加入 {"feature":"${it.feature}","action":"omit","reason":"…"} 明确不进包`, acceptEntry: { feature: it.feature, action: 'omit', reason: '<填写为什么可以接受>' } });
      }
    }
  }
  if (support.mode === 'legacy') {
    for (const a of accept) {
      if (a.feature.startsWith('layer.') || support.features!.includes(a.feature)) continue;
      problems.push({ code: 'accept_unknown_to_backend', severity: 'warning', kind: 'warning', feature: a.feature, message: `旧版打包器不认识 ${a.feature}（capabilities.features 没有它），不转交（转交会被旧版以 unknown_reference 拒绝）；内容若真用到它，旧版会在 from-scene/check 阶段自己报出`, hint: '保持旧版时这条确认不起作用；需要它（例如导出 item-fx 分层）就换用新版 studio-fx' });
    }
  }
  const forward = accept
    .filter((a) => (support.mode === 'reported' ? true : !a.feature.startsWith('layer.') && (support.mode !== 'legacy' || support.features!.includes(a.feature))))
    .map((a) => (support.mode === 'reported' && a.reason ? `${a.feature}:${a.action}:${cleanReason(a.reason)}` : `${a.feature}:${a.action}`));
  return { support, items, problems, forward };
}

// ---------------- from-scene 报告与实际产物核对 ----------------

export interface LayerRecord {
  id: string;
  kind: string;
  feature: string;
  scenePointer: string;
  requested: 'omit' | 'export';
  decision: string;
  reason?: string;
  inputSha256?: string;
  resources: { role: string; sha256: string; files?: number; to?: string }[];
  entities: string[];
  itemModels: string[];
  approximations: { feature: string; decision: string }[];
  stats?: Record<string, unknown>;
}

/** from-scene 的 layers[] 与场景 x-layers 逐条对应；不对应或 decision 不认识就报 problem。 */
export function reconcileReport(scene: Record<string, any>, plan: LayerPlan, fromScene: any): { records: LayerRecord[]; problems: LayerProblem[] } {
  const problems: LayerProblem[] = [];
  const sceneLayers: any[] = Array.isArray(scene['x-layers']) ? scene['x-layers'] : [];
  if (plan.support.mode !== 'reported') {
    if (Array.isArray(fromScene?.layers) && fromScene.layers.length) {
      problems.push({ code: 'layer_report_mismatch', severity: 'error', kind: 'invalid', message: `capabilities 显示是不报告分层的旧版打包器，但 from-scene 返回了 ${fromScene.layers.length} 条分层结论：能力报告与实际后端不一致`, hint: '确认 STUDIO_FX_BIN 指向的二进制与 capabilities 来自同一构建后重试' });
    }
    return { records: [], problems };
  }
  if (!sceneLayers.length) return { records: [], problems };
  const rep: any[] = Array.isArray(fromScene?.layers) ? fromScene.layers : [];
  if (fromScene?.sceneExtensions?.checked !== true) {
    problems.push({ code: 'layer_report_mismatch', severity: 'error', kind: 'invalid', message: 'from-scene 没有确认读取了原始场景的 x- 扩展（sceneExtensions.checked≠true）：不能担保分层没有被静默丢弃', hint: '更新 studio-fx 后重试' });
  }
  const records: LayerRecord[] = [];
  sceneLayers.forEach((l: any, i: number) => {
    const ptr = `/x-layers/${i}`;
    const kind = String(l?.kind ?? 'unknown');
    const feature = layerFeature(kind);
    const it = plan.items.find((x) => x.feature === feature);
    const r = rep.filter((x) => x?.scenePointer === ptr);
    if (r.length !== 1) {
      problems.push({ code: 'layer_report_mismatch', severity: 'error', kind: 'invalid', pointer: ptr, feature, message: `from-scene 对分层 ${ptr}（${kind} ${l?.id ?? ''}）给出 ${r.length} 条结论（应恰好 1 条）：无法确认它是否进包`, hint: '后端报告与场景对不上，属于后端问题：附上 export 返回值报告；不要用 omit 掩盖' });
      return;
    }
    const x = r[0];
    const decision = String(x.decision);
    if (!DECISIONS.has(decision)) {
      problems.push({ code: 'layer_report_mismatch', severity: 'error', kind: 'invalid', pointer: ptr, feature, message: `from-scene 对分层 ${ptr} 给出不认识的 decision "${decision}"：默认阻断`, hint: '更新 studio-agent 以认识该结论，或换回已知版本的 studio-fx' });
      return;
    }
    const requested = it?.request ?? 'export';
    if (decision === 'blocked' && fromScene?.ok === true) {
      problems.push({ code: 'layer_report_mismatch', severity: 'error', kind: 'invalid', pointer: ptr, feature, message: `from-scene 成功，却把分层 ${l?.id ?? i} 记为 blocked：无法确认它是否进包`, hint: '后端报告自相矛盾，默认阻断；更新 studio-fx' });
    }
    if (requested === 'omit' && EXPORTED.has(decision)) {
      problems.push({ code: 'layer_omit_ignored', severity: 'error', kind: 'invalid', pointer: ptr, feature, message: `targets.vanillaFx.accept 要求省略 ${feature}，但后端仍把分层 ${l?.id ?? i} 导出进包（decision=${decision}）：不能一边记「已省略」一边把它打进包`, hint: `想要它进包：删掉 targets.vanillaFx.accept 里的 {"feature":"${feature}","action":"omit"}；想省略：这是后端没有遵守 omit，更新 studio-fx 后重试` });
    }
    if (requested === 'export' && decision === 'omitted') {
      problems.push({ code: 'layer_report_mismatch', severity: 'error', kind: 'invalid', pointer: ptr, feature, message: `没有确认省略 ${feature}，后端却报告分层 ${l?.id ?? i} 已省略：交付会缺这一层而没有任何确认`, hint: `若可接受，在 targets.vanillaFx.accept 加 {"feature":"${feature}","action":"omit","reason":"…"}；否则检查后端` });
    }
    if (requested === 'export' && EXPORTED.has(decision) && it?.support.status !== 'exportable') {
      problems.push({ code: 'layer_report_mismatch', severity: 'error', kind: 'invalid', pointer: ptr, feature, message: `capabilities 说 ${feature} 不能导出（${it?.support.source}），from-scene 却导出了它：能力报告与实际不一致`, hint: '确认 capabilities 与 from-scene 来自同一个 studio-fx 构建' });
    }
    const stats = x.stats && typeof x.stats === 'object' ? x.stats : undefined;
    const inst: any[] = Array.isArray(stats?.instances) ? stats.instances : [];
    records.push({
      id: String(x.id ?? l?.id ?? i), kind, feature, scenePointer: ptr, requested, decision,
      reason: x.reason ?? undefined,
      inputSha256: typeof x.inputSha256 === 'string' ? x.inputSha256 : undefined,
      resources: (Array.isArray(x.resources) ? x.resources : []).map((q: any) => ({ role: String(q.role), sha256: String(q.sha256), ...(q.files !== undefined ? { files: q.files } : {}), ...(q.to ? { to: String(q.to) } : {}) })),
      entities: inst.map((q) => String(q.id)),
      itemModels: Array.isArray(stats?.itemModels) ? stats.itemModels.map(String) : [],
      approximations: (Array.isArray(x.features) ? x.features : []).filter((f: any) => f?.decision === 'approximated').map((f: any) => ({ feature: String(f.feature), decision: String(f.decision) })),
      stats: stats ? pickStats(stats) : undefined,
    });
    if (EXPORTED.has(decision) && typeof stats?.entityInstances === 'number' && stats.entityInstances !== inst.length) {
      problems.push({ code: 'layer_report_mismatch', severity: 'error', kind: 'invalid', pointer: ptr, feature, message: `分层 ${l?.id ?? i} 报告 ${stats.entityInstances} 个实体实例，但只列出 ${inst.length} 个：无法逐个核对`, hint: '后端报告不完整，更新 studio-fx' });
    }
  });
  const extra = rep.filter((x) => !sceneLayers.some((_, i) => x?.scenePointer === `/x-layers/${i}`));
  if (extra.length) problems.push({ code: 'layer_report_mismatch', severity: 'error', kind: 'invalid', message: `from-scene 报告了场景里没有的分层 ${extra.map((x) => x?.scenePointer).join(', ')}`, hint: '后端报告与场景对不上' });
  return { records, problems };
}

function pickStats(s: Record<string, any>): Record<string, unknown> {
  const out: Record<string, unknown> = {};
  for (const k of ['entityInstances', 'ops', 'maxError', 'maxStartLag', 'maxSubtickTiming', 'maxShear', 'maxDisplayLayerSpread', 'maxBrightnessPairGap', 'displayContextsBaked', 'animatedTextures']) if (s[k] !== undefined) out[k] = s[k];
  return out;
}

export interface PackageFacts {
  effect?: string;
  entities: string[];
  models: string[];
  /** 源草稿里的展示体实体（from-scene 由 displays 生成）。 */
  draftEntities?: string[];
  draftLayers?: { scenePointer?: string; id?: string; kind?: string; status?: string; inputSha256?: string }[];
  degrade?: unknown[];
  /** 播放文件 notes：后端实际应用的降级（omitted / approximated 能力名）。 */
  applied?: string[];
}

/** 读交付目录（package/effects/*.fxp.json 与 source/*.fx.json）的实际内容。 */
export function packageFacts(pkgRoot: string): PackageFacts | undefined {
  const eff = path.join(pkgRoot, 'package', 'effects');
  if (!isDir(eff)) return undefined;
  const fxps = readdirSync(eff).filter((f) => f.endsWith('.fxp.json')).sort();
  if (fxps.length !== 1) return undefined;
  const fxp = tryReadJson<any>(path.join(eff, fxps[0]));
  if (!fxp) return undefined;
  const facts: PackageFacts = {
    effect: fxp.effect?.id,
    entities: (Array.isArray(fxp.entities) ? fxp.entities : []).map((e: any) => String(e.id)),
    models: (Array.isArray(fxp.models) ? fxp.models : []).map(String),
    ...(fxp.notes && typeof fxp.notes === 'object' ? { applied: [...(fxp.notes.omitted ?? []), ...(fxp.notes.approximated ?? [])].map(String) } : {}),
  };
  const src = path.join(pkgRoot, 'source');
  const drafts = isDir(src) ? readdirSync(src).filter((f) => f.endsWith('.fx.json')) : [];
  if (drafts.length === 1) {
    const d = tryReadJson<any>(path.join(src, drafts[0]));
    if (d) {
      facts.draftEntities = (Array.isArray(d.entities) ? d.entities : []).map((e: any) => String(e.id));
      facts.draftLayers = Array.isArray(d.layers) ? d.layers.map((l: any) => ({ scenePointer: l.scenePointer, id: l.id, kind: l.kind, status: l.status ?? 'export', inputSha256: l.inputSha256 })) : [];
      facts.degrade = Array.isArray(d.degrade) ? d.degrade : [];
    }
  }
  return facts;
}

/**
 * 包内实际实体 = 展示体实体 + 已导出分层的实例；省略/空的分层不得留下实体。
 * displayCount 未知（verify 时无场景）时用源草稿的 entities。
 */
export function checkPackage(facts: PackageFacts, records: LayerRecord[], displayCount: number | undefined, mode: LayerMode): LayerProblem[] {
  const problems: LayerProblem[] = [];
  const displays = displayCount ?? facts.draftEntities?.length;
  const layerIds = records.filter((r) => EXPORTED.has(r.decision)).flatMap((r) => r.entities);
  const missing = layerIds.filter((id) => !facts.entities.includes(id));
  if (missing.length) problems.push({ code: 'layer_export_mismatch', severity: 'error', kind: 'invalid', message: `后端报告已导出的分层实体不在包里：${missing.slice(0, 8).join(', ')}`, hint: '交付包与 from-scene 报告不一致，不能交付' });
  if (displays !== undefined) {
    const expect = displays + layerIds.length;
    if (facts.entities.length !== expect) {
      const why = mode === 'legacy' ? '旧版打包器按约定不带出分层，但包里多出了实体：后端实际行为与能力报告不符' : '包内实体与「展示体 + 已导出分层实例」对不上：可能有被记为省略的分层仍然进包';
      problems.push({ code: 'layer_export_mismatch', severity: 'error', kind: 'invalid', message: `包内实体 ${facts.entities.length} 个（${facts.entities.slice(0, 8).join(', ')}${facts.entities.length > 8 ? ' …' : ''}），应为展示体 ${displays} + 分层实例 ${layerIds.length} = ${expect}：${why}`, hint: '不能交付：同一份交付说明不能既写「省略」又把它打进包。检查 targets.vanillaFx.accept 的 layer.* 条目与 studio-fx 版本' });
    }
  }
  const omittedModels = new Set(records.filter((r) => !EXPORTED.has(r.decision)).flatMap((r) => r.itemModels));
  const leaked = facts.models.filter((m) => omittedModels.has(m));
  if (leaked.length) problems.push({ code: 'layer_export_mismatch', severity: 'error', kind: 'invalid', message: `已省略分层的模型出现在包里：${leaked.join(', ')}`, hint: '不能交付' });
  return problems;
}

// ---------------- capabilities：分层导出说明与可实跑范例 ----------------

/** 范例资源（examples/item-fx）与它实测需要确认的近似项；由 .layer-export-test 按这些步骤实跑核对。 */
const EXAMPLE_ACCEPT: AcceptEntry[] = [
  { feature: 'item_fx.brightness_pair', action: 'approximate', reason: '范例：echo 实体 block≠sky，插件取较大值' },
  { feature: 'item_fx.spawn_lag', action: 'approximate', reason: '范例：亮度变化重生实体的首 tick 滞后可接受' },
  { feature: 'item_fx.texture_animation', action: 'approximate', reason: '范例：动画贴图按客户端时钟播放可接受' },
  { feature: 'particle.alpha_fade', action: 'omit', reason: '范例：粒子透明度渐变需要 Mod' },
  { feature: 'particle.color_end', action: 'approximate', reason: '范例：颜色渐变用 dust_color_transition 近似' },
  { feature: 'particle.lifetime', action: 'approximate', reason: '范例：粒子寿命由原版类型决定' },
  { feature: 'particle.motion', action: 'approximate', reason: '范例：粒子物理由原版决定' },
  { feature: 'scene.blocks', action: 'omit', reason: '范例：石台只用于预览' },
];

export const EXAMPLE_LAYERS = [
  { kind: 'item-fx', id: 'ripple', pack: '../assets/pack', timeline: '../assets/ripple.timeline.json' },
  { kind: 'item-fx', id: 'late', pack: '../assets/pack', timeline: '../assets/ripple.timeline.json', startTick: 40 },
];

export function exampleSteps(project: string, studioRoot: string): { tool?: string; args?: Record<string, unknown>; shell?: string[]; note?: string }[] {
  const src = path.join(studioRoot, 'examples', 'item-fx');
  return [
    { tool: 'create_project', args: { dir: project, example: 'lantern-orbit' } },
    { shell: ['mkdir', '-p', `${project}/assets`], note: '工具层不复制二进制资源，由宿主执行；分层引用必须在项目目录内' },
    { shell: ['cp', '-R', path.join(src, 'crystal_ripple_pack'), `${project}/assets/pack`] },
    { shell: ['cp', path.join(src, 'crystal_ripple.timeline.json'), `${project}/assets/ripple.timeline.json`] },
    { tool: 'patch_json', args: { project, file: 'scene/base.json', ops: [{ op: 'set', pointer: '/x-layers', value: EXAMPLE_LAYERS }] } },
    { tool: 'patch_json', args: { project, file: 'tickstage.project.json', ops: [{ op: 'set', pointer: '/targets/vanillaFx/accept', value: EXAMPLE_ACCEPT }] } },
    { tool: 'export', args: { project } },
    { tool: 'verify_package', args: { project, package: '<export 返回的 package>' } },
  ];
}

const shq = (s: string) => (/^[\w./@:+-]+$/.test(s) ? s : `'${s.replace(/'/g, `'\\''`)}'`);

export function layerExportGuide(caps: unknown, studioRoot: string): Record<string, unknown> {
  const s = layerSupport(caps);
  const out: Record<string, unknown> = {
    mode: s.mode,
    source: s.source,
    ...(s.reason ? { reason: s.reason } : {}),
    kinds: s.kinds.map((k) => ({ kind: k.kind, feature: k.feature, exported: k.exported, level: k.level })),
    ...(s.other ? { otherKinds: { exported: false, source: `capabilities.layers.kinds[${s.other.kind}]` } } : {}),
    omit: 'targets.vanillaFx.accept 的 {"feature":"layer.<kind>","action":"omit","reason":"…"} 表示交付包里没有该类分层（实体、模型、资源都没有）。export 把它转交后端并核对后端 decision=omitted 与包内实体；后端仍把它打进包时拒绝交付',
    rules: [
      '后端报告可导出（exported=true）且没有 omit 的分层会进包：实体按时间线的亮度段/循环轮次生成，计入实体总额；所需近似项由 export 以 blocked + acceptTemplate 给出',
      '后端报告不能导出、没有报告的种类、capabilities 读不到：默认阻断，只能 omit 或换种类',
      '旧版打包器（capabilities 无 layers 字段）：分层一律不进包，必须 omit；export 核对包内实体只来自展示体',
      '没有 displays 的纯分层作品可以导出（只要至少一层被导出）',
      'delivery.json.layers[] 记录每层的请求、后端 decision、inputSha256（层 JSON + 资源内容）、资源、实体与模型；verify_package 逐项复核',
      'report 只在包与该版本的导出视图、当前 export 配置（含 omit 意图与原因）、逐层依赖哈希、目录键、包内实际实体/模型都对得上且独立复核通过时才标 exported/packageVerified；对不上或依据不足时 packageBinding 给出逐包原因，不标绿、不自动导出',
    ],
  };
  const st = kindStatus(s, 'item-fx');
  const assets = path.join(studioRoot, 'examples', 'item-fx');
  if (st.status !== 'exportable') {
    out.example = { available: false, reason: `当前 studio-fx 不导出 item-fx 分层（${st.source}）：没有可实跑的分层导出范例` };
  } else if (!isDir(path.join(assets, 'crystal_ripple_pack'))) {
    out.example = { available: false, reason: `范例资源 ${assets}/crystal_ripple_pack 不存在` };
  } else {
    const steps = exampleSteps('lp', studioRoot);
    out.example = {
      available: true,
      what: 'lantern-orbit 范例 + 2 条 item-fx 分层（ripple、late）：交付包含 1 个展示体实体 lantern 与每层 3 个分层实例',
      expect: { entities: ['lantern', 'ripple_ripple', 'ripple_echo', 'ripple_ripple_2', 'late_ripple', 'late_echo', 'late_ripple_2'], layers: { ripple: 'approximated', late: 'approximated' } },
      steps,
      cli: steps.map((x) => (x.shell ? x.shell.map(shq).join(' ') : `node ${shq(path.join(studioRoot, 'agent/src/cli.ts'))} ${x.tool} --json ${shq(JSON.stringify(x.args))}`)),
      cwd: '在要建项目的工作区目录下逐行执行（--root 缺省为当前目录）；verify_package 的 package 取 export 输出的 package',
      verifiedBy: 'agent/.layer-export-test/layer-export.test.ts「capabilities 给出的范例按步骤实跑可导出」',
      omitVariant: '想要交付里没有分层：在 targets.vanillaFx.accept 追加 {"feature":"layer.item_fx","action":"omit","reason":"…"}，包内只剩 lantern',
    };
  }
  return out;
}

export interface DegradeRecord {
  /** 后端实际应用（播放文件 notes）或 agent 代为执行（legacy 的 layer.* omit）的确认。 */
  applied: AcceptEntry[];
  /** 请求了但内容里没有用上的确认（后端 degrade_unused）。 */
  unused: AcceptEntry[];
  source: string;
}

/** 请求的 accept 按实际产物分成「已应用 / 未用上」。applied 读不到时如实标记，不按请求推断。 */
export function splitDegrade(accept: AcceptEntry[], facts: PackageFacts, mode: LayerMode): DegradeRecord {
  if (!facts.applied) return { applied: [], unused: [], source: '播放文件没有 notes：无法确认实际应用了哪些降级' };
  const set = new Set(facts.applied);
  const isApplied = (a: AcceptEntry) => set.has(a.feature) || (mode === 'legacy' && a.feature.startsWith('layer.') && a.action === 'omit');
  return { applied: accept.filter(isApplied), unused: accept.filter((a) => !isApplied(a)), source: mode === 'legacy' ? 'package/effects/*.fxp.json notes（layer.* omit 由 agent 按旧版约定执行）' : 'package/effects/*.fxp.json notes' };
}

// ---------------- 导出意图（targets.vanillaFx.accept）比较与交付内容摘要 ----------------

const acceptLine = (a: AcceptEntry) => `${a.feature}:${a.action}${a.reason === undefined ? '' : `:${a.reason}`}`;

export function normAccept(list: unknown): AcceptEntry[] {
  return (Array.isArray(list) ? list : []).map((a: any) => ({ feature: String(a?.feature), action: String(a?.action), ...(a?.reason === undefined || a?.reason === null ? {} : { reason: String(a.reason) }) }));
}

/** 两份 accept 的差（与顺序无关；原因也算意图的一部分）。 */
export function acceptDiff(recorded: unknown, current: unknown): { onlyRecorded: string[]; onlyCurrent: string[] } {
  const a = normAccept(recorded).map(acceptLine);
  const b = normAccept(current).map(acceptLine);
  return { onlyRecorded: a.filter((x) => !b.includes(x)).sort(), onlyCurrent: b.filter((x) => !a.includes(x)).sort() };
}

/** 意图里显式省略的分层能力名（layer.<kind>:omit）。 */
export const omittedLayerFeatures = (accept: unknown) => new Set(normAccept(accept).filter((a) => a.feature.startsWith('layer.') && a.action === 'omit').map((a) => a.feature));

/**
 * export / verify_package / report 共用的可机读交付摘要：逐层结论、实际实体、模型、降级与文件指针。
 * 给了 facts（读自包内播放文件）时实体、模型与已应用降级以包内实际内容为准，否则来自 delivery.json。
 */
export function packageContents(pkgRel: string, d: any, facts?: PackageFacts): Record<string, unknown> {
  const layers: LayerRecord[] = Array.isArray(d?.layers) ? d.layers : [];
  const entities: string[] = facts?.entities ?? [...(d?.entities?.displays ?? []), ...Object.values<string[]>(d?.entities?.layers ?? {}).flat()];
  const layerIds = new Set(layers.flatMap((l) => l.entities ?? []));
  const models: string[] = facts?.models ?? (Array.isArray(d?.models) ? d.models : []);
  const LIMIT = 32;
  const mode = d?.layerSupport?.mode as LayerMode | undefined;
  const dg = facts?.applied ? splitDegrade(normAccept(d?.accepted), facts, mode ?? 'reported') : d?.degrade;
  const fmt = (a: AcceptEntry) => `${a.feature}:${a.action}`;
  return {
    source: facts ? '包内实际内容（package/effects/*.fxp.json 与 source/*.fx.json）' : 'delivery.json',
    layers: layers.map((l) => ({
      id: l.id, kind: l.kind, scenePointer: l.scenePointer, requested: l.requested, decision: l.decision,
      inputSha256: l.inputSha256,
      entities: facts ? (l.entities ?? []).filter((e) => facts.entities.includes(e)) : l.entities ?? [],
      itemModels: (l.itemModels ?? []).length,
      approximations: (l.approximations ?? []).map((a) => a.feature),
    })),
    entities: { total: entities.length, displays: entities.filter((e) => !layerIds.has(e)), layerInstances: entities.filter((e) => layerIds.has(e)) },
    models: { count: models.length, list: models.slice(0, LIMIT), ...(models.length > LIMIT ? { truncated: true } : {}) },
    degrade: dg ? { applied: (dg.applied ?? []).map(fmt), unused: (dg.unused ?? []).map(fmt) } : undefined,
    files: { delivery: `${pkgRel}/delivery.json`, playback: `${pkgRel}/package/effects/`, draft: `${pkgRel}/source/` },
  };
}

/** 未用上的确认：从记录生成（缓存命中也给出），提示两个方向的纠正。 */
export function unusedDegradeProblem(rec: DegradeRecord, layers: LayerRecord[]): LayerProblem | undefined {
  if (!rec.unused.length) return undefined;
  const omittedKinds = layers.filter((l) => l.decision === 'omitted').map((l) => l.feature);
  const layerish = rec.unused.filter((a) => /^item_fx\./.test(a.feature));
  const both = layerish.length && omittedKinds.length
    ? `其中 ${layerish.map((a) => a.feature).join('、')} 只对导出的分层起作用，而 ${omittedKinds.join('、')} 已按 omit 省略：想让分层进包就删掉 omit；确实要省略就删掉这些确认`
    : '删掉这些确认，免得以后内容变化时被静默套用';
  return { code: 'accept_unused', severity: 'warning', kind: 'warning', message: `targets.vanillaFx.accept 里 ${rec.unused.map((a) => `${a.feature}:${a.action}`).join('、')} 在这次交付里没有用上（后端没有应用它们，交付说明不会把它们记为已降级）`, hint: both };
}
