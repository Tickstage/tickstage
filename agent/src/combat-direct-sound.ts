/**
 * encounter_direct render 的可选配音：把已提交（新画或命中缓存）的无声 take 交给 combat/sound 的 studio-combat-sound，
 * 用原创合成音色 + studio-audio 混音得到有声 MP4。
 * - 画面不重画：输入是 take 目录里 director 原始的 <id>.mp4 与 <id>.report.json（原样、不改写）；视频流由 studio-audio 原样复制并核对。
 * - 声音单独成键：画面键 + 无声视频哈希 + 导演报告哈希 + 回放哈希 + 声音映射哈希 + 听者 + 声音工具源码与 ffmpeg 版本。
 *   只换声音（映射 / 工具）时画面命中缓存，只重混声音。
 * - 产物：<project>/out/encounter/director/<runId>/sound.<take>@<key>/，含有声 work/（web 约定：preview.mp4 有声、preview.wav、
 *   preview.report.json、preview.cues.json、audio.soundmap.json 与 report.audio），report.audio 按 web/lib/audio.mjs 的原创规则可复核。
 * - 任何一步失败都不把无声片当作有声作品交付：结果 ok=false，outDir 整批不发布。
 */
import { spawnSync } from 'node:child_process';
import { copyFileSync, existsSync, readdirSync, renameSync, statSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import { STUDIO_ROOT } from './backend.ts';
import type { CombatProject } from './combat-project.ts';
import { readJsonSafe } from './combat-project.ts';
import { ToolError, dirSha256, ensureDir, fileSha256, isDir, isFile, keyOf, rel, sha256, writeJson } from './util.ts';

export const SOUND_VERSION = 'direct-sound-1';
export const SOUND_TIMEOUT_MS = 10 * 60 * 1000;

const BIN = path.join(STUDIO_ROOT, 'combat', 'sound', 'bin', 'studio-combat-sound');
const PKG = path.join(STUDIO_ROOT, 'combat', 'sound', 'combat_sound');
const AUDIO_BIN = path.join(STUDIO_ROOT, 'audio', 'bin', 'studio-audio');
const AUDIO_PKG = path.join(STUDIO_ROOT, 'audio', 'studio_audio');
export const DEFAULT_SOUNDMAP = path.join(STUDIO_ROOT, 'examples', 'director', 'sound', 'combat.soundmap.json');
const VERIFY_KEYS = ['wav', 'tracks', 'videoCopy', 'duration', 'alignment', 'decode'];
/** 移除这些变量，studio-audio 就只能用本次生成的原创音色包，不会回落到本机原版 assets。 */
const VANILLA_ENV = ['STUDIO_AUDIO_ASSETS_ROOT', 'STUDIO_AUDIO_ASSET_INDEX'];

export interface SoundArg { map?: string; listener?: 'auto' | 'centered' }

/** 只哈希 .py 源码与入口脚本（__pycache__ 之类会变的缓存不进键）。 */
function pySourcesSha(dir: string): string {
  if (!isDir(dir)) return 'missing';
  const files = readdirSync(dir).filter((n) => n.endsWith('.py')).sort();
  return sha256(files.map((n) => `${n}\0${fileSha256(path.join(dir, n))}`).join('\n'));
}

function firstLine(cmd: string, args: string[]): string | undefined {
  const r = spawnSync(cmd, args, { encoding: 'utf8', timeout: 20_000 });
  if (r.status !== 0) return undefined;
  return `${r.stdout || r.stderr}`.split('\n')[0].trim() || undefined;
}

export interface SoundProbe {
  available: boolean;
  reason?: string;
  hint?: string;
  binary: string;
  defaultMap: string;
  fingerprint?: { combatSound: string; studioAudio: string; ffmpeg: string; python: string };
}

/** 真实探测：入口脚本、python3、ffmpeg/ffprobe、studio-audio；不可用时给出原因（不伪造有声结果）。 */
export function probeSound(): SoundProbe {
  const base = { binary: rel(STUDIO_ROOT, BIN), defaultMap: rel(STUDIO_ROOT, DEFAULT_SOUNDMAP) };
  const miss = (reason: string, hint: string): SoundProbe => ({ available: false, reason, hint, ...base });
  if (!isFile(BIN) || !isDir(PKG)) return miss(`studio-combat-sound 不存在（${base.binary}）`, '确认 studio/combat/sound 完整');
  if (!isFile(AUDIO_BIN) || !isDir(AUDIO_PKG)) return miss('studio-audio 不存在（audio/bin/studio-audio）', '确认仓库的 audio/ 目录完整');
  const python = firstLine('python3', ['--version']);
  if (!python) return miss('python3 不可用', '安装 Python 3.10+');
  const ffmpeg = firstLine('ffmpeg', ['-version']);
  if (!ffmpeg) return miss('ffmpeg 不可用', '安装 FFmpeg（带 libvorbis 与 aac）');
  if (!firstLine('ffprobe', ['-version'])) return miss('ffprobe 不可用', '安装 FFmpeg（含 ffprobe）');
  if (!isFile(DEFAULT_SOUNDMAP)) return miss(`缺省声音映射不存在（${base.defaultMap}）`, '给 sound.map 指定项目内的映射');
  return {
    available: true, ...base,
    fingerprint: {
      combatSound: sha256(`${fileSha256(BIN)}\n${pySourcesSha(PKG)}`),
      studioAudio: sha256(`${fileSha256(AUDIO_BIN)}\n${pySourcesSha(AUDIO_PKG)}`),
      ffmpeg, python,
    },
  };
}

export interface SoundSpec { mapAbs: string; mapLabel: string; mapSha: string; listener: 'auto' | 'centered' }

/** sound 参数：map 缺省用仓库的原创映射；给了就必须是项目内的 .json（相对项目根）。 */
export function resolveSound(p: CombatProject, arg: SoundArg | true): SoundSpec {
  const a: SoundArg = arg === true ? {} : arg;
  const listener = a.listener ?? 'auto';
  if (listener !== 'auto' && listener !== 'centered') throw new ToolError('usage', 'sound.listener 只能是 auto 或 centered');
  if (a.map === undefined) return { mapAbs: DEFAULT_SOUNDMAP, mapLabel: `<studio>/${rel(STUDIO_ROOT, DEFAULT_SOUNDMAP)}`, mapSha: fileSha256(DEFAULT_SOUNDMAP), listener };
  if (!/\.json$/i.test(a.map)) throw new ToolError('usage', `sound.map 必须是项目内的 .json：${a.map}`);
  const f = p.read(a.map);
  return { mapAbs: f.abs, mapLabel: `<project>/${rel(p.root, f.abs)}`, mapSha: f.sha256, listener };
}

/** web/lib/portable.mjs 的 audioInputsSha256（同一公式；查看器据此复算并确认 vanilla=false）。 */
export function audioInputsSha256(configSha256: string, vanilla: boolean, packs: [string, string][]): string {
  let d = `audio\0studio-scene-audio/1\0${configSha256}\nvanilla\0${vanilla}\n`;
  for (const [pointer, sha] of packs) d += `${pointer}\0${sha}\n`;
  return sha256(Buffer.from(d, 'utf8'));
}

export interface PictureTake {
  name: string;
  key: string;
  id: string;
  dir: string;
  /** 画面 take 的 result.json。 */
  res: any;
}

export function soundKey(t: PictureTake, spec: SoundSpec, probe: SoundProbe, replaySha: string): string {
  return keyOf({
    stage: 'encounter-direct-sound', version: SOUND_VERSION, picture: t.key,
    video: t.res.artifacts?.video?.sha256, directorReport: t.res.artifacts?.report?.sha256, replay: replaySha,
    map: spec.mapSha, listener: spec.listener, tool: probe.fingerprint, platform: process.platform, arch: process.arch,
  });
}

export function soundDir(p: CombatProject, runId: string, take: string, key: string): string {
  return p.outDir('director', runId, `sound.${take}@${key.slice(0, 10)}`);
}

interface Art { file: string; sha256: string; bytes: number }
const art = (dir: string, f: string): Art => ({ file: f, sha256: fileSha256(path.join(dir, f)), bytes: statSync(path.join(dir, f)).size });

export function verifySoundArtifacts(dir: string, arts: Record<string, Art>): boolean {
  for (const a of Object.values(arts ?? {})) {
    const f = path.join(dir, a.file);
    if (!isFile(f) || statSync(f).size !== a.bytes || fileSha256(f) !== a.sha256) return false;
  }
  return true;
}

export type SoundOutcome = { ok: true; res: any } | { ok: false; errors: any[] };

/**
 * 给一个已提交的无声 take 配音并提交到 sound.<take>@<key>/（result.json 为提交标记）。
 * runDir：同一局的 run 目录（replay.json）；replaySha：已核对的回放字节哈希。
 */
export function renderSound(p: CombatProject, runDir: string, runId: string, t: PictureTake, spec: SoundSpec, probe: SoundProbe, key: string, replaySha: string): SoundOutcome {
  const dir = soundDir(p, runId, t.name, key);
  const tmp = `${dir}.tmp-${process.pid}-${Date.now()}`;
  const work = path.join(tmp, 'work');
  ensureDir(work);
  const fail = (code: string, message: string, extra: Record<string, unknown> = {}): SoundOutcome => {
    const failed = tmp.replace(/\.tmp-/, '.failed-');
    renameSync(tmp, failed);
    return { ok: false, errors: [{ code, take: t.name, message, evidenceDir: rel(p.root, failed), note: '无声画面已缓存，但没有作为有声作品交付', ...extra }] };
  };
  const video = path.join(t.dir, `${t.id}.mp4`);
  const report = path.join(t.dir, `${t.id}.report.json`);
  const silentSha = t.res.artifacts?.video?.sha256;
  const reportSha = t.res.artifacts?.report?.sha256;
  if (!isFile(video) || fileSha256(video) !== silentSha || !isFile(report) || fileSha256(report) !== reportSha) {
    return fail('sound_input_changed', '画面 take 的无声视频或导演报告与缓存记录不一致，拒绝配音');
  }
  const pic = readJsonSafe(path.join(t.dir, 'work', 'report.json'));
  if (!pic) return fail('sound_input_changed', '画面 take 缺少 work/report.json');
  for (const f of ['cover.png', 'filmstrip.png', 'replay.json', 'director.report.json']) {
    if (isFile(path.join(t.dir, 'work', f))) copyFileSync(path.join(t.dir, 'work', f), path.join(work, f));
  }
  copyFileSync(spec.mapAbs, path.join(work, 'audio.soundmap.json'));
  if (fileSha256(path.join(work, 'audio.soundmap.json')) !== spec.mapSha) return fail('sound_input_changed', '声音映射在核对后被改动');
  const env = { ...process.env, PYTHONDONTWRITEBYTECODE: '1' };
  for (const k of VANILLA_ENV) delete env[k];
  const argv = ['render', '--replay', path.join(runDir, 'replay.json'), '--report', report, '--video', video, '--map', spec.mapAbs, '--listener', spec.listener, '--out', work, '--name', 'preview'];
  const t0 = Date.now();
  const r = spawnSync(BIN, argv, { cwd: STUDIO_ROOT, encoding: 'utf8', env, maxBuffer: 64 * 1024 * 1024, timeout: SOUND_TIMEOUT_MS });
  const ms = Date.now() - t0;
  let out: any;
  try {
    out = JSON.parse(r.stdout ?? '');
  } catch {
    out = undefined;
  }
  const relArgv = [rel(STUDIO_ROOT, BIN), ...argv.map((a) => (a.startsWith(p.root) ? `<project>${a.slice(p.root.length)}` : a.startsWith(STUDIO_ROOT) ? rel(STUDIO_ROOT, a) : a))].map((a) => a.replace(tmp, `<soundDir>`));
  writeFileSync(path.join(tmp, 'studio-combat-sound.stdout.json'), r.stdout ?? '');
  if (r.status !== 0 || !out?.ok) {
    const errs = Array.isArray(out?.errors) ? out.errors.slice(0, 8) : undefined;
    return fail(r.error ? 'sound_unavailable' : 'sound_failed', `studio-combat-sound 失败（退出码 ${r.status ?? 'null'}）：${errs ? errs.map((e: any) => `${e.code} ${e.message}`).join('；') : `${r.stderr ?? ''}${r.error ?? ''}`.trim().slice(-800)}`, { exitCode: r.status, toolErrors: errs, argv: relArgv });
  }
  const need = ['preview.mp4', 'preview.wav', 'preview.report.json', 'preview.cues.json', 'preview.combat-sound.json'];
  const missing = need.filter((f) => !isFile(path.join(work, f)));
  if (missing.length || !isDir(path.join(work, 'preview.pack'))) return fail('sound_output_missing', `studio-combat-sound 退出码 0 但缺少产物：${[...missing, ...(isDir(path.join(work, 'preview.pack')) ? [] : ['preview.pack/'])].join(', ')}`);
  const diag = readJsonSafe(path.join(work, 'preview.combat-sound.json'));
  const mix = readJsonSafe(path.join(work, 'preview.report.json'));
  if (!diag?.ok || !mix?.ok) return fail('sound_failed', '声音诊断或混音报告 ok 不为 true');
  const verify = mix.verify ?? {};
  const bad = VERIFY_KEYS.filter((k) => verify[k]?.ok !== true);
  if (bad.length) return fail('sound_verify_failed', `studio-audio 核对未通过：${bad.join('、')}`);
  if (diag.plan?.accounted !== true) return fail('sound_unaccounted', '区间内事件没有全部落到某个归宿（plan.accounted 不是 true）');
  const resources = Array.isArray(mix.resources) ? mix.resources : [];
  if (!resources.length || resources.some((x: any) => x?.origin === 'vanilla' || /^vanilla/.test(String(x?.layer ?? '')))) {
    return fail('sound_not_original', `混音用到了非本次原创音色包的资源：${JSON.stringify(resources).slice(0, 300)}`);
  }
  const vFrames = Number(verify.tracks?.video?.frames);
  if (!verify.tracks?.audio || vFrames !== t.res.video?.frames) return fail('sound_track_mismatch', `有声视频的视频帧数 ${vFrames} 与无声 take 的 ${t.res.video?.frames} 不一致，或没有音轨`);
  if (fileSha256(video) !== silentSha || fileSha256(report) !== reportSha) return fail('sound_input_changed', '配音期间无声视频或导演报告被改动');
  // 强/弱对应取声音工具自己的结论（新版 director 报告带 video.sha256 时它会做强校验）；本工具另记 director 是否记录了视频哈希
  const recorded = t.res.video?.sha256Recorded ?? null;
  const toolStrength = String(diag.correspondence?.video?.strength ?? '');
  const binding = {
    strength: /^strong/.test(toolStrength) ? 'strong' : 'weak',
    tool: toolStrength || null,
    directorRecordedVideoSha256: recorded ? true : false,
    note: recorded
      ? 'director 报告记录了视频 sha256，提交 take 时已核对与文件一致'
      : '旧版 director 报告不记录视频 sha256：配音工具只能核对帧数、帧率、分辨率；本工具另以 take 缓存记录的视频哈希核对输入未被替换',
  };

  const preview = art(work, 'preview.mp4');
  const wav = art(work, 'preview.wav');
  const cues = art(work, 'preview.cues.json');
  const config = art(work, 'audio.soundmap.json');
  const packSha = dirSha256(path.join(work, 'preview.pack'));
  const packs: [string, string][] = [['/packs/0', packSha]];
  const report2 = structuredClone(pic);
  report2.id = `${String(pic.id).slice(0, 52)}-snd${key.slice(0, 6)}`;
  report2.title = `${pic.title} · 有声`;
  report2.createdAt = new Date().toISOString();
  report2.source = { ...pic.source, effect: 'encounter_direct render + sound（studio-combat-sound）' };
  report2.render = {
    ...pic.render,
    sound: '战斗回放事件 → studio-combat-sound 原创合成音色 → studio-audio 混音；视频流原样复制（verify.videoCopy），画面与无声 take 相同',
    note: '离线渲染预览（有声）：没有导出安装包，没有在游戏内实机验证；不是 ./tickstage render --audio 的场景作品，没有便携包',
  };
  report2.artifacts = {
    ...pic.artifacts,
    preview: 'preview.mp4', audio: 'preview.wav', audioReport: 'preview.report.json', audioCues: 'preview.cues.json', audioConfig: 'audio.soundmap.json', soundDiagnostics: 'preview.combat-sound.json',
  };
  report2.audio = {
    format: 'studio.combat.sound', formatVersion: 1,
    note: '战斗配音（studio-combat-sound），不是 studio-scene-audio 场景音效；没有便携包，不能用 ./tickstage render 重放声音',
    distribution: 'original', vanilla: false,
    inputsSha256: audioInputsSha256(config.sha256, false, packs),
    inputsSha256Note: '按 web/lib/portable.mjs audioInputsSha256 的同一公式：config = 声音映射 sha256，packs = 本次生成的原创音色包目录摘要（util.dirSha256），vanilla = false',
    config: { file: 'audio.soundmap.json', sha256: config.sha256, source: spec.mapLabel },
    packs: [{ pointer: '/packs/0', dir: 'preview.pack', sha256: packSha, origin: 'studio-combat-sound 程序合成（原创）' }],
    cues: { file: 'preview.cues.json', sha256: cues.sha256 },
    policy: '只用 studio-combat-sound 合成的原创音色；子进程环境移除 STUDIO_AUDIO_ASSETS_ROOT / STUDIO_AUDIO_ASSET_INDEX，不回落本机原版资源',
    tool: { combatSound: probe.fingerprint?.combatSound.slice(0, 16), studioAudio: probe.fingerprint?.studioAudio.slice(0, 16), ffmpeg: probe.fingerprint?.ffmpeg, mix: mix.tool },
    video: { silent: { take: rel(p.root, t.dir), file: `${t.id}.mp4`, sha256: silentSha }, directorReport: { file: `${t.id}.report.json`, sha256: reportSha }, binding, correspondence: diag.correspondence?.video },
    listener: diag.listener,
    summary: { accounted: true, status: diag.plan?.status, oneshotCues: diag.plan?.oneshotCues, sustains: diag.plan?.sustains?.instances, mix: mix.summary },
    mix: { verify, summary: mix.summary },
    outputs: { preview: { file: 'preview.mp4', sha256: preview.sha256 }, wav: { file: 'preview.wav', sha256: wav.sha256 } },
    hints: diag.hints,
    warnings: diag.warnings,
  };
  writeJson(path.join(work, 'report.json'), report2);
  const arts: Record<string, Art> = {};
  for (const [k, f] of Object.entries<string>({ ...report2.artifacts, report: 'report.json' })) if (isFile(path.join(work, f))) arts[`work.${k}`] = art(tmp, `work/${f}`);
  const res = {
    ok: true as const, take: t.name, key, pictureKey: t.key, createdAt: report2.createdAt, ms,
    map: { source: spec.mapLabel, sha256: spec.mapSha }, listener: diag.listener?.mode ?? spec.listener,
    video: { frames: vFrames, silentSha256: silentSha, voicedSha256: preview.sha256, videoCopy: verify.videoCopy, audio: verify.tracks?.audio, binding },
    alignment: verify.alignment, plan: { status: diag.plan?.status, accounted: true, oneshotCues: diag.plan?.oneshotCues, sustains: diag.plan?.sustains?.instances },
    unknownEvents: diag.mapping?.unknownEvents ?? null,
    distribution: 'original',
    argv: relArgv,
    artifacts: arts,
  };
  writeJson(path.join(tmp, 'result.json'), res);
  if (existsSync(dir)) {
    renameSync(tmp, tmp.replace(/\.tmp-/, '.dup-'));
    const other = readJsonSafe(path.join(dir, 'result.json'));
    return other?.ok ? { ok: true, res: other } : { ok: true, res };
  }
  renameSync(tmp, dir);
  return { ok: true, res };
}

export function readSoundResult(dir: string): any {
  const r = readJsonSafe(path.join(dir, 'result.json'));
  return r?.ok && verifySoundArtifacts(dir, r.artifacts ?? {}) ? r : undefined;
}

export function isSoundDirDamaged(dir: string): boolean {
  return existsSync(path.join(dir, 'result.json')) && !readSoundResult(dir);
}
