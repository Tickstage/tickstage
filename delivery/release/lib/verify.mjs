// release verify：复核已发布版本目录（换包、改场景、改清单、证据被改、手改 verification.json、过期），并用作品库的扫描 API 实测展示结果。
import fs from 'node:fs/promises';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { readZip } from './zip.mjs';
import { derive, projectVerification } from './acceptance.mjs';
import { Issues, isObj, parseJson, readFileOr, sha256 } from './util.mjs';

// 这些完整性错误说明离线预览（视觉对照对象）变了：视觉结论作废，但安装包本身没变。
const PREVIEW_CODES = new Set(['preview_modified', 'cover_modified', 'filmstrip_modified', 'scene_modified', 'target_preview_record_modified', 'target_preview_record_invalid']);
const previewStale = (iss) => (iss.errors.some((e) => PREVIEW_CODES.has(e.code)) ? new Set(['visual']) : new Set());

const SCAN_MODULE = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../../../web/lib/scan.mjs');

export async function checkIntegrity(dir) {
  const iss = new Issues();
  const release = parseJson((await readFileOr(path.join(dir, 'release.json'))) ?? Buffer.from(''));
  if (!isObj(release) || release.schema !== 'mcmodels.release/1') { iss.err('release_missing', '不是发布版本目录（缺少 release.json）。', { path: 'release.json', hint: '传入 <out>/<name>/<version>/。' }); return { iss, release: null }; }
  const pkg = release.package;
  const zip = await readFileOr(path.join(dir, pkg.file));
  if (!zip) iss.err('package_missing', `安装包 ${pkg.file} 不存在。`, { path: pkg.file });
  else if (sha256(zip) !== pkg.sha256) iss.err('package_replaced', `安装包 ${pkg.file} 已被替换：哈希与发布记录不同。`, { path: pkg.file, expected: pkg.sha256, actual: sha256(zip), hint: '已发布版本不可修改；要发新内容请用新版本号重新 publish。' });
  else {
    const entries = new Map(readZip(zip).map((e) => [e.name, e.data]));
    for (const c of release.components) {
      const d = entries.get(`${pkg.prefix}/${c.path}`);
      if (!d || sha256(d) !== c.sha256) iss.err('package_component_mismatch', `安装包内 ${c.path} 与发布记录不符。`, { path: c.path });
    }
  }
  const man = await readFileOr(path.join(dir, pkg.manifest.file));
  if (!man) iss.err('package_manifest_missing', `安装包清单 ${pkg.manifest.file} 不存在。`, { path: pkg.manifest.file });
  else if (sha256(man) !== pkg.manifest.sha256 || parseJson(man)?.sha256 !== pkg.sha256) iss.err('package_manifest_modified', '安装包清单已被改动。', { path: pkg.manifest.file, hint: '清单发布后不可变；验收状态写在 acceptance.json。' });
  const scene = await readFileOr(path.join(dir, 'scene.json'));
  const report = parseJson((await readFileOr(path.join(dir, 'report.json'))) ?? Buffer.from(''));
  if (!scene || sha256(scene) !== release.binding.sceneSha256) iss.err('scene_modified', 'scene.json 与发布时绑定的场景不同。', { path: 'scene.json', expected: release.binding.sceneSha256, actual: scene ? sha256(scene) : null });
  if (!isObj(report) || report.sceneSha256 !== release.binding.sceneSha256 || report.release?.packageSha256 !== pkg.sha256) iss.err('report_modified', 'report.json 的场景或安装包哈希与发布记录不同。', { path: 'report.json' });
  const preview = await readFileOr(path.join(dir, 'preview.mp4'));
  if (release.presentation?.mode === 'target-preview') await checkTarget(dir, release, report, scene, preview, iss);
  else if (!preview || sha256(preview) !== release.inputs.workReport.preview.sha256) iss.err('preview_modified', 'preview.mp4 与发布时的离线预览不同。', { path: 'preview.mp4' });
  return { iss, release, report };
}

// 目标预览：scene.json 是来源记录。它登记的交付包字节必须就是本版本打包的组件，登记的输出哈希必须与目录里的视频、封面、胶片条一致。
async function checkTarget(dir, release, report, sceneBuf, preview, iss) {
  const tp = release.inputs?.targetPreview;
  const scene = sceneBuf ? parseJson(sceneBuf) : null;
  if (!isObj(tp) || !isObj(scene) || scene.schema !== 'mcmodels.target-preview-scene/1') { iss.err('target_preview_record_invalid', 'scene.json 不是目标预览来源记录，或 release.json 缺少 targetPreview。', { path: 'scene.json' }); return; }
  const outputs = scene.outputs ?? {};
  for (const [file, code, want] of [['preview.mp4', 'preview_modified', tp.preview?.sha256], ['cover.png', 'cover_modified', tp.cover?.sha256], ['filmstrip.png', 'filmstrip_modified', tp.filmstrip?.sha256]]) {
    const key = file.split('.')[0];
    const buf = file === 'preview.mp4' ? preview : await readFileOr(path.join(dir, file));
    const got = buf ? sha256(buf) : null;
    if (!got || got !== want || outputs[key]?.sha256 !== want) iss.err(code, `${file} 与发布时生成的目标预览不同（被替换、改动或缺失）。`, { path: file, expected: want ?? null, actual: got, hint: '已发布版本不可修改；预览变化要用新版本号重新 publish --target-preview，并重新验收。' });
  }
  const tr = await readFileOr(path.join(dir, tp.toolReport?.file ?? 'source/target-preview-tool-report.json'));
  if (!tr || sha256(tr) !== tp.toolReport?.sha256) iss.err('target_preview_record_modified', '目标预览工具报告副本与发布记录不同。', { path: tp.toolReport?.file ?? null });
  const comp = (role) => release.components.filter((c) => c.role === role).map((c) => c.sha256);
  if (scene.bundle?.manifestSha256 !== release.inputs.bundle.manifestSha256 || !comp('bundle-manifest').length) iss.err('target_preview_binding_mismatch', 'scene.json 登记的交付清单与本版本不同。', { path: 'scene.json' });
  if (!comp('resourcepack').includes(scene.bundle?.resourcePack?.sha256)) iss.err('target_preview_binding_mismatch', 'scene.json 登记的资源包不是本版本安装包里的资源包（跨版本换包）。', { path: 'scene.json' });
  if (!comp('playback').includes(scene.bundle?.playback?.sha256)) iss.err('target_preview_binding_mismatch', 'scene.json 登记的播放文件不是本版本安装包里的播放文件。', { path: 'scene.json' });
  if (scene.effect !== release.binding.effect || scene.renderer?.binarySha256 !== tp.tool?.sha256) iss.err('target_preview_binding_mismatch', 'scene.json 登记的效果或预览工具与发布记录不同。', { path: 'scene.json' });
  if (release.binding.previewSha256 !== tp.preview?.sha256) iss.err('target_preview_binding_mismatch', 'release.json 内部的预览哈希不一致。', { path: 'release.json' });
  if (report?.presentation?.mode !== 'target-preview' || report?.stats?.filmstrip?.sha256 !== tp.filmstrip?.sha256) iss.err('report_modified', 'report.json 的呈现方式或胶片条记录与发布记录不同。', { path: 'report.json' });
}

// acceptance.json 里的每个批次必须与导入时一次性写下（wx）的 evidence/<批次>/conclusion.json 完全一致，防止手改结论。
export async function checkBatches(dir, acc, iss) {
  for (const b of acc.batches ?? []) {
    const c = parseJson((await readFileOr(path.join(dir, 'evidence', b.id, 'conclusion.json'))) ?? Buffer.from(''));
    if (JSON.stringify(c) !== JSON.stringify(b)) iss.err('acceptance_modified', `acceptance.json 里的批次 ${b.id} 与导入时写下的 evidence/${b.id}/conclusion.json 不同（结论被手改）。`, { path: 'acceptance.json', hint: '不要手改 acceptance.json；从 conclusion.json 恢复后执行 refresh，或用 attach 导入新证据。' });
  }
}

// 记录文件被改动或缺失的批次作废（stale）。仍决定某个维度当前状态的批次报错，已被后续批次取代的只报警告。
async function checkEvidence(dir, acc, iss, now) {
  const invalid = new Set();
  const bad = [];
  for (const b of acc.batches ?? []) {
    for (const r of b.records ?? []) {
      const buf = await readFileOr(path.join(dir, r.file));
      if (!buf || sha256(buf) !== r.sha256) { invalid.add(b.id); bad.push({ b, r, missing: !buf }); }
    }
  }
  const active = new Set(Object.values(derive(acc, now, invalid).dimensions).map((d) => d.batch).filter(Boolean));
  for (const { b, r, missing } of bad) {
    const msg = `批次 ${b.id} 的记录 ${r.file} ${missing ? '不存在' : '内容已被改动'}，该批次结论作废。`;
    if (active.has(b.id)) iss.err('evidence_modified', msg, { path: r.file, hint: '为受影响的维度导入新的证据批次（同结论不需要 --supersede）。' });
    else iss.warn('evidence_modified', `${msg}（已被后续批次取代，不影响当前状态）`, { path: r.file });
  }
  return invalid;
}

// scanModule 只供测试注入替身查看方（如旧版只信 verification.json 的作品库），不暴露给 CLI。
export async function galleryView(dir, { scanModule = SCAN_MODULE } = {}) {
  let scan;
  try { scan = await import(pathToFileURL(scanModule).href); } catch (e) { return { available: false, reason: `无法加载作品库扫描模块：${e.message}` }; }
  const lib = await scan.scanLibrary([dir]);
  const e = lib.entries.find((x) => x.rel === '.') ?? lib.entries[0];
  if (!e) return { available: true, found: false };
  const p = scan.publicEntry(e);
  return {
    available: true, found: true, key: p.key, state: p.state, hasPreview: p.hasPreview, exported: p.exported, verified: p.verified,
    keyframeTicks: p.keyframeTicks, sceneSha256: p.sceneSha256, sceneShaActual: p.sceneShaActual, render: p.render,
    packages: Object.values(p.packageInfo).map((x) => ({ file: x.file, sha256: x.sha256, shell: x.shell, fileEntries: x.fileEntries, manifestProblem: x.manifest.problem ?? null, version: x.manifest.version ?? null, dependencies: x.manifest.dependencies ?? null })),
    verification: { present: p.verification.present, verified: p.verification.verified, reasons: p.verification.reasons, scope: p.verification.scope ?? [], records: (p.verification.records ?? []).map((r) => ({ file: r.file, ok: r.ok, problem: r.problem })) },
    files: Object.values(p.files).filter((f) => f.ok).map((f) => f.rel).sort(),
    notes: p.notes,
  };
}

export async function verifyRelease(dir, { now = new Date(), gallery = true, scanModule } = {}) {
  dir = path.resolve(dir);
  const { iss, release } = await checkIntegrity(dir);
  if (!release) return { ok: false, errors: iss.errors, warnings: iss.warnings };
  const acc = parseJson((await readFileOr(path.join(dir, 'acceptance.json'))) ?? Buffer.from(''));
  let state = null;
  if (!isObj(acc) || acc.release?.packageSha256 !== release.package.sha256) iss.err('acceptance_invalid', 'acceptance.json 缺失或不属于本版本。', { path: 'acceptance.json' });
  else {
    await checkBatches(dir, acc, iss);
    const invalid = await checkEvidence(dir, acc, iss, now.getTime());
    state = derive(acc, now.getTime(), invalid, previewStale(iss));
    const vbuf = await readFileOr(path.join(dir, 'verification.json'));
    if (vbuf) {
      const v = parseJson(vbuf);
      const expect = projectVerification({ ...acc, ...state }, release);
      if (v?.passed === true && expect.passed !== true && previewStale(iss).size) iss.err('visual_invalidated', 'verification.json 仍写着通过，但离线预览已被改动，视觉一致性结论已作废；按验收记录不能再显示通过（查看方是否显示绿标见 gallery 字段与 gallery_false_green）。', { path: 'verification.json', hint: '运行 release refresh 把作废写进 verification.json；预览变化要用新版本号重新发布并重新验收。' });
      else if (v?.passed === true && expect.passed !== true) iss.err('verification_tampered', 'verification.json 写着 passed: true，但按 acceptance.json 的证据计算并未整体通过。', { path: 'verification.json', hint: '不要手改 verification.json；用 release attach 导入证据。' });
      else if (JSON.stringify(v?.acceptance) !== JSON.stringify(expect.acceptance)) iss.warn('verification_outdated', 'verification.json 与当前计算的验收状态不同（证据过期或作废）。', { path: 'verification.json', hint: '运行 release refresh 重新生成。' });
    } else if ((acc.batches ?? []).length) iss.err('verification_missing', '已有证据批次，但 verification.json 不存在。', { path: 'verification.json', hint: '运行 release refresh。' });
  }
  const view = gallery ? await galleryView(dir, { scanModule }) : null;
  if (view?.found) {
    if (!view.exported) iss.err('gallery_not_exported', '作品库没有把安装包识别为已导出。', { path: release.package.file });
    if (view.verified && state?.overall !== 'passed') iss.err('gallery_false_green', '作品库显示实机验证通过，但验收并未整体通过。', { path: 'verification.json' });
  } else if (gallery) iss.warn('gallery_unavailable', view?.reason ?? '作品库扫描没有找到这个版本。');
  return {
    ok: iss.ok, errors: iss.errors, warnings: iss.warnings,
    release: { name: release.name, version: release.version, dir, presentation: release.presentation?.mode ?? 'legacy-scene-render', ...(release.binding.previewSha256 ? { previewSha256: release.binding.previewSha256 } : {}), package: release.package.file, packageSha256: release.package.sha256, dependencies: release.dependencies, effect: release.binding.effect, sceneSha256: release.binding.sceneSha256 },
    acceptance: state ? { overall: state.overall, label: state.overallLabel, reasons: state.reasons, dimensions: Object.fromEntries(Object.entries(state.dimensions).map(([d, v]) => [d, { status: v.status, batch: v.batch, note: v.note ?? null, records: v.records ?? [] }])) } : null,
    gallery: view,
  };
}

export async function refresh(dir, { now = new Date() } = {}) {
  dir = path.resolve(dir);
  const { iss, release } = await checkIntegrity(dir);
  // 只有预览类改动时仍允许 refresh：把视觉结论降为失效并重写给作品库的 verification.json（只会降级）。
  const stale = previewStale(iss);
  if (!release || iss.errors.some((e) => !PREVIEW_CODES.has(e.code))) return { ok: false, errors: iss.errors, warnings: iss.warnings };
  const previewErrors = iss.errors.splice(0);
  const acc = parseJson((await readFileOr(path.join(dir, 'acceptance.json'))) ?? Buffer.from(''));
  if (!isObj(acc) || acc.release?.packageSha256 !== release.package.sha256) { iss.err('acceptance_invalid', 'acceptance.json 缺失或不属于本版本。', { path: 'acceptance.json' }); return { ok: false, errors: iss.errors, warnings: iss.warnings }; }
  await checkBatches(dir, acc, iss);
  if (!iss.ok) return { ok: false, errors: iss.errors, warnings: iss.warnings };
  const invalid = await checkEvidence(dir, acc, iss, now.getTime());
  const state = derive(acc, now.getTime(), invalid, stale);
  const next = { ...acc, ...state, updatedAt: now.toISOString() };
  const { writeAtomic } = await import('./acceptance.mjs');
  await writeAtomic(path.join(dir, 'acceptance.json'), `${JSON.stringify(next, null, 2)}\n`);
  if ((acc.batches ?? []).length) await writeAtomic(path.join(dir, 'verification.json'), `${JSON.stringify(projectVerification(next, release), null, 2)}\n`);
  if (previewErrors.length) return { ok: false, errors: previewErrors, warnings: [...iss.warnings, ...iss.errors, { code: 'visual_invalidated', message: '离线预览已被改动：视觉一致性结论已作废并写入 verification.json；版本目录仍不完整，需要用新版本号重新发布。' }], acceptance: { overall: state.overall, label: state.overallLabel, reasons: state.reasons } };
  return { ok: true, errors: [], warnings: [...iss.warnings, ...iss.errors], acceptance: { overall: state.overall, label: state.overallLabel, reasons: state.reasons } };
}

export async function listReleases(root, { now = new Date() } = {}) {
  root = path.resolve(root);
  const out = [];
  for (const name of await fs.readdir(root).catch(() => [])) {
    if (name.startsWith('.')) continue;
    for (const version of await fs.readdir(path.join(root, name)).catch(() => [])) {
      if (version.startsWith('.')) continue;
      const dir = path.join(root, name, version);
      const rel = parseJson((await readFileOr(path.join(dir, 'release.json'))) ?? Buffer.from(''));
      if (!isObj(rel) || rel.schema !== 'mcmodels.release/1') continue;
      const acc = parseJson((await readFileOr(path.join(dir, 'acceptance.json'))) ?? Buffer.from(''));
      const st = isObj(acc) ? derive(acc, now.getTime()) : null;
      out.push({ name: rel.name, version: rel.version, dir, createdAt: rel.createdAt, presentation: rel.presentation?.mode ?? 'legacy-scene-render', package: rel.package.file, packageSha256: rel.package.sha256, effect: rel.binding.effect, acceptance: st?.overall ?? 'unknown', dimensions: st ? Object.fromEntries(Object.entries(st.dimensions).map(([d, v]) => [d, v.status])) : null });
    }
  }
  return { ok: true, errors: [], warnings: [], releases: out };
}

// attach 前置检查：只看已发布文件本身与批次是否被手改。已导入证据损坏不阻止导入新证据（新批次正是修复手段）。
export async function attachPrecheck(dir) {
  dir = path.resolve(dir);
  const { iss } = await checkIntegrity(dir);
  const acc = parseJson((await readFileOr(path.join(dir, 'acceptance.json'))) ?? Buffer.from(''));
  if (isObj(acc)) await checkBatches(dir, acc, iss);
  return { ok: iss.ok, errors: iss.errors };
}
