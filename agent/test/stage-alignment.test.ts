import { test } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { tmpdir } from 'node:os';
import { mkdtempSync, rmSync, writeFileSync, symlinkSync } from 'node:fs';
import { ffmpeg, toolchain } from '../src/backend.ts';
import { fileSha256, readJson, writeJson } from '../src/util.ts';
import { readPng } from '../src/png.ts';
import { align, correlate } from '../src/review/alignment.ts';
import { makeSheet } from '../src/review/sheet.ts';

test('motion search can abstain on a static, too short or repeating shot', () => {
  const cycle = Array.from({ length: 100 }, (_, i) => i % 8 === 0 ? 4 : 0);
  assert.equal(correlate(cycle, [...cycle, ...cycle]).reason, 'ambiguous_motion');
  assert.equal(correlate(cycle, cycle.map(() => 0)).reason, 'insufficient_motion_or_overlap');
  assert.equal(correlate([1,2,3], cycle).best, undefined);
  const unique = cycle.map((_, i) => (i * i % 89) / 9);
  assert.equal(correlate(unique, unique.slice(6)).best.offset, -6);
  const pulse = Array.from({length: 39}, (_, i) => Number(i === 15));
  const flash = Array.from({length: 49}, (_, i) => Number(i === 20 || i === 22));
  assert.equal(correlate(pulse, flash).reason, 'ambiguous_motion');
});

test('capture is local explicit data and cannot select a script, URL or escaping asset', t => {
  const dir = mkdtempSync(path.join(tmpdir(), 'capture-'));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const file = path.join(dir, 'clip.mp4'), spec = path.join(dir, 'info.json');
  writeFileSync(file, 'data');
  symlinkSync(file, path.join(dir, 'link.mp4'));
  for (const fields of [{ recording: '../clip.mp4' }, { recording: 'link.mp4' }, { recording: file },
    { recording: 'run.ts' }, { recording: 'file:///tmp/foo.mp4' }, { options: '-i' }, { recordingBox: [0, 1, 1, 1] },
    { markers: [{ name: 'hit', tick: 4, ms: 23 }] }, { anchorMs: -2 }, { anchorServerTick: 4 },
    { anchorMs: 0, markers: [{ name: 'hit', tick: 3, ms: 0, serverTick: 8 }] }]) {
    writeJson(spec, { recording: 'clip.mp4', ...fields });
    assert.throws(() => align({ video: file, frames: [], warnings: [] }, spec, dir), { code: 'invalid_capture' });
  }
});

test('align real MP4 at 20 Hz while keeping marker, motion and server offsets separate',
  { skip: !toolchain().ffmpeg.available }, t => {
    const dir = mkdtempSync(path.join(tmpdir(), 'capture-'));
    t.after(() => rmSync(dir, { recursive: true, force: true }));
    const file = path.join(dir, 'clip.mp4'), recording = path.join(dir, 'live.mp4');
    const result = ffmpeg(['-f', 'lavfi', '-i', 'color=black:s=192x108:r=20:d=2', '-vf',
      "drawbox=w=150:h=90:color=white:t=fill:enable='between(n,7,8)+between(n,17,23)+gte(n,34)'", file]);
    assert.ok(result.ok, result.stderr);
    assert.ok(ffmpeg(['-i', file, '-vf', 'tpad=start=10:start_mode=clone,fps=60', recording]).ok);
    const hash = fileSha256(recording);
    const preview = { frames: [], warnings: [], video: file, videoFrames: 40, eventTick: 210, range: { fromTick: 207 } };
    const auto = align(preview, recording, dir);
    assert.equal(auto.method, 'motion_estimate');
    assert.equal(readJson<any>(auto.report).firstCaptureMs, 500);
    const spec = path.join(dir, 'info.json');
    writeJson(spec, { recording: 'live.mp4', anchorMs: 350, anchorServerTick: 100,
      markers: [{ name: 'impact', tick: 14, ms: 1350, serverTick: 115 }] });
    const observed = align(preview, spec, dir);
    assert.equal(observed.method, 'supplied_anchor');
    assert.equal(observed.estimatedMotionLagTicks, 6);
    assert.equal(observed.markers[0].driftMs, 300);
    assert.equal(observed.markers[0].serverDriftTicks, 1);
    assert.equal(observed.semanticsVerified, false);
    assert.ok(readPng(observed.sheet!).width > 640);
    const timeline = readJson<any>(observed.report);
    const sheetHash = fileSha256(observed.sheet!);
    const images = ['preview', 'capture'].flatMap(view => timeline.samples.map((s: any, i: number) =>
      ({ view, tick: s.tick, path: path.join(path.dirname(observed.report), view + '-' + (i + 1) + '.png') })));
    assert.equal(fileSha256(makeSheet(dir, images, 640, 360)), sheetHash);
    assert.equal(timeline.samples.at(-1).tick, 246);
    assert.equal(timeline.samples.find((s: any) => s.relativeTick === 14).captureMs, 1050);
    assert.equal(fileSha256(recording), hash);
    writeJson(spec, { recording: 'live.mp4', anchorMs: 20000 });
    assert.throws(() => align(preview, spec, dir), { code: 'invalid_capture' });
  });

test('capture markers use the original 30 fps duration before resampling', { skip: !toolchain().ffmpeg.available }, t => {
  const dir = mkdtempSync(path.join(tmpdir(), 'capture-end-'));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const video = path.join(dir, 'preview.mp4'), recording = path.join(dir, 'short.mp4');
  const spec = path.join(dir, 'capture.json');
  assert.ok(ffmpeg(['-f', 'lavfi', '-i', 'color=black:s=192x108:r=20:d=1', video]).ok);
  const preview = { frames: [], warnings: [], video, videoFrames: 20 };
  for (const [frames, ms] of [[4, 145], [5, 160]]) {
    assert.ok(ffmpeg(['-f', 'lavfi', '-i', 'color=black:s=192x108:r=30', '-frames:v', String(frames), recording]).ok);
    writeJson(spec, { recording: 'short.mp4', anchorMs: 0, markers: [{ name: 'end', tick: 2, ms }] });
    if (frames === 4) assert.throws(() => align(preview, spec, dir), { code: 'invalid_capture' });
    else assert.equal(align(preview, spec, dir).markers[0].ms, ms);
  }
});
