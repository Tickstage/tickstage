// 发布前核对：作品报告 ↔ 交付包 ↔ 插件，全部按实算哈希绑定，名字只作辅助一致性检查。
import { spawnSync } from 'node:child_process';
import fs from 'node:fs/promises';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { readZip, ZipError } from './zip.mjs';
import { Issues, isObj, parseJson, parsePluginRequirement, parsePluginYml, readFileOr, satisfies, sha1, sha256, str, isFile } from './util.mjs';

const STUDIO_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../../..');
const DEFAULT_STUDIO_FX = path.join(STUDIO_ROOT, 'delivery/packer/target/release/studio-fx');

// ---------- 作品报告 ----------

export async function inspectWork(input, iss) {
  if (!input) { iss.err('missing_input', '缺少作品报告（--report 作品目录或 report.json）。', { path: 'report', hint: '传入 studio CLI 渲染出的作品目录，例如 out/lib/<id>/。' }); return null; }
  let dir = path.resolve(input);
  let reportPath = path.join(dir, 'report.json');
  if (await isFile(dir)) { reportPath = dir; dir = path.dirname(dir); }
  const reportBuf = await readFileOr(reportPath);
  if (!reportBuf) { iss.err('report_missing', `找不到作品报告 ${path.basename(reportPath)}。`, { path: 'report', hint: '先用 ./tickstage render <bundle>/preview/<id>.scene.json --out <dir> 渲染交付包里的预览场景。' }); return null; }
  const report = parseJson(reportBuf);
  if (!isObj(report)) { iss.err('report_invalid', 'report.json 不是 JSON 对象。', { path: 'report' }); return null; }
  if (report.format === 'studio-fx-target-preview-report' || (await readFileOr(path.join(dir, '.studio-fx-preview'))) || (await readFileOr(path.join(dir, '..', '.studio-fx-preview')))) {
    iss.err('target_preview_untrusted', '这是 studio-fx-preview 的输出目录。发布不接受外部渲染好的目标预览（视频、报告都可能来自别的包或被改过）。', { path: 'report', hint: '改用 publish --target-preview --bundle <交付包> ...：由发布工具从已核对的交付包字节重新渲染并绑定。' });
    return null;
  }
  if (report.version !== 1) iss.err('report_version', `report.json 的 version 应为 1，当前为 ${JSON.stringify(report.version ?? null)}。`, { path: 'report#/version' });
  if (report.status === 'failed') iss.err('report_failed', '作品渲染状态为 failed，不能发布。', { path: 'report#/status', hint: '修复渲染错误后重新渲染。' });
  else if (report.status !== 'preview') iss.err('report_status', `作品 status 应为 "preview"，当前为 ${JSON.stringify(report.status ?? null)}。`, { path: 'report#/status' });
  const sceneSha = str(report.sceneSha256)?.toLowerCase();
  if (!sceneSha) iss.err('report_scene_hash', 'report.json 缺少 sceneSha256，无法绑定场景。', { path: 'report#/sceneSha256' });

  const art = isObj(report.artifacts) ? report.artifacts : {};
  const pick = async (name, fallback, required) => {
    const rel = typeof art[name] === 'string' ? art[name] : fallback;
    if (path.isAbsolute(rel) || rel.split(/[\\/]/).includes('..')) { iss.err('report_artifact_unsafe', `artifacts.${name} 指向作品目录之外。`, { path: `report#/artifacts/${name}` }); return null; }
    const abs = path.join(dir, rel);
    const buf = await readFileOr(abs);
    if (!buf || buf.length === 0) {
      if (required) iss.err(`work_${name}_missing`, `作品缺少 ${name} 文件（${rel}）或为空。`, { path: `report#/artifacts/${name}`, hint: name === 'preview' ? '发布需要离线预览视频；用 ./tickstage render 重新渲染（不要加 --no-video）。' : undefined });
      return null;
    }
    return { rel, buf, sha256: sha256(buf), size: buf.length };
  };
  const scene = await pick('scene', 'scene.json', true);
  const preview = await pick('preview', 'preview.mp4', true);
  const cover = await pick('cover', 'cover.png', true);
  const filmstrip = await pick('filmstrip', 'filmstrip.png', false);
  if (scene && sceneSha && scene.sha256 !== sceneSha) {
    iss.err('scene_modified', 'scene.json 的实际 sha256 与 report.sceneSha256 不一致：预览不是用当前场景渲染的。', { path: 'report#/sceneSha256', expected: sceneSha, actual: scene.sha256, hint: '重新渲染作品，不要在渲染后手改 scene.json。' });
  }
  return { dir, reportBuf, report, reportSha256: sha256(reportBuf), sceneSha256: scene?.sha256 ?? null, files: { scene, preview, cover, filmstrip } };
}

// ---------- 交付包 ----------

function checkHashes(iss, where, entry, buf) {
  if (!buf) { iss.err('bundle_file_missing', `清单登记的 ${entry.path} 不存在。`, { path: where, hint: '交付目录不完整，用 studio-fx build 重新构建。' }); return false; }
  const bad = [];
  if (entry.size != null && entry.size !== buf.length) bad.push('size');
  if (entry.sha1 && entry.sha1 !== sha1(buf)) bad.push('sha1');
  if (entry.sha256 !== sha256(buf)) bad.push('sha256');
  if (bad.length) { iss.err('bundle_hash_mismatch', `${entry.path} 的 ${bad.join('/')} 与清单不符（文件被替换或清单过期）。`, { path: where, expected: entry.sha256, actual: sha256(buf), hint: '不要单独替换交付目录里的文件；重新 studio-fx build 整个目录。' }); return false; }
  return true;
}

function safeBundleRel(rel) {
  return typeof rel === 'string' && rel && !path.isAbsolute(rel) && !rel.includes('\\') && !rel.split('/').includes('..');
}

export async function inspectBundle(input, iss) {
  if (!input) { iss.err('missing_input', '缺少交付包目录（--bundle）。', { path: 'bundle', hint: '传入 studio-fx build --out 的目录，例如 delivery/dist/<id>/。' }); return null; }
  const dir = path.resolve(input);
  const st = await fs.stat(dir).catch(() => null);
  if (!st?.isDirectory()) { iss.err('bundle_missing', '交付包目录不存在。', { path: 'bundle' }); return null; }
  const listing = await listFiles(dir);
  if (listing.length === 0) { iss.err('bundle_empty', '交付包目录是空的。', { path: 'bundle', hint: '先运行 studio-fx build <fx.json> --out <dir>。' }); return null; }
  const manifestBuf = await readFileOr(path.join(dir, 'manifest.json'));
  if (!manifestBuf) { iss.err('bundle_manifest_missing', '交付包缺少 manifest.json，不是 studio-fx 交付目录。', { path: 'bundle/manifest.json', hint: '确认传入的是 studio-fx build 的输出目录，而不是 server-layout 或插件目录。' }); return null; }
  const manifest = parseJson(manifestBuf);
  if (!isObj(manifest) || manifest.format !== 'studio-fx-bundle' || manifest.formatVersion !== 1) {
    iss.err('bundle_format', 'manifest.json 不是 studio-fx-bundle v1。', { path: 'bundle/manifest.json' });
    return null;
  }
  const target = isObj(manifest.target) ? manifest.target : {};
  for (const k of ['minecraft', 'resourcePackFormat', 'playerPlugin', 'playbackFormatVersion']) {
    if (target[k] == null) iss.err('bundle_target', `manifest.target 缺少 ${k}。`, { path: `bundle/manifest.json#/target/${k}` });
  }
  const used = new Set(['manifest.json']);
  const rp = manifest.resourcePack;
  let resourcePack = null;
  if (!isObj(rp) || !safeBundleRel(rp.path) || !str(rp.sha256)) iss.err('bundle_resourcepack', 'manifest.resourcePack 缺少 path/sha256。', { path: 'bundle/manifest.json#/resourcePack' });
  else {
    used.add(rp.path);
    const buf = await readFileOr(path.join(dir, rp.path));
    if (checkHashes(iss, 'bundle/manifest.json#/resourcePack', rp, buf)) {
      resourcePack = { buf, rel: rp.path, size: buf.length, sha1: sha1(buf), sha256: sha256(buf), entries: null };
      inspectResourcePack(resourcePack, manifest, target, iss);
    }
  }
  const effects = [];
  const effs = Array.isArray(manifest.effects) ? manifest.effects : [];
  if (effs.length === 0) iss.err('bundle_no_effects', 'manifest.effects 为空，交付包里没有任何特效。', { path: 'bundle/manifest.json#/effects' });
  const ids = new Set();
  for (const [i, e] of effs.entries()) {
    const where = `bundle/manifest.json#/effects/${i}`;
    if (!isObj(e) || !str(e.id) || !str(e.version) || !str(e.namespace)) { iss.err('bundle_effect', '效果条目缺少 id/version/namespace。', { path: where }); continue; }
    if (ids.has(e.id)) iss.err('bundle_effect_duplicate', `效果 id ${e.id} 重复。`, { path: where });
    ids.add(e.id);
    const eff = { id: e.id, version: e.version, namespace: e.namespace, title: str(e.title), durationTicks: e.durationTicks, sourceSha256: str(e.source?.sha256), sounds: Array.isArray(e.sounds) ? e.sounds : [], itemModels: Array.isArray(e.itemModels) ? e.itemModels : [], capabilityStatus: e.capabilities?.status ?? null, playback: null, preview: null };
    for (const kind of ['playback', 'preview']) {
      const f = e[kind];
      if (!isObj(f) || !safeBundleRel(f.path) || !str(f.sha256)) { iss.err('bundle_effect_file', `效果 ${e.id} 缺少 ${kind} 文件登记。`, { path: `${where}/${kind}` }); continue; }
      used.add(f.path);
      const buf = await readFileOr(path.join(dir, f.path));
      if (checkHashes(iss, `${where}/${kind}`, f, buf)) eff[kind] = { buf, rel: f.path, size: buf.length, sha1: sha1(buf), sha256: sha256(buf) };
    }
    if (eff.playback) inspectPlayback(eff, resourcePack, target, iss, where);
    if (eff.capabilityStatus && eff.capabilityStatus !== 'ok') iss.warn('bundle_capability', `效果 ${e.id} 的能力状态为 ${eff.capabilityStatus}（存在省略或近似项），以 manifest 的 capabilities 为准。`, { path: `${where}/capabilities` });
    effects.push(eff);
  }
  for (const rel of listing) if (!used.has(rel)) iss.warn('bundle_unlisted_file', `交付目录里的 ${rel} 未在清单登记，不会进入发布。`, { path: `bundle/${rel}` });
  return { dir, manifestBuf, manifest, manifestSha256: sha256(manifestBuf), target, resourcePack, effects, customSounds: manifest.closure?.customSounds ?? [] };
}

function inspectResourcePack(rp, manifest, target, iss) {
  let entries;
  try { entries = readZip(rp.buf); } catch (e) {
    iss.err('resourcepack_corrupt', `资源包不是完整的 ZIP：${e instanceof ZipError ? e.message : e}`, { path: `bundle/${rp.rel}` });
    return;
  }
  rp.entries = entries.filter((x) => !x.dir).length;
  const names = new Set(entries.map((x) => x.name));
  const meta = entries.find((x) => x.name === 'pack.mcmeta');
  const pm = meta ? parseJson(meta.data)?.pack : null;
  if (!isObj(pm)) { iss.err('resourcepack_mcmeta', '资源包缺少可解析的 pack.mcmeta。', { path: `bundle/${rp.rel}#pack.mcmeta` }); }
  else {
    const fmt = target.resourcePackFormat;
    const min = pm.min_format ?? pm.pack_format;
    const max = pm.max_format ?? pm.pack_format;
    const lo = Array.isArray(min) ? min[0] : min;
    const hi = Array.isArray(max) ? max[0] : max;
    if (!(typeof lo === 'number' && typeof hi === 'number' && lo <= fmt && fmt <= hi)) {
      iss.err('resourcepack_format', `pack.mcmeta 的格式范围 ${JSON.stringify([min, max])} 不包含目标资源包格式 ${fmt}。`, { path: `bundle/${rp.rel}#pack.mcmeta` });
    }
  }
  for (const key of manifest.closure?.itemModels ?? []) {
    const m = /^([a-z0-9_.-]+):(.+)$/.exec(key);
    if (!m || !names.has(`assets/${m[1]}/items/${m[2]}.json`)) iss.err('resourcepack_closure', `资源包缺少 item_model ${key} 的定义。`, { path: `bundle/${rp.rel}`, hint: '资源包与清单不配套，重新构建交付目录。' });
  }
  if (rp.entries === 0) iss.err('resourcepack_empty', '资源包里没有任何文件。', { path: `bundle/${rp.rel}` });
}

function inspectPlayback(eff, rp, target, iss, where) {
  const doc = parseJson(eff.playback.buf);
  const p = `${where}/playback`;
  if (!isObj(doc) || doc.format !== 'studio-fx-playback') { iss.err('playback_format', `效果 ${eff.id} 的播放文件不是 studio-fx-playback。`, { path: p }); return; }
  if (doc.formatVersion !== target.playbackFormatVersion) iss.err('playback_version', `播放文件格式版本 ${doc.formatVersion} 与清单 playbackFormatVersion ${target.playbackFormatVersion} 不同。`, { path: p });
  const fx = isObj(doc.effect) ? doc.effect : {};
  if (fx.id !== eff.id || fx.version !== eff.version || fx.namespace !== eff.namespace) {
    iss.err('playback_effect_mismatch', `播放文件声明的效果 ${fx.namespace}:${fx.id}@${fx.version} 与清单 ${eff.namespace}:${eff.id}@${eff.version} 不同。`, { path: p, hint: '播放文件被换成了别的效果，重新构建交付目录。' });
  }
  if (doc.target?.minecraft !== target.minecraft || doc.target?.resourcePackFormat !== target.resourcePackFormat) {
    iss.err('playback_target_mismatch', `播放文件目标 ${doc.target?.minecraft}/${doc.target?.resourcePackFormat} 与清单 ${target.minecraft}/${target.resourcePackFormat} 不同。`, { path: p });
  }
  if (rp && (doc.resourcePack?.sha1 !== rp.sha1 || doc.resourcePack?.sha256 !== rp.sha256)) {
    iss.err('playback_resourcepack_mismatch', `效果 ${eff.id} 的播放文件绑定的资源包哈希与实际资源包不同（新播放文件配旧资源包或反之）。`, { path: p, expected: doc.resourcePack?.sha256 ?? null, actual: rp.sha256, hint: '播放文件和资源包必须来自同一次 studio-fx build。' });
  }
  if (eff.durationTicks != null && doc.durationTicks !== eff.durationTicks) iss.err('playback_duration', `播放文件时长 ${doc.durationTicks} 与清单 ${eff.durationTicks} 不同。`, { path: p });
  const known = new Set(eff.itemModels);
  for (const m of Array.isArray(doc.models) ? doc.models : []) if (!known.has(m)) iss.err('playback_model_unknown', `播放文件引用了清单里没有的模型 ${m}。`, { path: p });
}

// ---------- 插件 ----------

export async function inspectPlugin(input, target, iss) {
  if (!input) { iss.err('missing_input', '缺少播放插件 JAR（--plugin）。', { path: 'plugin', hint: '例如 delivery/dist/plugin/studio-fx-player-0.1.0.jar。' }); return null; }
  const file = path.resolve(input);
  const buf = await readFileOr(file);
  if (!buf || buf.length === 0) { iss.err('plugin_missing', '插件 JAR 不存在或为 0 字节。', { path: 'plugin' }); return null; }
  const digest = sha256(buf);
  const side = await readFileOr(`${file}.sha256`);
  if (side) {
    const want = side.toString('utf8').trim().split(/\s+/)[0]?.toLowerCase();
    if (want !== digest) iss.err('plugin_sidecar_mismatch', '插件旁的 .sha256 与 JAR 实际哈希不同（JAR 被替换）。', { path: 'plugin', expected: want, actual: digest });
  }
  let entries;
  try { entries = readZip(buf); } catch (e) { iss.err('plugin_corrupt', `插件不是完整的 JAR：${e.message}`, { path: 'plugin' }); return null; }
  const get = (n) => entries.find((x) => x.name === n)?.data;
  const ymlBuf = get('plugin.yml') ?? get('paper-plugin.yml');
  if (!ymlBuf) { iss.err('plugin_descriptor', 'JAR 里没有 plugin.yml，不是 Paper/Bukkit 插件。', { path: 'plugin' }); return null; }
  const yml = parsePluginYml(ymlBuf.toString('utf8'));
  const req = target ? parsePluginRequirement(target.playerPlugin) : null;
  if (target && !req) iss.err('bundle_target', `manifest.target.playerPlugin 无法解析：${JSON.stringify(target?.playerPlugin ?? null)}。`, { path: 'bundle/manifest.json#/target/playerPlugin' });
  else if (req) {
    if (yml.name !== req.name) iss.err('plugin_name_mismatch', `交付包需要插件 ${req.name}，提供的是 ${yml.name ?? '未知'}。`, { path: 'plugin' });
    if (!yml.version || !satisfies(yml.version, req.conds)) iss.err('plugin_version_mismatch', `插件版本 ${yml.version ?? '未知'} 不满足交付包要求 ${req.text}。`, { path: 'plugin', hint: '换用与交付包同一次构建的插件，或重新构建交付包。' });
  }
  if (target?.minecraft && yml['api-version'] && !String(target.minecraft).startsWith(yml['api-version'])) {
    iss.err('plugin_api_mismatch', `插件 api-version ${yml['api-version']} 与目标 Minecraft ${target.minecraft} 不符。`, { path: 'plugin' });
  }
  const config = get('config.yml')?.toString('utf8') ?? null;
  if (!config) iss.err('plugin_config_missing', '插件 JAR 里没有默认 config.yml，无法生成服务端配置。', { path: 'plugin' });
  return { buf, sha256: digest, sha1: sha1(buf), name: yml.name, version: yml.version, apiVersion: yml['api-version'] ?? null, fileName: `${String(yml.name ?? 'plugin').toLowerCase().replace(/[^a-z0-9]+/g, '-')}-${yml.version ?? '0'}.jar`, config };
}

// 从插件自带的默认 config.yml 生成服务端配置，只改 resource-pack.sha1 一行。
export function renderPluginConfig(template, sha1hex) {
  const re = /^(resource-pack:\s*(?:#.*)?\r?\n(?:(?:[ \t]+.*|[ \t]*#.*|)\r?\n)*?[ \t]+sha1:[ \t]*)""/m;
  if (!re.test(template)) return null;
  return template.replace(re, `$1"${sha1hex}"`);
}

// ---------- 可选：studio-fx verify 深度复核 ----------

export function deepVerify(bundleDir, bin, iss) {
  const exe = bin ?? process.env.STUDIO_FX ?? DEFAULT_STUDIO_FX;
  const r = spawnSync(exe, ['verify', bundleDir], { encoding: 'utf8', timeout: 120000 });
  if (r.error) { iss.warn('deep_verify_skipped', `没有运行 studio-fx verify（${r.error.code ?? r.error.message}），只做了本工具的哈希与引用核对。`, { hint: '构建打包器（cargo build --release --manifest-path delivery/packer/Cargo.toml）或用 --studio-fx 指定路径。' }); return { ran: false }; }
  const out = parseJson(Buffer.from(r.stdout ?? ''));
  if (!isObj(out)) { iss.err('deep_verify_failed', `studio-fx verify 输出不是 JSON（退出码 ${r.status}）。`, { path: 'bundle' }); return { ran: true, ok: false }; }
  if (out.ok !== true) {
    for (const e of out.errors ?? []) iss.err('deep_verify_failed', `studio-fx verify：${e.code} ${e.pointer ?? ''} ${e.message ?? ''}`.trim(), { path: 'bundle' });
    if (!(out.errors ?? []).length) iss.err('deep_verify_failed', 'studio-fx verify 返回 ok=false。', { path: 'bundle' });
  }
  return { ran: true, ok: out.ok === true, vanillaCheck: out.summary?.vanillaCheck ?? null };
}

async function listFiles(root) {
  const out = [];
  async function walk(d) {
    for (const ent of await fs.readdir(d, { withFileTypes: true })) {
      const p = path.join(d, ent.name);
      if (ent.isDirectory()) await walk(p);
      else out.push(path.relative(root, p).split(path.sep).join('/'));
    }
  }
  await walk(root);
  return out.filter((r) => !r.split('/').some((s) => s === '.DS_Store'));
}

export async function inspectInputs({ report, bundle, plugin, source, studioFx, skipDeepVerify, targetPreview, effect: effectId }) {
  const iss = new Issues();
  if (targetPreview && report) iss.err('usage_conflict', '--target-preview 与 --report 不能同时使用：目标预览由发布工具自己渲染，不接收外部作品。', { path: 'report' });
  const work = targetPreview ? null : await inspectWork(report, iss);
  const b = await inspectBundle(bundle, iss);
  const p = await inspectPlugin(plugin, b?.target, iss);
  let effect = null;
  if (targetPreview && b) {
    // 目标预览按效果 id 精确选择（只在清单内匹配），不看文件名；多效果交付包必须显式 --effect。
    const hits = effectId ? b.effects.filter((e) => e.id === effectId) : b.effects;
    if (hits.length === 1) effect = hits[0];
    else if (effectId) iss.err('target_effect_missing', `交付包清单里没有效果 ${effectId}。`, { path: 'effect', expected: b.effects.map((e) => e.id) });
    else if (hits.length > 1) iss.err('target_effect_ambiguous', '交付包有多个效果，目标预览需要用 --effect <id> 指定其中一个。', { path: 'effect', expected: b.effects.map((e) => e.id) });
    if (effect && !effect.playback) { iss.err('target_effect_unverified', `效果 ${effect.id} 的播放文件没有通过核对，不能渲染。`, { path: 'bundle' }); effect = null; }
    if (effect) for (const other of b.effects) if (other !== effect) iss.warn('effect_without_preview', `交付包里的效果 ${other.id} 没有目标预览，也会随安装包发布。`, { path: 'bundle' });
  } else if (effectId && b) iss.err('usage_conflict', '--effect 只用于 --target-preview；旧入口按作品场景哈希确定效果。', { path: 'effect' });
  if (work?.sceneSha256 && b) {
    const hits = b.effects.filter((e) => e.preview?.sha256 === work.sceneSha256);
    if (hits.length === 1) effect = hits[0];
    else if (hits.length > 1) iss.err('ambiguous_effect', '交付包里有多个效果使用同一个预览场景，无法确定作品对应哪个效果。', { path: 'bundle' });
    else iss.err('scene_mismatch', '作品的场景与交付包里任何效果的预览场景（preview/<id>.scene.json）哈希都不同：这份作品不是这个交付包的预览。', {
      path: 'report#/sceneSha256', actual: work.sceneSha256, expected: b.effects.map((e) => e.preview?.sha256).filter(Boolean),
      hint: `用 ./tickstage render <bundle>/${b.effects[0]?.preview?.rel ?? 'preview/<id>.scene.json'} --out <dir> 渲染交付包自带的预览场景，再发布。`,
    });
  }
  if (effect && work) {
    const ref = str(work.report.source?.effect);
    const want = `${effect.namespace}:${effect.id}@${effect.version}`;
    if (ref && ref !== want) iss.err('effect_ref_mismatch', `作品报告声明的效果 ${ref} 与按场景哈希匹配到的 ${want} 不同。`, { path: 'report#/source/effect' });
    if (work.report.durationTicks != null && effect.durationTicks != null && work.report.durationTicks !== effect.durationTicks) iss.err('duration_mismatch', `作品时长 ${work.report.durationTicks} tick 与效果 ${effect.durationTicks} tick 不同。`, { path: 'report#/durationTicks' });
    for (const other of b.effects) if (other !== effect) iss.warn('effect_without_preview', `交付包里的效果 ${other.id} 没有对应的离线预览作品，也会随安装包发布。`, { path: 'bundle' });
  }
  if (source && b) {
    const buf = await readFileOr(path.resolve(source));
    const s = buf ? sha256(buf) : null;
    if (!buf) iss.err('source_missing', 'fx 源文件不存在。', { path: 'source' });
    else if (!b.effects.some((e) => e.sourceSha256 === s)) iss.err('source_mismatch', 'fx 源文件的 sha256 与交付包任何效果记录的 source.sha256 都不同：交付包不是从这个源构建的。', { path: 'source', actual: s, hint: '用当前源重新 studio-fx build，或传入构建时用的源。' });
  }
  let deep = { ran: false };
  if (b && !skipDeepVerify) deep = deepVerify(b.dir, studioFx, iss);
  return { iss, work, bundle: b, plugin: p, effect, deep, sourceSha256Given: !!source };
}
