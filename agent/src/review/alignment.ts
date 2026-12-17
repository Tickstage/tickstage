import path from 'node:path';
import { existsSync, lstatSync, readFileSync, realpathSync, rmSync } from 'node:fs';
import { directory, requireStage } from '../revisions.ts';
import { fileSha256, isInside, readJson, writeJson } from '../util.ts';
import { ffmpeg, ffprobe } from '../backend.ts';
import { makeSheet } from './sheet.ts';
import type { ReviewResult } from './shared.ts';

// Times in a capture are presentation times from its first displayed frame.
// All preview offsets are relative to the selected event (otherwise tick 0).
type Box = [number, number, number, number];
interface Marker { name: string; tick: number; ms: number; serverTick?: number }
interface Capture {
  recording: string;
  anchorMs?: number;
  anchorServerTick?: number;
  markers?: Marker[];
  previewBox?: Box;
  recordingBox?: Box;
}

function check(value: unknown, message: string): asserts value {
  requireStage(value, 'invalid_capture', message);
}

function keys(obj: unknown, allowed: string[]) {
  check(obj && typeof obj === 'object' && !Array.isArray(obj) &&
    Object.keys(obj).every(k => allowed.includes(k)), 'Expected fields from ' + allowed.join(', '));
}

function input(file: string): Capture {
  const full = path.resolve(file);
  const json = /\.json$/i.test(full);
  check(lstatSync(full).isFile(), 'Expected a local file');
  if (json) check(lstatSync(full).size <= 65536, 'Capture manifest exceeds 64 KiB');
  const data = json ? readJson<Capture>(full) : { recording: path.basename(full) } as Capture;
  keys(data, ['recording', 'anchorMs', 'anchorServerTick', 'markers', 'previewBox', 'recordingBox']);
  check(typeof data.recording === 'string' && !path.isAbsolute(data.recording) && !data.recording.includes(":")
    && /\.(mp4|mov)$/i.test(data.recording), 'Expected a relative MP4 or MOV filename');
  const base = realpathSync(path.dirname(full));
  const movie = path.resolve(base, data.recording);
  check(isInside(movie, base) && existsSync(movie) && isInside(realpathSync(movie), base) && lstatSync(movie).isFile()
    && lstatSync(movie).size <= 512 * 1024 * 1024, 'Expected a local recording of at most 512 MiB');
  for (const box of [data.previewBox, data.recordingBox]) {
    if (box === undefined) continue;
    check(Array.isArray(box) && box.length === 4 && box.every(n => Number.isFinite(n) && n >= 0)
      && box[2] >= .02 && box[3] >= .02 && box[0] + box[2] <= 1 && box[1] + box[3] <= 1,
      'Use a normalized [left, top, width, height] box within the frame');
  }
  const valid = (n: number) => Number.isFinite(n) && n >= 0 && n < 120000;
  if (data.anchorMs !== undefined) check(valid(data.anchorMs), 'Invalid anchorMs');
  if (data.anchorServerTick !== undefined) check(data.anchorMs !== undefined &&
    Number.isSafeInteger(data.anchorServerTick) && data.anchorServerTick >= 0, 'Invalid anchorServerTick');
  if (data.markers !== undefined) {
    check(data.anchorMs !== undefined && Array.isArray(data.markers) && data.markers.length <= 64,
      'Supply anchorMs and up to 64 observed markers');
    const names = new Set<string>();
    for (const m of data.markers) {
      keys(m, ['name', 'tick', 'ms', 'serverTick']);
      check(typeof m.name === 'string' && !!m.name.trim() && !names.has(m.name) && m.name.length <= 96
        && Number.isSafeInteger(m.tick) && valid(m.ms), 'Invalid or duplicate marker');
      names.add(m.name);
      if (m.serverTick !== undefined) check(data.anchorServerTick !== undefined &&
        Number.isSafeInteger(m.serverTick) && m.serverTick >= 0, 'A server marker needs an anchorServerTick');
    }
  }
  return { ...data, recording: movie };
}

function decode(file: string) {
  return ['-protocol_whitelist', 'file', '-f', 'mov', '-threads', '2', '-i', file];
}

// Resampling can round either side of the last frame. Validate capture
// timestamps against the original video stream, independent of audio.
function durationMs(movie: string) {
  const result = ffprobe(['-protocol_whitelist', 'file', '-f', 'mov', '-select_streams', 'v:0',
    '-show_entries', 'stream=duration_ts,time_base', movie], { timeoutMs: 30000 });
  const stream = result.json?.streams?.[0];
  const [num, den] = String(stream?.time_base).split('/').map(Number);
  const ms = Number(stream?.duration_ts) * num * 1000 / den;
  requireStage(result.ok && Number.isFinite(ms) && ms > 0, 'alignment_video',
    result.stderr.slice(-1000) || 'Cannot determine capture duration');
  return ms;
}

function render(args: string[]) {
  const r = ffmpeg(['-nostdin', '-xerror', ...args], { timeoutMs: 120000 });
  requireStage(r.ok, 'alignment_video', r.stderr.slice(-1000) || 'Video processing failed');
}

const normalize = 'setpts=PTS-STARTPTS,fps=20:start_time=0:round=near';
function motion(movie: string, dir: string, box?: Box) {
  const tmp = path.join(dir, 'sample.gray');
  const crop = box ? ',crop=iw*' + box[2] + ':ih*' + box[3] + ':iw*' + box[0] + ':ih*' + box[1] : '';
  try {
    render([...decode(movie), '-map', '0:v:0', '-vf', normalize + crop + ',scale=80:48:flags=area,format=gray',
      '-frames:v', '2401', '-f', 'rawvideo', tmp]);
    const raw = readFileSync(tmp);
    const size = 80 * 48;
    check(raw.length >= size * 2 && raw.length <= 2400 * size, 'Use 2 to 2400 frames at 20 Hz');
    // Suppress small compression differences. Compare activity, not game vs preview colours.
    const values: number[] = [];
    for (let i = size; i < raw.length; i += size) {
      let sum = 0;
      for (let j = i; j < i + size; j++) sum += Math.max(0, Math.abs(raw[j] - raw[j - size]) - 3);
      values.push(Math.sqrt(sum / size));
    }
    return values;
  } finally { rmSync(tmp, { force: true }); }
}

// Search rigid offsets only. A time warp would conceal a late impact or a slow server.
export function correlate(a: number[], b: number[], expected?: number) {
  const scores: { offset: number; score: number; samples: number }[] = [];
  const min = Math.max(8, Math.ceil(a.length * .8));
  for (let offset = min - a.length; offset <= b.length - min; offset++) {
    if (expected !== undefined && Math.abs(offset - expected) > 20) continue;
    const from = Math.max(0, -offset), to = Math.min(a.length, b.length - offset);
    let x = 0, y = 0, xx = 0, yy = 0, xy = 0;
    for (let i = from; i < to; i++) {
      const l = a[i], r = b[i + offset];
      x += l; y += r; xx += l * l; yy += r * r; xy += l * r;
    }
    const n = to - from;
    if (n < min) continue;
    const vx = xx - x * x / n, vy = yy - y * y / n;
    if (vx < n * .0001 || vy < n * .0001) continue;
    const score = (xy - x * y / n) / Math.sqrt(vx * vy);
    scores.push({ offset, score, samples: n });
  }
  scores.sort((l, r) => r.score - l.score);
  const best = scores[0];
  // Suppress shoulders of the same peak, but keep ties and distinct peaks
  // separated by just one intervening low score.
  const rival = best && scores.find(v => {
    const d = Math.abs(v.offset - best.offset);
    return d > 2 || d > 0 && best.score - v.score < 1e-10
      || d === 2 && scores.some(s => s.offset === (best.offset + v.offset) / 2 && s.score < v.score);
  });
  const reason = !best ? 'insufficient_motion_or_overlap' : best.score < .65 ? 'weak_match'
    : rival && best.score - rival.score < .10 ? 'ambiguous_motion' : null;
  return { best, rival, reason };
}

const panel = ',scale=640:360:force_original_aspect_ratio=decrease,pad=640:360:(ow-iw)/2:(oh-ih)/2,setsar=1';
function pairs(dir: string, a: string, b: string, shift: number, begin: number, end: number, samples: number[], startTick: number) {
  const file = path.join(dir, 'paired.mp4');
  const row = (index: number, start: number, stop: number) => '[' + index + ':v:0]' + normalize
    + ',trim=start_frame=' + start + ':end_frame=' + stop + ',setpts=PTS-STARTPTS' + panel + '[v' + index + ']';
  render([...decode(a), ...decode(b), '-filter_complex', row(0, begin, end) + ';'
    + row(1, begin + shift, end + shift) + ';[v0][v1]hstack=shortest=1[out]',
    '-map', '[out]', '-r', '20', '-fps_mode', 'cfr', '-frames:v', String(end - begin), '-an', '-c:v', 'libx264', '-pix_fmt', 'yuv420p', '-movflags', '+faststart', file]);
  const frames = [];
  for (const [view, left] of [['preview', 0], ['capture', 640]] as const) {
    const select = samples.map(n => 'eq(n,' + (n - begin) + ')').join('+');
    render([...decode(file), '-vf', "select='" + select + "',crop=640:360:" + left + ':0',
      '-fps_mode', 'passthrough', path.join(dir, view + '-%d.png')]);
    for (const [i, frame] of samples.entries()) frames.push({ view, tick: startTick + frame, path: path.join(dir, view + '-' + (i + 1) + '.png') });
  }
  return { video: file, sheet: makeSheet(dir, frames, 640, 360) };
}

export function align(preview: ReviewResult, capture: string, parent: string) {
  const spec = input(capture);
  const file = preview.video;
  check(file, 'Expected a preview video');
  const dir = directory(parent, 'alignment');
  const start = (preview.range as { fromTick: number } | undefined)?.fromTick ?? 0;
  const zero = Number(preview.eventTick ?? 0) - start;
  const a = motion(file, dir, spec.previewBox), b = motion(spec.recording, dir, spec.recordingBox);
  check(a.length + 1 === preview.videoFrames, 'Preview duration differs from the tick range');
  const anchor = spec.anchorMs;
  const captureMs = anchor === undefined ? undefined : durationMs(spec.recording);
  if (anchor !== undefined) check(anchor < captureMs!, 'Anchor outside recording');
  const expected = anchor === undefined ? undefined : Math.round(anchor / 50) - zero;
  const match = correlate(a, b, expected);
  const estimate = match.reason ? undefined : match.best.offset;
  const offset = expected ?? estimate;
  const markers = (spec.markers ?? []).map(m => {
    check(m.ms < captureMs! && zero + m.tick >= 0 && zero + m.tick <= a.length,
      'Marker outside selected video range: ' + m.name);
    return { ...m, driftMs: m.ms - anchor! - m.tick * 50,
      serverDriftTicks: m.serverTick === undefined ? undefined : m.serverTick - spec.anchorServerTick! - m.tick };
  });
  const report = path.join(dir, 'timeline.json');
  const summary = {
    report, method: expected !== undefined ? 'supplied_anchor' : offset !== undefined ? 'motion_estimate' : 'unresolved',
    anchorMs: anchor, estimatedMotionLagTicks: estimate !== undefined && expected !== undefined ? estimate - expected : undefined,
    motionWarning: match.reason, markers, semanticsVerified: false,
  };
  let media;
  if (offset !== undefined) {
    const begin = Math.max(0, -offset), end = Math.min(a.length + 1, b.length + 1 - offset);
    check(end - begin >= 2, 'No usable overlap at this anchor');
    const samples = new Set([begin, end - 1, zero, ...markers.map(m => m.tick + zero)]);
    for (let i = 1; i < 4; i++) samples.add(begin + Math.round((end - 1 - begin) * i / 4));
    const indices = [...samples].filter(i => i >= begin && i < end).sort((a,b) => a-b);
    const paired = pairs(dir, file, spec.recording, offset, begin, end, indices, start);
    media = { ...paired, frames: end - begin, firstPreviewTick: start + begin, firstCaptureMs: (begin + offset) * 50,
      samples: indices.map(i => ({ previewFrame: i, tick: start + i, relativeTick: i - zero, captureMs: (i + offset) * 50 })) };
  }
  writeJson(report, { ...summary, ...media, match, spec, event: preview.event, view: preview.videoView,
    previewSha256: fileSha256(file), recordingSha256: fileSha256(spec.recording),
    previewFirstTick: start, eventFrame: zero, previewMotion: a, recordingMotion: b });
  return { ...summary, video: media?.video, sheet: media?.sheet };
}
