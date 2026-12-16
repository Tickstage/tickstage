/** Local author workspaces own src/, assets/ and native/. Only new snapshots are published. */
import { copyFileSync, existsSync, lstatSync, mkdirSync, mkdtempSync, readFileSync, readdirSync,
  realpathSync, renameSync, rmSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import { EXIT, ToolError, fileSha256, readJson, sha256, stableStringify, writeJson, writeAtomic } from './util.ts';

export type Hashes = Record<string, string>;
export const MANIFEST = 'tickstage.project.json';
const ID = /^[a-f0-9]{64}$/;
const sourceNames = new Set(['src', 'assets', 'native', 'kit', 'package.json', 'tsconfig.json', 'views.json']);

export function requireStage(condition: unknown, code: string, message: string, details = {}): asserts condition {
  if (!condition) throw new ToolError(code, message, EXIT.INVALID, details);
}

function checkEntry(file: string) {
  const stat = lstatSync(file);
  requireStage(stat.isDirectory() || stat.isFile(), 'unsafe_entry', 'Expected a regular file or directory: ' + file);
  return stat;
}

/** Walk in lexical order. Do not silently follow links from input or generated files. */
export function tree(dir: string, scope: 'all' | 'source' | 'project' = 'all', copyTo?: string): Hashes {
  const hashes: Hashes = Object.create(null);
  let count = 0, bytes = 0;
  const seen = new Set<string>();
  function walk(rel: string, depth: number) {
    requireStage(depth < 64, 'tree_depth', rel);
    for (const name of readdirSync(path.join(dir, rel)).sort()) {
      if (scope === 'source' && !rel && !sourceNames.has(name)) continue;
      if (scope === 'project' && ['out', '.studio-agent', '.git', 'node_modules'].includes(name)) continue;
      const key = rel ? rel + '/' + name : name;
      const file = path.join(dir, key), info = checkEntry(file);
      const normalized = key.normalize('NFC').toLowerCase();
      requireStage(!seen.has(normalized), 'path_collision', key);
      seen.add(normalized);
      requireStage(++count <= 20000, 'tree_limit', 'Too many files in ' + dir);
      if (info.isDirectory()) {
        if (copyTo) mkdirSync(path.join(copyTo, key));
        walk(key, depth + 1);
      } else {
        bytes += info.size;
        requireStage(bytes <= 512 * 1024 * 1024, 'tree_limit', 'Input exceeds 512 MiB');
        hashes[key] = fileSha256(file);
        if (copyTo) copyFileSync(file, path.join(copyTo, key));
      }
    }
  }
  requireStage(checkEntry(dir).isDirectory(), 'directory_expected', dir);
  walk('', 0);
  return hashes;
}

export function directory(parent: string, name: string) {
  const dir = path.join(parent, name);
  if (!existsSync(dir)) mkdirSync(dir);
  requireStage(checkEntry(dir).isDirectory(), 'directory_expected', dir);
  return dir;
}

export function changes(a: Hashes, b: Hashes) {
  const names = [...new Set([...Object.keys(a), ...Object.keys(b)])].sort();
  return names.filter(f => a[f] !== b[f]).map(file => ({
    file, change: !Object.hasOwn(a, file) ? 'added' : !Object.hasOwn(b, file) ? 'removed' : 'modified',
  }));
}

export function digest(value: unknown) { return sha256(stableStringify(value)); }

export interface Revision {
  root: string;
  id: string;
  dir: string;
  inputs: Hashes;
  outputs: Hashes;
  entry: string;
}

function revisions(root: string) { return directory(directory(root, 'out'), 'revisions'); }

function latest(root: string): string | undefined {
  const file = path.join(revisions(root), 'latest');
  if (!existsSync(file)) return;
  requireStage(checkEntry(file).isFile(), 'bad_pointer', file);
  const id = readFileSync(file, 'utf8').trim();
  requireStage(ID.test(id), 'bad_pointer', file);
  return id;
}

export function revision(root: string, id = latest(root)): Revision {
  requireStage(id && ID.test(id), 'revision_not_found', 'Expected a revision ID. Run stage make <entry.ts> first.');
  const dir = path.join(revisions(root), id);
  requireStage(existsSync(dir) && checkEntry(dir).isDirectory(), 'revision_not_found', id);
  const record = path.join(dir, 'revision.json');
  requireStage(checkEntry(record).isFile(), 'dirty_output', record);
  const meta = readJson<Pick<Revision, 'entry'|'inputs'|'outputs'>>(record);
  requireStage(digest(meta) === id, 'dirty_output', 'Revision manifest changed: ' + id);
  const support = Object.fromEntries(Object.entries(meta.inputs).filter(([k]) => k.startsWith('native/') || k === 'views.json'));
  const side = path.join(dir, 'support');
  requireStage(!changes(support, tree(side)).length, 'dirty_output', 'Snapshot support files changed: ' + id);
  const delta = changes(meta.outputs, tree(path.join(dir, 'project')));
  requireStage(!delta.length, 'dirty_output', 'Generated files changed. Preserve edits in src/ or assets/.', { changes: delta });
  return { ...meta, root, id, dir: path.join(dir, 'project') };
}

export function entryInfo(file: string) {
  const entry = realpathSync(file);
  requireStage(entry.endsWith('.ts') && checkEntry(entry).isFile(), 'invalid_entry', 'Pass a trusted .ts entry under src/');
  let src = path.dirname(entry);
  while (path.basename(src) !== 'src' && src !== path.dirname(src)) src = path.dirname(src);
  requireStage(path.basename(src) === 'src', 'invalid_entry', 'Entry must be under src/');
  const root = path.dirname(src);
  requireStage(existsSync(path.join(root, 'package.json')), 'invalid_workspace', 'Missing package.json. Use stage init first.');
  return { entry, root };
}

/** All partial writes stay in a temporary sibling. A failed build never replaces latest. */
export function prepareRevision(file: string, repro: boolean, build: (entry: string, dest: string) => unknown) {
  const { root, entry } = entryInfo(file);
  const inputs = tree(root, 'source');
  const base = revisions(root);
  const previous = latest(root);
  if (previous) revision(root, previous);
  const temp = mkdtempSync(path.join(base, '.make-'));
  try {
    const next = directory(temp, 'next');
    const project = directory(next, 'project');
    const diagnostics = build(entry, project);
    const outputs = tree(project);
    if (repro) {
      const second = directory(temp, 'second');
      build(entry, second);
      const delta = changes(outputs, tree(second));
      requireStage(!delta.length, 'non_deterministic', 'Two builds produced different files', { changes: delta });
    }
    const side = directory(next, 'support');
    for (const key of Object.keys(inputs)) {
      if (!key.startsWith('native/') && key !== 'views.json') continue;
      const dest = path.join(side, key);
      mkdirSync(path.dirname(dest), { recursive: true });
      copyFileSync(path.join(root, key), dest);
      requireStage(inputs[key] === fileSha256(dest), 'stale_source', key);
    }
    const meta = { inputs, entry: path.relative(root, entry), outputs };
    const id = digest(meta);
    writeJson(path.join(next, 'revision.json'), meta);
    // Lock only the two short filesystem transactions. A render may take
    // minutes, so recheck source, predecessor and snapshot before activation.
    function commit(activate: boolean) {
      const lock = path.join(base, '.publish');
      try { mkdirSync(lock); } catch { throw new ToolError('publish_busy', 'Another build is publishing ' + root); }
      try {
        requireStage(latest(root) === previous && digest(tree(root, 'source')) === digest(inputs),
          'stale_source', 'Inputs or latest revision changed during make. Run again.');
        if (previous) revision(root, previous);
        if (!activate && !existsSync(path.join(base, id))) renameSync(next, path.join(base, id));
        const result = revision(root, id);
        if (activate) writeAtomic(path.join(base, 'latest'), id + '\n');
        return result;
      } finally { rmSync(lock, { recursive: true }); }
    }
    return { result: commit(false), diagnostics, activate: () => commit(true) };
  } finally { rmSync(temp, { recursive: true, force: true }); }
}
