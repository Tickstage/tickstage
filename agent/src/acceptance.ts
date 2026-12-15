#!/usr/bin/env node
/** 独立的最终验收入口。日常 CLI/MCP 不导入此文件，也不检查任何游戏环境。 */
import { spawnSync } from 'node:child_process';
import { randomUUID } from 'node:crypto';
import { existsSync, lstatSync, mkdirSync, readFileSync, readdirSync, realpathSync } from 'node:fs';
import path from 'node:path';
import { StdioServerTransport } from '@modelcontextprotocol/sdk/server/stdio.js';
import * as be from './backend.ts';
import { main } from './cli.ts';
import { bindCurrentExport, currentExportView, Run } from './engine.ts';
import { createServer } from './mcp.ts';
import { Project } from './project.ts';
import { toolRegistry } from './tools.ts';
import type { ToolDef, ToolEnv, ToolOutput } from './tools.ts';
import { EXIT, ToolError, fileSha256, isDir, isFile, keyOf, rel, sha256, stableStringify } from './util.ts';

const BACKEND = 'minecraft-client';
const SCRIPT = path.join(be.STUDIO_ROOT, 'delivery/live-preview/live.py');
const ROOT = 'out/final-acceptance';
const HEX = /^[a-f0-9]{64}$/;
const project = { type: 'string', minLength: 1, description: '工作区内已 export 的项目目录' };
const fields = {
  project, variant: { type: 'string', pattern: '^[a-z0-9][a-z0-9-]{0,31}$', description: '省略取项目默认变体' },
  offline: { type: 'string', pattern: '^out/.+', description: '项目内 studio-fx-preview 的特效子目录，默认 out/target-preview/<effect>。从已有报告读取采样时刻、机位和亮度' },
};
const schema = (properties: object, ...required: string[]) => ({ type: 'object', additionalProperties: false, required: ['project', ...required], properties });

function invalid(code: string, message: string): never {
  throw new ToolError(code, message, EXIT.INVALID);
}

function failure(status: string, code: string, message: string, extra = {}): ToolOutput {
  return { exitCode: EXIT.RUNTIME, data: { ok: false, status, ...extra, inGameVerified: false, errors: [{ code, message }] } };
}

// 不允许包清单、后端报告或已落盘的任务记录提供工作区外的路径。包括悬空软链。
function local(root: string, name: string): string {
  if (typeof name !== 'string' || name.includes('\\') || name.split('/').some(s => !s || s === '.' || s === '..') || path.isAbsolute(name))
    invalid('unsafe_path', '只允许目录内的规范相对路径');
  let file = root;
  for (const part of name.split('/')) {
    file = path.join(file, part);
    const stat = lstatSync(file, { throwIfNoEntry: false });
    if (stat && !stat.isDirectory() && !(stat.isFile() && stat.nlink === 1)) invalid('unsafe_path', '拒绝链接或特殊文件');
  }
  return file;
}

function json(root: string, name: string, expected?: string): any {
  const file = local(root, name);
  try {
    if (lstatSync(file).size <= 16 * 1024 * 1024) {
      const bytes = readFileSync(file);
      if (!expected || sha256(bytes) === expected) return JSON.parse(bytes.toString('utf8'));
    }
  } catch { /* 统一按无效记录处理 */ }
  invalid('invalid_record', `缺失、损坏或过大的记录 ${name}`);
}

function treeHash(root: string): string {
  const files: [string, string][] = [];
  function walk(dir: string) {
    for (const name of readdirSync(dir).sort()) {
      const file = local(dir, name);
      if (isDir(file)) walk(file);
      else files.push([rel(root, file), fileSha256(file)]);
    }
  }
  walk(root);
  return sha256(JSON.stringify(files));
}

function open(args: any, env: ToolEnv) {
  return Project.open(path.resolve(env.cwd, args.project), env.ws);
}

function current(p: Project, variant: string) {
  const run = new Run(p, p.root);
  const { view, scene } = currentExportView(run, variant);
  const viewPath = local(p.root, `.studio-agent/export-views/${view.slice(0, 16)}.json`);
  if (!isFile(viewPath) || fileSha256(viewPath) !== view) invalid('stale_export', '未找到当前内容的导出视图，请先 export');
  const layered = !!scene['x-layers']?.length;
  if (layered) {
    local(p.root, '.studio-agent/scenes');
    local(p.root, '.studio-agent/tmp');
    // 合成后的层引用相对 scenes。拒绝覆盖操作重新引入的越界引用。
    const check = (v: unknown): void => {
      if (typeof v === 'string' && /[/\\]/.test(v)) {
        const ref = path.resolve(p.stateDir('scenes'), v);
        local(p.root, rel(p.root, ref));
      } else if (v && typeof v === 'object') Object.values(v).forEach(check);
    };
    check(scene['x-layers']);
  }
  return { run, view, viewPath, layered, duration: scene.durationTicks as number };
}

function packageIdentity(p: Project, variant: string) {
  const { run, view, layered, duration } = current(p, variant);
  be.requireBackend('studioFx');
  if (layered) be.requireBackend('studio');
  const dir = local(p.root, 'out/packages');
  const names = isDir(dir) ? readdirSync(dir).filter(n => n.startsWith(variant + '@') && /^[a-z0-9-]+@[a-f0-9]{10}$/.test(n)) : [];
  const checked = new Map<string, string>();
  for (const n of names) {
    const root = local(dir, n);
    const d = json(root, 'delivery.json');
    if (d.exportViewSha256 !== view) continue;
    // inspectPackage 和 studio-fx verify 都会读取清单指定的文件，必须先限定路径。
    for (const f of d.files ?? []) local(root, f.path);
    const manifest = json(root, 'package/manifest.json');
    if (manifest.effects?.length !== 1) invalid('invalid_bundle', '最终验收需要单作品交付包');
    const effect = manifest.effects[0];
    if (!/^[a-z0-9_.-]+$/.test(effect.id) || !d.files.some((f: any) => f.path === `source/${effect.id}.fx.json` && f.sha256 === effect.source?.sha256))
      invalid('invalid_bundle', '正式包与导出源文件不符');
    for (const entry of [manifest.resourcePack, effect.playback, effect.preview]) local(path.join(root, 'package'), entry?.path);
    checked.set(n, treeHash(root));
  }
  const bound = bindCurrentExport(run, variant, view, [...checked.keys()]);
  if (bound.status !== 'verified' || !bound.package) invalid('unverified_package', `${bound.reason}；请先 export 并复核当前变体`);
  const root = local(p.root, bound.package);
  const manifest = json(root, 'package/manifest.json');
  const effect = manifest.effects[0];
  if (effect.durationTicks !== duration || !Number.isInteger(duration) || duration < 1) invalid('invalid_bundle', '交付包时长与当前作品不符');
  return {
    variant, package: bound.package, exportViewSha256: view, intentSha256: sha256(stableStringify(p.manifest.export)),
    inputsSha256: bound.basis.inputsSha256, deliverySha256: checked.get(path.basename(root))!, manifestSha256: fileSha256(path.join(root, 'package/manifest.json')),
    bundleSha256: treeHash(path.join(root, 'package')), effect: effect.id,
  };
}

function offlineInputs(p: Project, offline: string) {
  if (!offline.startsWith('out/')) invalid('unsafe_path', '离线证据必须在项目 out/ 内');
  const dir = local(p.root, offline);
  const report = json(dir, 'report.json');
  const frames = report.render?.frames;
  if (!Array.isArray(frames) || !frames.length) invalid('missing_offline', '需要已有的离线成片关键帧');
  for (const frame of frames) {
    if (typeof frame.file !== 'string' || !frame.file.startsWith('frames/') || !frame.file.endsWith('.png') || !isFile(local(dir, frame.file)))
      invalid('invalid_frame', '离线关键帧路径无效');
  }
  local(dir, 'layers.json');
  return dir;
}

function checkOffline(p: Project, offline: string, identity: any) {
  const dir = offlineInputs(p, offline);
  const bundle = local(p.root, identity.package + '/package');
  const result = spawnSync('python3', ['-B', SCRIPT, 'check', '--bundle', bundle, '--offline', dir], {
    cwd: be.STUDIO_ROOT, encoding: 'utf8', timeout: 60000, maxBuffer: 16 * 1024 * 1024,
  });
  let data;
  try { data = JSON.parse(result.stdout); } catch { /* 报告后端不可用 */ }
  if (!data || data.error === 'ModuleNotFoundError') return undefined;
  if (result.status !== 0 || data.operation !== 'check' || data.gameStarted !== false || data.ok !== true ||
      data.bundle?.manifestSha256 !== identity.manifestSha256 || data.profile?.effect !== identity.effect)
    invalid('offline_mismatch', String(data.error ?? '离线画面与正式包不匹配'));
  return data.profile;
}

const pluginPath = () => process.env.TICKSTAGE_FX_PLUGIN || process.env.STUDIO_FX_PLAYER_JAR;

function prepare(args: any, env: ToolEnv, enabled: boolean, start: boolean): ToolOutput {
  const p = open(args, env);
  const variant = p.pick('variant', args.variant)[0];
  const identity = packageIdentity(p, variant);
  const offline = args.offline ?? `out/target-preview/${identity.effect}`;
  const base = { backend: BACKEND, identity, offline, inGameVerified: false };
  if (!enabled) return { exitCode: 0, data: { ...base, ok: true, status: 'disabled', hint: '仅最终验收时由宿主显式开启 --allow-final-acceptance' } };
  const player = pluginPath(), runtime = process.env.TICKSTAGE_PAPER_RUNTIME;
  const cache = process.env.TICKSTAGE_CLIENT_CACHE || process.env.MCT_CACHE_DIR;
  if (!isFile(SCRIPT) || !player || !isFile(player) || !runtime || !cache)
    return failure('unavailable', 'missing_backend', '需要验收后端、正式播放器 JAR、TICKSTAGE_PAPER_RUNTIME 和 TICKSTAGE_CLIENT_CACHE，不会安装或回退', base);
  const profile = checkOffline(p, offline, identity);
  if (!profile) return failure('unavailable', 'missing_python', '离线核验不可用，请检查 python3 和 Pillow', base);
  const plan = { ...base, profile, playerSha256: fileSha256(player), backendSha256: fileSha256(SCRIPT),
    runtimeKey: sha256(JSON.stringify([path.resolve(runtime), path.resolve(cache)])) };
  const planKey = keyOf(plan);
  if (!start) return { exitCode: 0, data: { ok: true, status: 'planned', ...plan, planKey, startArgs: { project: args.project, variant, offline, planKey } } };
  if (args.planKey !== planKey) invalid('stale_plan', '包、播放器、后端或选项与计划不符，请重新 final_plan');

  if (!isDir(runtime) || !isDir(cache)) return failure('unavailable', 'missing_runtime', '缺少本地 Paper 运行时或客户端缓存', base);
  const runId = randomUUID();
  const dir = local(p.root, ROOT);
  mkdirSync(dir, { recursive: true });
  const job = { runId, planKey, plan, started: Date.now() };
  const r = spawnSync('python3', ['-IB', path.join(import.meta.dirname, 'acceptance-run.py')], {
    cwd: dir, encoding: 'utf8', timeout: 15000, input: JSON.stringify(job),
    env: { ...process.env, STUDIO_ROOT: be.STUDIO_ROOT, TICKSTAGE_PAPER_RUNTIME: realpathSync(runtime),
      TICKSTAGE_CLIENT_CACHE: realpathSync(cache), TICKSTAGE_FX_PLUGIN: realpathSync(player) },
  });
  if (r.status !== 0) return failure('unavailable', 'launch_failed', '无法启动本机 Python 验收进程');
  const result = JSON.parse(r.stdout);
  if (result.busy) return failure('busy', 'acceptance_busy', '已有最终验收正在运行，不重复启动');
  return { exitCode: 0, data: { ok: true, status: 'preparing', runId, planKey, ...plan, next: { tool: 'final_status', args: { project: args.project, runId } } } };
}

// 查询只读。按原计划重算内容和文件身份，不运行 TS、重新出片、生成分层草稿或启动游戏。
function checkBinding(p: Project, plan: any) {
  const id = plan.identity;
  const variant = p.pick('variant', id.variant)[0];
  if (!/^[a-z0-9-]+@[a-f0-9]{10}$/.test(path.basename(id.package)) ||
      !id.package.startsWith(`out/packages/${variant}@`) || id.package.split('/').length !== 3)
    invalid('invalid_record', '验收包引用无效');
  const { run, view, viewPath, layered } = current(p, variant);
  const pkg = local(p.root, id.package);
  if (view !== id.exportViewSha256 || sha256(stableStringify(p.manifest.export)) !== id.intentSha256 ||
      !isDir(pkg) || treeHash(pkg) !== id.deliverySha256) invalid('stale_capture', '作品、导出设置或交付包已变化');
  if (layered) {
    be.requireBackend('studio');
    const r = be.studio(['validate', run.rel(viewPath)], { cwd: p.root });
    if (!r.ok || !id.inputsSha256 || r.json?.inputsSha256 !== id.inputsSha256) invalid('stale_capture', '分层依赖已变化或无法复核');
  }
  const offline = offlineInputs(p, plan.offline);
  const profile = plan.profile;
  if (!isFile(path.join(offline, 'layers.json')) || fileSha256(path.join(offline, 'report.json')) !== profile.offlineReportSha256 ||
      fileSha256(path.join(offline, 'layers.json')) !== profile.layersSha256 ||
      profile.frames.some((f: any) => fileSha256(local(offline, f.path)) !== f.sha256))
    invalid('stale_capture', '离线机位、报告或原始帧已变更');
  const player = pluginPath();
  if (player && (!isFile(player) || fileSha256(player) !== plan.playerSha256)) invalid('stale_capture', '验收播放器已变化或缺失');
  return player ? 'matched' : 'recorded-only';
}

function readFrames(p: Project, dir: string, doc: any, opts: any, images?: Buffer[]) {
  if (!Array.isArray(doc.frames) || doc.frames.length > opts.frames.length) invalid('invalid_frames', '后端帧列表不符');
  const paths = new Set<string>();
  return doc.frames.map((f: any, i: number) => {
    const file = local(dir, f.path);
    if (f.tick !== opts.frames[i].tick || f.sample?.runId !== doc.runId || paths.has(file) || !file.endsWith('.png') || !isFile(file) ||
        !HEX.test(f.sha256) || lstatSync(file).size > 64 * 1024 * 1024) invalid('invalid_frame', '无效的采样时刻、文件名或 PNG');
    const buf = readFileSync(file);
    if (buf.length < 33 || buf.toString('hex', 0, 8) !== '89504e470d0a1a0a' || buf.toString('ascii', 12, 16) !== 'IHDR' ||
        buf.readUInt32BE(16) !== f.width || buf.readUInt32BE(20) !== f.height || `${f.width}x${f.height}` !== opts.size.join('x') ||
        sha256(buf) !== f.sha256) invalid('invalid_frame', '已记录的 PNG 尺寸或内容不符');
    paths.add(file);
    if (images && i < 4 && buf.length <= 4 * 1024 * 1024) images.push(buf);
    return { tick: f.tick, path: rel(p.root, file), width: f.width, height: f.height, sha256: f.sha256 };
  });
}

function readPairs(p: Project, capture: string, doc: any, done: any, images?: Buffer[]) {
  const dir = local(capture, 'review');
  const review = json(dir, 'review.json', done.reviewSha256);
  if (!done.reviewSha256 || review.runId !== doc.runId || review.captureReportSha256 !== done.reportSha256 ||
      review.pairs?.length !== doc.frames.length) invalid('invalid_review', '对照图索引与实机报告不符');
  const pairs = review.pairs.map((pair: any, i: number) => {
    const file = local(dir, pair.path);
    if (!file.endsWith('.png') || pair.tick !== doc.frames[i].tick || pair.gameSha256 !== doc.frames[i].sha256 ||
        pair.offlineSha256 !== doc.profile.frames[i].sha256 || lstatSync(file).size > 128 * 1024 * 1024)
      invalid('invalid_review', '对照图与实机或离线帧不符');
    const bytes = readFileSync(file);
    if (bytes.toString('hex', 0, 8) !== '89504e470d0a1a0a' || sha256(bytes) !== pair.sha256) invalid('invalid_review', '对照图已被更改');
    if (images && i < 4 && bytes.length <= 4 * 1024 * 1024) images.push(bytes);
    return { tick: pair.tick, path: rel(p.root, file), sha256: pair.sha256 };
  });
  return { left: 'offline', right: BACKEND, pairs };
}

function status(args: any, env: ToolEnv): ToolOutput {
  const p = open(args, env);
  const dir = local(p.root, `${ROOT}/${args.runId}`);
  const { runId, plan, planKey, started, pid } = json(dir, 'job.json');
  if (runId !== args.runId || plan.backend !== BACKEND || keyOf(plan) !== planKey || !Number.isSafeInteger(pid) || pid < 1)
    invalid('invalid_record', '验收记录身份不一致');
  const base = { ...plan, runId, planKey, inGameVerified: false, visualReview: 'pending' };
  const hasExit = existsSync(local(dir, 'exit.json'));
  const done = hasExit ? json(dir, 'exit.json') : undefined;
  if (hasExit && !done) invalid('invalid_record', '完成记录无效');
  const capture = local(dir, 'capture');
  const file = done ? 'report.json' : 'status.json';
  if (done && (done.runId !== runId || done.planKey !== planKey)) invalid('invalid_record', '验收进程的完成记录不符');
  if (done?.error || (done && !done.reportSha256)) return failure('failed', 'capture_failed', done.error ?? '验收进程未生成报告', base);
  if (!done) {
    let alive = true;
    try { process.kill(pid, 0); } catch { alive = false; }
    if (!alive || Date.now() - started > 32 * 60_000 + plan.profile.frames.at(-1).tick * 100) {
      if (existsSync(local(dir, 'exit.json'))) return status(args, env);
      return failure('failed', 'worker_lost', '验收进程已中断或超时', base);
    }
  }
  const playerCheck = checkBinding(p, plan);
  const pathToDoc = local(capture, file);
  if (!done && !existsSync(pathToDoc)) return { exitCode: 0, data: { ...base, ok: true, status: 'preparing', frames: [], playerCheck } };
  const doc = json(capture, file, done?.reportSha256);
  if (doc.schemaVersion !== 1 || doc.backend !== BACKEND || !doc.runId || typeof doc.runId !== 'string' ||
      !['preparing', 'starting', 'capturing', 'complete', 'failed'].includes(doc.state)) invalid('invalid_report', '无法识别验收报告');
  if (doc.state === 'failed' || (done && (!done.ok || done.exitCode !== 0 || doc.state !== 'complete' || doc.ok !== true)))
    return failure('failed', 'capture_failed', String(doc.error ?? '验收进程未成功完成').slice(0, 500), { ...base, backendExit: done?.exitCode });
  if ((done || doc.frames?.length || doc.profile) && (doc.bundle?.manifestSha256 !== plan.identity.manifestSha256 ||
      doc.runtime?.pluginSha256 !== plan.playerSha256 || stableStringify(doc.profile) !== stableStringify(plan.profile)))
    invalid('invalid_report', '报告与本次包、播放器或离线取景不符');
  if (done && doc.cleanup?.stopped !== true) invalid('invalid_report', '隔离测试进程未确认退出');
  const imageBytes = args.images ? [] as Buffer[] : undefined;
  const frames = readFrames(p, capture, doc, plan.profile, done ? undefined : imageBytes);
  if (done && frames.length !== plan.profile.frames.length) invalid('missing_frames', '已结束但首轮帧不全');
  const review = done ? readPairs(p, capture, doc, done, imageBytes) : undefined;
  const state = done ? 'complete' : doc.state === 'complete' ? 'capturing' : doc.state;
  return {
    exitCode: 0, imageBytes,
    data: { ...base, ok: true, status: state, playerCheck, captureId: doc.runId, frames, review,
      report: done ? rel(p.root, pathToDoc) : undefined, reportSha256: done?.reportSha256 },
  };
}

function acceptanceTools(enabled: boolean): ToolDef[] {
  const tools: ToolDef[] = [
    {
      name: 'final_plan', title: '核对最终验收计划', writes: 'none',
      description: '独立复核当前变体对应的唯一正式交付包，生成采样计划。不会启动游戏、安装或部署。仅获授权时才返回 startArgs。',
      inputSchema: schema(fields), handler: (a, env) => prepare(a, env, enabled, false),
    },
    {
      name: 'final_status', title: '查询本次最终验收', writes: 'none',
      description: '只读指定 runId 的进度和实机帧。images 可附前四张 PNG，完成后附左离线、右实机对照图。complete 表示已采集，视觉验收仍待判断。',
      inputSchema: schema({ project, runId: { type: 'string', pattern: '^[a-f0-9]{8}-[a-f0-9]{4}-4[a-f0-9]{3}-[89ab][a-f0-9]{3}-[a-f0-9]{12}$' }, images: { type: 'boolean' } }, 'runId'),
      handler: status,
    },
  ];
  if (enabled) tools.push({
    name: 'final_start', title: '启动一次本地隔离的最终验收', writes: 'outputs', idempotent: false,
    description: '仅在用户明确授权最终验收时传入 final_plan 的 startArgs。会启动本地隔离的 Paper 与 Minecraft 客户端，异步返回 runId。无自动重试或离线回退。',
    inputSchema: schema({ ...fields, planKey: { type: 'string', pattern: HEX.source } }, 'planKey'),
    handler: (a, env) => prepare(a, env, true, true),
  });
  return tools;
}

const hint = '独立最终验收。先 final_plan。仅宿主显式传 --allow-final-acceptance 时提供 final_start。final_status 只读。';
const argv = process.argv.slice(2);
const enabled = argv[0] === '--allow-final-acceptance';
if (enabled) argv.shift();
const table = toolRegistry(acceptanceTools(enabled));
if (argv[0] === 'mcp') {
  await createServer(argv.slice(1), table, 'tickstage-final-acceptance', hint).connect(new StdioServerTransport());
} else {
  process.exitCode = main(argv, table, hint);
}
