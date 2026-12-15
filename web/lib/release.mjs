// delivery/release 作品：呈现方式（仅草稿 / 按资源包渲染 / 未知）与分项验收记录（acceptance.json）的只读解读。
// 查看器不重新渲染、不推断结论；只按记录与当前文件的哈希对应关系“降级”，从不把记录抬成通过。

export const DIMENSIONS = [
  ['install', '安装'],
  ['playback', '播放'],
  ['visual', '视觉'],
  ['performance', '性能'],
  ['sound', '音效'],
];
export const DIM_STATUS_LABEL = {
  passed: '通过',
  failed: '未通过',
  partial: '部分通过',
  untested: '未测',
  not_applicable: '不适用',
  expired: '已过期',
  stale: '记录作废',
  unknown: '无法识别',
  unbound: '不对应当前版本',
};
const KNOWN_STATUS = new Set(['passed', 'failed', 'partial', 'untested', 'not_applicable', 'expired', 'stale']);
const ACCEPTANCE_SCHEMA = 'mcmodels.release-acceptance/1';
const ISO_TIME = /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}(:\d{2}(\.\d+)?)?(Z|[+-]\d{2}:?\d{2})$/;
const str = (v) => (typeof v === 'string' && v.trim() ? v.trim() : null);

export function isReleaseReport(report) {
  const kind = str(report?.source?.kind);
  return !!(kind?.startsWith('release') || (report?.release && typeof report.release === 'object') || report?.artifacts?.acceptance || report?.artifacts?.release);
}

/**
 * 呈现方式。只有字段齐全、互相一致、且预览视频与发布记录对应时才算“按资源包渲染”。
 * 未知模式一律不当作真实预览。
 */
export function describePresentation(report, { previewSha256 = null, releaseDoc = null } = {}) {
  const release = isReleaseReport(report);
  const declared = str(report?.presentation?.mode) ?? str(report?.render?.presentation);
  if (!release && !declared) return { release: false, mode: 'scene', trusted: false, label: '离线场景预览（studio 渲染器）', problems: [] };
  const render = report?.render && typeof report.render === 'object' ? report.render : {};
  if (declared === 'target-preview') {
    const problems = [];
    if (str(report?.presentation?.mode) !== 'target-preview') problems.push('report.presentation.mode 不是 target-preview');
    if (str(render.presentation) !== 'target-preview') problems.push('render.presentation 不是 target-preview');
    if (render.models !== 'resource-pack') problems.push(`render.models 应为 resource-pack，当前为 ${JSON.stringify(render.models ?? null)}`);
    if (render.legacySketchUsed !== false) problems.push('render.legacySketchUsed 不是 false（可能用了包围盒草图）');
    if (render.engine !== 'studio-fx-preview') problems.push(`render.engine 应为 studio-fx-preview，当前为 ${JSON.stringify(render.engine ?? null)}`);
    if (render.faithfulModels !== true) problems.push('render.faithfulModels 不是 true（模型解析有错误，画面可能有占位）');
    if (releaseDoc) {
      if (str(releaseDoc.presentation?.mode) !== 'target-preview') problems.push('release.json 记录的呈现方式不是 target-preview');
      const bound = str(releaseDoc.binding?.previewSha256)?.toLowerCase();
      if (!bound) problems.push('release.json 没有记录 preview.mp4 的哈希');
      else if (!previewSha256) problems.push('找不到 preview.mp4，无法与发布记录对应');
      else if (bound !== previewSha256) problems.push('preview.mp4 与 release.json 记录的不是同一个文件（预览被替换）');
    } else if (release) problems.push('没有 release.json，无法核对预览视频来自目标预览');
    return problems.length
      ? { release, mode: 'target-preview-unverified', trusted: false, label: '声明为按资源包渲染，但记录不一致，不予采信', problems }
      : { release, mode: 'target-preview', trusted: true, label: '按资源包渲染（目标预览：交付资源包里的真实模型 + 播放文件时间线）', problems: [], note: str(report?.presentation?.label) };
  }
  if (declared === 'legacy-scene-render' || (release && !declared)) {
    return { release, mode: 'draft', trusted: false, label: '仅草稿：渲染交付包 preview/*.scene.json 的包围盒色块草图，不代表真实模型外观', problems: [], implied: !declared };
  }
  return { release, mode: 'unknown', trusted: false, label: `未知呈现方式 ${JSON.stringify(declared)}：查看器不认识，不当作按资源包渲染`, problems: [`呈现方式 ${declared} 未登记`] };
}

/**
 * 解读 acceptance.json。ctx：{ sceneSha256, sceneShaActual, packages: [{sha256}], previewSha256, presentation, now,
 * fileHash(rel) → Promise<sha256|null> }。
 */
export async function readAcceptance(doc, ctx) {
  const out = { present: true, schema: str(doc?.schema), recognized: false, bound: false, overall: 'unknown', recordedOverall: null, recordedLabel: null, dims: [], problems: [], passed: false };
  if (!doc || typeof doc !== 'object' || Array.isArray(doc)) {
    out.problems.push('验收记录顶层不是对象，无法解读。');
    return out;
  }
  if (out.schema !== ACCEPTANCE_SCHEMA) {
    out.problems.push(`验收记录格式 ${JSON.stringify(out.schema)} 不认识（应为 ${ACCEPTANCE_SCHEMA}），不解读其中的结论。`);
    return out;
  }
  out.recognized = true;
  out.recordedOverall = str(doc.overall);
  out.recordedLabel = str(doc.overallLabel);
  const rel = doc.release && typeof doc.release === 'object' ? doc.release : {};
  out.release = { name: str(rel.name), version: str(rel.version) };

  const bind = [];
  const pkgSha = str(rel.packageSha256)?.toLowerCase();
  const sceneSha = str(rel.sceneSha256)?.toLowerCase();
  if (!pkgSha) bind.push('验收记录缺少 release.packageSha256。');
  else if (!ctx.packages.some((p) => p.sha256 === pkgSha)) bind.push(ctx.packages.length ? '验收记录对应的安装包不是当前的安装包（sha256 不同）。' : '验收记录绑定了安装包，但当前作品没有可用的安装包。');
  if (!sceneSha) bind.push('验收记录缺少 release.sceneSha256。');
  else if (sceneSha !== ctx.sceneSha256 || sceneSha !== ctx.sceneShaActual) bind.push('验收记录对应的场景与当前 scene.json / report.sceneSha256 不同。');
  // 与 studio-release verify 同口径：安装包与场景决定记录是否对应当前版本；预览视频（视觉对照对象）变了只作废视觉一项。
  // 只有目标预览 / 草稿真正混用时才整体不对应。
  const visualStale = [];
  const recordTarget = str(rel.presentation) === 'target-preview';
  const workTarget = ctx.presentation?.mode === 'target-preview' || ctx.presentation?.mode === 'target-preview-unverified';
  if (ctx.presentation?.mode === 'target-preview' || recordTarget) {
    if (recordTarget !== workTarget) bind.push('验收记录与作品的呈现方式不一致（目标预览 / 草稿混用）。');
    else {
      if (ctx.presentation?.mode !== 'target-preview') visualStale.push(`作品的目标预览不予采信（${(ctx.presentation?.problems ?? []).join('；') || '记录不一致'}）`);
      const pv = str(rel.previewSha256)?.toLowerCase();
      if (!pv) visualStale.push('验收记录没有登记对照的 preview.mp4 哈希');
      else if (pv !== ctx.previewSha256) visualStale.push('验收记录对照的 preview.mp4 不是当前文件（预览被替换或重新渲染）');
    }
  }
  out.bound = bind.length === 0;
  out.problems.push(...bind);
  if (visualStale.length) out.problems.push(`${visualStale.join('；')}：视觉结论作废，安装、播放等其余分项保留。`);

  // 记录文件：按批次登记的 sha256 逐个核对；缺失或改动则该批作废（stale）。私有记录只核对，不提供下载。
  const batchRecords = new Map();
  const badBatches = new Map();
  for (const b of Array.isArray(doc.batches) ? doc.batches : []) {
    const id = str(b?.id);
    for (const r of Array.isArray(b?.records) ? b.records : []) {
      const file = str(r?.file);
      if (!file) continue;
      const want = str(r?.sha256)?.toLowerCase();
      batchRecords.set(file, { want, batch: id, private: r?.private === true });
      const got = await ctx.fileHash(file);
      if (!want || got !== want) {
        const why = got == null ? '文件不存在或路径越界' : !want ? '没有登记 sha256' : '文件内容已改动';
        if (id) badBatches.set(id, [...(badBatches.get(id) ?? []), `${file.split('/').pop()}：${why}`]);
      }
    }
  }

  const soundApplicable = doc.soundApplicable !== false;
  const dims = doc.dimensions && typeof doc.dimensions === 'object' ? doc.dimensions : {};
  for (const [key, label] of DIMENSIONS) {
    const d = dims[key] && typeof dims[key] === 'object' ? dims[key] : null;
    const recorded = str(d?.status);
    const dim = { key, label, recorded, status: recorded ?? 'untested', note: str(d?.note), scope: Array.isArray(d?.scope) ? d.scope.map(str).filter(Boolean) : [], verifiedAt: str(d?.verifiedAt), expiresAt: str(d?.expiresAt), batch: str(d?.batch), why: null };
    if (!d) dim.why = '验收记录里没有这一项，按未测处理。';
    else if (!KNOWN_STATUS.has(recorded)) {
      dim.status = 'unknown';
      dim.why = `状态 ${JSON.stringify(d.status ?? null)} 无法识别，不算通过。`;
    } else if (recorded === 'not_applicable' && (key !== 'sound' || soundApplicable)) {
      dim.status = 'untested';
      dim.why = key === 'sound' ? '交付包含声音，音效不能标为不适用，按未测处理。' : '只有音效可以在交付包没有声音时标为不适用，按未测处理。';
    } else if (recorded !== 'untested' && recorded !== 'not_applicable') {
      if (dim.expiresAt) {
        const exp = ISO_TIME.test(dim.expiresAt) ? Date.parse(dim.expiresAt) : NaN;
        if (!Number.isFinite(exp) || exp <= ctx.now) {
          dim.status = 'expired';
          dim.why = Number.isFinite(exp) ? `证据已于 ${dim.expiresAt} 过期。` : `expiresAt ${JSON.stringify(dim.expiresAt)} 不是带时区的时间。`;
        }
      }
      if (dim.status !== 'expired' && dim.batch && badBatches.has(dim.batch)) {
        dim.status = 'stale';
        dim.why = `证据批次 ${dim.batch} 的记录有问题：${badBatches.get(dim.batch).join('；')}。`;
      }
      const recs = Array.isArray(d.records) ? d.records.map(str).filter(Boolean) : [];
      if (dim.status !== 'expired' && dim.status !== 'stale' && recorded === 'passed' && !recs.length) {
        dim.status = 'unknown';
        dim.why = '标为通过却没有引用任何记录，不算通过。';
      }
      if (dim.status !== 'expired' && dim.status !== 'stale' && recs.length) {
        const bad = [];
        for (const f of recs) {
          const known = batchRecords.get(f);
          const got = await ctx.fileHash(f);
          if (got == null) bad.push(`${f.split('/').pop()} 不存在`);
          else if (known?.want && known.want !== got) bad.push(`${f.split('/').pop()} 已改动`);
          else if (!known) bad.push(`${f.split('/').pop()} 不在任何证据批次里`);
        }
        if (bad.length) {
          dim.status = 'stale';
          dim.why = `引用的记录有问题：${bad.join('；')}。`;
        }
      }
    }
    if (!out.bound && dim.status !== 'untested') {
      dim.shown = dim.status;
      dim.status = 'unbound';
      dim.why = '验收记录不对应当前文件，这一项结论不适用于当前版本。';
    } else if (key === 'visual' && visualStale.length && dim.status !== 'untested') {
      dim.shown = dim.status;
      dim.status = 'unbound';
      dim.why = `视觉结论作废，不适用于当前预览：${visualStale.join('；')}。`;
    }
    out.dims.push(dim);
  }

  const st = out.dims.map((x) => x.status);
  const allPassed = out.dims.every((x) => x.status === 'passed' || (x.key === 'sound' && x.status === 'not_applicable'));
  if (!out.bound) out.overall = 'unbound';
  else if (allPassed && out.recordedOverall === 'passed') out.overall = 'passed';
  else if (allPassed) out.overall = 'pending_signoff';
  else if (st.includes('failed')) out.overall = 'failed';
  else if (st.every((x) => x === 'untested')) out.overall = 'untested';
  else out.overall = 'partial';
  if (out.recordedOverall === 'passed' && out.overall !== 'passed') out.problems.push('验收记录自称整体通过，但逐项核对后并未全部通过，按未整体验收显示。');
  out.passed = out.overall === 'passed';
  out.counts = {
    passed: st.filter((x) => x === 'passed').length,
    failed: st.filter((x) => x === 'failed').length,
    untested: st.filter((x) => x === 'untested').length,
    other: st.filter((x) => !['passed', 'failed', 'untested', 'not_applicable'].includes(x)).length,
  };
  return out;
}

export const OVERALL_LABEL = {
  passed: '整体验收通过',
  pending_signoff: '各项通过，待整体签收',
  failed: '有项目未通过，未整体验收',
  partial: '部分已测，未整体验收',
  untested: '尚未实机验收',
  unbound: '验收记录不对应当前版本',
  unknown: '验收记录无法解读',
};
