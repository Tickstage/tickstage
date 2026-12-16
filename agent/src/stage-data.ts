import path from 'node:path';
import { homedir } from 'node:os';
import { existsSync, mkdtempSync, rmSync } from 'node:fs';
import { spawnSync } from 'node:child_process';
import { checkCompilerInputs } from './project-compile.ts';
import { Project } from './project.ts';
import { validateProject } from './author-project.ts';
import { toolEnv, callTool } from './tools.ts';
import { ToolError, EXIT } from './util.ts';
import { MANIFEST, changes, digest, directory, requireStage, revision, tree } from './revisions.ts';
import type { Revision } from './revisions.ts';

export function author(entry: string) {
  const child = spawnSync(process.execPath, ['--max-old-space-size=512', path.join(import.meta.dirname, 'stage-worker.ts'), entry],
    { cwd: path.dirname(entry), timeout: 60_000, killSignal: 'SIGKILL', maxBuffer: 64 * 1024 * 1024,
      stdio: ['ignore', 'pipe', 'pipe', 'pipe'], env: { ...process.env, NODE_OPTIONS: '', NODE_PATH: '' } });
  for (const stream of [child.stdout, child.stderr]) if (stream?.length) process.stderr.write(stream);
  if (child.error || !child.output[3]?.length) {
    throw new ToolError('worker_failed', child.error?.message ?? 'No data from entry', EXIT.RUNTIME);
  }
  const result = JSON.parse(child.output[3].toString());
  if (!result.ok) throw new ToolError(result.code, result.message, EXIT.INVALID, {
    ...result.details, location: result.location,
  });
  requireStage(child.status === 0, 'worker_failed', 'Author process did not finish normally');
  return result.draft;
}

export function validate(dir: string) {
  const env = toolEnv(dir);
  checkCompilerInputs(Project.openRaw(dir, env.ws));
  const v = validateProject(dir, env);
  requireStage(v.data.ok, 'invalid_project', 'Generated project did not validate', v.data);
  return v.data;
}

// Encounter validation writes timing and cache records. It must not run in
// the candidate tree whose bytes become the immutable revision.
export function validateCandidate(dir: string) {
  const scratch = mkdtempSync(path.join(path.dirname(dir), '.validate-'));
  try {
    tree(dir, 'all', scratch);
    return validate(scratch);
  } finally {
    rmSync(scratch, { recursive: true, force: true });
  }
}

export function checkTypes(root: string) {
  const pkg = path.resolve(import.meta.dirname, '../../sdk/node_modules');
  const tsc = path.join(pkg, 'typescript/bin/tsc');
  if (!existsSync(tsc)) throw new ToolError('missing_typescript', 'Run npm ci --prefix sdk in the engine checkout', EXIT.RUNTIME);
  const child = spawnSync(process.execPath, [tsc, '--typeRoots', path.join(pkg, '@types'), '--noEmit', '--pretty', 'false',
    '--project', path.join(root, 'tsconfig.json')], { cwd: root, encoding: 'utf8', timeout: 60_000 });
  requireStage(child.status === 0, 'typecheck_failed', (child.error?.message || child.stdout || child.stderr).slice(0, 4096));
}

export function checkTargets(dir: string, targets: string[], emit: boolean, accept: string[]) {
  const output = callTool('project_compile', { project: dir, mode: emit ? 'compile' : 'check', targets, accept }, toolEnv(dir));
  const result = output.data;
  const entries = Object.entries<any>(result.targets ?? {}).map(([key, t]) => [key, {
    status: t.status, counts: t.trackCounts, warnings: t.warnings, errors: t.errors,
    report: t.report && path.resolve(dir, t.report),
  }]);
  return { ok: !!result.ok, status: result.status, code: result.code, error: result.error,
    targets: Object.fromEntries(entries), acceptTemplate: result.acceptTemplate, verification: result.verification,
    delivery: result.delivery && path.resolve(dir, result.delivery), inGameVerified: false };
}

export function openSource(root: string, id?: string): Revision {
  if (existsSync(path.join(root, MANIFEST))) {
    requireStage(!id, 'data_only', 'Use a workspace for --revision');
    // Accept the exact project path printed by make without creating runs inside a frozen tree.
    const rev = path.basename(path.dirname(root));
    const owner = path.resolve(root, '../../../..');
    if (/^[0-9a-f]{64}$/.test(rev) && root === path.join(owner, 'out', 'revisions', rev, 'project')
      && existsSync(path.resolve(root, '../revision.json'))) {
      return revision(owner, rev);
    }
    const outputs = tree(root, 'project');
    return { root, id: digest(outputs), dir: root, inputs: {}, entry: '', outputs };
  }
  requireStage(id || existsSync(path.join(root, 'out/revisions/latest')), 'missing_revision', 'No snapshot. Run stage make <entry.ts> first.');
  return revision(root, id);
}

export function runCopy(source: Revision) {
  // Plain projects can be on read-only media. Never create a working
  // directory inside data received from another author.
  const base = source.entry ? directory(source.root, 'out')
    : directory(directory(homedir(), '.tickstage'), 'inspect');
  const runs = directory(base, 'runs');
  const folder = mkdtempSync(path.join(runs, 'run-'));
  const dir = directory(folder, 'project');
  const actual = tree(source.dir, 'project', dir);
  requireStage(!changes(source.outputs, actual).length && !changes(actual, tree(dir)).length,
    'stale_project', 'Project changed during copy or contains reserved paths');
  return { dir, folder };
}
