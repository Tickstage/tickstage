// 作品的声音（docs/audio.md §13，./studio render --audio）：交叉核对来源标记，核对成品音轨与混音记录，决定能否分享。
// 原则：只有每个来源标记都一致指向“原创”、且成品视频 / WAV 的哈希与 report.audio 记录相符时，带声音的文件才进分享包；
// 任何一处指向本机原版、互相矛盾、无法核实或与记录不符，都按本机专用处理（可本机试听，不进 ZIP、不提供下载）。
// 没有任何声音信号的旧作品不受影响。
import fs from 'node:fs/promises';
import path from 'node:path';
import { vanillaFromInputs } from './portable.mjs';

const AUDIO_EXT = new Set(['.wav', '.ogg', '.oga', '.opus', '.mp3', '.flac', '.m4a', '.aac', '.weba']);
const VIDEO_EXT = new Set(['.mp4', '.m4v', '.mov', '.webm']);
const AUDIO_ARTIFACTS = ['audio', 'audioReport', 'audioCues', 'audioConfig'];
const MAX_MOOV = 32 * 1024 * 1024;
const MAX_JSON = 2 * 1024 * 1024;
const VERIFY_KEYS = ['wav', 'tracks', 'videoCopy', 'duration', 'alignment', 'decode'];

const isObj = (v) => !!v && typeof v === 'object' && !Array.isArray(v);
const s = (v) => (typeof v === 'string' ? v : '');
const short = (h) => (typeof h === 'string' && h.length > 16 ? `${h.slice(0, 12)}…` : h);

export const isAudioFile = (rel) => AUDIO_EXT.has(path.extname(rel).toLowerCase());
export const isVideoFile = (rel) => VIDEO_EXT.has(path.extname(rel).toLowerCase());

/**
 * MP4/MOV 是否带音轨：读 moov 里各 trak 的 hdlr，handler 为 soun 即有声音。
 * 不解码、不依赖 ffprobe；无法解析时返回 null（调用方按“无法确认”处理）。WebM 不解析，返回 null。
 */
export async function hasSoundTrack(abs) {
  const ext = path.extname(abs).toLowerCase();
  if (ext === '.webm') return null;
  let fh;
  try {
    fh = await fs.open(abs, 'r');
    const { size } = await fh.stat();
    let pos = 0;
    const hdr = Buffer.alloc(16);
    for (let n = 0; pos + 8 <= size && n < 4096; n++) {
      await fh.read(hdr, 0, 16, pos);
      let len = hdr.readUInt32BE(0);
      const type = hdr.toString('latin1', 4, 8);
      let head = 8;
      if (len === 1) { len = Number(hdr.readBigUInt64BE(8)); head = 16; } else if (len === 0) len = size - pos;
      if (!Number.isSafeInteger(len) || len < head || pos + len > size) return null;
      if (type === 'moov') {
        if (len > MAX_MOOV) return null;
        const buf = Buffer.alloc(len);
        await fh.read(buf, 0, len, pos);
        let found = false;
        for (let i = buf.indexOf('hdlr', 8, 'latin1'); i >= 0 && i + 16 <= buf.length; i = buf.indexOf('hdlr', i + 4, 'latin1')) {
          if (buf.toString('latin1', i + 12, i + 16) === 'soun') found = true;
        }
        return found;
      }
      pos += len;
    }
    return null;
  } catch {
    return null;
  } finally {
    await fh?.close();
  }
}

const LABEL = {
  original: '原创声音：音源随便携包，成品视频与 WAV 可随作品 ZIP 分享',
  'original-bad': '原创声音，但成品音轨与混音记录不符：成品视频与 WAV 不进分享包',
  'local-only': '含本机原版声音：仅限本机试听，成品视频与 WAV 不导出、不提供下载',
  unverified: '声音来源无法核实：按本机专用处理，成品视频与 WAV 不导出、不提供下载',
};
const NOTICE = {
  'local-only': '这段预览含 Minecraft 原版声音，只能在本机试听；不可公开、分享，也不要复制到默认作品库。',
  unverified: '这段预览的声音来源无法核实，按本机专用处理：只在本机试听，不随作品导出。',
  'original-bad': '这段预览的音轨与混音记录不符，可能被替换；只在本机试听，不随作品导出。',
};

/**
 * ctx：{ report, files（白名单，带 abs）, packageAudio（verifyPackage 的 audio 摘要，可无）,
 *        hash(file) → sha256, readJson(abs) }。
 * 返回值里 blockedAbs / pinned 带绝对路径，只在服务端使用；publicAudio() 去掉它们。
 */
export async function inspectAudio({ report, files, packageAudio = null }, io) {
  const out = {
    present: false, declared: false, distribution: 'none', label: '', notice: null,
    markers: [], problems: [], outputs: [], blocked: [], soundFiles: [],
    blockedAbs: new Set(), pinned: new Map(), replayNeedsLocal: false,
  };
  const problem = (code, where, message, extra = {}) => out.problems.push({ code, path: where, message, ...extra });
  const okFiles = Object.values(files ?? {}).filter((f) => f.ok);

  // 白名单里带声音的文件：音频文件，以及带音轨的视频。
  const sound = [];
  for (const f of okFiles) {
    if (isAudioFile(f.rel)) sound.push({ f, kind: 'audio' });
    else if (isVideoFile(f.rel)) {
      const has = await hasSoundTrack(f.abs);
      if (has === true) sound.push({ f, kind: 'video' });
      else if (has === null && f.kind === 'video') sound.push({ f, kind: 'video-unknown' });
    }
  }
  const ra = isObj(report.audio) ? report.audio : null;
  const declaredArtifacts = AUDIO_ARTIFACTS.filter((k) => report.artifacts && report.artifacts[k] != null);
  const signals = [
    report.audio != null && 'report.audio',
    declaredArtifacts.length && `report.artifacts.${declaredArtifacts.join('/')}`,
    report.portable?.audio != null && 'report.portable.audio',
    packageAudio?.present && 'portable/portable.json 的 audio',
    ...sound.filter((x) => x.kind !== 'video-unknown').map((x) => `${x.f.rel}（${x.kind === 'audio' ? '音频文件' : '视频带音轨'}）`),
  ].filter(Boolean);
  out.soundFiles = sound.map((x) => ({ name: x.f.name, rel: x.f.rel, kind: x.kind }));
  if (!signals.length) {
    // 没有任何声音信号：旧作品或普通静音作品。无法解析音轨的视频不因此被拦（与旧版行为一致）。
    return out;
  }
  out.present = true;
  out.declared = !!ra;
  out.signals = signals;

  const mark = (source, says, value) => out.markers.push({ source, says, value: value ?? null });
  if (!ra) {
    problem('audio_undeclared', 'report.json#/audio', `有声音（${signals.join('、')}），但 report.json 没有 audio 记录，无法确认声音来源`);
  } else {
    // ---- 来源标记：逐个读出“原创 / 本机原版 / 无法判断” ----
    const dist = s(ra.distribution);
    mark('report.audio.distribution', dist === 'original' ? 'original' : dist === 'local-only' ? 'local' : 'unknown', ra.distribution);
    mark('report.audio.vanilla', ra.vanilla === false ? 'original' : ra.vanilla === true ? 'local' : 'unknown', ra.vanilla);
    const packs = (Array.isArray(ra.packs) ? ra.packs : []).map((p) => [s(p?.pointer), s(p?.sha256)]);
    const fromInputs = vanillaFromInputs(s(ra.inputsSha256), s(ra.config?.sha256), packs);
    mark('report.audio.inputsSha256（按配置摘要与音源摘要复算）', fromInputs === false ? 'original' : fromInputs === true ? 'local' : 'unknown', fromInputs === null ? '无法复算' : `vanilla=${fromInputs}`);
    if (fromInputs === null) problem('audio_inputs_mismatch', 'report.json#/audio/inputsSha256', 'report.audio.inputsSha256 不能由 config.sha256 与 packs 复算出来，音效记录被改过或不完整');
    if (packageAudio?.present) {
      const note = packageAudio.vanillaNote;
      mark('portable.json 的 audio.vanilla', note === '未使用' ? 'original' : note ? 'local' : 'unknown', note);
      mark('portable.json 的 audio.inputsSha256（复算）', packageAudio.vanilla === false ? 'original' : packageAudio.vanilla === true ? 'local' : 'unknown', packageAudio.vanilla == null ? '无法复算' : `vanilla=${packageAudio.vanilla}`);
      mark('portable.json 的 replay.render', packageAudio.renderNeedsVanilla ? 'local' : 'original', packageAudio.renderNeedsVanilla ? '含 --audio-vanilla' : '不含 --audio-vanilla');
    }
    const mr = files?.audioReport?.ok ? files.audioReport : null;
    let mix = null;
    if (mr && mr.size <= MAX_JSON) mix = await io.readJson(mr.abs).catch(() => null);
    if (!isObj(mix) || !Array.isArray(mix.resources)) {
      mark('preview.report.json 的 resources', 'unknown', mr ? '无法解析' : '缺失');
      problem('audio_mix_report_missing', mr?.rel ?? 'preview.report.json', mr ? '混音报告无法解析，无法确认用到的声音资源' : 'report.artifacts.audioReport 缺失，无法确认用到的声音资源');
    } else {
      const vanillaLayer = mix.resources.some((r) => s(r?.origin) === 'vanilla' || /^vanilla/.test(s(r?.layer)));
      mark('preview.report.json 的 resources', vanillaLayer ? 'local' : 'original', mix.resources.map((r) => s(r?.layer)).join(', ') || '无');
    }

    // ---- 成品与记录：preview.mp4 / preview.wav / audio.json / audio.cues.json ----
    const byRel = new Map(okFiles.map((f) => [f.rel, f]));
    for (const [key, label] of [['preview', '有声预览视频'], ['wav', 'WAV 母带']]) {
      const o = isObj(ra.outputs?.[key]) ? ra.outputs[key] : null;
      const item = { key, label, file: s(o?.file) || null, ok: false, expected: s(o?.sha256) || null, actual: null };
      out.outputs.push(item);
      if (!item.file || !item.expected) { problem('audio_output_unrecorded', `report.json#/audio/outputs/${key}`, `report.audio.outputs.${key} 没有记录文件名或 sha256`); continue; }
      const f = byRel.get(item.file);
      if (!f) { problem('audio_output_missing', item.file, `${label} ${item.file} 不在作品白名单里或不存在`); continue; }
      item.actual = await io.hash(f);
      if (item.actual !== item.expected) {
        problem('audio_output_tampered', item.file, `${label} ${item.file} 与混音记录不符（记录 ${short(item.expected)}，实际 ${short(item.actual)}），可能被替换`, { expected: item.expected, actual: item.actual });
        continue;
      }
      item.ok = true;
      out.pinned.set(f.abs, item.actual);
    }
    for (const [key, rec, label] of [['audioConfig', ra.config, '作品目录的音效配置'], ['audioCues', ra.cues, '交给 studio-audio 的事件清单']]) {
      const want = s(rec?.sha256);
      const f = files?.[key]?.ok ? files[key] : null;
      if (!f) { problem('audio_record_missing', `report.json#/artifacts/${key}`, `${label}缺失`); continue; }
      if (s(rec?.file) && s(rec.file) !== f.rel) problem('audio_record_mismatch', f.rel, `${label}在 report.artifacts 里是 ${f.rel}，report.audio 记的是 ${rec.file}`);
      const got = await io.hash(f);
      if (want !== got) problem(key === 'audioConfig' ? 'audio_config_tampered' : 'audio_cues_tampered', f.rel, `${label} ${f.rel} 与 report.audio 记录的 sha256 不符`, { expected: want || null, actual: got });
    }
    if (ra.summary?.accounted !== true) problem('audio_unaccounted', 'report.json#/audio/summary', '台账没有对齐（summary.accounted 不是 true），有声音来源没有结论');
    const verify = isObj(ra.mix?.verify) ? ra.mix.verify : {};
    const failed = VERIFY_KEYS.filter((k) => verify[k]?.ok !== true);
    if (failed.length) problem('audio_verify_failed', 'report.json#/audio/mix/verify', `混音核对未全部通过：${failed.join('、')}`);
    for (const x of sound) {
      if (!out.pinned.has(x.f.abs)) problem('audio_undeclared_file', x.f.rel, `${x.f.rel} ${x.kind === 'audio' ? '是音频文件' : '带音轨'}，但不是 report.audio.outputs 记录的成品，来源不明`);
    }
  }

  // ---- 结论 ----
  const says = new Set(out.markers.map((m) => m.says));
  if (!ra || says.has('unknown')) out.distribution = says.has('local') ? 'local-only' : 'unverified';
  else if (says.has('local')) out.distribution = 'local-only';
  else out.distribution = 'original';
  if (says.has('local') && says.has('original')) {
    problem('audio_distribution_conflict', 'report.json#/audio/distribution',
      `来源标记互相矛盾，按本机原版处理：${out.markers.filter((m) => m.says !== 'unknown').map((m) => `${m.source} → ${m.says === 'local' ? '本机原版' : '原创'}`).join('；')}`);
  }
  out.replayNeedsLocal = out.distribution !== 'original';
  const outputsOk = out.outputs.length > 0 && out.outputs.every((o) => o.ok);
  const key = out.distribution === 'original' ? (outputsOk && !out.problems.length ? 'original' : 'original-bad') : out.distribution;
  out.label = LABEL[key];
  out.notice = NOTICE[key] ?? null;
  out.state = key;

  // 只有“全部标记为原创 + 没有任何问题 + 与记录逐字节相符”的成品可以分享，其余带声音的文件一律拦下。
  for (const x of sound) {
    if (key === 'original' && out.pinned.has(x.f.abs)) continue;
    const reason = key === 'local-only' ? '含本机原版声音，仅限本机试听'
      : key === 'unverified' ? '声音来源无法核实'
        : out.pinned.has(x.f.abs) ? '声音记录有问题，不随作品导出' : '不是混音记录登记的成品，来源不明';
    out.blocked.push({ name: x.f.name, rel: x.f.rel, reason });
    out.blockedAbs.add(x.f.abs);
  }
  if (key !== 'original') out.pinned.clear();
  return out;
}

/** 声音不是原创（本机原版、来源无法核实）时，核对通过的便携包降级为“需本机资源”：画面可重放，声音不能完整重放。 */
export function applyAudioToReplay(replay, audio) {
  if (!replay || !audio?.present) return replay;
  replay.audioState = audio.state;
  if (!audio.replayNeedsLocal) return replay;
  const why = audio.distribution === 'local-only'
    ? '声音用本机原版资源试听渲染，便携包不含这些声音'
    : '声音来源无法核实';
  if (replay.state === 'ok') {
    replay.state = 'needs-local';
    replay.label = `画面可重放，声音不能完整重放：${why}`;
    replay.hints = [
      { text: audio.distribution === 'local-only'
        ? '接手方需要本机 Minecraft assets（STUDIO_AUDIO_ASSETS_ROOT / STUDIO_AUDIO_ASSET_INDEX）并加 --audio-vanilla 才能重现声音；没有这些资源时只能加 --no-audio 重放画面。'
        : '确认声音来源后再交接；在此之前只能加 --no-audio 重放画面。' },
      ...replay.hints,
    ];
  } else if (replay.state === 'private' || replay.state === 'self-contained') {
    replay.hints = [{ text: `另外：${why}，不能视为可完整重放。` }, ...replay.hints];
  }
  return replay;
}

/** 无法核对（报告读不出、核对出错）时：所有音频与视频文件按来源不明拦下，只降级。 */
export function blockAllSound(files, label, problem) {
  const sound = Object.values(files ?? {}).filter((f) => f.ok && (isAudioFile(f.rel) || isVideoFile(f.rel)));
  return {
    present: true, declared: false, state: 'unverified', distribution: 'unverified', label, notice: NOTICE.unverified,
    markers: [], outputs: [], soundFiles: sound.map((f) => ({ name: f.name, rel: f.rel, kind: isAudioFile(f.rel) ? 'audio' : 'video-unknown' })), replayNeedsLocal: true,
    problems: [problem], blocked: sound.map((f) => ({ name: f.name, rel: f.rel, reason: label })), blockedAbs: new Set(sound.map((f) => f.abs)), pinned: new Map(),
  };
}

/** inspectAudio 的安全外壳：出错时 blockAllSound。 */
export function workAudio(report, files, packageAudio, io) {
  return inspectAudio({ report, files, packageAudio }, io).catch((err) => blockAllSound(files, `声音核对出错（${err.code ?? err.name}），按来源不明处理`,
    { code: 'audio_unreadable', path: 'report.json#/audio', message: `核对声音时出错：${err.code ?? err.name}` }));
}

export function publicAudio(a) {
  if (!a?.present) return { present: false, state: 'none', distribution: 'none', label: '', notice: null, markers: [], problems: [], outputs: [], blocked: [] };
  const { blockedAbs, pinned, ...rest } = a;
  return { ...rest, shareable: a.state === 'original' };
}
