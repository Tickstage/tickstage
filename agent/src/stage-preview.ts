import path from 'node:path';
import { existsSync, lstatSync, readdirSync, realpathSync } from 'node:fs';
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
