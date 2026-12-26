import { readFileSync } from 'node:fs';
import path from 'node:path';
import Ajv from 'ajv';
import * as be from './backend.ts';
import { summarize } from './diagnose.ts';
import { deliveryBudget, deliveryCaps, preflight } from './export-budget.ts';
import type { Diagnostic } from './diagnose.ts';
import * as eng from './engine.ts';
import { BALANCE_TOOL } from './project-balance.ts';
import { COMPILE_TOOL } from './project-compile.ts';
import { AUTHOR_TOOLS } from './author-project.ts';
import { CombatUnavailable } from './combat-backend.ts';
import { CONTENT_TEST } from './content-test.ts';
import { CONTENT_TOOLS } from './content-tools.ts';
import { COMBAT_TOOLS } from './combat-tools.ts';
import { diffImages, readPng, writePng } from './png.ts';
import { EXPORT_TARGET, MANIFEST, Project } from './project.ts';
import type { Workspace } from './project.ts';
import { EXIT, ToolError, guardOutputs, ensureDir, isFile, isInside, realish, rel, stableStringify, tryReadJson, writeJson } from './util.ts';

export interface ToolEnv { mcp?:boolean; ws: Workspace; cwd: string; traceFile?: string }

export interface ToolOutput {
  data: Record<string, any>;
  exitCode: number;
  images?: string[];
  imageBytes?: Buffer[];
}

export interface ToolDef {
  name: string;
  title: string;
  description: string;
  inputSchema: Record<string, any>;
  writes: 'none' | 'project' | 'outputs';
  idempotent?: boolean;
  handler: (args: any, env: ToolEnv) => ToolOutput;
}

const projectArg = { type: 'string', description: '项目目录（相对当前工作目录或绝对路径，必须在工作区内）' };
const nameList = (what: string) => ({ oneOf: [{ type: 'string' }, { type: 'array', items: { type: 'string' } }], description: `${what}名，或数组；"*" 表示全部；省略用 defaults` });
const timeSpec = { oneOf: [{ type: 'number' }, { type: 'string' }], description: 'tick 数、"2.5s"、"50%" 或 "end"' };

function exitFor(status: string | undefined, ok: boolean): number {
  if (ok) return EXIT.OK;
  if (status === 'unavailable') return EXIT.RUNTIME;
  return EXIT.INVALID;
}

function open(args: { project: string; fx?: string }, env: ToolEnv): { p: Project; run: eng.Run } {
  if (typeof args.project !== 'string' || !args.project) throw new ToolError('usage', '需要 project');
  const dir = path.resolve(env.cwd, args.project);
  const p = Project.open(dir, env.ws, args.fx);
  return { p, run: new eng.Run(p, args.project) };
}

function tag(ds: Diagnostic[], target: string): Diagnostic[] {
  return ds.map((d) => ({ target, ...d }));
}

function dedupe(ds: Diagnostic[]): Diagnostic[] {
  const seen = new Set<string>();
  const renames = new Map<string, Diagnostic>();
  for (const d of ds) {
    const ops = (d.fix?.args as any)?.ops;
    if ((d.code === 'unknown_field' || d.code === 'unrendered_field') && ops?.length === 2) renames.set(`${(d.fix!.args as any).file}#${ops[1].pointer}`, d);
  }
  for (const d of ds) {
    const ops = (d.fix?.args as any)?.ops;
    if (d.code !== 'missing_field' || ops?.length !== 1) continue;
    const r = renames.get(`${(d.fix!.args as any).file}#${ops[0].pointer}`);
    if (r) {
      delete d.fix;
      d.suggestion = `很可能是同一元素里的 "${r.scene?.pointer.split('/').at(-1)}" 拼错导致：用那条诊断的 fix 改名即可`;
      d.causedBy = r.scene?.pointer;
    }
  }
  return ds.filter((d) => {
    const k = stableStringify({ c: d.code, m: d.message, s: d.source, p: d.scene });
    if (seen.has(k)) return false;
    seen.add(k);
    return true;
  });
}

function stagesSummary(run: eng.Run) {
  const by: Record<string, { hit: number; miss: number; always: number }> = {};
  for (const s of run.stages) {
    by[s.stage] ??= { hit: 0, miss: 0, always: 0 };
    by[s.stage][s.cache]++;
  }
  return { events: run.stages.map((s) => ({ ...s, key: s.key.slice(0, 12) })), byStage: by };
}


interface Target { variant: string; shot: string; c: eng.ContentResult; s?: eng.SceneResult; v?: eng.ValidateResult }

function prepare(run: eng.Run, variants: string[], shots: string[]): { targets: Target[]; diagnostics: Diagnostic[] } {
  const targets: Target[] = [];
  const diags: Diagnostic[] = [];
  for (const variant of variants) {
    const c = eng.content(run, variant);
    diags.push(...tag(c.diagnostics, variant));
    for (const shot of shots) {
      const t: Target = { variant, shot, c };
      if (c.ok) {
        t.s = eng.composeScene(run, c, shot);
        diags.push(...tag(t.s.diagnostics, `${variant}.${shot}`));
        if (t.s.ok) {
          t.v = eng.validate(run, t.s);
          diags.push(...tag(t.v.diagnostics, `${variant}.${shot}`));
        }
      }
      targets.push(t);
    }
  }
  return { targets, diagnostics: diags };
}

function validateTool(args: { project: string; variants?: string | string[]; shots?: string | string[]; insights?: boolean }, env: ToolEnv): ToolOutput {
  const { p, run } = open(args, env);
  const variants = p.pick('variant', args.variants);
  const shots = p.pick('shot', args.shots);
  const { targets, diagnostics } = prepare(run, variants, shots);
  const results = [];
  for (const t of targets) {
    const ok = !!t.v?.ok;
    const r: Record<string, unknown> = { target: `${t.variant}.${t.shot}`, variant: t.variant, ok, sceneId: t.s?.scene?.id, sceneFile: t.s?.sceneFile ? run.rel(t.s.sceneFile) : undefined, sceneSha256: t.s?.sceneSha?.slice(0, 16), inputsSha256: t.v?.inputsSha256?.slice(0, 16), summary: t.v?.summary };
    if (ok && args.insights !== false && t.shot === shots[0]) {
      const st = eng.stats(run, t.c, t.s!, t.v?.inputsSha256);
      r.simulation = { peak: st.peak, samples: st.samples, stateHash: st.stateHash };
      diagnostics.push(...tag(st.diagnostics, t.variant));
    }
    results.push(r);
  }
  const budget = deliveryBudget(p.manifest.export?.target ?? EXPORT_TARGET, deliveryCaps());
  const contents = [...new Map(targets.filter((t) => t.c.ok && t.c.scene).map((t) => [t.variant, t.c])).values()];
  const exportPreflight = contents.map((c) => {
    const pf = preflight({ variant: c.variant, scene: c.scene!, budget, configured: !!p.manifest.export, accept: p.manifest.export?.accept, map: c.map, where: (f, ptr) => p.where(f, ptr) });
    const exceeded = pf.checks.filter((x) => x.status === 'exceeded');
    if (pf.verdict === 'blocked') {
      diagnostics.push({ target: c.variant, code: 'export_budget_exceeded', severity: 'warning', stage: 'export-preflight', message: `变体 ${c.variant} 超出 ${budget.target} 交付预算：${exceeded.map((x) => `${x.key} ${x.used}/${x.max}`).join('，')}`, suggestion: '预览仍可渲染；直接 export 会失败。按 exportPreflight[].suggestions 调整，或另建导出用变体', exceeded: exceeded.map((x) => ({ key: x.key, used: x.used, max: x.max, over: x.over, source: x.source })) });
    }
    return { ...pf, previewValid: targets.filter((t) => t.variant === c.variant).every((t) => t.v?.ok) };
  });
  const preflightNext = exportPreflight.filter((x) => x.verdict === 'blocked').map((x) => `export 预检：变体 ${x.variant} 超出交付预算，直接 export 会失败（见 exportPreflight）`);
  const ds = dedupe(diagnostics);
  const ok = targets.every((t) => t.v?.ok);
  const fixes = ds.filter((d) => d.fix).map((d) => d.fix);
  return {
    exitCode: ok ? EXIT.OK : EXIT.INVALID,
    data: {
      ok, status: ok ? 'valid' : 'invalid', project: { id: p.manifest.id, fx: p.manifest.fxId, title: p.manifest.title, kind: p.manifest.source.kind },
      targets: results, counts: summarize(ds), diagnostics: ds, stages: stagesSummary(run), exportPreflight,
      next: [...(ok ? [`render {"project":"${args.project}"}`] : fixes.length ? ['按 diagnostics[].fix 编辑源文件，然后再 validate'] : ['按 diagnostics[].source 打开文件修改，然后再 validate']), ...preflightNext],
    },
  };
}


function renderTool(args: { project: string; variants?: string | string[]; shots?: string | string[]; outputs?: string | string[]; mode?: 'full' | 'frames' | 'range'; ticks?: (string | number)[]; from?: string | number; to?: string | number; dryRun?: boolean }, env: ToolEnv): ToolOutput {
  const { p, run } = open(args, env);
  const mode = args.mode ?? 'full';
  const variants = p.pick('variant', args.variants);
  const shots = p.pick('shot', args.shots);
  const outputs = p.pick('output', args.outputs);
  if (mode === 'frames' && !args.ticks?.length) throw new ToolError('usage', 'mode=frames 需要 ticks（例如 [0, "50%", "end"]）');
  if (mode === 'range' && (args.from === undefined || args.to === undefined)) throw new ToolError('usage', 'mode=range 需要 from 与 to');
  const { targets, diagnostics } = prepare(run, variants, shots);
  const items: Record<string, unknown>[] = [];
  let failed = 0;
  for (const t of targets) {
    if (!t.v?.ok) {
      failed++;
      items.push({ target: `${t.variant}.${t.shot}`, status: 'invalid' });
      continue;
    }
    const dur = Number(t.s!.scene!.durationTicks);
    for (const output of outputs) {
      const label = `${t.variant}.${t.shot}.${output}`;
      if (args.dryRun) {
        const rk = eng.renderKey(t.s!.sceneSha!, t.v.inputsSha256, eng.settings(p.manifest.outputs[output]));
        const vid = `${label}@${rk.slice(0, 10)}`;
        items.push({ target: label, versionId: vid, wouldRender: !isFile(p.outDir('versions', vid, 'version.json')) });
        continue;
      }
      if (mode === 'full') {
        const r = eng.renderFull(run, t.c, t.s!, t.v, output);
        diagnostics.push(...tag(r.diagnostics, label));
        if (!r.record) {
          failed++;
          items.push({ target: label, status: 'failed' });
          continue;
        }
        const rec = r.record;
        items.push({ target: label, versionId: rec.versionId, status: rec.status, cache: r.cache, dir: rec.workDir, artifacts: rec.artifacts, stats: pickStats(rec.stats) });
      } else if (mode === 'frames') {
        const ticks = args.ticks!.map((x) => eng.resolveTick(x, dur));
        const f = eng.frames(run, t.s!, t.v, output, ticks);
        diagnostics.push(...tag(f.diagnostics, label));
        if (!f.ok) failed++;
        items.push({ target: label, status: f.ok ? 'preview' : 'failed', mode, dir: f.dir, frames: f.frames });
      } else {
        const from = eng.resolveTick(args.from!, dur);
        const to = eng.resolveTick(args.to!, dur);
        const c = eng.clip(run, t.s!, t.v, output, from, to);
        diagnostics.push(...tag(c.diagnostics, label));
        if (!c.ok) failed++;
        items.push({ target: label, status: c.ok ? 'preview' : 'failed', mode, clip: c.file, cache: c.cache, range: { from, to, frames: c.ticks?.length }, framesDir: c.frames?.dir, encoder: 'studio png 帧 + ffmpeg libx264（后端没有区间视频命令）' });
      }
    }
  }
  const ds = dedupe(diagnostics);
  const ok = failed === 0;
  return {
    exitCode: ok ? EXIT.OK : EXIT.INVALID,
    images: ok && mode === 'frames' && !args.dryRun ? items.flatMap((i: any) => (i.frames ?? []).map((f: any) => f.file)).slice(0, 6) : undefined,
    data: {
      ok, status: ok ? (args.dryRun ? 'planned' : 'preview') : 'invalid', mode, dryRun: !!args.dryRun,
      items, counts: summarize(ds), diagnostics: ds, stages: stagesSummary(run),
      note: '状态 preview = 离线 GPU 预览，未在游戏内验证',
      next: ok ? [] : ['先修 diagnostics 再 render'],
    },
  };
}

function pickStats(s: any): Record<string, unknown> | undefined {
  if (!s) return undefined;
  return { frames: s.frames, durationSeconds: s.durationSeconds, peakParticles: s.peakParticles, peakParticlesTick: s.peakParticlesTick, meanParticles: s.meanParticles, blankFrames: s.blankFrames, coverTick: s.cover?.tick, effectPixelRatio: s.cover?.effectPixelRatio, frameDigest: s.frameDigest };
}


function pick(o: any, keys: string[]): Record<string, unknown> {
  const r: Record<string, unknown> = {};
  for (const k of keys) if (o?.[k] !== undefined) r[k] = o[k];
  return r;
}

function sceneFor(run: eng.Run, rec: eng.VersionRecord): { s: eng.SceneResult; v: eng.ValidateResult } {
  const p = run.project;
  const file = p.stateDir('scenes', `${rec.keys.scene.slice(0, 16)}.json`);
  if (!isFile(file)) throw new ToolError('missing_scene', `版本 ${rec.versionId} 的合成场景缺失（.studio-agent 被清理过？）`, EXIT.RUNTIME);
  const scene = JSON.parse(readFileSync(file, 'utf8'));
  const s: eng.SceneResult = { ok: true, variant: rec.variant, shot: rec.shot, label: `${rec.variant}.${rec.shot}`, sceneSha: rec.keys.scene, sceneFile: file, scene, diagnostics: [], hasLayers: Array.isArray(scene['x-layers']) && scene['x-layers'].length > 0 };
  if (s.hasLayers && rec.keys.inputs) {
    const now = eng.validate(run, s);
    if (now.inputsSha256 !== rec.keys.inputs) {
      throw new ToolError('stale_dependencies', `版本 ${rec.versionId} 渲染后，它的 x-layers 引用的文件已被修改：无法按该版本补渲关键帧/比较帧（只能读它已有的视频、封面、条带）`, EXIT.USAGE, { recorded: rec.keys.inputs.slice(0, 16), current: now.inputsSha256?.slice(0, 16) });
    }
  }
  return { s, v: { ok: true, key: '', inputsSha256: rec.keys.inputs, diagnostics: [] } };
}

function reportTool(args: { project: string; version: string; keyframes?: boolean; images?: boolean }, env: ToolEnv): ToolOutput {
  const { p, run } = open(args, env);
  const rec = eng.findVersion(p, args.version);
  const report = tryReadJson<any>(path.join(p.root, rec.report));
  if (!report) throw new ToolError('missing_report', `${rec.report} 不存在或损坏`, EXIT.RUNTIME);
  const strip = report.stats?.filmstrip ?? {};
  let keyframes: any[] = (strip.ticks ?? []).map((t: number, i: number) => ({ tick: t, particles: strip.particles?.[i] }));
  if (args.keyframes) {
    const { s, v } = sceneFor(run, rec);
    const f = eng.frames(run, s, v, rec.output, keyframes.map((k) => k.tick));
    if (f.ok) keyframes = f.frames.map((x) => ({ tick: x.tick, particles: x.particles, file: x.file, cache: x.cache }));
  }
  const binding = eng.bindPackage(run, rec);
  const bound = binding.status === 'verified';
  const images = args.images ? [rec.artifacts.cover, rec.artifacts.filmstrip, ...(args.keyframes ? keyframes.map((k) => k.file).filter(Boolean) : [])].filter(Boolean) : undefined;
  return {
    exitCode: EXIT.OK,
    images,
    data: {
      ok: true, versionId: rec.versionId, status: report.status, variant: rec.variant, shot: rec.shot, output: rec.output,
      paths: { dir: rec.workDir, ...rec.artifacts, report: rec.report, version: rel(p.root, p.outDir('versions', rec.versionId, 'version.json')) },
      video: { frames: report.stats?.video?.frames, fps: report.fps, size: `${report.width}x${report.height}`, codec: report.stats?.video?.codec, durationSeconds: report.stats?.durationSeconds },
      stats: pickStats(report.stats),
      keyframes,
      cover: report.stats?.cover,
      warnings: rec.warnings,
      levels: { validated: true, preview: report.status === 'preview', exported: bound, packageVerified: bound, inGameVerified: false },
      package: bound ? binding.package : undefined,
      packageBinding: binding,
      render: report.render,
      keys: { content: rec.keys.content.slice(0, 12), scene: rec.keys.scene.slice(0, 12), inputs: rec.keys.inputs.slice(0, 12), render: rec.keys.render.slice(0, 12) },
      stages: stagesSummary(run),
    },
  };
}


function diffJson(a: any, b: any, ptr = '', out: { pointer: string; a: unknown; b: unknown }[] = [], limit = 60): typeof out {
  if (out.length >= limit) return out;
  if (stableStringify(a) === stableStringify(b)) return out;
  if (a && b && typeof a === 'object' && typeof b === 'object' && Array.isArray(a) === Array.isArray(b)) {
    const keys = new Set([...Object.keys(a), ...Object.keys(b)]);
    for (const k of keys) diffJson(a[k], b[k], `${ptr}/${k}`, out, limit);
    return out;
  }
  const short = (x: unknown) => { const s = JSON.stringify(x); return s && s.length > 120 ? s.slice(0, 117) + '…' : x; };
  out.push({ pointer: ptr || '/', a: short(a), b: short(b) });
  return out;
}

function flatNum(o: any, pre = '', out: Record<string, number> = {}): Record<string, number> {
  for (const [k, v] of Object.entries(o ?? {})) {
    if (/sha256|digest/i.test(k)) continue;
    if (typeof v === 'number') out[pre + k] = v;
    else if (v && typeof v === 'object' && !Array.isArray(v)) flatNum(v, `${pre}${k}.`, out);
  }
  return out;
}

function compareTool(args: { project: string; a: string; b: string; ticks?: (string | number)[]; images?: boolean }, env: ToolEnv): ToolOutput {
  const { p, run } = open(args, env);
  const A = eng.findVersion(p, args.a);
  const B = eng.findVersion(p, args.b);
  const sa = sceneFor(run, A);
  const sb = sceneFor(run, B);
  const dur = Math.min(Number(sa.s.scene!.durationTicks), Number(sb.s.scene!.durationTicks));
  const ticks = (args.ticks?.length ? args.ticks : ['25%', '50%', '75%']).map((x) => eng.resolveTick(x, dur));
  const fa = eng.frames(run, sa.s, sa.v, A.output, ticks);
  const fb = eng.frames(run, sb.s, sb.v, B.output, ticks);
  if (!fa.ok || !fb.ok) {
    return { exitCode: EXIT.RUNTIME, data: { ok: false, status: 'failed', diagnostics: [...fa.diagnostics, ...fb.diagnostics] } };
  }
  const outDir = p.outDir('compare', `${A.versionId}__${B.versionId}`);
  ensureDir(outDir);
  const pixel = [];
  const imgs: string[] = [];
  for (let i = 0; i < ticks.length; i++) {
    const ia = readPng(path.join(p.root, fa.frames[i].file));
    let ib = readPng(path.join(p.root, fb.frames[i].file));
    let scaled = false;
    if (ia.width !== ib.width || ia.height !== ib.height) {
      const tmp = path.join(outDir, `scaled_b_${i}.png`);
      be.requireBackend('ffmpeg');
      const r = be.ffmpeg(['-i', path.join(p.root, fb.frames[i].file), '-vf', `scale=${ia.width}:${ia.height}:flags=bilinear`, tmp]);
      if (!r.ok) throw new ToolError('encode_failed', `缩放失败：${r.stderr.slice(-300)}`, EXIT.RUNTIME);
      ib = readPng(tmp);
      rmSync(tmp, { force: true });
      scaled = true;
    }
    const d = diffImages(ia, ib);
    const tname = String(ticks[i]).replace('.', '_');
    const heat = path.join(outDir, `diff_t${tname}.png`);
    const side = path.join(outDir, `side_t${tname}.png`);
    writePng(heat, d.heat);
    writePng(side, d.side);
    imgs.push(rel(p.root, side), rel(p.root, heat));
    pixel.push({ tick: ticks[i], ...d.stats, scaledB: scaled || undefined, particles: { a: fa.frames[i].particles, b: fb.frames[i].particles }, a: fa.frames[i].file, b: fb.frames[i].file, sideBySide: rel(p.root, side), heatmap: rel(p.root, heat) });
  }
  const statsA = flatNum(A.stats);
  const statsB = flatNum(B.stats);
  const statDiff: Record<string, { a?: number; b?: number; delta?: number }> = {};
  for (const k of new Set([...Object.keys(statsA), ...Object.keys(statsB)])) {
    if (statsA[k] !== statsB[k]) statDiff[k] = { a: statsA[k], b: statsB[k], delta: statsA[k] !== undefined && statsB[k] !== undefined ? Math.round((statsB[k] - statsA[k]) * 1e4) / 1e4 : undefined };
  }
  const sceneDiff = diffJson(sa.s.scene, sb.s.scene);
  const identicalVideo = !!A.stats?.frameDigest && A.stats?.frameDigest === B.stats?.frameDigest;
  const result = {
    ok: true,
    a: { versionId: A.versionId, variant: A.variant, shot: A.shot, output: A.output, cover: A.artifacts.cover, preview: A.artifacts.preview },
    b: { versionId: B.versionId, variant: B.variant, shot: B.shot, output: B.output, cover: B.artifacts.cover, preview: B.artifacts.preview },
    sameContent: A.keys.content === B.keys.content,
    sameScene: A.keys.scene === B.keys.scene,
    identicalVideoFrames: identicalVideo,
    settingsDiff: diffJson(A.settings, B.settings),
    sceneDiff: { count: sceneDiff.length, truncated: sceneDiff.length >= 60, changes: sceneDiff },
    statsDiff: statDiff,
    pixel,
    dir: rel(p.root, outDir),
    stages: stagesSummary(run),
  };
  writeJson(path.join(outDir, 'compare.json'), result);
  return { exitCode: EXIT.OK, data: result, images: args.images ? imgs : undefined };
}

function exportTool(args: { project: string; variant?: string; version?: string }, env: ToolEnv): ToolOutput {
  const { p, run } = open(args, env);
  let variant = args.variant;
  let fromVersion: string | undefined;
  if (args.version) {
    const rec = eng.findVersion(p, args.version);
    variant = rec.variant;
    fromVersion = rec.versionId;
  }
  variant = p.pick('variant', variant)[0];
  const c = eng.content(run, variant);
  const diags = [...c.diagnostics];
  if (!c.ok) return { exitCode: EXIT.INVALID, data: { ok: false, status: 'invalid', variant, diagnostics: diags, stages: stagesSummary(run) } };
  if (fromVersion) {
    const rec = eng.findVersion(p, fromVersion);
    if (rec.keys.content !== c.key) {
      diags.push({ code: 'stale_version', severity: 'warning', stage: 'export', message: `所选版本 ${fromVersion} 之后内容已修改：导出用的是当前内容，不是该版本渲染时的内容`, suggestion: '重新 render 后用新的 versionId 导出，保证交付与预览一致' });
    }
  }
  const r = eng.exportPackage(run, c);
  const all = dedupe([...diags, ...r.diagnostics]);
  return {
    exitCode: exitFor(r.status, r.ok),
    data: {
      ok: r.ok, status: r.status, variant, fromVersion, package: r.packageDir, cache: r.cache,
      delivery: r.delivery ? pick(r.delivery, ['status', 'levels', 'note', 'target', 'namespace', 'resourcePack', 'accepted', 'notExported', 'verify', 'layerSupport']) : undefined,
      contents: r.contents,
      blocked: r.blocked,
      acceptTemplate: r.status === 'blocked' ? {
        note: '工具不会替你确认降级。把每条 reason 换成真实理由（不能以 < 开头）后，再按 ops 编辑源文件',
        args: { project: args.project, file: MANIFEST, ops: [{ op: 'set', pointer: '/targets/vanillaFx/accept', value: [...(p.manifest.export?.accept ?? []), ...(r.blocked ?? [])] }] },
      } : undefined,
      counts: summarize(all), diagnostics: all, stages: stagesSummary(run),
      next: r.ok ? [`verify_package {"project":"${args.project}","package":"${r.packageDir}"}`] : r.status === 'blocked' ? ['对 blocked 的能力二选一：填好 acceptTemplate 里的 reason 后编辑源文件 显式确认；或修改内容去掉相关字段（diagnostics[].likelySceneFields）。然后再 export'] : ['先修 diagnostics'],
    },
  };
}

function verifyTool(args: { project: string; package: string }, env: ToolEnv): ToolOutput {
  const { run } = open(args, env);
  const r = eng.verifyPackage(run, args.package);
  return { exitCode: r.ok ? EXIT.OK : EXIT.INVALID, data: { ok: r.ok, status: r.ok ? 'exported' : 'invalid', package: args.package, checks: r.checks, contents: r.contents, diagnostics: r.diagnostics, note: '通过 = 包内文件与登记哈希一致、studio-fx verify 通过、交付说明与包内实际内容一致；只核对包本身，不说明它对应哪个预览版本（见 report 的 packageBinding）；仍未在游戏内验证' } };
}


const P = { project: projectArg, fx: { type: 'string', description: '要处理的 scene / script / model id，多特效工程请显式选择' } };

export const TOOLS: ToolDef[] = [
  {
    name: 'validate', title: '合成并校验', writes: 'outputs',
    description: '合成场景并交给 studio-core 校验（不用 GPU），再做一次仿真统计。诊断定位到 源文件:行:列 + 字段 pointer + 相关 tick，附建议与可直接调用的 fix（文件与修改建议）。按哈希缓存，未变化的目标直接命中。',
    inputSchema: { type: 'object', additionalProperties: false, required: ['project'], properties: { ...P, variants: nameList('变体'), shots: nameList('机位'), insights: { type: 'boolean', description: '默认 true：给出空白时段、结尾留白等 tick 级洞察' } } },
    handler: validateTool,
  },
  {
    name: 'render', title: '渲染（整片/指定帧/时间段，可批量）', writes: 'outputs',
    description: '对 变体×机位×输出 批量渲染。mode=full：整片作品目录（preview.mp4、cover.png、filmstrip.png、report.json）；mode=frames：ticks 指定帧 PNG（逐帧缓存）；mode=range：from..to 时间段 MP4（后端出帧 + ffmpeg 编码）。按缓存键只重跑变化部分：换机位/输出只重渲，不重跑内容合成与导出。版本目录按哈希命名，永不覆盖。dryRun 只报告将命中还是重渲。',
    inputSchema: {
      type: 'object', additionalProperties: false, required: ['project'],
      properties: { ...P, variants: nameList('变体'), shots: nameList('机位'), outputs: nameList('输出'), mode: { enum: ['full', 'frames', 'range'] }, ticks: { type: 'array', items: timeSpec }, from: timeSpec, to: timeSpec, dryRun: { type: 'boolean' } },
    },
    handler: renderTool,
  },
  {
    name: 'report', title: '读取版本报告', writes: 'outputs',
    description: '读取一个版本的可观察结果：视频/封面/关键帧条带/场景/report 路径、帧数与时长、粒子统计、警告、各级状态（preview/exported/packageVerified/inGameVerified）。exported/packageVerified 只在 packageBinding.status=verified 时为 true：包须与该版本的导出视图、当前 export 配置、逐层依赖哈希、目录键、包内实际实体/模型逐项对上并通过独立复核；否则 packageBinding 给出逐包原因。不自动导出。keyframes:true 时把条带对应的 tick 渲染成单独 PNG（缓存）。',
    inputSchema: { type: 'object', additionalProperties: false, required: ['project', 'version'], properties: { ...P, version: { type: 'string' }, keyframes: { type: 'boolean' }, images: { type: 'boolean' } } },
    handler: reportTool,
  },
  {
    name: 'compare', title: '比较两个版本', writes: 'outputs',
    description: '比较版本 a 与 b：内容/场景/设置差异（pointer 列表）、统计差、在相同 tick 上的逐像素差（平均差、变化像素占比）并输出并排图与差异热图。默认 tick 为 25%/50%/75%。',
    inputSchema: { type: 'object', additionalProperties: false, required: ['project', 'a', 'b'], properties: { ...P, a: { type: 'string' }, b: { type: 'string' }, ticks: { type: 'array', items: timeSpec }, images: { type: 'boolean' } } },
    handler: compareTool,
  },
  {
    name: 'export', title: '导出检查与打包', writes: 'outputs',
    description: '检查导出目标（minecraft-java-1.21.11+paper）能力并产出可验证的交付包：studio-fx from-scene → build → verify。不支持的能力报 blocked，附可粘贴的 accept 条目，工具不会替你确认。机位只用于预览，导出键不含相机。成功 = exported（包已独立复核），仍未在游戏内验证。不部署、不上传。',
    inputSchema: { type: 'object', additionalProperties: false, required: ['project'], properties: { ...P, variant: { type: 'string' }, version: { type: 'string', description: '按版本选变体' } } },
    handler: exportTool,
  },
  {
    name: 'verify_package', title: '复核交付包', writes: 'none',
    description: '对交付包重新计算 delivery.json 登记的全部文件哈希、检查多余文件、再跑一次 studio-fx verify，并把交付说明（逐层结论、实体、模型、降级）与包内实际内容逐项核对。返回 checks 与可机读 contents（逐层结论、实际实体/模型、降级、文件指针）。只读。',
    inputSchema: { type: 'object', additionalProperties: false, required: ['project', 'package'], properties: { ...P, package: { type: 'string', description: 'export 返回的 package 路径（项目内相对路径）' } } },
    handler: verifyTool,
  },
  ...CONTENT_TOOLS, CONTENT_TEST,
  ...COMBAT_TOOLS,
  ...AUTHOR_TOOLS,
  COMPILE_TOOL, BALANCE_TOOL,
];

const ajv = new Ajv({ allErrors: true, strict: false });
export function toolRegistry(tools: ToolDef[]) {
  const validators = new Map(tools.map((t) => [t.name, ajv.compile(t.inputSchema)]));
  return { tools, call: (name: string, args: unknown, env: ToolEnv) => invoke(tools, validators, name, args, env) };
}

export const registry = toolRegistry(TOOLS);
export const callTool = registry.call;

function invoke(tools: ToolDef[], validators: Map<string, import('ajv').ValidateFunction>, name: string, args: unknown, env: ToolEnv): ToolOutput {
  const tool = tools.find((t) => t.name === name);
  if (!tool) return { exitCode: EXIT.USAGE, data: { ok: false, status: 'usage', errors: [{ code: 'unknown_tool', message: `没有工具 "${name}"，可用：${tools.map((t) => t.name).join(', ')}` }] } };
  const a = args ?? {};
  const v = validators.get(name)!;
  if (!v(a)) {
    return { exitCode: EXIT.USAGE, data: { ok: false, status: 'usage', errors: (v.errors ?? []).map((e) => ({ code: 'invalid_argument', pointer: e.instancePath || '/', message: `${e.instancePath || '参数'} ${e.message}${e.params && 'additionalProperty' in e.params ? `：${(e.params as any).additionalProperty}` : ''}` })), inputSchema: tool.inputSchema } };
  }
  try {
    const project = (a as any).project;
    if (typeof project === 'string') {
      const root = realish(path.resolve(env.cwd, project));
      if (!env.ws.roots.some((r) => isInside(root, r))) throw new ToolError('outside_workspace', '项目目录不在工作区内');
      guardOutputs(root);
    }
    return tool.handler(a, env);
  } catch (e) {
    if (e instanceof ToolError) {
      const status = e.code === 'script_untrusted' ? 'unavailable' : e.exitCode === EXIT.INVALID ? 'invalid' : e.exitCode === EXIT.USAGE ? 'usage' : 'error';
      return { exitCode: e.exitCode, data: { ok: false, status, errors: [{ code: e.code, message: e.message, ...e.details }] } };
    }
    if (e instanceof be.BackendUnavailable || e instanceof CombatUnavailable) {
      return { exitCode: EXIT.RUNTIME, data: { ok: false, status: 'unavailable', errors: [{ code: 'unavailable', backend: e.backend, message: e.message }] } };
    }
    return { exitCode: EXIT.RUNTIME, data: { ok: false, status: 'error', errors: [{ code: 'internal_error', message: String((e as Error)?.stack ?? e).slice(0, 2000) }] } };
  }
}

export function toolEnv(cwd: string, roots: string[] = [], trusted: string[] = []): ToolEnv {
  const ws = defaultWorkspace(cwd, roots, trusted);
  const real = realish(cwd);
  return { ws, cwd: ws.roots.some((r) => isInside(real, r)) ? real : ws.roots[0] };
}

export function defaultWorkspace(cwd: string, roots: string[] = [], trusted: string[] = []): Workspace {
  return {
    roots: (roots.length ? roots : [cwd]).map((r) => realish(path.resolve(cwd, r))),
    trustedScriptRoots: trusted.map((r) => realish(path.resolve(cwd, r))),
  };
}
