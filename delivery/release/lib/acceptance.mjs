// 实机验收：按维度分别记录，证据只追加不覆盖。工具只会降级结论，绝不替人填“通过”。
import fs from 'node:fs/promises';
import path from 'node:path';
import { HEX64, ISO_TIME, Issues, isObj, parseJson, privacyHits, readFileOr, sha256, stableJson, str } from './util.mjs';

export const DIMENSIONS = ['install', 'playback', 'visual', 'performance', 'sound'];
export const DIMENSION_LABEL = { install: '安装与资源包加载', playback: '实机播放', visual: '视觉一致性（对照离线预览）', performance: '性能', sound: '音效' };
const STATUSES = new Set(['passed', 'failed', 'partial', 'untested', 'not_applicable']);
export const STATUS_LABEL = { passed: '通过', failed: '未通过', partial: '部分通过', untested: '未测', not_applicable: '不适用', expired: '证据已过期', stale: '证据失效' };
export const OVERALL_LABEL = { passed: '整体验收通过', failed: '有维度未通过，未整体验收', partial: '部分已测，未整体验收', pending_signoff: '各维度已通过，但缺少明确的整体通过结论', untested: '未做实机验收' };
const RECORD_KINDS = new Set(['log', 'screenshot', 'checklist', 'data', 'video', 'report']);
const BOUND_ROLES = new Set(['resourcepack', 'plugin', 'playback']);
const TEXT_EXT = /\.(log|txt|json|csv|md|yml|yaml|xml|tsv)$/i;
const VIDEO_EXT = /\.(mp4|webm|mov|m4v)$/i;
const MAX_RECORD = 100 * 1024 * 1024;
const TOP_KEYS = new Set(['schema', 'executor', 'method', 'client', 'target', 'verifiedAt', 'expiresAt', 'source', 'tested', 'records', 'dimensions', 'overall', 'note']);

export function emptyAcceptance({ name, version, packageSha256, sceneSha256, components, sounds, presentation, previewSha256, legacySketchSha256 }, at) {
  return {
    schema: 'mcmodels.release-acceptance/1',
    release: { name, version, packageSha256, sceneSha256, ...(presentation ? { presentation, previewSha256, legacySketchSha256 } : {}) },
    subject: components.filter((c) => BOUND_ROLES.has(c.role)).map(({ role, effect, path: p, sourceName, sha256: s }) => ({ role, ...(effect ? { effect } : {}), name: path.posix.basename(p), ...(sourceName ? { sourceName } : {}), sha256: s })),
    required: DIMENSIONS,
    soundApplicable: !!sounds,
    batches: [],
    ...derive({ batches: [], required: DIMENSIONS }, Date.parse(at)),
    updatedAt: at,
  };
}

// 当前状态：每个维度取最近一批给出非“未测”结论的证据；过期、失效的证据不计。
// staleDims：发布目录里对应的被测对象已变化（如预览被改），这些维度已有的结论一律作废。
export function derive(acc, now, invalidBatches = new Set(), staleDims = new Set()) {
  const dims = {};
  for (const d of acc.required ?? DIMENSIONS) dims[d] = { status: 'untested', batch: null };
  for (const b of acc.batches ?? []) {
    for (const [d, v] of Object.entries(b.dimensions ?? {})) {
      if (!dims[d] || v.status === 'untested') continue;
      const expired = b.expiresAt && Date.parse(b.expiresAt) <= now;
      dims[d] = {
        status: invalidBatches.has(b.id) || staleDims.has(d) ? 'stale' : expired ? 'expired' : v.status,
        recorded: v.status, batch: b.id, verifiedAt: b.verifiedAt, expiresAt: b.expiresAt ?? null,
        note: v.note ?? null, scope: v.scope ?? [], records: (v.records ?? []).map((id) => b.records.find((r) => r.id === id)?.file).filter(Boolean),
      };
    }
  }
  const sts = Object.values(dims).map((x) => x.status);
  const last = acc.batches?.at(-1);
  let overall;
  if (sts.includes('failed')) overall = 'failed';
  else if (sts.every((s) => s === 'passed' || s === 'not_applicable')) overall = last?.overall === 'passed' && !invalidBatches.has(last.id) ? 'passed' : 'pending_signoff';
  else overall = sts.every((s) => s === 'untested') ? 'untested' : 'partial';
  const reasons = Object.entries(dims).filter(([, v]) => v.status !== 'passed' && v.status !== 'not_applicable')
    .map(([d, v]) => `${DIMENSION_LABEL[d]}：${STATUS_LABEL[v.status]}${v.note ? `（${v.note}）` : ''}`);
  if (overall === 'pending_signoff') reasons.push('最近一批证据没有写 overall: "passed"');
  return { dimensions: dims, overall, overallLabel: OVERALL_LABEL[overall], reasons };
}

function parseChecksums(text) {
  const out = [];
  for (const line of text.split(/\r?\n/)) {
    const m = /^([0-9a-fA-F]{64})\s+\*?(.+)$/.exec(line.trim());
    if (m) out.push({ sha256: m[1].toLowerCase(), name: m[2].trim().split(/[\\/]/).pop() });
  }
  return out;
}

// 证据绑定：实测组件必须与本版本的资源包、插件、每个播放文件逐个哈希相同；同名不同哈希视为“换包”。
function bindTested(tested, subject, packageSha256, checksumEntries, iss) {
  const pairs = [];
  if (tested.packageSha256 != null) {
    const s = String(tested.packageSha256).toLowerCase();
    if (s !== packageSha256) iss.err('evidence_package_mismatch', '证据实测的安装包与本版本安装包哈希不同：测的是别的包。', { path: 'evidence#/tested/packageSha256', expected: packageSha256, actual: s, hint: '用本版本 dist/ 下的 ZIP 重新实测，或把证据导入到它实际测的那个版本。' });
    else return { mode: 'package', matched: subject.map((c) => ({ ...c, via: 'package' })) };
  }
  for (const c of Array.isArray(tested.components) ? tested.components : []) {
    if (!isObj(c) || !HEX64.test(String(c.sha256 ?? '').toLowerCase())) { iss.err('evidence_tested_invalid', 'tested.components 每项需要 role 和 64 位 sha256。', { path: 'evidence#/tested/components' }); continue; }
    pairs.push({ role: str(c.role), effect: str(c.effect), name: str(c.name), sha256: c.sha256.toLowerCase(), from: 'components' });
  }
  for (const e of checksumEntries) pairs.push({ name: e.name, sha256: e.sha256, from: 'checksums' });
  if (!pairs.length && tested.packageSha256 == null) { iss.err('evidence_unbound', '证据没有说明实测的是哪些文件（tested.packageSha256、tested.components 或 tested.checksums）。', { path: 'evidence#/tested', hint: '附上实测时的 sha256 清单（如 shasum -a 256 输出），工具按哈希绑定，不按文件名。' }); return null; }
  const matched = [];
  for (const c of subject) {
    const hit = pairs.find((p) => p.sha256 === c.sha256);
    if (hit) { matched.push({ ...c, via: hit.from }); continue; }
    const rival = pairs.find((p) => (p.role && p.role === c.role && (!c.effect || !p.effect || p.effect === c.effect)) || (p.name && (p.name === c.name || p.name === c.sourceName)));
    if (rival) iss.err('evidence_component_replaced', `实测的 ${c.role}${c.effect ? ` ${c.effect}` : ''} 与本版本不是同一个文件（同名或同角色但哈希不同）：证据对应的是替换前/后的另一版。`, { path: 'evidence#/tested', expected: c.sha256, actual: rival.sha256, hint: '用本版本的文件重新实测；不要把旧包的证据挂到新包上。' });
    else iss.err('evidence_component_missing', `证据没有覆盖本版本的 ${c.role}${c.effect ? ` ${c.effect}` : ''}（${c.name}）。`, { path: 'evidence#/tested', expected: c.sha256, hint: '实测记录里应包含资源包、插件和每个播放文件的 sha256。' });
  }
  return { mode: tested.packageSha256 != null ? 'package' : 'components', matched };
}

export async function attachEvidence(releaseDir, evidencePath, { supersede = false, now = new Date(), integrity } = {}) {
  const iss = new Issues();
  const accPath = path.join(releaseDir, 'acceptance.json');
  const acc = parseJson((await readFileOr(accPath)) ?? Buffer.from(''));
  const release = parseJson((await readFileOr(path.join(releaseDir, 'release.json'))) ?? Buffer.from(''));
  if (!isObj(acc) || !isObj(release)) { iss.err('release_missing', '不是发布版本目录（缺少 release.json 或 acceptance.json）。', { path: 'release', hint: '传入 <out>/<name>/<version>/。' }); return { iss }; }
  if (integrity && !integrity.ok) { for (const e of integrity.errors) iss.err('release_tampered', `发布目录已被改动，拒绝导入证据：${e.message}`, { path: e.path }); return { iss }; }
  const rawBuf = evidencePath ? await readFileOr(path.resolve(evidencePath)) : null;
  if (!rawBuf) { iss.err('evidence_missing', '缺少证据结论文件（--evidence）。', { path: 'evidence' }); return { iss }; }
  const ev = parseJson(rawBuf);
  if (!isObj(ev)) { iss.err('evidence_invalid', '证据结论不是 JSON 对象。', { path: 'evidence' }); return { iss }; }
  const evDir = path.dirname(path.resolve(evidencePath));
  const nowMs = now.getTime();
  const rawSha = sha256(rawBuf);
  if (acc.batches.some((b) => b.conclusionSha256 === rawSha)) { iss.err('evidence_duplicate', '这份证据结论已经导入过。', { path: 'evidence' }); return { iss }; }

  if (ev.schema !== 'mcmodels.release-evidence/1') iss.err('evidence_schema', `schema 应为 "mcmodels.release-evidence/1"，当前为 ${JSON.stringify(ev.schema ?? null)}。`, { path: 'evidence#/schema' });
  for (const k of Object.keys(ev)) if (!TOP_KEYS.has(k)) iss.err('unknown_field', `不认识的字段 ${k}（拼写错误的字段不会被静默忽略）。`, { path: `evidence#/${k}` });
  for (const k of ['executor', 'method', 'client']) if (!str(ev[k])) iss.err('evidence_field', `缺少 ${k}。`, { path: `evidence#/${k}` });
  if (!str(ev.target?.environment) || !str(ev.target?.version)) iss.err('evidence_field', 'target 需要 environment 和 version。', { path: 'evidence#/target' });
  const at = str(ev.verifiedAt);
  if (!at || !ISO_TIME.test(at)) iss.err('evidence_time', 'verifiedAt 必须是带时区的 ISO 8601 时间。', { path: 'evidence#/verifiedAt' });
  else if (Date.parse(at) > nowMs + 5 * 60 * 1000) iss.err('evidence_time', `verifiedAt ${at} 晚于当前时间。`, { path: 'evidence#/verifiedAt' });
  if (ev.expiresAt != null) {
    if (!ISO_TIME.test(String(ev.expiresAt))) iss.err('evidence_time', 'expiresAt 必须是带时区的 ISO 8601 时间。', { path: 'evidence#/expiresAt' });
    else if (Date.parse(ev.expiresAt) <= nowMs) iss.err('evidence_expired', `证据已于 ${ev.expiresAt} 过期，不能导入。`, { path: 'evidence#/expiresAt', hint: '重新实测后导入新的证据。' });
  }

  // 绑定
  const tested = isObj(ev.tested) ? ev.tested : {};
  let checksumEntries = [];
  let checksumsSha = null;
  if (tested.checksums != null) {
    const cbuf = await readFileOr(path.resolve(evDir, String(tested.checksums)));
    if (!cbuf) iss.err('evidence_checksums_missing', 'tested.checksums 指向的文件不存在。', { path: 'evidence#/tested/checksums' });
    else { checksumEntries = parseChecksums(cbuf.toString('utf8')); checksumsSha = sha256(cbuf); if (!checksumEntries.length) iss.err('evidence_checksums_empty', 'tested.checksums 里没有可识别的 "<sha256>  <文件>" 行。', { path: 'evidence#/tested/checksums' }); }
  }
  const binding = bindTested(tested, acc.subject, acc.release.packageSha256, checksumEntries, iss);
  const testedScene = tested.sceneSha256 != null ? String(tested.sceneSha256).toLowerCase() : null;
  const targetMode = acc.release.presentation === 'target-preview';
  const testedPreview = tested.previewSha256 != null ? String(tested.previewSha256).toLowerCase() : null;
  if (targetMode && testedScene && testedScene === acc.release.legacySketchSha256) iss.err('evidence_legacy_sketch', '证据对照的是交付包里的包围盒草图（preview/*.scene.json），不是本版本的目标预览。旧草图不能作为目标预览的视觉依据。', { path: 'evidence#/tested/sceneSha256', expected: acc.release.sceneSha256, actual: testedScene, hint: '对照本版本 preview.mp4 实机比对，tested.sceneSha256 写 scene.json 的 sha256，tested.previewSha256 写 preview.mp4 的 sha256。' });
  else if (testedScene && testedScene !== acc.release.sceneSha256) iss.err('evidence_scene_mismatch', '证据对照的离线预览场景不是本版本的场景（跨场景证据）。', { path: 'evidence#/tested/sceneSha256', expected: acc.release.sceneSha256, actual: testedScene });
  if (testedPreview && targetMode && testedPreview !== acc.release.previewSha256) iss.err('evidence_preview_mismatch', '证据对照的预览视频不是本版本的 preview.mp4（预览被重新渲染或换成了别的视频）。', { path: 'evidence#/tested/previewSha256', expected: acc.release.previewSha256, actual: testedPreview, hint: '预览变化后旧的视觉结论失效，请对照当前 preview.mp4 重新实测。' });

  // 记录文件
  const records = [];
  const ids = new Set();
  for (const [i, r] of (Array.isArray(ev.records) ? ev.records : []).entries()) {
    const p = `evidence#/records/${i}`;
    const id = str(r?.id);
    if (!id || !/^[a-z0-9][a-z0-9_-]{0,47}$/.test(id) || ids.has(id)) { iss.err('record_id', '每条记录需要唯一的 id（小写字母、数字、-、_）。', { path: p }); continue; }
    ids.add(id);
    const kind = str(r.kind);
    if (!RECORD_KINDS.has(kind)) { iss.err('record_kind', `kind 必须是 ${[...RECORD_KINDS].join('/')} 之一。`, { path: `${p}/kind` }); continue; }
    const src = str(r.file) ? path.resolve(evDir, r.file) : null;
    const st = src ? await fs.lstat(src).catch(() => null) : null;
    if (!st?.isFile()) { iss.err('record_missing', `记录 ${id} 的文件不存在（相对证据文件所在目录解析）。`, { path: `${p}/file` }); continue; }
    if (st.size > MAX_RECORD || st.size === 0) { iss.err('record_size', `记录 ${id} 为空或超过 100 MB。`, { path: `${p}/file` }); continue; }
    const buf = await fs.readFile(src);
    const digest = sha256(buf);
    if (r.sha256 != null && String(r.sha256).toLowerCase() !== digest) { iss.err('record_hash_mismatch', `记录 ${id} 的实际 sha256 与证据声明的不同（文件在记录后被改动）。`, { path: `${p}/sha256`, expected: String(r.sha256).toLowerCase(), actual: digest }); continue; }
    const scan = TEXT_EXT.test(src) ? privacyHits(buf) : [];
    let priv = r.private === true || scan.length > 0 || (kind === 'log' && r.private !== false);
    if (scan.length && r.private === false) iss.warn('record_forced_private', `记录 ${id} 含疑似本机信息（${scan.join('、')}），已强制标为私有，不会进入作品库下载。`, { path: p });
    const video = kind === 'video' || VIDEO_EXT.test(src);
    records.push({ id, kind, src, buf, sha256: digest, size: buf.length, private: priv, privacy: scan, video, name: path.basename(src), note: str(r.note) });
  }

  // 维度结论
  const dimIn = isObj(ev.dimensions) ? ev.dimensions : {};
  if (!Object.keys(dimIn).length) iss.err('evidence_no_dimensions', '证据没有给出任何维度结论（dimensions）。', { path: 'evidence#/dimensions' });
  const dims = {};
  for (const [d, v] of Object.entries(dimIn)) {
    const p = `evidence#/dimensions/${d}`;
    if (!DIMENSIONS.includes(d)) { iss.err('unknown_dimension', `不认识的维度 ${d}，只接受 ${DIMENSIONS.join('、')}。`, { path: p }); continue; }
    const status = str(v?.status);
    if (!STATUSES.has(status)) { iss.err('invalid_status', `${d}.status 必须是 ${[...STATUSES].join('/')} 之一，当前为 ${JSON.stringify(v?.status ?? null)}（"ok"、true 等都不算）。`, { path: `${p}/status` }); continue; }
    const refs = Array.isArray(v.records) ? v.records : [];
    for (const ref of refs) if (!records.some((r) => r.id === ref)) iss.err('unknown_record', `${d} 引用了不存在的记录 ${ref}。`, { path: `${p}/records` });
    const refRecs = records.filter((r) => refs.includes(r.id));
    if (status === 'passed' && !refRecs.some((r) => !r.video)) iss.err('dimension_no_evidence', `${d} 标为 passed，但没有引用任何非视频的记录（日志、截图、检查清单或数据）。只有结论不算通过。`, { path: `${p}/records` });
    if ((status === 'failed' || status === 'partial') && !refRecs.length && !str(v.note)) iss.err('dimension_no_detail', `${d} 为 ${status}，需要 note 或记录说明哪里没通过。`, { path: p });
    if (status === 'not_applicable' && !(d === 'sound' && !acc.soundApplicable)) iss.err('not_applicable_invalid', `${d} 不能标为不适用${d === 'sound' ? '：本版本含声音' : ''}。`, { path: `${p}/status` });
    if (d === 'visual' && status === 'passed' && testedScene !== acc.release.sceneSha256 && !(targetMode && testedScene === acc.release.legacySketchSha256)) iss.err('evidence_scene_unbound', 'visual 标为 passed 时必须在 tested.sceneSha256 写明对照的离线预览场景哈希。', { path: 'evidence#/tested/sceneSha256', expected: acc.release.sceneSha256 });
    if (d === 'visual' && status === 'passed' && targetMode && testedPreview == null) iss.err('evidence_preview_unbound', '目标预览版本的 visual 标为 passed 时，必须在 tested.previewSha256 写明对照的 preview.mp4 哈希。', { path: 'evidence#/tested/previewSha256', expected: acc.release.previewSha256 });
    dims[d] = { status, records: refs.filter((x) => typeof x === 'string'), note: str(v.note), scope: Array.isArray(v.scope) ? v.scope.map(str).filter(Boolean) : [] };
  }
  if (ev.overall != null && !['passed', 'failed', 'partial'].includes(ev.overall)) iss.err('invalid_status', 'overall 只能是 passed/failed/partial，或者不写。', { path: 'evidence#/overall' });

  // 改判需要显式确认
  const current = derive(acc, nowMs);
  for (const [d, v] of Object.entries(dims)) {
    const cur = current.dimensions[d];
    if (v.status !== 'untested' && cur?.batch && cur.recorded !== v.status && !supersede) {
      iss.err('dimension_already_recorded', `${d} 已由批次 ${cur.batch} 记为 ${cur.recorded}，本批要改成 ${v.status}。`, { path: `evidence#/dimensions/${d}`, hint: '确认要改判时加 --supersede；旧批次会保留在历史里。' });
    }
  }
  if (!iss.ok) return { iss };

  const batchId = `${String(acc.batches.length + 1).padStart(3, '0')}-${rawSha.slice(0, 8)}`;
  const batch = {
    id: batchId, importedAt: now.toISOString(), conclusionSha256: rawSha,
    executor: str(ev.executor), method: str(ev.method), client: str(ev.client),
    target: { environment: str(ev.target.environment), version: str(ev.target.version) },
    verifiedAt: at, expiresAt: ev.expiresAt ?? null, source: str(ev.source), note: str(ev.note),
    overall: ev.overall ?? null,
    binding: { mode: binding.mode, checksumsSha256: checksumsSha, sceneSha256: testedScene, ...(targetMode ? { previewSha256: testedPreview } : {}), matched: binding.matched.map(({ role, effect, name, sha256: s, via }) => ({ role, ...(effect ? { effect } : {}), name, sha256: s, via })) },
    records: records.map((r) => ({ id: r.id, kind: r.kind, file: `evidence/${batchId}/${r.id}-${r.name}`, sha256: r.sha256, size: r.size, private: r.private, ...(r.privacy.length ? { privacy: r.privacy } : {}), ...(r.note ? { note: r.note } : {}) })),
    dimensions: dims,
    superseded: supersede ? Object.keys(dims).filter((d) => current.dimensions[d]?.batch && current.dimensions[d].recorded !== dims[d].status) : [],
  };
  const next = { ...acc, batches: [...acc.batches, batch] };
  const state = derive(next, nowMs);
  if (ev.overall === 'passed' && state.overall !== 'passed') {
    iss.err('overall_contradiction', `证据写了 overall: "passed"，但各维度并未全部通过：${state.reasons.join('；')}。`, { path: 'evidence#/overall', hint: '整体通过要求安装、播放、视觉一致性、性能、音效都有明确的 passed（音效仅在不含声音时可写 not_applicable）。' });
    return { iss };
  }

  const bdir = path.join(releaseDir, 'evidence', batchId);
  await fs.mkdir(bdir, { recursive: true });
  for (const [i, r] of records.entries()) await fs.writeFile(path.join(releaseDir, batch.records[i].file), r.buf, { flag: 'wx' });
  await fs.writeFile(path.join(bdir, 'conclusion.json'), stableJson(batch), { flag: 'wx' });
  Object.assign(next, state, { updatedAt: now.toISOString() });
  await writeAtomic(accPath, stableJson(next));
  const verification = projectVerification(next, release);
  await writeAtomic(path.join(releaseDir, 'verification.json'), stableJson(verification));
  for (const r of records) if (r.private) iss.warn('record_private', `记录 ${r.id}（${r.kind}）按私有保存，只留在本机发布目录，不进入安装包，也不在作品库提供下载。`);
  return { iss, batch, state, verification };
}

// 给作品库的验证文件：passed 只在整体结论为 passed 时为 true，其余一律 false 并逐维度说明。
export function projectVerification(acc, release) {
  const batches = acc.batches ?? [];
  const last = batches.at(-1);
  const activeIds = new Set(Object.values(acc.dimensions ?? {}).map((d) => d.batch).filter(Boolean));
  const active = batches.filter((b) => activeIds.has(b.id));
  const expiries = active.map((b) => b.expiresAt).filter(Boolean).sort();
  const records = [];
  for (const b of active) for (const r of b.records) {
    if (r.private || r.kind === 'video' || VIDEO_EXT.test(r.file)) continue;
    records.push({ kind: r.kind, file: r.file, sha256: r.sha256 });
  }
  return {
    schema: 'mcmodels.verification/1',
    passed: acc.overall === 'passed',
    method: last?.method ?? null,
    verifiedAt: last?.verifiedAt ?? null,
    ...(expiries.length ? { expiresAt: expiries[0] } : {}),
    executor: last?.executor ?? null,
    client: last?.client ?? null,
    target: last?.target ?? null,
    scope: [
      ...DIMENSIONS.map((d) => `${DIMENSION_LABEL[d]}：${STATUS_LABEL[acc.dimensions?.[d]?.status ?? 'untested']}${acc.dimensions?.[d]?.note ? `（${acc.dimensions[d].note}）` : ''}`),
      ...(acc.release.presentation === 'target-preview' ? [`呈现方式：目标预览（真实资源包模型，scene.json ${acc.release.sceneSha256.slice(0, 12)}…，preview.mp4 ${acc.release.previewSha256.slice(0, 12)}…）；交付包包围盒草图不作为视觉依据`] : []),
      ...active.map((b) => `证据批次 ${b.id} 的绑定方式：${b.binding.mode === 'package' ? '实测的就是本版本安装包（ZIP sha256 相同）' : `实测的是 ${b.binding.matched.length} 个组件（${b.binding.matched.map((m) => m.role).join('、')}）的哈希，与本包内文件逐字节相同；包内 README、SHA256SUMS、生成的 config.yml 未经实测`}`),
    ],
    scene: { sha256: acc.release.sceneSha256 },
    packages: [{ artifact: 'package', file: release.package.file, sha256: release.package.sha256, version: release.version, manifestSha256: release.package.manifest.sha256, dependencies: release.dependencies }],
    records,
    note: `${OVERALL_LABEL[acc.overall]}。${acc.overall === 'passed' ? '' : (acc.reasons ?? []).join('；')}`.trim(),
    acceptance: { file: 'acceptance.json', overall: acc.overall, dimensions: Object.fromEntries(Object.entries(acc.dimensions ?? {}).map(([d, v]) => [d, v.status])) },
  };
}

async function writeAtomic(file, text) {
  const tmp = `${file}.tmp-${process.pid}`;
  await fs.writeFile(tmp, text);
  await fs.rename(tmp, file);
}

export { writeAtomic };
