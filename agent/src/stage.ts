#!/usr/bin/env node
import { parseArgs } from 'node:util';
import path from 'node:path';
import { realpathSync, lstatSync } from 'node:fs';
import { authorBudget, deliveryBudget } from './stage-budget.ts';
import { init } from './stage-init.ts';
import { author, checkTargets, checkTypes, openSource, runCopy, validate, validateCandidate } from './stage-data.ts';
import { changes, entryInfo, prepareRevision, requireStage, revision } from './revisions.ts';
import { compareFrames, preview } from './stage-preview.ts';
import { ToolError, readJson, writeJson } from './util.ts';
import type { ReviewOptions } from './review/frames.ts';

const help = `Tickstage · code authoring (Node 24)
  stage init <empty-folder>
  stage make <trusted/src/main.ts> [--repro] [--check] [review or delivery options]
  stage inspect <workspace|data-folder> [--revision ID] [--against ID]

Review:
  --model ID [--clip NAME] | --fx ID | --encounter ID [--event actor:skill:cast:1]
  --ticks 0,12,24,32  --views front,side,top  --seed 7  --size 640x360  --video
  --view NAME   named settings in views.json, overridden by CLI options
  --views front,side,top,orbit    up to 240 stills in total; video uses the first view
  Custom FX view: preview.shots.hero = { camera: { eye:[1,3,6], target:[0,1,0], fov:50 } }
  --align <recording.mp4|capture.json>  compare with a local recording at 20 Hz (implies --video)
  --against ID  compare generated files and requested views against a previous revision

Delivery:
  --targets mythicmobs,modelengine  check capabilities, no automatic acceptance
  --native-mm  list or copy the frozen native/ YAML separately (no semantic validation)
  --emit  compile and verify; repeat --accept target:feature:action:reason as needed

make runs trusted code with your full local permissions. --repro typechecks and builds
twice. --check skips rendering. inspect reads generated data only and never runs
author code. No command deploys content or starts a game server.`;

const string = { type: 'string' } as const;
const flag = { type: 'boolean' } as const;
const options = {
  model: string, clip: string, fx: string, encounter: string, ticks: string, views: string,
  size: string, event: string, seed: string, view: string, video: flag, align: string,
  revision: string, against: string, repro: flag, check: flag, emit: flag, targets: string,
  'native-mm': flag, accept: { type: 'string', multiple: true },
} as const;

function request(root: string, values: Record<string, any>) {
  const args: Record<string, any> = Object.create(null);
  if (values.view) {
    const file = path.join(root, 'views.json');
    requireStage(lstatSync(file).isFile(), 'invalid_views', file);
    const views = readJson<Record<string, ReviewOptions>>(file);
    requireStage(Object.hasOwn(views, values.view), 'unknown_view', values.view);
    for (const [k, v] of Object.entries(views[values.view])) args[k] = v;
  }
  for (const k of ['model','clip','fx','encounter','size','event','video']) {
    if (values[k] !== undefined) args[k] = values[k];
  }
  if (values.views !== undefined) args.views = values.views.split(',');
  if (values.ticks !== undefined) args.ticks = values.ticks.split(',').map((n: string) => n.trim() ? Number(n) : NaN);
  if (values.seed !== undefined) args.seed = Number(values.seed);
  for (const [k, v] of Object.entries(args)) {
    if (k === 'ticks' || k === 'views') {
      requireStage(Array.isArray(v) && v.length > 0 && v.length <= (k === 'ticks' ? 256 : 16)
        && v.every(item => k === 'ticks' ? Number.isSafeInteger(item) : typeof item === 'string' && /^[\w-]+$/.test(item)),
        'invalid_option', k);
    } else if (k === 'seed') requireStage(Number.isSafeInteger(v), 'invalid_seed', String(v));
    else if (k === 'video') requireStage(typeof v === 'boolean', 'invalid_option', k);
    else requireStage(['model','clip','fx','encounter','size','event'].includes(k)
      && typeof v === 'string' && /^[a-zA-Z0-9_.:-]+$/.test(v), 'invalid_option', k);
  }
  requireStage([args.model, args.fx, args.encounter].filter(Boolean).length <= 1, 'ambiguous_subject', 'Choose model, fx or encounter');
  requireStage(!args.clip || args.model, 'invalid_option', '--clip requires --model');
  return args as ReviewOptions;
}

async function main(argv: string[]) {
  const { values, positionals } = parseArgs({ args: argv, options, allowPositionals: true });
  const [command, input] = positionals;
  requireStage(positionals.length === 2 && ['init', 'make', 'inspect'].includes(command), 'usage', help);
  if (command === 'init') {
    requireStage(!Object.keys(values).length, 'usage', help);
    return init(path.resolve(input));
  }
  const make = command === 'make';
  requireStage(make ? !values.revision : !values.repro, 'usage', '--revision is for inspect, --repro for make');
  requireStage(!values.emit || values.targets || values['native-mm'], 'usage', '--emit requires --targets or --native-mm');
  requireStage(!values.accept || values.targets, 'usage', '--accept requires --targets');
  requireStage(!values['native-mm'] || !values.targets?.split(',').includes('mythicmobs'), 'duplicate_mm',
    'Choose either explicit native files or generated MM for a delivery.');
  const root = make ? entryInfo(input).root : realpathSync(input);
  const frozen = make ? undefined : openSource(root, values.revision);
  const opts = request(frozen?.entry ? path.resolve(frozen.dir, '../support') : root, values);
  if (values.align !== undefined) {
    requireStage(values.align, 'invalid_capture', 'Expected a capture file');
    opts.video = true;
  }
  requireStage(!values.check || !Object.keys(opts).length, 'usage', 'Do not combine --check with preview options');
  requireStage(!values.against || make || frozen?.entry, 'data_only', '--against requires an author workspace');
  const previous = values.against ? revision(frozen?.root ?? root, values.against) : undefined;
  let built;
  if (make) {
    const { materialize } = await import('./author-data.ts');
    if (values.repro) checkTypes(root);
    built = prepareRevision(input, !!values.repro, (entry, dir) => {
      const result = materialize(author(entry), dir, path.join(root, 'assets'));
      const validation = validateCandidate(dir);
      return { warnings: result.warnings, validation };
    });
  }
  const source = built?.result ?? frozen!;
  const { dir, folder } = runCopy(source);
  const report: Record<string, any> = {
    ok: true, revision: source.id, project: source.dir, files: Object.keys(source.outputs).length,
    report: path.join(folder, 'result.json'), validation: built?.diagnostics ?? validate(dir),
    activated: false, typecheck: values.repro ? 'passed' : 'not_run', rebuilt: !!values.repro,
  };
  if (previous) report.diff = { against: previous.id, changes: changes(previous.outputs, source.outputs), inputs: changes(previous.inputs, source.inputs) };
  try {
    report.budget = authorBudget(dir);
    if (!values.check && (make || Object.keys(opts).length)) {
      report.preview = await preview(source, opts, dir, folder);
      if (values.align) {
        const { align } = await import('./review/alignment.ts');
        report.alignment = align(report.preview, values.align, folder);
      }
      if (previous) {
        const prior = runCopy(previous);
        validate(prior.dir);
        report.diff.preview = await preview(previous, opts, prior.dir, prior.folder);
        report.diff.visual = compareFrames(report.diff.preview, report.preview, folder);
      }
    }
    if (values['native-mm']) {
      requireStage(source.entry, 'missing_native', 'Use a make snapshot for native files');
      const { nativePack } = await import('./native-pack.ts');
      report.native = nativePack(path.resolve(source.dir, '../support/native'), path.join(folder, 'native-mm'), !!values.emit);
    }
    if (values.targets) {
      report.delivery = checkTargets(dir, values.targets.split(','), !!values.emit, values.accept ?? []);
      report.ok = report.delivery.ok;
      if (report.ok && report.delivery.delivery) report.delivery.budget = deliveryBudget(report.delivery.delivery);
      if (!report.ok) {
        report.code = report.delivery.code ?? 'delivery_failed';
        report.message = report.delivery.error?.message ?? 'Review the target reports before accepting a difference.';
      }
    }
    if (report.ok && built) {
      writeJson(report.report, report);
      built.activate();
      report.activated = true;
    }
    return report;
  } catch (err: any) {
    report.ok = false;
    report.code = err.code ?? 'run_error';
    report.message = err.message;
    report.details = err.details;
    return report;
  } finally {
    writeJson(report.report, report);
  }
}

if (process.argv.length < 3 || process.argv.includes('--help')) {
  console.log(help);
} else {
  try {
    const report = await main(process.argv.slice(2));
    // Detailed per-frame measurements and absolute paths remain in the report.
    const summarize = (r: Record<string, any>) => {
      if (!r) return;
      const { frames, evidence, ...summary } = r;
      return { ...summary, count: frames.length, first: frames[0]?.path };
    };
    if ('report' in report) {
      if (report.budget) report.budget = report.budget.summary;
      if (report.delivery?.budget) report.delivery.budget = report.delivery.budget.summary;
      report.preview = summarize(report.preview);
      if (report.diff?.preview) {
        report.diff.preview = summarize(report.diff.preview);
        const rows = report.diff.visual.samples;
        const strongest = rows.reduce((a: any, b: any) =>
          (a.changedRatio ?? -1) >= (b.changedRatio ?? -1) ? a : b);
        report.diff.visual.samples = [strongest];
        report.diff.visual.compared = rows.filter((r: any) => r.pair).length;
        report.diff.visual.skipped = rows.length - report.diff.visual.compared;
      }
    }
    console.log(JSON.stringify(report));
    if (!report.ok) process.exitCode = 1;
  } catch (err: any) {
    console.log(JSON.stringify({ ok: false, code: err.code ?? 'error', message: err.message, details: err.details }, null, 2));
    process.exitCode = err instanceof ToolError ? err.exitCode : 1;
  }
}
