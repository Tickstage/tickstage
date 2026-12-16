import path from 'node:path';
import { existsSync, lstatSync, readdirSync, realpathSync } from 'node:fs';
import { readPng, diffImages, writePng } from './png.ts';
import { paths } from './backend.ts';
import { combatPaths } from './combat-backend.ts';
import { directory, digest, requireStage } from './revisions.ts';
import type { Revision } from './revisions.ts';
import { fileSha256, isInside, readJson, writeJson } from './util.ts';
import type { ReviewOptions, ReviewResult } from './review/frames.ts';

function cacheKey(source: Revision, request: ReviewOptions) {
  const binaries = combatPaths();
  const files = [paths.project, paths.studio, binaries.director, binaries.coreJar, binaries.bridgeJar];
  for (const folder of [import.meta.dirname, path.join(import.meta.dirname, 'review')]) {
    for (const name of readdirSync(folder).sort()) if (name.endsWith('.ts')) files.push(path.join(folder, name));
  }
  const backend = files.map(p => p && existsSync(p) ? fileSha256(p) : null);
  return digest({ outputs: source.outputs, request, backend, node: process.version, platform: process.platform, arch: process.arch });
}

function mediaHashes(result: ReviewResult, root: string) {
  const files = [...result.frames.map(f => f.path), result.sheet, result.video].filter((f): f is string => !!f);
  requireStage(files.length, 'no_frames', 'No review media returned');
  return files.map(p => {
    requireStage(isInside(realpathSync(p), root) && lstatSync(p).isFile(), 'invalid_preview', p);
    return fileSha256(p);
  });
}

export async function preview(source: Revision, request: ReviewOptions, dir: string, folder: string) {
  const cache = directory(path.dirname(folder), 'index');
  const root = realpathSync(path.dirname(folder));
  const file = path.join(cache, cacheKey(source, request) + '.json');
  if (existsSync(file) && lstatSync(file).isFile()) {
    try {
      const hit = readJson<{ result: ReviewResult; hashes: string[] }>(file);
      if (digest(mediaHashes(hit.result, root)) === digest(hit.hashes)) return { ...hit.result, cached: true };
    } catch {
      // An evicted render or broken manifest is a cache miss.
    }
  }
  const { review } = await import('./review/frames.ts');
  const result = review(dir, directory(folder, 'review'), request);
  const hashes = mediaHashes(result, root);
  writeJson(file, { result, hashes });
  return { ...result, cached: false };
}

// Pair by view and event-relative tick. Do not present different cameras as
// comparable image measurements, even if the subjects have the same ID.
export function compareFrames(before: ReviewResult, after: ReviewResult, folder: string) {
  const t0 = (r: ReviewResult) => typeof r.eventTick === 'number' ? r.eventTick : 0;
  type Frame = ReviewResult['frames'][number];
  const camera = (r: ReviewResult, f: Frame) =>
    (r.evidence as {view: string; tick?: number; camera?: unknown}[]).find(
      e => e.view === f.view && (e.tick === undefined || f.tick === e.tick))?.camera;
  const pairs = after.frames.map(f => ({
    after: f, before: before.frames.find(b => b.view === f.view && b.tick - t0(before) === f.tick - t0(after)),
  }));
  const samples = pairs.map((p, i) => {
    const b = p.before, a = p.after;
    const keys = { view: a.view, previousTick: b?.tick, tick: a.tick };
    if (!b) return { ...keys, skipped: 'no_matching_tick' };
    const c = camera(before, b);
    if (!c || digest(c) !== digest(camera(after, a) ?? null)) return { ...keys, skipped: 'camera_changed' };
    const left = readPng(b.path), right = readPng(a.path);
    if (left.width !== right.width || left.height !== right.height) return { ...keys, skipped: 'size_changed' };
    const { stats, heat, side } = diffImages(left, right);
    const prefix = path.join(folder, 'compare-' + i);
    writePng(prefix + '.png', side);
    writePng(prefix + '-heat.png', heat);
    return { ...keys, ...stats, pair: prefix + '.png', heat: prefix + '-heat.png' };
  });
  return { previousEventTick: before.eventTick, eventTick: after.eventTick, samples };
}
