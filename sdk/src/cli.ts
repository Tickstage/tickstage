#!/usr/bin/env node
import { mkdirSync, readFileSync, watch, writeFileSync } from 'node:fs';
import { spawn } from 'node:child_process';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { parseArgs } from 'node:util';
import { buildEffect, describeEffect, SDK_VERSION, variantNames } from './effect.ts';
import type { BuildResult, Effect, SceneManifest } from './effect.ts';
import { listEffectFiles, loadEffect, resolveEffectPath } from './loader.ts';
import { parseParamString } from './params.ts';
import type { ParamInput } from './params.ts';
import { checkInputSize, validateScene } from './validate.ts';
import { parseTargets } from './delivery.ts';
import type { PhaseInfo } from './builder.ts';
import type { Scene, SceneIssue } from './types.ts';
import { EMITTER_KINDS } from './types.ts';

const EXIT = { ok: 0, invalid: 1, usage: 2, script: 3 } as const;

const USAGE = `mcfx ${SDK_VERSION} — AI 用 TypeScript 场景创作 CLI：粒子发射器与展示体（输出 v1 场景 JSON）

用法: node sdk/src/cli.ts <命令> [参数]

  list [--dir D]                          列出效果（JSON）
  describe <effect>                       参数表与变体（JSON）
  build <effect> [opts] [--out F] [--meta F]
                                          构建单个场景；无 --out 时场景 JSON 写到 stdout
  batch <effect...> [--seeds 1,2,5..8] [--variants all|a,b] [--out DIR]
  batch --plan plan.json [--out DIR]      按计划批量构建，写 <sceneId>.json 与 manifest.json
  validate <scene.json...>                校验任意场景 JSON
  inspect <effect|scene.json> [opts] [--width N] [--json]
                                          文本时间轴：阶段、各类发射器与展示体活动密度、粒子峰值
  watch <effect> [opts] --out F           源文件变更即重建（每次新进程，无需重编引擎）

opts: --seed N  --variant NAME  --param k=v（可重复）  --params-json '{"k":v}'  --id SCENE_ID  --no-meta
      --target preview,paper（覆盖效果声明的交付目标；含 paper 时 Paper 打包器上限不满足即失败）

<effect> 可以是 .ts 路径或 examples/effects 下的 id（如 frost-bloom）。
诊断写到 stderr，格式 {"ok":false,"errors":[{code,path,message,source,hint}],"warnings":[...]}。
退出码: 0 成功 / 1 场景校验失败 / 2 用法或参数错误 / 3 脚本加载或运行错误`;

type Opts = {
  seed?: string;
  variant?: string;
  param?: string[];
  'params-json'?: string;
  id?: string;
  'no-meta'?: boolean;
  target?: string;
  out?: string;
  meta?: string;
  seeds?: string;
  variants?: string;
  plan?: string;
  dir?: string;
  width?: string;
  json?: boolean;
  help?: boolean;
};

function parse(argv: string[]): { cmd?: string; pos: string[]; o: Opts } {
  const { values, positionals } = parseArgs({
    args: argv,
    allowPositionals: true,
    options: {
      seed: { type: 'string' },
      variant: { type: 'string' },
      param: { type: 'string', multiple: true, short: 'p' },
      'params-json': { type: 'string' },
      id: { type: 'string' },
      'no-meta': { type: 'boolean' },
      target: { type: 'string' },
      out: { type: 'string', short: 'o' },
      meta: { type: 'string' },
      seeds: { type: 'string' },
      variants: { type: 'string' },
      plan: { type: 'string' },
      dir: { type: 'string' },
      width: { type: 'string' },
      json: { type: 'boolean' },
      help: { type: 'boolean', short: 'h' },
    },
  });
  return { cmd: positionals[0], pos: positionals.slice(1), o: values as Opts };
}

const out = (x: unknown) => process.stdout.write(JSON.stringify(x, null, 2) + '\n');
const diag = (ok: boolean, errors: SceneIssue[], warnings: SceneIssue[] = []) => {
  if (errors.length || warnings.length) process.stderr.write(JSON.stringify({ ok, errors, warnings }) + '\n');
};
const usageError = (message: string, hint?: string): number => {
  diag(false, [{ code: 'usage', severity: 'error', path: '', message, hint: hint ?? '运行 --help 查看用法' }]);
  return EXIT.usage;
};

class UsageError extends Error {}

function parseSeed(s: string): number {
  const n = Number(s);
  if (!/^\d+$/.test(s.trim()) || !Number.isSafeInteger(n)) throw new UsageError(`seed "${s}" 应为 0..9007199254740991 的整数`);
  return n;
}

/** "1,2,5..8" → [1,2,5,6,7,8] */
function parseSeeds(s: string): number[] {
  const seeds: number[] = [];
  for (const part of s.split(',').map((x) => x.trim()).filter(Boolean)) {
    const m = /^(\d+)\.\.(\d+)$/.exec(part);
    if (m) {
      const [a, b] = [parseSeed(m[1]), parseSeed(m[2])];
      if (b < a || b - a > 10000) throw new UsageError(`种子区间 "${part}" 非法或过大`);
      for (let i = a; i <= b; i++) seeds.push(i);
    } else seeds.push(parseSeed(part));
  }
  return seeds;
}

function paramOverrides(effect: Effect, o: Opts): ParamInput {
  const params: ParamInput = {};
  if (o['params-json']) {
    try {
      Object.assign(params, JSON.parse(o['params-json']));
    } catch {
      throw new UsageError('--params-json 不是合法 JSON');
    }
  }
  for (const kv of o.param ?? []) {
    const i = kv.indexOf('=');
    if (i <= 0) throw new UsageError(`--param "${kv}" 应为 key=value`);
    const k = kv.slice(0, i).trim();
    const spec = effect.params[k];
    params[k] = spec ? parseParamString(spec, kv.slice(i + 1)) : kv.slice(i + 1);
  }
  return params;
}

async function load(ref: string | undefined) {
  if (!ref) throw new UsageError('缺少 <effect> 参数');
  const r = await loadEffect(ref);
  if (r.error) {
    diag(false, [r.error]);
    return undefined;
  }
  return r as { effect: Effect; file: string };
}

function targetsOf(o: Opts) {
  if (o.target === undefined) return undefined;
  try {
    return parseTargets(o.target);
  } catch (e) {
    throw new UsageError((e as Error).message);
  }
}

function buildFrom(effect: Effect, file: string, o: Opts): BuildResult {
  return buildEffect(
    effect,
    { seed: o.seed !== undefined ? parseSeed(o.seed) : undefined, variant: o.variant, params: paramOverrides(effect, o), id: o.id, meta: !o['no-meta'], targets: targetsOf(o) },
    file,
  );
}

/** 构建摘要里的 rig 与交付余量（完整报告见 --meta） */
function summary(m: SceneManifest): Record<string, unknown> {
  const out: Record<string, unknown> = {};
  if (m.rigs?.length) out.rigs = m.rigs.map(({ partsDetail: _p, ...r }) => r);
  if (m.delivery) out.delivery = { targets: m.targets, paper: { fits: m.delivery.paper.fits, ...m.delivery.paper.usage, issues: m.delivery.paper.issues.length } };
  return out;
}

const exitFor = (r: BuildResult) =>
  r.ok ? EXIT.ok : r.errors.some((e) => ['script_error', 'nondeterminism'].includes(e.code)) ? EXIT.script : r.scene ? EXIT.invalid : EXIT.usage;

function write(file: string, text: string): void {
  mkdirSync(path.dirname(path.resolve(file)), { recursive: true });
  writeFileSync(file, text);
}

async function cmdList(o: Opts): Promise<number> {
  const files = listEffectFiles(o.dir ? path.resolve(o.dir) : undefined);
  const items: unknown[] = [];
  const errors: SceneIssue[] = [];
  for (const f of files) {
    const r = await loadEffect(f);
    if (r.error) errors.push(r.error);
    else if (r.effect) items.push({ id: r.effect.id, title: r.effect.title, file: r.file, tags: r.effect.tags ?? [], variants: variantNames(r.effect) });
  }
  out(items);
  diag(errors.length === 0, errors);
  return errors.length ? EXIT.script : EXIT.ok;
}

async function cmdDescribe(pos: string[]): Promise<number> {
  const l = await load(pos[0]);
  if (!l) return EXIT.script;
  out(describeEffect(l.effect, l.file));
  return EXIT.ok;
}

async function cmdBuild(pos: string[], o: Opts): Promise<number> {
  const l = await load(pos[0]);
  if (!l) return EXIT.script;
  const r = buildFrom(l.effect, l.file, o);
  diag(r.ok, r.errors, r.warnings);
  if (!r.ok || !r.json) return exitFor(r);
  if (o.meta) write(o.meta, JSON.stringify(r.manifest, null, 2) + '\n');
  if (o.out) {
    write(o.out, r.json);
    out({ ok: true, out: o.out, sceneId: r.manifest.sceneId, sha256: r.manifest.sha256, stats: r.manifest.stats, warnings: r.warnings.length, ...summary(r.manifest) });
  } else process.stdout.write(r.json);
  return EXIT.ok;
}

interface PlanJob {
  effect: string;
  seed?: number;
  variant?: string;
  params?: ParamInput;
  id?: string;
}

async function cmdBatch(pos: string[], o: Opts): Promise<number> {
  const outDir = path.resolve(o.out ?? 'out');
  let jobs: PlanJob[] = [];
  if (o.plan) {
    try {
      const plan = JSON.parse(readFileSync(o.plan, 'utf8'));
      jobs = Array.isArray(plan) ? plan : plan.jobs;
      if (!Array.isArray(jobs)) throw new Error();
    } catch {
      throw new UsageError(`无法读取计划 ${o.plan}`);
    }
  } else {
    if (pos.length === 0) throw new UsageError('batch 需要 <effect...> 或 --plan');
    const seeds = o.seeds ? parseSeeds(o.seeds) : [undefined];
    for (const ref of pos) {
      const l = await load(ref);
      if (!l) return EXIT.script;
      const vs = !o.variants ? ['default'] : o.variants === 'all' ? variantNames(l.effect) : o.variants.split(',').map((s) => s.trim());
      for (const variant of vs) for (const seed of seeds) jobs.push({ effect: ref, seed, variant, params: paramOverrides(l.effect, o) });
    }
  }

  const cache = new Map<string, { effect: Effect; file: string } | undefined>();
  const results: (SceneManifest & { ok: boolean; out?: string; errors?: SceneIssue[] })[] = [];
  const seen = new Set<string>();
  let failed = 0;
  for (const job of jobs) {
    if (!cache.has(job.effect)) cache.set(job.effect, await load(job.effect));
    const l = cache.get(job.effect);
    if (!l) {
      failed++;
      continue;
    }
    const r = buildEffect(l.effect, { seed: job.seed, variant: job.variant, params: job.params, id: job.id, meta: !o['no-meta'] }, l.file);
    const id = r.manifest.sceneId;
    if (seen.has(id)) {
      r.ok = false;
      r.errors.push({ code: 'duplicate_scene_id', severity: 'error', path: 'id', message: `批次内场景 id 重复: ${id}`, hint: '为带 params 的任务指定不同 id' });
    }
    seen.add(id);
    if (r.ok && r.json) {
      const file = path.join(outDir, `${id}.json`);
      write(file, r.json);
      results.push({ ok: true, ...r.manifest, out: path.relative(outDir, file) });
    } else {
      failed++;
      results.push({ ok: false, ...r.manifest, errors: r.errors });
      diag(false, r.errors, r.warnings);
    }
  }
  const manifest = { sdkVersion: SDK_VERSION, total: results.length, failed, scenes: results };
  write(path.join(outDir, 'manifest.json'), JSON.stringify(manifest, null, 2) + '\n');
  out({ ok: failed === 0, outDir, total: results.length, failed, manifest: path.join(outDir, 'manifest.json') });
  return failed ? EXIT.invalid : EXIT.ok;
}

function cmdValidate(pos: string[]): number {
  if (pos.length === 0) throw new UsageError('validate 需要至少一个场景 JSON 文件');
  const reports = pos.map((f) => {
    let data: unknown;
    try {
      const text = readFileSync(f, 'utf8');
      const big = checkInputSize(text);
      if (big) return { file: f, ok: false, errors: [big], warnings: [] };
      data = JSON.parse(text);
    } catch (err) {
      return { file: f, ok: false, errors: [{ code: 'invalid_json', severity: 'error', path: '', message: (err as Error).message }], warnings: [] };
    }
    return { file: f, ...validateScene(data) };
  });
  out(reports.length === 1 ? reports[0] : reports);
  return reports.every((r) => r.ok) ? EXIT.ok : EXIT.invalid;
}

async function cmdInspect(pos: string[], o: Opts): Promise<number> {
  const ref = pos[0];
  if (!ref) throw new UsageError('inspect 需要 <effect|scene.json>');
  let scene: Scene;
  let phases: PhaseInfo[] = [];
  let title = '';
  let stats;
  if (ref.endsWith('.json')) {
    const text = readFileSync(ref, 'utf8');
    const big = checkInputSize(text);
    if (big) {
      diag(false, [big]);
      return EXIT.invalid;
    }
    scene = JSON.parse(text);
    const v = validateScene(scene);
    if (!v.ok) {
      diag(false, v.errors, v.warnings);
      return EXIT.invalid;
    }
    stats = v.stats!;
  } else {
    const l = await load(ref);
    if (!l) return EXIT.script;
    const r = buildFrom(l.effect, l.file, o);
    diag(r.ok, r.errors, r.warnings);
    if (!r.ok || !r.scene) return exitFor(r);
    scene = r.scene;
    phases = r.manifest.phases;
    title = r.manifest.title;
    stats = r.manifest.stats!;
  }
  const width = Math.max(20, Math.min(200, Math.round(Number(o.width ?? 72)) || 72));
  const T = scene.durationTicks;
  const bucket = (t: number) => Math.min(width - 1, Math.floor((t / T) * width));
  const density: Record<string, number[]> = Object.fromEntries(EMITTER_KINDS.map((k) => [k, new Array(width).fill(0)]));
  for (const e of scene.emitters) for (let t = e.start; t < e.end; t++) density[e.kind][bucket(t)] += e.count;
  // 展示体：每列有多少个展示体在运动（相邻关键帧位姿不同的区段）
  const displays = scene.displays ?? [];
  const moving = new Array(width).fill(0);
  for (const d of displays) {
    const cols = new Set<number>();
    const k = d.keyframes;
    for (let i = 1; i < k.length; i++) {
      const pose = (x: (typeof k)[number]) => JSON.stringify([x.translation, x.rotation ?? [0, 0, 0], x.scale ?? [1, 1, 1]]);
      const same = pose(k[i - 1]) === pose(k[i]);
      if (same) continue;
      const a = Math.max(0, Math.min(T, k[i - 1].tick));
      const b = Math.max(0, Math.min(T, k[i].tick));
      for (let c = bucket(a); c <= bucket(Math.max(a, b - 1e-9)); c++) cols.add(c);
    }
    for (const c of cols) moving[c]++;
  }
  if (o.json) {
    out({ id: scene.id, title, durationTicks: T, width, phases, density, ...(displays.length ? { displays: moving } : {}), stats });
    return EXIT.ok;
  }
  const ramp = ' .:-=+*#%@';
  const max = Math.max(1, ...Object.values(density).flat());
  const lines = [`${scene.id}${title ? `  「${title}」` : ''}  ${T} ticks (${(T / 20).toFixed(1)}s)  每列≈${(T / width).toFixed(1)} tick`];
  const axis = new Array(width).fill('-');
  for (let s = 0; s <= T; s += 20 * 5) axis[bucket(s)] = '|';
  lines.push(`${'秒/5'.padEnd(8)} ${axis.join('')}`);
  for (const ph of phases) {
    const row = new Array(width).fill(' ');
    for (let i = bucket(ph.start); i <= bucket(Math.max(ph.start, ph.end - 1)); i++) row[i] = '█';
    lines.push(`${ph.name.slice(0, 8).padEnd(8)} ${row.join('')}  [${ph.start},${ph.end})`);
  }
  for (const k of EMITTER_KINDS) {
    const row = density[k].map((d) => (d === 0 ? ' ' : ramp[Math.max(1, Math.ceil((Math.sqrt(d / max)) * (ramp.length - 1)))]));
    lines.push(`${k.padEnd(8)} ${row.join('')}  ${scene.emitters.filter((e) => e.kind === k).length}`);
  }
  if (displays.length) {
    const dmax = Math.max(1, ...moving);
    const row = moving.map((d) => (d === 0 ? ' ' : ramp[Math.max(1, Math.ceil((d / dmax) * (ramp.length - 1)))]));
    lines.push(`${'display'.padEnd(8)} ${row.join('')}  ${displays.length}`);
  }
  lines.push(
    `方块 ${stats.blocks}  发射器 ${stats.emitters}  总粒子 ${stats.totalParticles}  峰值 ${stats.peakParticles} @tick ${stats.peakTick}` +
      (displays.length ? `  展示体 ${stats.displays}  关键帧 ${stats.keyframes}` : ''),
    `相机 eye=${JSON.stringify(scene.camera.eye)} target=${JSON.stringify(scene.camera.target)} fov=${scene.camera.fov}`,
  );
  process.stdout.write(lines.join('\n') + '\n');
  return EXIT.ok;
}

function cmdWatch(pos: string[], argv: string[], o: Opts): Promise<number> {
  const file = pos[0] && resolveEffectPath(pos[0]);
  if (!file) throw new UsageError(`找不到效果 "${pos[0] ?? ''}"`);
  if (!o.out) throw new UsageError('watch 需要 --out <scene.json>');
  const cli = fileURLToPath(import.meta.url);
  const args = [cli, 'build', ...argv.slice(argv.indexOf('watch') + 1)];
  let timer: NodeJS.Timeout | undefined;
  let running = false;
  let again = false;
  const run = (trigger: string) => {
    if (running) {
      again = true;
      return;
    }
    running = true;
    process.stderr.write(JSON.stringify({ event: 'rebuild', trigger }) + '\n');
    const child = spawn(process.execPath, args, { stdio: 'inherit' });
    child.on('exit', (code) => {
      process.stderr.write(JSON.stringify({ event: 'done', exitCode: code }) + '\n');
      running = false;
      if (again) {
        again = false;
        run('queued');
      }
    });
  };
  const schedule = (trigger: string) => {
    clearTimeout(timer);
    timer = setTimeout(() => run(trigger), 120);
  };
  const outAbs = path.resolve(o.out);
  for (const dir of new Set([path.dirname(file), path.dirname(cli)])) {
    watch(dir, { recursive: true }, (_e, name) => {
      if (!name || !/\.[cm]?ts$/.test(String(name))) return;
      const changed = path.join(dir, String(name));
      if (changed !== outAbs) schedule(path.relative(process.cwd(), changed));
    });
  }
  run('start');
  return new Promise(() => {});
}

async function main(argv: string[]): Promise<number> {
  let parsed;
  try {
    parsed = parse(argv);
  } catch (err) {
    return usageError((err as Error).message);
  }
  const { cmd, pos, o } = parsed;
  if (!cmd || o.help || cmd === 'help') {
    process.stdout.write(USAGE + '\n');
    return cmd ? EXIT.ok : EXIT.usage;
  }
  try {
    switch (cmd) {
      case 'list':
        return await cmdList(o);
      case 'describe':
        return await cmdDescribe(pos);
      case 'build':
        return await cmdBuild(pos, o);
      case 'batch':
        return await cmdBatch(pos, o);
      case 'validate':
        return cmdValidate(pos);
      case 'inspect':
        return await cmdInspect(pos, o);
      case 'watch':
        return await cmdWatch(pos, argv, o);
      default:
        return usageError(`未知命令 "${cmd}"`);
    }
  } catch (err) {
    if (err instanceof UsageError) return usageError(err.message);
    // 兜底：文件读写、JSON 解析等意外错误也以机器可读形式报告
    const e = err as NodeJS.ErrnoException;
    const io = typeof e?.code === 'string' && e.code.startsWith('E');
    diag(false, [
      {
        code: io ? 'io_error' : err instanceof SyntaxError ? 'invalid_json' : 'internal_error',
        severity: 'error',
        path: '',
        message: e?.message ?? String(err),
        hint: io ? `检查路径与权限（${e.code}）` : undefined,
      },
    ]);
    return io || err instanceof SyntaxError ? EXIT.usage : EXIT.script;
  }
}

process.exitCode = await main(process.argv.slice(2));
