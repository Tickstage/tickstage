// 目标预览：用 studio-fx-preview 真实二进制，从“已按哈希核对过的交付包字节”渲染真实物品模型 + 播放时间线。
// 不接受任何外部视频：渲染在本工具新建的工作目录里进行，输入是内存中已核对的字节写出的快照，输出逐项回核。
import { spawnSync } from 'node:child_process';
import fs from 'node:fs/promises';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { decodePng, encodePngRgb, filmstrip } from './png.mjs';
import { isObj, parseJson, readFileOr, sha256, stableJson } from './util.mjs';

const STUDIO_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../../..');
export const DEFAULT_PREVIEW_TOOL = path.join(STUDIO_ROOT, 'delivery/packer/target/release/studio-fx-preview');
export const PRESENTATION = {
  target: { mode: 'target-preview', label: '目标预览：交付资源包里的真实物品模型 + 播放文件时间线，由 studio-fx-preview 离屏渲染' },
  legacy: { mode: 'legacy-scene-render', label: '旧预览：渲染交付包 preview/*.scene.json（包围盒色块草图），不代表真实模型外观' },
};
const WORK_PREFIX = '.target-work-';
const THUMB_HEIGHT = 180;
const NUM = '-?\\d+(\\.\\d+)?';
const VEC3 = new RegExp(`^${NUM},${NUM},${NUM}$`);

// 渲染参数：只接受白名单里的键和严格格式；记录的是规范化后的值，用于幂等键与报告。
export function normalizeParams(raw = {}, iss) {
  const p = {};
  const bad = (k, msg) => iss.err('target_preview_params', `${k} ${msg}`, { path: k });
  if (raw.previewSize != null) {
    const m = /^(\d{2,5})x(\d{2,5})$/.exec(String(raw.previewSize));
    if (!m || +m[1] % 2 || +m[2] % 2 || +m[1] < 64 || +m[2] < 64 || +m[1] > 3840 || +m[2] > 2160) bad('--preview-size', '需形如 1280x720，偶数，64..3840 × 64..2160。');
    else p.size = `${+m[1]}x${+m[2]}`;
  }
  if (raw.previewFps != null) {
    const n = Number(raw.previewFps);
    if (!Number.isInteger(n) || n < 1 || n > 120) bad('--preview-fps', '需为 1..120 的整数。'); else p.fps = n;
  }
  if (raw.previewTime != null) {
    const t = String(raw.previewTime);
    if (['night', 'day'].includes(t)) p.time = t;
    else if (/^\d{1,5}$/.test(t) && +t <= 24000) p.time = +t;
    else bad('--preview-time', '只能是 night、day 或 0..24000 的游戏刻（数值需要 formatVersion 2 的 studio-fx-preview）。');
  }
  if (raw.previewGamma != null) {
    const n = Number(raw.previewGamma);
    if (!Number.isFinite(n) || n < 0 || n > 1) bad('--preview-gamma', '需在 0..1 之间。'); else p.gamma = n;
  }
  if (raw.particleSeed != null) {
    const n = Number(raw.particleSeed);
    if (!Number.isInteger(n) || n < 0 || n > 0xffffffff) bad('--particle-seed', '需为非负整数。'); else p.particleSeed = n;
  }
  if (raw.previewTicks != null) {
    const parts = String(raw.previewTicks).split(',').map((s) => s.trim());
    if (!parts.length || parts.length > 32 || !parts.every((s) => /^\d+(\.\d+)?$/.test(s))) bad('--preview-ticks', '需为逗号分隔的非负数，最多 32 个。');
    else p.ticks = parts.map(Number);
  }
  for (const [k, flag] of [['previewEye', 'eye'], ['previewTarget', 'target']]) {
    if (raw[k] == null) continue;
    if (!VEC3.test(String(raw[k]).replace(/\s+/g, ''))) bad(`--preview-${flag}`, '需形如 x,y,z。'); else p[flag] = String(raw[k]).replace(/\s+/g, '').split(',').map(Number);
  }
  if (raw.previewFov != null) {
    const n = Number(raw.previewFov);
    if (!Number.isFinite(n) || n < 10 || n > 140) bad('--preview-fov', '需在 10..140 度之间。'); else p.fov = n;
  }
  if (raw.anchorYaw != null) {
    const n = Number(raw.anchorYaw);
    if (!Number.isFinite(n) || Math.abs(n) > 360) bad('--anchor-yaw', '需在 -360..360 之间。'); else p.anchorYaw = n;
  }
  return p;
}

function toolArgs(p) {
  const a = [];
  if (p.size) a.push('--size', p.size);
  if (p.fps) a.push('--fps', String(p.fps));
  if (p.time != null) a.push('--time', String(p.time));
  if (p.gamma != null) a.push('--gamma', String(p.gamma));
  if (p.particleSeed != null) a.push('--particle-seed', String(p.particleSeed));
  if (p.ticks) a.push('--ticks', p.ticks.join(','));
  if (p.eye) a.push('--eye', p.eye.join(','));
  if (p.target) a.push('--target', p.target.join(','));
  if (p.fov != null) a.push('--fov', String(p.fov));
  if (p.anchorYaw != null) a.push('--anchor-yaw', String(p.anchorYaw));
  return a;
}

// 渲染前即可确定的身份：同一安装包、同一交付清单、同一效果、同一预览工具二进制、同一参数、同一客户端 jar ⇒ 同一预览。
// 视频编码器输出不是逐字节确定的，所以幂等按输入判断，不按视频字节判断。
export async function prepareTarget({ bundle, effect, params, toolPath, clientJar }, iss) {
  const exe = path.resolve(toolPath ?? process.env.STUDIO_FX_PREVIEW ?? DEFAULT_PREVIEW_TOOL);
  const st = await fs.stat(exe).catch(() => null);
  if (!st?.isFile()) { iss.err('target_preview_tool_missing', '找不到 studio-fx-preview 可执行文件，无法生成目标预览。', { path: 'studio-fx-preview', hint: '使用已构建的 delivery/packer/target/release/studio-fx-preview，或用 --studio-fx-preview 指定。' }); return null; }
  const toolBuf = await fs.readFile(exe);
  if (exe !== DEFAULT_PREVIEW_TOOL) iss.warn('target_preview_tool_override', '目标预览使用的不是仓库默认路径下的 studio-fx-preview；报告里按二进制 sha256 记录。', { path: 'studio-fx-preview' });
  let jar = null;
  if (clientJar) {
    const abs = path.resolve(clientJar);
    const buf = await readFileOr(abs);
    if (!buf) { iss.err('client_jar_missing', '--client-jar 指向的文件不存在。', { path: 'client-jar' }); return null; }
    jar = { abs, sha256: sha256(buf), size: buf.length, fileName: path.basename(abs) };
  }
  const tool = { name: 'studio-fx-preview', abs: exe, sha256: sha256(toolBuf), size: toolBuf.length };
  const inputs = {
    effect: `${effect.namespace}:${effect.id}@${effect.version}`,
    bundleManifestSha256: bundle.manifestSha256,
    resourcePackSha256: bundle.resourcePack.sha256,
    playbackSha256: effect.playback.sha256,
    toolSha256: tool.sha256,
    params,
    clientJarSha256: jar?.sha256 ?? null,
  };
  return { tool, jar, inputs, inputsKey: sha256(stableJson(inputs)) };
}

async function writeSnapshot(root, bundle) {
  const files = [
    { rel: 'manifest.json', buf: bundle.manifestBuf },
    { rel: bundle.resourcePack.rel, buf: bundle.resourcePack.buf },
    ...bundle.effects.flatMap((e) => [e.playback, e.preview].filter(Boolean).map((f) => ({ rel: f.rel, buf: f.buf }))),
  ];
  for (const f of files) {
    const abs = path.join(root, ...f.rel.split('/'));
    await fs.mkdir(path.dirname(abs), { recursive: true });
    await fs.writeFile(abs, f.buf, { flag: 'wx' });
  }
  return files.map((f) => ({ rel: f.rel, sha256: sha256(f.buf) }));
}

function chooseCover(frames) {
  let best = 0;
  frames.forEach((f, i) => {
    const b = frames[best];
    if (f.triangles > b.triangles || (f.triangles === b.triangles && f.particles > b.particles)) best = i;
  });
  return best;
}

function degradations(rep, layersDoc, extra) {
  const out = [];
  for (const n of Array.isArray(rep.notes) ? rep.notes : []) {
    if (!isObj(n) || !n.code) continue;
    out.push({ code: `preview_${n.kind ?? 'note'}_${n.code}`, kind: n.kind ?? null, message: String(n.message ?? '') });
  }
  const sounds = Array.isArray(layersDoc?.sounds) ? layersDoc.sounds : [];
  if (sounds.length) out.push({ code: 'preview_sound_silent', kind: 'not_rendered', message: `视频无音轨：播放文件里的 ${sounds.length} 个声音事件（${[...new Set(sounds.map((s) => s.sound))].join('、')}）没有进入预览，音效只能实机验收。` });
  const unv = rep.verify?.summary?.vanillaCheck?.unverified ?? [];
  if (Array.isArray(unv) && unv.length) out.push({ code: 'preview_vanilla_unverified', kind: 'unverified', message: `交付包引用的原版资源未对照客户端核实（${rep.verify?.summary?.vanillaCheck?.clientJar ?? '?'}）：${unv.join('、')}。` });
  const missing = rep.clientJar?.spritesMissing ?? [];
  if (Array.isArray(missing) && missing.length) out.push({ code: 'preview_sprites_missing', kind: 'approximated', message: `客户端 jar 里找不到这些粒子贴图，仍按纯色绘制：${missing.join('、')}。` });
  const overlay = rep.resourcePack?.vanillaOverlay ?? [];
  if (Array.isArray(overlay) && overlay.length) out.push({ code: 'preview_vanilla_overlay', kind: 'supplemented', message: `渲染时从本机客户端 jar 只读补入 ${overlay.length} 个原版资源（仅在本机临时目录使用，不进入发布目录和安装包）。` });
  const diags = rep.diagnostics?.assets ?? [];
  const warnDiags = Array.isArray(diags) ? diags.filter((d) => d?.severity && d.severity !== 'error') : [];
  if (warnDiags.length) out.push({ code: 'preview_asset_diagnostics', kind: 'diagnostic', message: `资源解析有 ${warnDiags.length} 条非致命诊断：${warnDiags.map((d) => d.message ?? d.code ?? '?').slice(0, 5).join('；')}` });
  for (const e of extra) out.push(e);
  return out;
}

// 渲染并回核。返回发布目录要写的文件字节与可追溯记录；任何不一致都记为错误并返回 null。
export async function renderTarget({ bundle, effect, prep, params, workParent, keepWork }, iss) {
  const work = await fs.mkdtemp(path.join(workParent, WORK_PREFIX));
  try {
    const snap = await writeSnapshot(path.join(work, 'bundle'), bundle);
    const args = ['bundle', '--out', 'render', '--effect', effect.id, ...toolArgs(params), ...(prep.jar ? ['--client-jar', prep.jar.abs] : [])];
    const r = spawnSync(prep.tool.abs, args, { cwd: work, encoding: 'utf8', timeout: 600000, maxBuffer: 64 * 1024 * 1024 });
    // 渲染期间快照不得被改动：逐个文件按核对时的哈希复算。
    for (const f of snap) {
      const now = await readFileOr(path.join(work, 'bundle', ...f.rel.split('/')));
      if (!now || sha256(now) !== f.sha256) { iss.err('target_preview_snapshot_changed', `渲染期间交付包快照 ${f.rel} 被改动，预览作废。`, { path: f.rel }); return null; }
    }
    // 记录的工具哈希必须就是实际执行的二进制（有人可能在渲染期间重新构建 packer）。
    const toolAfter = await readFileOr(prep.tool.abs);
    if (!toolAfter || sha256(toolAfter) !== prep.tool.sha256) { iss.err('target_preview_tool_changed', 'studio-fx-preview 二进制在渲染前后不一致（被重新构建或替换），无法确定是哪个版本渲染的，预览作废。', { path: 'studio-fx-preview', hint: '等构建完成后重新发布。' }); return null; }
    const scrub = (s) => String(s ?? '').split(work).join('<work>').split(prep.jar?.abs ?? '\0').join('<client-jar>').slice(-2000);
    if (r.error) { iss.err('target_preview_failed', `无法运行 studio-fx-preview：${r.error.code ?? r.error.message}`, { path: 'studio-fx-preview' }); return null; }
    const edir = path.join(work, 'render', effect.id);
    const rep = parseJson((await readFileOr(path.join(edir, 'report.json'))) ?? Buffer.from(''));
    if (r.status === 2) { iss.err('target_preview_params', `studio-fx-preview 拒绝了渲染参数：${scrub(r.stderr).trim()}`, { path: 'studio-fx-preview' }); return null; }
    if (r.status === 1) {
      const top = parseJson(Buffer.from(r.stdout ?? ''));
      const errs = [...(top?.errors ?? []).map((e) => `${e.code ?? ''} ${e.pointer ?? ''} ${e.message ?? ''}`.trim()), ...((rep?.diagnostics?.assets ?? []).filter((d) => d?.severity === 'error').map((d) => d.message ?? d.code))];
      iss.err(top?.stage === 'verify' ? 'target_preview_verify_failed' : 'target_preview_unfaithful', `studio-fx-preview 判定${top?.stage === 'verify' ? '交付包校验失败' : '模型不忠实（有 Error 级资源诊断）'}，不生成目标预览：${errs.slice(0, 8).join('；') || '见工具输出'}`, { path: 'bundle', hint: '修复交付包资源后重新 studio-fx build；本工具不会退回旧草图。' });
      return null;
    }
    if (r.status !== 0) { iss.err('target_preview_failed', `studio-fx-preview 退出码 ${r.status ?? r.signal}：${scrub(r.stderr).trim()}`, { path: 'studio-fx-preview' }); return null; }

    // ---- 回核工具输出：效果、资源包、播放文件必须就是交给它的那一份 ----
    const want = `${effect.namespace}:${effect.id}@${effect.version}`;
    const layers = parseJson((await readFileOr(path.join(edir, 'layers.json'))) ?? Buffer.from(''));
    const fail = (code, msg) => { iss.err(code, msg, { path: 'studio-fx-preview' }); return null; };
    if (!isObj(rep) || rep.format !== 'studio-fx-target-preview-report' || ![1, 2].includes(rep.formatVersion)) return fail('target_preview_report', `工具没有写出可识别的 studio-fx-target-preview-report（支持 formatVersion 1、2，当前 ${JSON.stringify(rep?.formatVersion ?? null)}）。`);
    if (rep.effect !== want) return fail('target_preview_effect_mismatch', `工具报告的效果 ${rep.effect} 不是要发布的 ${want}。`);
    if (rep.faithfulModels !== true) return fail('target_preview_unfaithful', '工具报告 faithfulModels 不是 true。');
    if (rep.resourcePack?.sha256 !== bundle.resourcePack.sha256 || layers?.resourcePack?.sha1 !== bundle.resourcePack.sha1) return fail('target_preview_pack_mismatch', '工具渲染用的资源包哈希与已核对的资源包不同。');
    if (layers?.effect?.playbackSha256 !== effect.playback.sha256 || `${layers?.effect?.namespace}:${layers?.effect?.id}@${layers?.effect?.version}` !== want) return fail('target_preview_playback_mismatch', '工具渲染用的播放文件与已核对的播放文件不同。');
    const render = rep.render;
    const video = render?.video;
    if (!isObj(render) || !isObj(video) || video.file !== 'preview.mp4') return fail('target_preview_no_video', '工具没有生成视频。');
    const frames = Array.isArray(render.frames) ? render.frames : [];
    if (!frames.length || frames.length > 32) return fail('target_preview_frames', `关键帧数量 ${frames.length} 不在 1..32。`);
    const mp4 = await readFileOr(path.join(edir, 'preview.mp4'));
    if (!mp4 || mp4.length < 16 || mp4.toString('latin1', 4, 8) !== 'ftyp') return fail('target_preview_no_video', 'preview.mp4 缺失或不是 MP4。');
    const [W, H] = render.size ?? [];
    const decoded = [];
    const frameRecs = [];
    for (const f of frames) {
      if (typeof f.file !== 'string' || !/^frames\/tick_[0-9_]+\.png$/.test(f.file)) return fail('target_preview_frames', `关键帧路径 ${f.file} 不符合约定。`);
      const buf = await readFileOr(path.join(edir, f.file));
      if (!buf) return fail('target_preview_frames', `关键帧 ${f.file} 缺失。`);
      let img;
      try { img = decodePng(buf); } catch (e) { return fail('target_preview_frames', `关键帧 ${f.file} 无法解析：${e.message}`); }
      if (img.width !== W || img.height !== H) return fail('target_preview_frames', `关键帧 ${f.file} 尺寸 ${img.width}x${img.height} 与渲染尺寸 ${W}x${H} 不同。`);
      decoded.push(img);
      frameRecs.push({ tick: f.tick, sha256: sha256(buf), entities: f.entities, triangles: f.triangles, particles: f.particles, buf });
    }
    const ci = chooseCover(frameRecs);
    const cover = frameRecs[ci].buf;
    const factor = Math.max(1, Math.floor(H / THUMB_HEIGHT));
    const strip = encodePngRgb(filmstrip(decoded, factor));
    const endTick = video.coversTicks?.[1] ?? null;
    const extra = [];
    if (endTick != null && effect.durationTicks != null && endTick > effect.durationTicks) extra.push({ code: 'preview_video_tail', kind: 'note', message: `视频覆盖 0..${endTick} tick，比效果时长 ${effect.durationTicks} tick 多出粒子余辉部分。` });
    if (render.camera?.auto) extra.push({ code: 'preview_camera_auto', kind: 'approximated', message: '机位按模型包围盒自动取景，不是游戏内实测机位。' });
    const degr = degradations(rep, layers, extra);
    const toolReport = Buffer.from(stableJson(rep).split(work).join('<work>').split(prep.jar?.abs ?? '\0').join('<client-jar>'));
    return {
      preview: mp4, cover, filmstrip: strip, toolReport,
      layersSha256: sha256((await readFileOr(path.join(edir, 'layers.json'))) ?? Buffer.from('')),
      timelineSha256: sha256((await readFileOr(path.join(edir, 'itemfx.timeline.json'))) ?? Buffer.from('')),
      particlesSha256: sha256((await readFileOr(path.join(edir, 'particles.json'))) ?? Buffer.from('')),
      rep, layers, frames: frameRecs.map(({ buf, ...x }) => x), coverIndex: ci, thumbHeight: Math.floor(H / factor), degradations: degr,
      adapter: parseJson(Buffer.from(r.stdout ?? ''))?.renderer ?? null,
      snapshot: snap,
    };
  } finally {
    // 只清理本次 mkdtemp 建的工作目录（含资源包解压、可能的原版补丁文件）；--keep-work 时保留供核验。
    if (!keepWork && path.dirname(work) === workParent && path.basename(work).startsWith(WORK_PREFIX)) await fs.rm(work, { recursive: true, force: true });
  }
}

// 发布目录里的 scene.json：如实写明 preview.mp4 / cover.png / filmstrip.png 的来源与参数。旧草图只作为“未使用”登记。
export function targetScene({ bundle, effect, prep, params, out, plugin }) {
  const { rep, layers } = out;
  const r = rep.render;
  return {
    schema: 'mcmodels.target-preview-scene/1',
    presentation: PRESENTATION.target.mode,
    statement: '本文件不是可交给 studio render 的场景。它记录本目录 preview.mp4、cover.png、filmstrip.png 的真实来源：studio-fx-preview 从下列交付包字节解析资源包里的真实物品模型，按播放文件时间线离屏渲染。交付包 preview/*.scene.json（包围盒色块草图）没有参与渲染。',
    effect: `${effect.namespace}:${effect.id}@${effect.version}`,
    durationTicks: effect.durationTicks,
    bundle: {
      manifestSha256: bundle.manifestSha256,
      resourcePack: { path: bundle.resourcePack.rel, sha1: bundle.resourcePack.sha1, sha256: bundle.resourcePack.sha256 },
      playback: { path: effect.playback.rel, sha256: effect.playback.sha256 },
      snapshot: out.snapshot,
    },
    plugin: { name: plugin.name, version: plugin.version, sha256: plugin.sha256 },
    legacySketch: effect.preview ? { path: effect.preview.rel, sha256: effect.preview.sha256, usedForPreview: false } : null,
    renderer: { tool: prep.tool.name, binarySha256: prep.tool.sha256, reportFormatVersion: rep.formatVersion, adapter: out.adapter },
    params: {
      requested: params,
      effective: {
        size: r.size, fps: r.video.fps, time: r.time,
        camera: { eye: r.camera?.eye, target: r.camera?.target, fovY: r.camera?.fovY, auto: !!r.camera?.auto },
        anchorYaw: layers?.anchor?.yaw ?? 0, ticks: out.frames.map((f) => f.tick),
        ...(rep.lighting ? { lighting: rep.lighting } : {}),
        ...(rep.cull != null ? { cull: rep.cull } : {}),
        ...(rep.particles?.seed != null ? { particleSeed: rep.particles.seed } : {}),
      },
      clientJar: prep.jar ? { provided: true, fileName: prep.jar.fileName, sha256: prep.jar.sha256, spritesLoaded: rep.clientJar?.spritesLoaded ?? null, spritesMissing: rep.clientJar?.spritesMissing ?? null, use: '只读：粒子贴图在内存中使用；包外原版模型/贴图只补进本机临时目录，不分发' } : { provided: false },
    },
    layers: { layersSha256: out.layersSha256, itemFxTimelineSha256: out.timelineSha256, particlesSha256: out.particlesSha256 },
    models: Object.fromEntries(Object.entries(rep.models ?? {}).map(([id, m]) => [id, { missing: !!m.missing, triangles: (m.layers ?? []).reduce((s, l) => s + (l.triangles ?? 0), 0) }])),
    particles: { events: rep.particles?.events ?? 0, kinds: rep.particles?.kinds ?? [], sprites: prep.jar ? 'client-jar' : 'none（纯色方块）' },
    sounds: { events: Array.isArray(layers?.sounds) ? layers.sounds.length : 0, rendered: false },
    outputs: {
      preview: { file: 'preview.mp4', sha256: sha256(out.preview), size: out.preview.length, frames: r.video.frames, fps: r.video.fps, codec: r.video.codec, coversTicks: r.video.coversTicks },
      cover: { file: 'cover.png', sha256: sha256(out.cover), fromFrame: out.frames[out.coverIndex].tick, rule: '关键帧中三角形最多者，平局取粒子最多者，再平局取最早者' },
      filmstrip: { file: 'filmstrip.png', sha256: sha256(out.filmstrip), ticks: out.frames.map((f) => f.tick), thumbHeight: out.thumbHeight, layout: 'single-row' },
      frames: out.frames,
    },
    degradations: out.degradations,
  };
}
