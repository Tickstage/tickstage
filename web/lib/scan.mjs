// 扫描渲染产物目录，产出只读作品索引。只登记 report.json 声明的文件和约定文件名，绝不暴露目录里的其他文件。
import { createHash } from 'node:crypto';
import { createReadStream } from 'node:fs';
import fs from 'node:fs/promises';
import path from 'node:path';
import { applyAudioToReplay, isAudioFile, publicAudio, workAudio } from './audio.mjs';
import { inspectReplay, MANIFEST as PORTABLE_MANIFEST, PORTABLE_DIR, publicReplay } from './portable.mjs';
import { DIM_STATUS_LABEL as DIM_LABEL, describePresentation, isReleaseReport, readAcceptance } from './release.mjs';
import { degradeAcceptance, degradeVerification, inspectTargetOutputs, integrityNote } from './target-integrity.mjs';

export const TICKS_PER_SECOND = 20;
const MAX_DEPTH = 8;
const MAX_ENTRIES = 5000;
const MAX_JSON_BYTES = 2 * 1024 * 1024;
const SKIP_DIRS = new Set(['node_modules', 'target', '.git']);

const CONVENTIONAL = {
  preview: 'preview.mp4',
  cover: 'cover.png',
  filmstrip: 'filmstrip.png',
  scene: 'scene.json',
  report: 'report.json',
};
// 作品 ZIP / 便携包 ZIP 里才会出现的文件名：带这些文件的归档不是可安装包。
// 同一目录里同时出现这几组文件，才认定是作品目录或便携包（单个 report.json 可能只是资源包里的普通文件）。
const REPLAY_SHAPES = [['report.json', 'scene.json'], ['portable.json', 'origin.scene.json']];
function replayMarker(names) {
  const dirs = new Map();
  for (const n of names ?? []) {
    const i = n.lastIndexOf('/');
    const d = i < 0 ? '' : n.slice(0, i);
    if (!dirs.has(d)) dirs.set(d, new Set());
    dirs.get(d).add(n.slice(i + 1));
  }
  for (const [d, set] of dirs) {
    const shape = REPLAY_SHAPES.find((ns) => ns.every((x) => set.has(x)));
    if (shape) return shape.map((x) => (d ? `${d}/${x}` : x)).join(' + ');
  }
  return null;
}
const PACKAGE_NAMES = new Set(['package', 'pack', 'plugin', 'resourcepack', 'datapack', 'installer', 'bundle']);
const PACKAGE_EXT = new Set(['.zip', '.jar', '.mcpack', '.mcaddon']);
const VIDEO_EXT = new Set(['.mp4', '.webm', '.mov', '.m4v']);
const IMAGE_EXT = new Set(['.png', '.jpg', '.jpeg', '.webp', '.gif']);

export function fileKind(name, rel) {
  const ext = path.extname(rel).toLowerCase();
  if (PACKAGE_NAMES.has(name) || PACKAGE_EXT.has(ext)) return 'package';
  if (VIDEO_EXT.has(ext)) return 'video';
  if (isAudioFile(rel)) return 'audio';
  if (IMAGE_EXT.has(ext)) return 'image';
  if (ext === '.json') return 'json';
  return 'other';
}

// 只接受落在作品目录内的相对路径；绝对路径、..、反斜杠穿越、NUL 一律拒绝。
export function safeRelative(rel) {
  if (typeof rel !== 'string' || rel.length === 0 || rel.length > 512) return null;
  if (rel.includes('\0') || rel.includes('\\')) return null;
  if (path.isAbsolute(rel) || /^[a-zA-Z]:/.test(rel)) return null;
  const norm = path.posix.normalize(rel);
  if (norm === '.' || norm.startsWith('../') || norm === '..' || norm.split('/').includes('..')) return null;
  return norm;
}

async function readJson(file) {
  const st = await fs.stat(file);
  if (st.size > MAX_JSON_BYTES) throw Object.assign(new Error('too_large'), { code: 'too_large', size: st.size });
  const text = await fs.readFile(file, 'utf8');
  return JSON.parse(text.replace(/^﻿/, ''));
}

const shaCache = new Map();
async function sha256File(file, st) {
  const sig = `${st.size}:${st.mtimeMs}`;
  const hit = shaCache.get(file);
  if (hit && hit.sig === sig) return hit.value;
  const hash = createHash('sha256');
  await new Promise((resolve, reject) => {
    createReadStream(file).on('data', (c) => hash.update(c)).on('end', resolve).on('error', reject);
  });
  const value = hash.digest('hex');
  shaCache.set(file, { sig, value });
  return value;
}

async function findReports(root, issues) {
  const found = [];
  async function walk(dir, depth) {
    if (found.length >= MAX_ENTRIES) return;
    let dirents;
    try {
      dirents = await fs.readdir(dir, { withFileTypes: true });
    } catch (err) {
      if (depth > 0) issues.push({ dir, text: `无法读取子目录（${err.code ?? err.message}），已跳过。` });
      return;
    }
    const hasReport = dirents.some((d) => d.isFile() && d.name === 'report.json');
    if (hasReport) found.push(dir);
    // 便携包目录（有 portable.json、没有 report.json）不是作品，也不往里找。
    else if (dirents.some((d) => d.isFile() && d.name === PORTABLE_MANIFEST)) return;
    if (depth >= MAX_DEPTH) return;
    dirents.sort((a, b) => a.name.localeCompare(b.name));
    for (const d of dirents) {
      // 不跟随符号链接，避免扫描逃出用户指定的目录。
      if (!d.isDirectory() || d.isSymbolicLink()) continue;
      if (d.name.startsWith('.') || SKIP_DIRS.has(d.name)) continue;
      await walk(path.join(dir, d.name), depth + 1);
    }
  }
  await walk(root, 0);
  if (found.length >= MAX_ENTRIES) issues.push({ dir: root, text: `作品数超过 ${MAX_ENTRIES}，只显示前 ${MAX_ENTRIES} 个。` });
  return found;
}

function num(v) {
  return typeof v === 'number' && Number.isFinite(v) ? v : null;
}
function str(v) {
  return typeof v === 'string' && v.trim() ? v.trim() : null;
}

async function resolveFile(dir, dirReal, name, rel, declared) {
  const safe = safeRelative(rel);
  if (!safe) return { name, rel: String(rel), declared, ok: false, problem: 'unsafe' };
  const abs = path.join(dir, safe);
  let real;
  try {
    real = await fs.realpath(abs);
  } catch {
    return { name, rel: safe, declared, ok: false, problem: 'missing' };
  }
  if (real !== dirReal && !real.startsWith(dirReal + path.sep)) {
    return { name, rel: safe, declared, ok: false, problem: 'unsafe' };
  }
  const st = await fs.stat(real).catch(() => null);
  if (!st || !st.isFile()) return { name, rel: safe, declared, ok: false, problem: 'missing' };
  return { name, rel: safe, declared, ok: true, abs: real, size: st.size, mtimeMs: Math.round(st.mtimeMs), kind: fileKind(name, safe) };
}

function flatPrimitives(obj) {
  if (!obj || typeof obj !== 'object' || Array.isArray(obj)) return null;
  const out = {};
  for (const [k, v] of Object.entries(obj)) {
    if (v == null || typeof v === 'object') continue;
    out[k] = v;
  }
  return Object.keys(out).length ? out : null;
}

// error 可以是字符串、{message} 或 CLI 的 {stage, exitCode, errors:[{code,message,path}]}。
function describeError(err) {
  if (err == null) return { error: null, errorDetails: [] };
  if (typeof err === 'string') return { error: err, errorDetails: [] };
  if (typeof err !== 'object') return { error: String(err), errorDetails: [] };
  const details = Array.isArray(err.errors)
    ? err.errors.slice(0, 50).map((e) => (e && typeof e === 'object' ? { code: str(e.code), message: str(e.message) ?? JSON.stringify(e), path: str(e.path) } : { message: String(e) }))
    : [];
  const stage = str(err.stage);
  const head = str(err.message) ?? (details[0] ? `${details[0].path ? `${details[0].path}：` : ''}${details[0].message}` : null);
  const error = [stage ? `${stage} 阶段失败` : null, head].filter(Boolean).join('：') || '渲染失败';
  return { error, errorDetails: details };
}

async function loadEntry(root, rootIndex, dir, now, roots = []) {
  const rel = path.relative(root, dir).split(path.sep).join('/') || '.';
  const key = `${rootIndex}:${rel}`;
  const dirName = rel === '.' ? path.basename(root) : path.basename(dir);
  const notes = [];
  const entry = { key, rel, rootIndex, dirName, notes, dirAbs: dir };

  let report;
  try {
    report = await readJson(path.join(dir, 'report.json'));
  } catch (err) {
    entry.broken = true;
    entry.title = dirName;
    entry.id = dirName;
    entry.state = 'broken';
    entry.files = {};
    entry.reportWarnings = [];
    entry.brokenReason =
      err.code === 'too_large'
        ? `report.json 有 ${(err.size / 1048576).toFixed(1)} MB，超过 2 MB 上限，没有读取。`
        : err instanceof SyntaxError
          ? `report.json 不是合法的 JSON：${err.message}`
          : `report.json 读取失败：${err.code ?? err.message}`;
    return entry;
  }
  if (!report || typeof report !== 'object' || Array.isArray(report)) {
    return Object.assign(entry, {
      broken: true, title: dirName, id: dirName, state: 'broken', files: {}, reportWarnings: [],
      brokenReason: 'report.json 顶层应是一个对象。',
    });
  }

  if (report.version !== 1) notes.push(`report.json 的 version 是 ${JSON.stringify(report.version ?? null)}，查看器按 version 1 解读，部分信息可能缺失。`);
  entry.id = str(report.id) ?? dirName;
  if (!str(report.id)) notes.push('report.json 缺少 id，暂用目录名代替。');
  entry.title = str(report.title) ?? entry.id;
  entry.work = str(report.work) ?? entry.title;
  entry.seed = report.seed ?? null;
  entry.fps = num(report.fps);
  entry.width = num(report.width);
  entry.height = num(report.height);
  entry.durationTicks = num(report.durationTicks);
  entry.durationSec = entry.durationTicks != null ? entry.durationTicks / TICKS_PER_SECOND : null;
  entry.sceneSha256 = str(report.sceneSha256)?.toLowerCase() ?? null;
  entry.stats = report.stats && typeof report.stats === 'object' ? report.stats : null;
  entry.createdAt = str(report.createdAt) ?? str(report.generatedAt);
  for (const f of ['fps', 'width', 'height', 'durationTicks']) {
    if (report[f] == null) notes.push(`report.json 缺少 ${f}。`);
    else if (num(report[f]) == null) notes.push(`report.json 的 ${f} 不是数字。`);
  }
  entry.reportWarnings = Array.isArray(report.warnings)
    ? report.warnings.map((w) => (typeof w === 'string' ? { message: w } : w && typeof w === 'object' ? w : { message: String(w) }))
    : [];
  if (report.warnings != null && !Array.isArray(report.warnings)) notes.push('report.json 的 warnings 不是数组，已忽略。');

  const status = report.status;
  if (status === 'failed') entry.state = 'failed';
  else {
    entry.state = 'preview';
    if (status !== 'preview') notes.push(`status 为 ${JSON.stringify(status ?? null)}，不是 preview 或 failed，按离线预览显示。`);
  }
  Object.assign(entry, describeError(report.error ?? report.failure));
  const source = report.source && typeof report.source === 'object' ? report.source : {};
  entry.variant = str(source.variant);
  entry.effect = str(source.effect);
  entry.params = flatPrimitives(source.params);
  entry.render = flatPrimitives(report.render);
  const fs_ = report.stats?.filmstrip;
  entry.keyframeTicks = fs_ && Array.isArray(fs_.ticks) && fs_.ticks.length > 0 && fs_.ticks.length <= 64 && fs_.ticks.every((t) => num(t) != null) ? fs_.ticks : null;

  // 文件白名单：report 声明的 artifacts + 约定文件名回退。
  const dirReal = await fs.realpath(dir);
  const declared = report.artifacts && typeof report.artifacts === 'object' && !Array.isArray(report.artifacts) ? report.artifacts : {};
  if (report.artifacts != null && declared !== report.artifacts) notes.push('report.json 的 artifacts 不是对象，改用约定文件名查找。');
  const files = {};
  for (const [name, rel] of Object.entries(declared)) {
    if (!/^[\w.-]{1,64}$/.test(name)) continue;
    const r = await resolveFile(dir, dirReal, name, rel, true);
    files[name] = r;
  }
  for (const [name, rel] of Object.entries(CONVENTIONAL)) {
    if (files[name]?.ok) continue;
    const r = await resolveFile(dir, dirReal, name, rel, false);
    if (r.ok) {
      if (files[name]) notes.push(`artifacts.${name} 指向的 ${files[name].rel} 不可用，已回退到约定文件 ${rel}。`);
      files[name] = r;
    } else if (!files[name] && name === 'report') {
      files[name] = r;
    }
  }
  for (const f of Object.values(files)) {
    if (f.ok) continue;
    if (f.problem === 'unsafe') notes.push(`artifacts.${f.name} 的路径 ${JSON.stringify(f.rel)} 指向作品目录之外，已拒绝。`);
    else if (f.declared) notes.push(`artifacts.${f.name} 声明的 ${f.rel} 不存在。`);
  }
  if (!files.preview?.ok && entry.state !== 'failed') notes.push('没有找到预览视频（preview.mp4）。');
  if (!files.cover?.ok && entry.state !== 'failed') notes.push('没有找到封面图（cover.png）。');
  entry.files = files;
  entry.hasPreview = !!files.preview?.ok;

  // 场景哈希：以磁盘上的 scene.json 为准。
  entry.sceneShaActual = null;
  const sceneInfo = { ok: false };
  if (files.scene?.ok) {
    entry.sceneShaActual = await sha256File(files.scene.abs, { size: files.scene.size, mtimeMs: files.scene.mtimeMs });
    if (files.scene.size <= 8 * 1024 * 1024) {
      const bytes = await fs.readFile(files.scene.abs).catch(() => null);
      if (bytes) Object.assign(sceneInfo, { ok: true, bytes, sha256: createHash('sha256').update(bytes).digest('hex') });
    }
    if (entry.sceneSha256 && entry.sceneShaActual !== entry.sceneSha256) {
      notes.push('scene.json 的实际 sha256 与 report.json 记录的 sceneSha256 不一致，预览可能不是当前场景渲染的。');
    }
  }

  entry.packageInfo = {};
  for (const f of Object.values(files)) {
    if (!f.ok || f.kind !== 'package') continue;
    entry.packageInfo[f.name] = await inspectPackage(dir, dirReal, f, files);
  }
  entry.packages = Object.keys(entry.packageInfo);
  for (const p of Object.values(entry.packageInfo)) {
    if (p.replayArchive) notes.push(`${p.file} 是作品/重放归档，不是可安装包：${p.replayArchive}`);
    else if (p.shell) notes.push(`安装包 ${p.file} 是空壳：${p.shell}`);
    else if (p.manifest.problem) notes.push(`安装包 ${p.file} 的清单不可用：${p.manifest.problem}`);
  }
  entry.exported = Object.values(entry.packageInfo).some((p) => !p.shell && !p.replayArchive);

  // 独立重放：便携包逐文件核对、与 report 绑定、扫描本机路径。
  entry.replay = await inspectReplay(dir, report, sceneInfo, { roots }).catch((err) => ({
    state: 'invalid', label: `便携包核对出错（${err.code ?? '内部错误'}）`, problems: [{ code: 'portable_unreadable', path: PORTABLE_DIR, message: `核对时出错：${err.code ?? err.name}` }], hints: [], files: null, localPaths: [],
  }));
  if (entry.replay.state === 'invalid' || entry.replay.state === 'missing' || entry.replay.state === 'failed') {
    notes.push(`${entry.replay.label}（${entry.replay.problems.length} 个问题，见“独立重放”）。`);
  } else if (entry.replay.state === 'private') {
    notes.push(`便携包有 ${entry.replay.localPaths.length} 处本机路径，默认不提供下载，完整作品 ZIP 也不带它。`);
  }

  // 发布作品：呈现方式与分项验收。
  await loadRelease(dir, dirReal, report, entry, now);

  // 目标预览：主动核对 scene.json 登记的预览视频、封面、胶片条，不符则视觉作废、整体不通过。
  const integrity = await inspectTargetOutputs({ report, files: entry.files, sceneShaActual: entry.sceneShaActual }, {
    resolve: (name, rel) => resolveFile(dir, dirReal, name, rel, false), hash: (f) => sha256File(f.abs, f), readJson,
  }).catch((err) => ({ applicable: true, ok: false, items: [], problems: [`目标预览产物核对出错：${err.message}`] }));
  degradeAcceptance(entry.acceptance, integrity);
  if (integrityNote(integrity)) notes.push(integrityNote(integrity));
  // 产物与来源记录不符时，“按资源包渲染”不再成立：降为存疑，不自封真实预览。
  if (integrity?.applicable && !integrity.ok && entry.presentation.mode === 'target-preview') {
    entry.presentation = { ...entry.presentation, mode: 'target-preview-unverified', trusted: false, label: '声明为按资源包渲染，但预览产物与来源记录不符，不予采信', problems: [...entry.presentation.problems, ...integrity.problems.slice(0, 10)] };
  }

  entry.verification = await loadVerification(dir, dirReal, report, entry, now);
  degradeVerification(entry.verification, integrity);
  if (entry.presentation.release && entry.presentation.mode !== 'target-preview' && entry.verification.verified) {
    notes.push('实机验证证据核对通过，但预览不是按资源包渲染的画面，预览与实机外观可能不同。');
  }
  if (report.render?.verified === true && !entry.verification.verified) notes.push('report.render.verified 为 true，但没有通过核对的实机验证证据，仍按离线预览显示。');

  // 声音：在白名单定型（含实机记录）之后核对，带声音的文件是否可分享以此为准；非原创时便携包降为“需本机资源”。
  entry.audio = await workAudio(report, entry.files, entry.replay.audio, { hash: (f) => sha256File(f.abs, f), readJson });
  applyAudioToReplay(entry.replay, entry.audio);
  if (entry.audio.present && entry.audio.state !== 'original') {
    notes.push(`声音：${entry.audio.label}${entry.audio.problems.length ? `（${entry.audio.problems.length} 个问题，见“声音”）` : ''}。`);
  }
  return entry;
}

// ---------- 发布作品：呈现方式与分项验收 ----------

async function loadRelease(dir, dirReal, report, entry, now) {
  const release = isReleaseReport(report);
  const declared = typeof report.presentation?.mode === 'string' || typeof report.render?.presentation === 'string';
  let previewSha256 = null;
  let releaseDoc = null;
  if (release || declared) {
    if (entry.files.preview?.ok) previewSha256 = await sha256File(entry.files.preview.abs, entry.files.preview);
    if (entry.files.release?.ok && entry.files.release.size <= MAX_JSON_BYTES) releaseDoc = await readJson(entry.files.release.abs).catch(() => null);
  }
  entry.presentation = describePresentation(report, { previewSha256, releaseDoc });
  for (const p of entry.presentation.problems) entry.notes.push(`呈现方式：${p}。`);

  entry.acceptance = null;
  let af = entry.files.acceptance?.ok ? entry.files.acceptance : null;
  if (!af && release) {
    const r = await resolveFile(dir, dirReal, 'acceptance', 'acceptance.json', false);
    if (r.ok) af = r;
  }
  if (!af) return;
  let doc;
  try {
    doc = await readJson(af.abs);
  } catch {
    entry.acceptance = { present: true, recognized: false, bound: false, overall: 'unknown', dims: [], problems: [`${af.rel} 无法解析，不解读其中的验收结论。`], passed: false, file: af.rel };
    return;
  }
  const packages = Object.values(entry.packageInfo).filter((p) => !p.shell && !p.replayArchive).map((p) => ({ sha256: p.sha256 }));
  const fileHash = async (rel) => {
    const r = await resolveFile(dir, dirReal, 'x', rel, false);
    return r.ok ? sha256File(r.abs, r) : null;
  };
  entry.acceptance = { ...(await readAcceptance(doc, {
    sceneSha256: entry.sceneSha256, sceneShaActual: entry.sceneShaActual, packages, previewSha256, presentation: entry.presentation, now, fileHash,
  })), file: af.rel };
}

// ---------- 安装包 ----------

// 只读 ZIP 的中央目录，数出有内容的文件条目；.zip/.jar/.mcpack/.mcaddon 都是 ZIP 格式。
async function zipEntries(file, size) {
  const fh = await fs.open(file, 'r');
  try {
    const tailLen = Math.min(size, 22 + 65535);
    const tail = Buffer.alloc(tailLen);
    await fh.read(tail, 0, tailLen, size - tailLen);
    let eocd = -1;
    for (let i = tailLen - 22; i >= 0; i--) if (tail.readUInt32LE(i) === 0x06054b50) { eocd = i; break; }
    if (eocd < 0) return null;
    const total = tail.readUInt16LE(eocd + 10);
    const cdSize = tail.readUInt32LE(eocd + 12);
    const cdOff = tail.readUInt32LE(eocd + 16);
    if (total === 0xffff || cdSize === 0xffffffff || cdOff === 0xffffffff) return { zip64: true, total: Infinity, files: Infinity };
    if (cdOff + cdSize > size || cdSize > 64 * 1024 * 1024) return null;
    const cd = Buffer.alloc(cdSize);
    await fh.read(cd, 0, cdSize, cdOff);
    let pos = 0;
    let files = 0;
    const names = [];
    for (let i = 0; i < total; i++) {
      if (pos + 46 > cd.length || cd.readUInt32LE(pos) !== 0x02014b50) return null;
      const usize = cd.readUInt32LE(pos + 24);
      const nameLen = cd.readUInt16LE(pos + 28);
      const name = cd.toString('utf8', pos + 46, pos + 46 + nameLen);
      if (!name.endsWith('/') && usize > 0) files++;
      if (names.length < 20000) names.push(name);
      pos += 46 + nameLen + cd.readUInt16LE(pos + 30) + cd.readUInt16LE(pos + 32);
    }
    return { total, files, names };
  } finally {
    await fh.close();
  }
}

// 每个安装包旁边必须有一份清单 <包路径>.manifest.json，写明包的 sha256、名称、版本和依赖。
async function inspectPackage(dir, dirReal, f, files) {
  const info = { name: f.name, file: f.rel, size: f.size, sha256: await sha256File(f.abs, f), shell: null, fileEntries: null, manifest: { file: `${f.rel}.manifest.json` } };
  if (f.size === 0) info.shell = '文件为 0 字节。';
  else if (PACKAGE_EXT.has(path.extname(f.rel).toLowerCase())) {
    const z = await zipEntries(f.abs, f.size).catch(() => null);
    if (!z) info.shell = '不是可读取的 ZIP/JAR 归档。';
    else if (z.files === 0) info.shell = `归档里没有任何有内容的文件（共 ${z.total} 个条目）。`;
    else info.fileEntries = z.files;
    const marker = replayMarker(z?.names);
    if (marker) info.replayArchive = `归档里有 ${marker}，这是作品库导出的作品或重放包，安装不了，不算已导出，也不能作为实机验证的依据。`;
  }
  const m = info.manifest;
  const mf = await resolveFile(dir, dirReal, freeName(files, `${f.name}.manifest`), m.file, false);
  if (!mf.ok) {
    m.problem = mf.problem === 'unsafe' ? '清单路径越界，已拒绝。' : `缺少清单 ${m.file}。`;
    return info;
  }
  files[mf.name] = mf;
  m.sha256 = await sha256File(mf.abs, mf);
  let doc;
  try {
    doc = await readJson(mf.abs);
  } catch {
    m.problem = '清单不是合法的 JSON。';
    return info;
  }
  m.declaredSha256 = str(doc?.sha256)?.toLowerCase() ?? null;
  m.packageName = str(doc?.name);
  m.version = str(doc?.version);
  m.dependencies = depList(doc?.dependencies);
  if (!m.declaredSha256) m.problem = '清单缺少 sha256。';
  else if (m.declaredSha256 !== info.sha256) m.problem = '清单里的 sha256 与当前安装包不符，清单描述的是另一个文件。';
  else if (!m.version) m.problem = '清单缺少 version。';
  else if (!m.dependencies) m.problem = '清单缺少 dependencies 数组（没有依赖时写 []）。';
  return info;
}

function freeName(files, base) {
  let name = base;
  for (let i = 2; files[name]; i++) name = `${base}-${i}`;
  return name;
}

// 依赖摘要：每项 "名称@版本"，排序去重；格式不对返回 null。
function depList(v) {
  if (!Array.isArray(v)) return null;
  const out = [];
  for (const d of v) {
    if (typeof d === 'string' && d.includes('@')) out.push(d.trim());
    else if (d && typeof d === 'object' && str(d.name) && str(d.version)) out.push(`${str(d.name)}@${str(d.version)}`);
    else return null;
  }
  return [...new Set(out)].sort();
}

function depDiff(expected, actual) {
  const name = (s) => s.slice(0, s.lastIndexOf('@'));
  const ex = new Map(expected.map((d) => [name(d), d]));
  const ac = new Map(actual.map((d) => [name(d), d]));
  const out = [];
  for (const [n, d] of ac) if (!ex.has(n)) out.push(`新增 ${d}`);
  for (const [n, d] of ex) if (!ac.has(n)) out.push(`缺少 ${d}`);
  for (const [n, d] of ac) if (ex.has(n) && ex.get(n) !== d) out.push(`${ex.get(n)} → ${d}`);
  return out;
}

// ---------- 实机验证证据 ----------

// 证据来自同目录 verification.json 或 report.verification。证据是自述记录：查看器只核对字段是否齐全、
// 是否与当前场景/安装包/记录文件对应，不证明证据真实。任何一项不满足都不算通过。
const ISO_TIME = /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}(:\d{2}(\.\d+)?)?(Z|[+-]\d{2}:?\d{2})$/;

async function loadVerification(dir, dirReal, report, entry, now) {
  let evidence = null;
  let source = null;
  const vf = await resolveFile(dir, dirReal, 'verification', 'verification.json', false);
  if (vf.ok) {
    entry.files.verification = vf;
    try {
      evidence = await readJson(vf.abs);
    } catch {
      return unverified({ present: true, source: 'verification.json' }, [{ key: 'file', label: '证据文件', ok: false, message: 'verification.json 无法解析，不能作为实机验证证据。' }]);
    }
    source = 'verification.json';
  } else if (report.verification && typeof report.verification === 'object') {
    evidence = report.verification;
    source = 'report.json';
  }
  if (!evidence || typeof evidence !== 'object' || Array.isArray(evidence)) {
    return unverified({ present: source !== null, source }, source !== null ? [{ key: 'file', label: '证据文件', ok: false, message: '证据顶层应是一个对象。' }] : []);
  }

  const target = evidence.target && typeof evidence.target === 'object' ? evidence.target : {};
  const info = {
    present: true,
    source,
    schema: str(evidence.schema),
    passed: evidence.passed === true,
    method: str(evidence.method),
    at: str(evidence.verifiedAt),
    expiresAt: str(evidence.expiresAt),
    executor: str(evidence.executor),
    client: str(evidence.client),
    target: { environment: str(target.environment), version: str(target.version) },
    scope: Array.isArray(evidence.scope) ? evidence.scope.map(str).filter(Boolean) : str(evidence.scope) ? [str(evidence.scope)] : [],
    note: str(evidence.note),
    evidenceSceneSha256: str(evidence.scene?.sha256)?.toLowerCase() ?? null,
    records: [],
    packages: [],
  };
  const checks = [];
  const add = (key, label, ok, message, expected, actual) => checks.push({ key, label, ok, message: ok ? null : message, expected: expected ?? null, actual: actual ?? null });

  add('passed', '结论', info.passed, `passed 必须是 true，当前为 ${evidence.passed === undefined ? '缺失' : JSON.stringify(evidence.passed)}。`);
  add('method', '记录方式', !!info.method, '缺少 method（怎么验证的）。');
  const at = info.at && ISO_TIME.test(info.at) ? Date.parse(info.at) : NaN;
  add('verifiedAt', '验证时间', Number.isFinite(at) && at <= now + 5 * 60 * 1000,
    !info.at ? '缺少 verifiedAt。' : !Number.isFinite(at) ? `verifiedAt ${JSON.stringify(info.at)} 不是带时区的 ISO 8601 时间。` : `verifiedAt ${info.at} 晚于当前时间。`);
  if (info.expiresAt) {
    const exp = ISO_TIME.test(info.expiresAt) ? Date.parse(info.expiresAt) : NaN;
    add('expiresAt', '有效期', Number.isFinite(exp) && exp > now, Number.isFinite(exp) ? `证据已于 ${info.expiresAt} 过期。` : `expiresAt ${JSON.stringify(info.expiresAt)} 不是带时区的 ISO 8601 时间。`);
  }
  add('executor', '执行者', !!info.executor, '缺少 executor（谁执行的验证）。');
  add('client', '测试客户端', !!info.client, '缺少 client（用什么客户端及版本测试）。');
  add('target', '目标环境', !!(info.target.environment && info.target.version),
    `target 需要 environment 和 version，当前缺少 ${[!info.target.environment && 'environment', !info.target.version && 'version'].filter(Boolean).join('、')}。`);
  add('scope', '验证范围', info.scope.length > 0, '缺少 scope（验证覆盖了哪些内容）。');
  if (entry.state === 'failed') add('render', '渲染状态', false, '渲染状态为失败，不标记为实机验证。');

  // 场景：证据 = report = 磁盘实算。
  const sceneMsg = !info.evidenceSceneSha256
    ? (str(evidence.sceneSha256) ? '证据只有旧格式的顶层 sceneSha256；请按约定写 scene.sha256 并补齐其他字段。' : '证据缺少 scene.sha256，无法确认对应哪个场景。')
    : !entry.sceneSha256 ? 'report.json 缺少 sceneSha256，无法核对。'
      : !entry.sceneShaActual ? '找不到 scene.json，无法核对当前场景。'
        : entry.sceneShaActual !== entry.sceneSha256 ? 'scene.json 已在渲染后改动，与 report.sceneSha256 不一致。'
          : '证据对应的是另一版场景，当前场景未经实机验证。';
  add('scene', '场景', !!info.evidenceSceneSha256 && info.evidenceSceneSha256 === entry.sceneSha256 && info.evidenceSceneSha256 === entry.sceneShaActual,
    sceneMsg, info.evidenceSceneSha256, entry.sceneShaActual ?? entry.sceneSha256);

  // 安装包：当前每个包都要有对应证据，证据里的包也都要仍然存在。
  const evPkgs = (Array.isArray(evidence.packages) ? evidence.packages : evidence.package ? [evidence.package] : [])
    .filter((p) => p && typeof p === 'object')
    .map((p) => ({ artifact: str(p.artifact), file: str(p.file), sha256: str(p.sha256)?.toLowerCase() ?? null, version: str(p.version), manifestSha256: str(p.manifestSha256)?.toLowerCase() ?? null, dependencies: depList(p.dependencies) }));
  info.packages = evPkgs;
  const used = new Set();
  for (const p of Object.values(entry.packageInfo)) {
    const ev = evPkgs.find((x) => x.artifact === p.name) ?? evPkgs.find((x) => x.file === p.file);
    const label = `安装包 ${p.file}`;
    if (ev) used.add(ev);
    if (p.replayArchive) { add(`pkg:${p.name}`, label, false, p.replayArchive); continue; }
    if (p.shell) { add(`pkg:${p.name}`, label, false, `空壳包不能作为通过依据：${p.shell}`); continue; }
    if (p.manifest.problem) { add(`pkg:${p.name}`, label, false, `清单不可用：${p.manifest.problem}`); continue; }
    if (!ev) { add(`pkg:${p.name}`, label, false, '当前有这个安装包，但证据没有记录它，实机验证的不是这个包。', null, p.sha256); continue; }
    if (ev.sha256 !== p.sha256) {
      const same = ev.file && path.posix.basename(ev.file) === path.posix.basename(p.file);
      const vers = ev.version && p.manifest.version && ev.version !== p.manifest.version ? `证据 ${ev.version}，当前 ${p.manifest.version}；` : '';
      add(`pkg:${p.name}`, label, false, `${same ? '与证据里的包同名但内容不同（可能换了版本）' : '安装包已被替换，与证据里的包不是同一个文件'}（${vers}sha256 不同），当前包未经实机验证。`, ev.sha256, p.sha256);
      continue;
    }
    add(`pkg:${p.name}`, label, true);
    add(`ver:${p.name}`, `${label} 版本`, ev.version === p.manifest.version, ev.version ? '证据记录的版本与清单不同。' : '证据缺少包版本。', ev.version, p.manifest.version);
    add(`man:${p.name}`, `${label} 清单`, ev.manifestSha256 === p.manifest.sha256, ev.manifestSha256 ? '清单已改动，与证据记录的不同。' : '证据缺少 manifestSha256。', ev.manifestSha256, p.manifest.sha256);
    const diff = ev.dependencies ? depDiff(ev.dependencies, p.manifest.dependencies) : null;
    add(`dep:${p.name}`, `${label} 依赖`, !!diff && diff.length === 0, diff ? `依赖与证据不同：${diff.join('；')}。` : '证据缺少依赖摘要 dependencies（没有依赖时写 []）。',
      ev.dependencies?.join(', ') || (ev.dependencies ? '无' : null), p.manifest.dependencies.join(', ') || '无');
  }
  for (const ev of evPkgs) {
    if (used.has(ev)) continue;
    add(`gone:${ev.artifact ?? ev.file}`, `安装包 ${ev.file ?? ev.artifact ?? '?'}`, false, '证据记录了这个安装包，但当前作品里没有它。', ev.sha256, '不存在');
  }

  // 实机记录：至少一份存在、哈希相符、不是视频的记录文件。
  const recs = Array.isArray(evidence.records) ? evidence.records : [];
  const workFiles = new Set(Object.values(entry.files).filter((f) => f.ok).map((f) => f.abs));
  let good = 0;
  for (const [i, r] of recs.entries()) {
    const file = str(r?.file);
    const rec = { kind: str(r?.kind), file, ok: false, problem: null };
    info.records.push(rec);
    if (!file) { rec.problem = '缺少 file。'; continue; }
    const rf = await resolveFile(dir, dirReal, freeName(entry.files, `record-${i + 1}`), file, false);
    if (!rf.ok) { rec.problem = rf.problem === 'unsafe' ? '路径越界，已拒绝。' : '文件不存在。'; continue; }
    rec.file = rf.rel;
    if (rf.rel === PORTABLE_DIR || rf.rel.startsWith(`${PORTABLE_DIR}/`)) { rec.problem = '这是便携重放包里的文件，不是实机记录。'; continue; }
    if (workFiles.has(rf.abs)) { rec.problem = '这是作品自身的文件（渲染产物、场景、报告或安装包），不是实机记录。'; continue; }
    if (rf.kind === 'video' || rec.kind === 'video') { rec.problem = '视频不是验证记录。'; continue; }
    const want = str(r?.sha256)?.toLowerCase();
    const got = await sha256File(rf.abs, rf);
    if (!want) { rec.problem = '缺少 sha256。'; continue; }
    if (want !== got) { rec.problem = '文件内容与证据记录的 sha256 不同。'; continue; }
    rec.ok = true;
    rec.artifact = rf.name;
    entry.files[rf.name] = rf;
    good++;
  }
  add('records', '实机记录', good > 0,
    recs.length === 0 ? '证据没有附带任何实机记录（日志、截图或检查清单），只有结论不算通过。' : `没有可核对的实机记录：${info.records.filter((r) => !r.ok).map((r) => `${r.file ?? '?'} ${r.problem.replace(/。$/, '')}`).join('；')}。`,
    null, `${good}/${recs.length} 份可核对`);

  // 发布作品的分项验收：有记录时必须整体通过，验证面板才可能变绿（与 studio-release 的 gallery_false_green 同口径）。
  const acc = entry.acceptance;
  if (acc?.present) {
    add('acceptance', '分项验收', acc.passed,
      !acc.recognized ? (acc.problems[0] ?? '验收记录无法解读。')
        : !acc.bound ? `验收记录不对应当前版本：${acc.problems.join('')}`
          : `分项验收未整体通过：${acc.dims.filter((d) => d.status !== 'passed' && !(d.key === 'sound' && d.status === 'not_applicable')).map((d) => `${d.label}${DIM_LABEL[d.status] ?? d.status}`).join('、') || '缺少整体签收'}。`,
      null, acc.overall);
  }

  const pkgNames = Object.values(entry.packageInfo).map((p) => p.file);
  info.coverage = pkgNames.length ? `场景 + 安装包 ${pkgNames.join('、')}` : '仅场景（没有安装包）';
  const failed = checks.filter((c) => !c.ok);
  return { ...info, checks, verified: failed.length === 0, reasons: failed.map((c) => c.message), reason: failed[0]?.message ?? null };
}

function unverified(info, checks) {
  return { ...info, checks, verified: false, reasons: checks.map((c) => c.message), reason: checks[0]?.message ?? null, records: [], packages: [] };
}

export async function scanLibrary(roots, { now = Date.now() } = {}) {
  const issues = [];
  const rootInfo = [];
  const entries = [];
  const realRoots = roots.map((r) => path.resolve(r));
  for (const [i, input] of roots.entries()) {
    const abs = path.resolve(input);
    const info = { index: i, input, path: abs, ok: false };
    rootInfo.push(info);
    let st;
    try {
      st = await fs.stat(abs);
    } catch (err) {
      info.problem = err.code === 'ENOENT' ? '目录不存在' : `无法访问（${err.code ?? err.message}）`;
      continue;
    }
    if (!st.isDirectory()) {
      info.problem = '这是一个文件，不是目录';
      continue;
    }
    info.ok = true;
    const real = await fs.realpath(abs);
    realRoots.push(real);
    const dirs = await findReports(real, issues);
    for (const dir of dirs) {
      const e = await loadEntry(real, i, dir, now, realRoots).catch((err) => ({
        key: `${i}:${path.relative(real, dir) || '.'}`, rel: path.relative(real, dir) || '.', rootIndex: i,
        dirName: path.basename(dir), title: path.basename(dir), id: path.basename(dir), state: 'broken', broken: true,
        brokenReason: `读取失败：${err.message}`, files: {}, reportWarnings: [], notes: [],
      }));
      entries.push(e);
    }
    info.count = dirs.length;
  }
  return { scannedAt: Date.now(), roots: rootInfo, entries, issues };
}

// 给前端的视图：去掉绝对路径。
export function publicEntry(e) {
  const files = {};
  for (const [name, f] of Object.entries(e.files ?? {})) {
    files[name] = f.ok
      ? { name, rel: f.rel, ok: true, size: f.size, mtimeMs: f.mtimeMs, kind: f.kind, declared: f.declared }
      : { name, rel: f.rel, ok: false, problem: f.problem, declared: f.declared };
  }
  const blocked = new Map((e.audio?.blocked ?? []).map((b) => [b.rel, b.reason]));
  for (const f of Object.values(files)) if (f.ok && blocked.has(f.rel)) f.shareBlocked = blocked.get(f.rel);
  const packageInfo = {};
  for (const [k, p] of Object.entries(e.packageInfo ?? {})) packageInfo[k] = { ...p, replayArchive: p.replayArchive ?? null };
  const { verification } = e;
  return {
    key: e.key, rel: e.rel, rootIndex: e.rootIndex, dirName: e.dirName,
    id: e.id, title: e.title, work: e.work ?? e.title, state: e.state, broken: !!e.broken, brokenReason: e.brokenReason ?? null,
    seed: e.seed ?? null, fps: e.fps ?? null, width: e.width ?? null, height: e.height ?? null,
    durationTicks: e.durationTicks ?? null, durationSec: e.durationSec ?? null,
    sceneSha256: e.sceneSha256 ?? null, sceneShaActual: e.sceneShaActual ?? null,
    stats: e.stats ?? null, createdAt: e.createdAt ?? null, error: e.error ?? null, errorDetails: e.errorDetails ?? [],
    variant: e.variant ?? null, effect: e.effect ?? null, params: e.params ?? null, render: e.render ?? null, keyframeTicks: e.keyframeTicks ?? null,
    reportWarnings: e.reportWarnings ?? [], notes: e.notes ?? [],
    hasPreview: !!e.hasPreview, exported: !!e.exported, packages: e.packages ?? [], packageInfo,
    replay: publicReplay(e.replay) ?? { state: 'na', label: '', problems: [], hints: [], localPaths: [] },
    presentation: e.presentation ?? null,
    audio: publicAudio(e.audio),
    acceptance: e.acceptance ?? null,
    verified: !!verification?.verified,
    verification: verification ? { ...verification } : { present: false, verified: false, reason: null, reasons: [], checks: [], records: [], packages: [] },
    files,
  };
}
