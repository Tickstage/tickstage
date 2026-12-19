import { readdirSync } from 'node:fs';
import path from 'node:path';
import { isDir, tryReadJson } from './util.ts';

export type LayerMode = 'reported' | 'unknown';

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
  other?: KindSupport;
  doc?: string;
}

export const layerFeature = (kind: string) => `layer.${kind.replace(/[^a-z_]/g, '_')}`;

const DECISIONS = new Set(['exported', 'approximated', 'omitted', 'blocked', 'empty']);
const EXPORTED = new Set(['exported', 'approximated']);

export function layerSupport(caps: unknown): LayerSupport {
  const c = caps as Record<string, any> | undefined;
  if (!c || typeof c !== 'object') return { mode: 'unknown', source: 'studio-fx capabilities', reason: 'studio-fx capabilities 不可用（后端缺失或输出不是 JSON）', kinds: [] };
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
      if (!k.exported) other = e;
    } else kinds.push(e);
  }
  return { mode: 'reported', source: 'studio-fx capabilities.layers', kinds, other, doc: typeof L.doc === 'string' ? L.doc : undefined };
}

export function kindStatus(s: LayerSupport, kind: string): { status: 'exportable' | 'not_exportable' | 'unknown'; source: string } {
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
  acceptEntry?: AcceptEntry;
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
  forward: string[];
}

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
  const forward = accept
    .filter(a => support.mode === 'reported' || !a.feature.startsWith('layer.'))
    .map((a) => (support.mode === 'reported' && a.reason ? `${a.feature}:${a.action}:${cleanReason(a.reason)}` : `${a.feature}:${a.action}`));
  return { support, items, problems, forward };
}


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

export function reconcileReport(scene: Record<string, any>, plan: LayerPlan, fromScene: any): { records: LayerRecord[]; problems: LayerProblem[] } {
  const problems: LayerProblem[] = [];
  const sceneLayers: any[] = Array.isArray(scene['x-layers']) ? scene['x-layers'] : [];
  if (plan.support.mode !== 'reported') {
    if (Array.isArray(fromScene?.layers) && fromScene.layers.length) {
      problems.push({ code: 'layer_report_mismatch', severity: 'error', kind: 'invalid', message: `capabilities 显示是未报告分层能力，但 from-scene 返回了 ${fromScene.layers.length} 条分层结论：能力报告与实际后端不一致`, hint: '确认 STUDIO_FX_BIN 指向的二进制与 capabilities 来自同一构建后重试' });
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
  draftEntities?: string[];
  draftLayers?: { scenePointer?: string; id?: string; kind?: string; status?: string; inputSha256?: string }[];
  degrade?: unknown[];
  applied?: string[];
}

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

export function checkPackage(facts: PackageFacts, records: LayerRecord[], displayCount: number | undefined): LayerProblem[] {
  const problems: LayerProblem[] = [];
  const displays = displayCount ?? facts.draftEntities?.length;
  const layerIds = records.filter((r) => EXPORTED.has(r.decision)).flatMap((r) => r.entities);
  const missing = layerIds.filter((id) => !facts.entities.includes(id));
  if (missing.length) problems.push({ code: 'layer_export_mismatch', severity: 'error', kind: 'invalid', message: `后端报告已导出的分层实体不在包里：${missing.slice(0, 8).join(', ')}`, hint: '交付包与 from-scene 报告不一致，不能交付' });
  if (displays !== undefined) {
    const expect = displays + layerIds.length;
    if (facts.entities.length !== expect) {
      const why = '包内实体与「展示体 + 已导出分层实例」对不上：可能有被记为省略的分层仍然进包';
      problems.push({ code: 'layer_export_mismatch', severity: 'error', kind: 'invalid', message: `包内实体 ${facts.entities.length} 个（${facts.entities.slice(0, 8).join(', ')}${facts.entities.length > 8 ? ' …' : ''}），应为展示体 ${displays} + 分层实例 ${layerIds.length} = ${expect}：${why}`, hint: '不能交付：同一份交付说明不能既写「省略」又把它打进包。检查 targets.vanillaFx.accept 的 layer.* 条目与 studio-fx 版本' });
    }
  }
  const omittedModels = new Set(records.filter((r) => !EXPORTED.has(r.decision)).flatMap((r) => r.itemModels));
  const leaked = facts.models.filter((m) => omittedModels.has(m));
  if (leaked.length) problems.push({ code: 'layer_export_mismatch', severity: 'error', kind: 'invalid', message: `已省略分层的模型出现在包里：${leaked.join(', ')}`, hint: '不能交付' });
  return problems;
}


export interface DegradeRecord {
  applied: AcceptEntry[];
  unused: AcceptEntry[];
  source: string;
}

export function splitDegrade(accept: AcceptEntry[], facts: PackageFacts): DegradeRecord {
  if (!facts.applied) return { applied: [], unused: [], source: '播放文件没有 notes：无法确认实际应用了哪些降级' };
  const set = new Set(facts.applied);
  const isApplied = (a: AcceptEntry) => set.has(a.feature);
  return { applied: accept.filter(isApplied), unused: accept.filter((a) => !isApplied(a)), source: 'package/effects/*.fxp.json notes' };
}


const acceptLine = (a: AcceptEntry) => `${a.feature}:${a.action}${a.reason === undefined ? '' : `:${a.reason}`}`;

export function normAccept(list: unknown): AcceptEntry[] {
  return (Array.isArray(list) ? list : []).map((a: any) => ({ feature: String(a?.feature), action: String(a?.action), ...(a?.reason === undefined || a?.reason === null ? {} : { reason: String(a.reason) }) }));
}

export function acceptDiff(recorded: unknown, current: unknown): { onlyRecorded: string[]; onlyCurrent: string[] } {
  const a = normAccept(recorded).map(acceptLine);
  const b = normAccept(current).map(acceptLine);
  return { onlyRecorded: a.filter((x) => !b.includes(x)).sort(), onlyCurrent: b.filter((x) => !a.includes(x)).sort() };
}

export const omittedLayerFeatures = (accept: unknown) => new Set(normAccept(accept).filter((a) => a.feature.startsWith('layer.') && a.action === 'omit').map((a) => a.feature));

export function packageContents(pkgRel: string, d: any, facts?: PackageFacts): Record<string, unknown> {
  const layers: LayerRecord[] = Array.isArray(d?.layers) ? d.layers : [];
  const entities: string[] = facts?.entities ?? [...(d?.entities?.displays ?? []), ...Object.values<string[]>(d?.entities?.layers ?? {}).flat()];
  const layerIds = new Set(layers.flatMap((l) => l.entities ?? []));
  const models: string[] = facts?.models ?? (Array.isArray(d?.models) ? d.models : []);
  const LIMIT = 32;
  const dg = facts?.applied ? splitDegrade(normAccept(d?.accepted), facts) : d?.degrade;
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

export function unusedDegradeProblem(rec: DegradeRecord, layers: LayerRecord[]): LayerProblem | undefined {
  if (!rec.unused.length) return undefined;
  const omittedKinds = layers.filter((l) => l.decision === 'omitted').map((l) => l.feature);
  const layerish = rec.unused.filter((a) => /^item_fx\./.test(a.feature));
  const both = layerish.length && omittedKinds.length
    ? `其中 ${layerish.map((a) => a.feature).join('、')} 只对导出的分层起作用，而 ${omittedKinds.join('、')} 已按 omit 省略：想让分层进包就删掉 omit；确实要省略就删掉这些确认`
    : '删掉这些确认，免得以后内容变化时被静默套用';
  return { code: 'accept_unused', severity: 'warning', kind: 'warning', message: `targets.vanillaFx.accept 里 ${rec.unused.map((a) => `${a.feature}:${a.action}`).join('、')} 在这次交付里没有用上（后端没有应用它们，交付说明不会把它们记为已降级）`, hint: both };
}
