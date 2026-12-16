/**
 * 流水线与分阶段缓存。每个阶段只哈希它真正依赖的输入：
 *
 *   content  ← 内容源文件（data 片段 / ts 脚本+依赖）、变体定义、[ts: SDK 源码哈希 + Node 主版本]、工具层版本
 *   scene    ← content + 机位相机（纯合成，按 sceneSha 内容寻址）
 *   validate ← sceneSha + studio 二进制哈希（含 x-layers 时每次都跑：外部依赖由后端重新哈希）
 *   stats    ← contentSha（不含相机）+ studio 二进制哈希
 *   render   ← sceneSha + 后端报告的 inputsSha256（x-layers 依赖）+ 输出设置 + studio 二进制 + ffmpeg 版本
 *   frames   ← 同 render，但不含编码设置（codec/bitrate/cover/strip）；逐 tick 缓存
 *   export   ← 导出视图（内容 + 规范机位）+ accept（含原因）+ namespace + studio-fx 二进制哈希 + 分层能力模式
 *              + from-scene 报告的逐层结论与 inputSha256（层 JSON + 引用资源内容）
 *
 * 所有产物写在 <project>/out/（版本目录按键命名，永不覆盖）与 <project>/.studio-agent/（中间件），不改源文件。
 */
import { appendFileSync, existsSync, mkdtempSync, readFileSync, readdirSync, renameSync, rmSync, symlinkSync } from 'node:fs';
import path from 'node:path';
import * as be from './backend.ts';
import { centroid, enrich, fromIssues } from './diagnose.ts';
import { deliveryCaps } from './export-budget.ts';
import { acceptDiff, checkPackage, layerFeature, layerSupport, normAccept, omittedLayerFeatures, packageContents, packageFacts, planLayers, reconcileReport, splitDegrade, unusedDegradeProblem } from './export-layers.ts';
import type { AcceptEntry, LayerMode, LayerProblem, LayerRecord, PackageFacts } from './export-layers.ts';
import type { DiagContext, Diagnostic } from './diagnose.ts';
import { MANIFEST, Project, SourceMap, applyVariantOps, compileData, serializeScene, shotCamera } from './project.ts';
import type { Content, Output } from './project.ts';
import { EXIT, ToolError, ensureDir, fileSha256, fmtTick, isDir, isFile, keyOf, rel, sha256, stableStringify, tryReadJson, writeAtomic, writeJson } from './util.ts';
import { AGENT_VERSION } from './util.ts';

export interface StageEvent {
  stage: string;
  target: string;
  key: string;
  cache: 'hit' | 'miss' | 'always';
  ok: boolean;
  ms: number;
  detail?: string;
}

export class Run {
  project: Project;
  projectArg: string;
  stages: StageEvent[] = [];
  constructor(project: Project, projectArg: string) {
    this.project = project;
    this.projectArg = projectArg;
  }
  record(ev: StageEvent): void {
    this.stages.push(ev);
    ensureDir(this.project.stateDir());
    appendFileSync(this.project.stateDir('runs.jsonl'), JSON.stringify({ ...ev, key: ev.key.slice(0, 16) }) + '\n');
  }
  diag(stage: string, extra: Partial<DiagContext> = {}): DiagContext {
    return { project: this.project, projectArg: this.projectArg, stage, ...extra };
  }
  /** 项目内相对路径（输出给调用方）。 */
  rel(abs: string): string {
    return rel(this.project.root, abs);
  }
}

const short = (k: string) => k.slice(0, 10);

// ---------------- content ----------------

export interface ContentResult {
  ok: boolean;
  variant: string;
  key: string;
  contentSha?: string;
  scene?: Record<string, any>;
  camera?: Record<string, unknown>;
  map?: SourceMap;
  diagnostics: Diagnostic[];
}

export function content(run: Run, variant: string): ContentResult {
  const p = run.project;
  const m = p.manifest;
  const t0 = Date.now();
  const vdef = m.variants[variant];
  if (m.source.kind === 'data') {
    const c = compileData(p, variant);
    const key = keyOf({ stage: 'content', fx: m.fxId, source: m.source, variant: vdef, id: m.id, name: variant, inputs: c.inputs });
    const diags = fromIssues(c.issues, run.diag('compose', { map: c.map, scene: c.scene, variant }));
    const errs = diags.filter((d) => d.severity === 'error');
    const stored = p.stateDir('content', `${key}.json`);
    const hit = isFile(stored);
    let contentSha: string | undefined;
    if (!errs.length) {
      const body = serializeScene(c.scene, undefined);
      contentSha = sha256(body);
      if (!hit) writeJson(stored, { scene: c.scene, camera: c.camera, map: c.map.toJSON(), contentSha, inputs: c.inputs });
    }
    run.record({ stage: 'content', target: variant, key, cache: hit ? 'hit' : 'miss', ok: !errs.length, ms: Date.now() - t0, detail: `data:${c.inputs.length} files` });
    return { ok: !errs.length, variant, key, contentSha, scene: c.scene, camera: c.camera, map: c.map, diagnostics: diags };
  }
  return contentTs(run, variant, t0);
}

/** 只读重建导出视图。缺少对应的 TS 缓存时不运行脚本，也不重导出。 */
export function currentExportView(run: Run, variant: string) {
  const p = run.project;
  const c = p.manifest.source.kind === 'data' ? compileData(p, variant) : contentTs(run, variant, Date.now(), true);
  if (!c.scene || ('issues' in c ? c.issues.some(d => !d.severity || d.severity === 'error') : !c.ok)) {
    throw new ToolError('invalid_content', '当前内容无法合成，请先 validate 和 export', EXIT.INVALID);
  }
  return { view: sha256(serializeScene(c.scene, CANONICAL_CAMERA)), scene: c.scene };
}

function contentTs(run: Run, variant: string, t0: number, cacheOnly = false): ContentResult {
  const p = run.project;
  const m = p.manifest;
  if (m.source.kind !== 'ts') throw new Error('unreachable');
  const vdef = m.variants[variant];
  const scriptRel = m.source.script;
  if (!p.trusted) {
    if (cacheOnly) throw new ToolError('script_untrusted', 'TS 项目未授信，无法复核导出视图');
    const d = enrich({
      code: 'script_untrusted', severity: 'error',
      message: `项目 ${p.root === run.projectArg ? '' : run.projectArg} 是 ts 项目，但所在目录没有被宿主授信，脚本不会运行`,
      hint: '可信 TS 只能在宿主启动参数 --trust-scripts <dir> 指定的目录内运行（工具调用无法自行授信）；或改用 data 项目',
      file: MANIFEST, pointer: `/fx/${p.manifest.fxId}`,
    }, run.diag('compose'));
    run.record({ stage: 'content', target: variant, key: '', cache: 'miss', ok: false, ms: Date.now() - t0, detail: 'untrusted' });
    return { ok: false, variant, key: '', diagnostics: [d] };
  }
  const script = p.resolve(scriptRel);
  const deps: { file: string; sha256: string }[] = [{ file: scriptRel, sha256: fileSha256(script) }];
  for (const d of m.source.deps ?? []) {
    const abs = p.resolve(d);
    deps.push({ file: d, sha256: isDir(abs) ? `dir:${dirHash(abs, cacheOnly)}` : isFile(abs) ? fileSha256(abs) : 'missing' });
  }
  const tc = be.toolchain();
  const key = keyOf({ stage: 'content', fx: m.fxId, kind: 'ts', id: m.id, name: variant, variant: { seed: vdef.seed, params: vdef.params, sdkVariant: vdef.sdkVariant, durationTicks: vdef.durationTicks }, deps, sdk: tc.sdk.sha256, node: tc.node.sha256 });
  const stored = p.stateDir('content', `${key}.json`);
  if (cacheOnly) p.resolve(run.rel(stored));
  let built = tryReadJson<{ scene: Record<string, any>; sdkWarnings: any[] }>(stored);
  const hit = !!built;
  const diags: Diagnostic[] = [];
  if (!built) {
    if (cacheOnly) throw new ToolError('stale_export', '当前 TS 输入没有对应缓存，请重新 export', EXIT.INVALID);
    const tmp = p.stateDir('tmp', `ts-${process.pid}-${Date.now()}.json`);
    ensureDir(path.dirname(tmp));
    const args = ['build', script, '--id', `${m.isolated ? m.fxId : m.id}.${variant}`, '--out', tmp];
    if (vdef.seed !== undefined) args.push('--seed', String(vdef.seed));
    if (vdef.sdkVariant) args.push('--variant', vdef.sdkVariant);
    if (vdef.params) args.push('--params-json', JSON.stringify(vdef.params));
    const r = be.sdk(args, { cwd: p.root });
    if (r.exitCode !== 0) {
      const line = r.stderr.trim().split('\n').reverse().find((l) => l.startsWith('{'));
      let errs: any[] = [];
      try {
        errs = line ? JSON.parse(line).errors ?? [] : [];
      } catch {
        /* ignore */
      }
      if (!errs.length) errs = [{ code: 'script_error', message: r.stderr.slice(-1500) || `SDK 退出码 ${r.exitCode}` }];
      for (const e of errs) diags.push(enrich(e, run.diag('sdk', { variant })));
      run.record({ stage: 'content', target: variant, key, cache: 'miss', ok: false, ms: Date.now() - t0, detail: 'ts build failed' });
      return { ok: false, variant, key, diagnostics: diags };
    }
    const scene = JSON.parse(readFileSync(tmp, 'utf8'));
    rmSync(tmp, { force: true });
    // SDK 把诊断写到 stderr 的一行 JSON（stdout 的 warnings 只是条数）
    let sdkWarnings: any[] = [];
    const diagLine = r.stderr.trim().split('\n').reverse().find((l) => l.startsWith('{'));
    try {
      const w = diagLine ? JSON.parse(diagLine).warnings : [];
      if (Array.isArray(w)) sdkWarnings = w;
    } catch {
      /* 没有诊断行 */
    }
    built = { scene, sdkWarnings };
    writeJson(stored, built);
  }
  const scene = structuredClone(built.scene);
  const camera = scene.camera;
  delete scene.camera;
  const map = new SourceMap();
  map.add('', scriptRel, '', 'script');
  const issues: any[] = [];
  applyVariantOps(p, scene, map, variant, issues);
  if (vdef.durationTicks !== undefined) scene.durationTicks = vdef.durationTicks;
  for (const w of built.sdkWarnings) diags.push(enrich({ ...w, severity: 'warning' }, run.diag('sdk', { variant })));
  diags.push(...fromIssues(issues, run.diag('compose', { map, scene, variant })));
  const ok = !diags.some((d) => d.severity === 'error');
  if (!cacheOnly) run.record({ stage: 'content', target: variant, key, cache: hit ? 'hit' : 'miss', ok, ms: Date.now() - t0, detail: 'ts' });
  return { ok, variant, key, contentSha: sha256(serializeScene(scene, undefined)), scene, camera, map, diagnostics: diags };
}

function dirHash(d: string, rejectLinks = false): string {
  const parts: string[] = [];
  const walk = (x: string) => {
    for (const e of readdirSync(x, { withFileTypes: true }).sort((a, b) => a.name.localeCompare(b.name))) {
      if (e.name.startsWith('.')) continue;
      const q = path.join(x, e.name);
      if (rejectLinks && !e.isDirectory() && !e.isFile()) throw new ToolError('unsafe_path', 'TS 依赖中含有链接或特殊文件', EXIT.INVALID);
      if (e.isDirectory()) walk(q);
      else parts.push(`${path.relative(d, q)}\0${fileSha256(q)}`);
    }
  };
  walk(d);
  return sha256(parts.join('\n'));
}

// ---------------- scene ----------------

export interface SceneResult {
  ok: boolean;
  variant: string;
  shot: string;
  label?: string;
  sceneSha?: string;
  sceneFile?: string;
  scene?: Record<string, any>;
  map?: SourceMap;
  hasLayers?: boolean;
  diagnostics: Diagnostic[];
}

export function composeScene(run: Run, c: ContentResult, shot: string): SceneResult {
  const p = run.project;
  if (!c.ok || !c.scene || !c.map) return { ok: false, variant: c.variant, shot, diagnostics: [] };
  const cam = shotCamera(p, shot, { scene: c.scene, camera: c.camera, map: c.map, issues: [], inputs: [] } as Content);
  const map = SourceMap.from([...c.map.entries]);
  if (cam.ref) map.add('/camera', cam.ref.file, cam.ref.pointer, `shot:${shot}`);
  const diags = fromIssues(cam.issues, run.diag('compose', { map, scene: c.scene, variant: c.variant, shot }));
  if (diags.some((d) => d.severity === 'error')) return { ok: false, variant: c.variant, shot, diagnostics: diags };
  const body = serializeScene(c.scene, cam.camera);
  const sceneSha = sha256(body);
  const file = p.stateDir('scenes', `${sceneSha.slice(0, 16)}.json`);
  if (!isFile(file)) writeAtomic(file, body);
  const scene = JSON.parse(body);
  return { ok: true, variant: c.variant, shot, label: `${c.variant}.${shot}`, sceneSha, sceneFile: file, scene, map, hasLayers: Array.isArray(scene['x-layers']) && scene['x-layers'].length > 0, diagnostics: diags };
}

// ---------------- validate ----------------

export interface ValidateResult {
  ok: boolean;
  key: string;
  inputsSha256?: string;
  dependencies?: unknown[];
  summary?: Record<string, unknown>;
  diagnostics: Diagnostic[];
}

export function validate(run: Run, s: SceneResult): ValidateResult {
  const p = run.project;
  const t0 = Date.now();
  const studioFp = be.requireBackend('studio');
  const key = keyOf({ stage: 'validate', scene: s.sceneSha, studio: studioFp.sha256 });
  const stored = p.stateDir('stages', 'validate', `${key}.json`);
  let rec = s.hasLayers ? undefined : tryReadJson<any>(stored);
  const hit = !!rec;
  if (!rec) {
    const r = be.studio(['validate', run.rel(s.sceneFile!)], { cwd: p.root });
    if (r.json === undefined) {
      const errs = be.backendErrors(r, 'validate');
      run.record({ stage: 'validate', target: s.label!, key, cache: 'miss', ok: false, ms: Date.now() - t0, detail: 'backend_error' });
      return { ok: false, key, diagnostics: errs.map((e) => enrich(e, run.diag('validate'))) };
    }
    rec = { ok: r.ok, exitCode: r.exitCode, json: r.json };
    writeJson(stored, rec);
  }
  const j = rec.json;
  const ctx = run.diag('validate', { map: s.map, scene: s.scene, variant: s.variant, shot: s.shot });
  const diags: Diagnostic[] = [];
  for (const e of j.errors ?? []) diags.push(enrich({ ...e, severity: 'error' }, { ...ctx, stage: j.stage === 'layer' ? 'layer' : 'validate' }));
  for (const w of j.warnings ?? []) diags.push(enrich({ ...w, severity: 'warning' }, ctx));
  run.record({ stage: 'validate', target: s.label!, key, cache: s.hasLayers ? 'always' : hit ? 'hit' : 'miss', ok: rec.ok, ms: Date.now() - t0 });
  return {
    ok: rec.ok,
    key,
    inputsSha256: j.inputsSha256 ?? j.sceneSha256,
    dependencies: j.dependencies,
    summary: rec.ok ? { durationTicks: j.durationTicks, blocks: j.blocks, emitters: j.emitters, displays: j.displays, peakParticleEstimate: j.peakParticleEstimate, layers: j.layers } : undefined,
    diagnostics: diags,
  };
}

// ---------------- stats（仿真洞察，不用 GPU） ----------------

export function stats(run: Run, c: ContentResult, s: SceneResult, inputsSha256?: string): { key: string; samples?: any; diagnostics: Diagnostic[]; peak?: { visible: number; tick: number }; stateHash?: string } {
  const p = run.project;
  const t0 = Date.now();
  const studioFp = be.requireBackend('studio');
  const dur = Number(s.scene?.durationTicks) || 1;
  const every = Math.max(1, Math.round(dur / 240));
  // 实测 stats 只统计粒子、不随分层依赖变化；仍并入依赖哈希，后端将来计入分层时不会读到陈旧结果
  const key = keyOf({ stage: 'stats', content: c.contentSha, studio: studioFp.sha256, every, layers: s.hasLayers ? [s.sceneSha, inputsSha256] : undefined });
  const stored = p.stateDir('stages', 'stats', `${key}.json`);
  let j = tryReadJson<any>(stored);
  const hit = !!j;
  if (!j) {
    const r = be.studio(['stats', run.rel(s.sceneFile!), '--every', String(every)], { cwd: p.root });
    if (!r.ok) {
      run.record({ stage: 'stats', target: c.variant, key, cache: 'miss', ok: false, ms: Date.now() - t0 });
      return { key, diagnostics: be.backendErrors(r, 'stats').map((e) => enrich(e, run.diag('stats'))) };
    }
    j = r.json;
    writeJson(stored, j);
  }
  run.record({ stage: 'stats', target: c.variant, key, cache: hit ? 'hit' : 'miss', ok: true, ms: Date.now() - t0, detail: 'camera-independent' });
  const diags: Diagnostic[] = [];
  const samples: { tick: number; visible: number }[] = j.samples ?? [];
  const firstActive = samples.find((x) => x.visible > 0)?.tick;
  const lastActive = [...samples].reverse().find((x) => x.visible > 0)?.tick;
  const displays = (s.scene?.displays ?? []).length;
  if (firstActive !== undefined && displays === 0) {
    let start: number | undefined;
    for (const x of samples) {
      if (x.tick < firstActive || (lastActive !== undefined && x.tick > lastActive)) continue;
      if (x.visible === 0 && start === undefined) start = x.tick;
      if (x.visible > 0 && start !== undefined) {
        if (x.tick - start >= 20) {
          diags.push({ code: 'silent_window', severity: 'info', stage: 'stats', message: `tick ${start}..${x.tick} 之间没有可见粒子（约 ${((x.tick - start) / 20).toFixed(1)} 秒）`, ticks: [start, x.tick], suggestion: '若不是刻意留白：在这段时间加一个发射器，或把后续阶段提前' });
        }
        start = undefined;
      }
    }
    if (lastActive !== undefined && dur - lastActive > Math.max(40, dur * 0.25)) {
      const to = Math.min(dur, lastActive + 20);
      const ref = s.map?.map('/durationTicks');
      diags.push({
        code: 'tail_silence', severity: 'info', stage: 'stats',
        message: `最后可见粒子在 tick ${lastActive}，之后 ${dur - lastActive} tick 是空白`, ticks: [lastActive, dur],
        suggestion: `把 durationTicks 缩短到 ${to} 左右`,
        source: ref ? { ...run.project.where(ref.file, ref.pointer), via: ref.via } as Diagnostic['source'] : undefined,
        fix: ref && ref.file.endsWith('.json') ? { tool: 'patch_json', args: { project: run.projectArg, file: ref.file, ops: [{ op: 'set', pointer: ref.pointer, value: to }] }, effect: `durationTicks → ${to}` } : undefined,
      });
    }
  }
  if (firstActive === undefined && displays === 0) {
    diags.push({ code: 'no_visible_particles', severity: 'warning', stage: 'stats', message: '整段仿真都没有可见粒子，也没有展示体', suggestion: '检查发射器 start/end、count 与 lifetime' });
  }
  return { key, samples: { every, count: samples.length, firstActive, lastActive }, peak: { visible: j.peakVisible, tick: j.peakTick }, stateHash: j.stateHash, diagnostics: diags };
}

// ---------------- render ----------------

export interface Settings {
  width: number;
  height: number;
  fps: number;
  msaa: number;
  codec: string;
  bitrate?: number;
  particles: boolean;
  particleBlend: string;
  cover?: string | number;
  stripCount?: number;
}

export function settings(o: Output): Settings {
  const [w, h] = (o.size ?? '1280x720').split('x').map(Number);
  return { width: w, height: h, fps: o.fps ?? 30, msaa: o.msaa ?? 4, codec: o.codec ?? 'libx264', bitrate: o.bitrate, particles: o.particles ?? true, particleBlend: o.particleBlend ?? 'alpha', cover: o.cover, stripCount: o.stripCount };
}

function frameFlags(st: Settings): string[] {
  const a = ['--size', `${st.width}x${st.height}`, '--fps', String(st.fps), '--msaa', String(st.msaa), '--particle-blend', st.particleBlend];
  if (!st.particles) a.push('--no-particles');
  return a;
}

export interface VersionRecord {
  versionId: string;
  label: string;
  variant: string;
  shot: string;
  output: string;
  status: 'preview' | 'failed';
  keys: { content: string; scene: string; inputs: string; render: string };
  toolchain: { studio?: string; ffmpeg?: string; agent: string };
  settings: Settings;
  workDir: string;
  artifacts: Record<string, string>;
  /** 产物哈希（相对项目根的路径 → sha256），缓存命中时据此核对产物未被改动 */
  artifactSha256?: Record<string, string>;
  portable?: { entry: string; manifest: string; assets?: number; manifestSha256?: string };
  report: string;
  stats?: Record<string, unknown>;
  warnings: Diagnostic[];
  sources: { file: string; sha256: string }[];
}

export function renderKey(scene: string, inputs: string | undefined, st: Settings): string {
  const tc = be.toolchain();
  return keyOf({ stage: 'render', scene, inputs, settings: st, studio: tc.studio.sha256, ffmpeg: tc.ffmpeg.version });
}

export function renderFull(run: Run, c: ContentResult, s: SceneResult, v: ValidateResult, output: string): { record?: VersionRecord; cache: 'hit' | 'miss'; diagnostics: Diagnostic[] } {
  const p = run.project;
  const t0 = Date.now();
  const tc = be.toolchain();
  be.requireBackend('studio');
  const st = settings(p.manifest.outputs[output]);
  const key = renderKey(s.sceneSha!, v.inputsSha256, st);
  const label = `${s.variant}.${s.shot}.${output}`;
  const versionId = `${label}@${short(key)}`;
  const dir = p.outDir('versions', versionId);
  const recFile = path.join(dir, 'version.json');
  const existing = tryReadJson<VersionRecord>(recFile);
  const notes: Diagnostic[] = [];
  if (existing?.status === 'preview') {
    const bad = damaged(p.root, existing.artifactSha256 ?? { [existing.report]: '' });
    if (!bad.length) {
      run.record({ stage: 'render', target: label, key, cache: 'hit', ok: true, ms: Date.now() - t0 });
      return { record: existing, cache: 'hit', diagnostics: [] };
    }
    notes.push(quarantine(p, dir, bad, 'render'));
  }
  be.requireBackend('ffmpeg');
  const args = ['render', run.rel(s.sceneFile!), '--out', run.rel(dir), ...frameFlags(st), '--codec', st.codec];
  if (st.bitrate) args.push('--bitrate', String(st.bitrate));
  if (st.cover !== undefined) args.push('--cover', String(st.cover));
  if (st.stripCount) args.push('--strip-count', String(st.stripCount));
  const r = be.studio(args, { cwd: p.root });
  const ctx = run.diag('render', { map: s.map, scene: s.scene, variant: s.variant, shot: s.shot });
  if (!r.ok) {
    run.record({ stage: 'render', target: label, key, cache: 'miss', ok: false, ms: Date.now() - t0, detail: r.json?.stage });
    return { cache: 'miss', diagnostics: be.backendErrors(r, 'render').map((e) => enrich({ ...e, severity: 'error' }, ctx)) };
  }
  const j = r.json;
  const workDir = path.resolve(p.root, j.dir);
  const warnings = (j.warnings ?? []).map((w: any) => enrich({ ...w, severity: 'warning' }, ctx));
  const artifacts: Record<string, string> = {};
  for (const [k, f] of Object.entries(j.artifacts ?? {})) artifacts[k] = run.rel(path.join(workDir, String(f)));
  const artifactSha256: Record<string, string> = {};
  // 含 x-layers 时后端另写可脱离本机重放的便携包（scene.json + assets/ + portable.json）
  const portable = j.portable?.ok ? { entry: run.rel(String(j.portable.entry)), manifest: run.rel(String(j.portable.manifest)), assets: j.portable.assets, manifestSha256: j.portable.manifestSha256 } : undefined;
  for (const f of [...Object.values(artifacts), run.rel(path.join(workDir, 'report.json')), ...(portable ? [portable.manifest] : [])]) {
    const abs = path.join(p.root, f);
    if (isFile(abs)) artifactSha256[f] = fileSha256(abs);
  }
  const content = tryReadJson<{ inputs?: { file: string; sha256: string }[] }>(p.stateDir('content', `${c.key}.json`));
  const record: VersionRecord = {
    versionId, label, variant: s.variant, shot: s.shot, output, status: 'preview',
    keys: { content: c.key, scene: s.sceneSha!, inputs: v.inputsSha256 ?? '', render: key },
    toolchain: { studio: tc.studio.sha256, ffmpeg: tc.ffmpeg.version, agent: AGENT_VERSION },
    settings: st, workDir: run.rel(workDir), artifacts, artifactSha256, portable, report: run.rel(path.join(workDir, 'report.json')),
    stats: j.stats, warnings, sources: content?.inputs ?? [],
  };
  writeJson(recFile, record);
  run.record({ stage: 'render', target: label, key, cache: 'miss', ok: true, ms: Date.now() - t0, detail: `${j.stats?.frames ?? '?'} frames` });
  return { record, cache: 'miss', diagnostics: [...notes, ...warnings] };
}

/** 返回缺失或哈希不符的产物（hash 为空串时只检查存在）。 */
function damaged(root: string, files: Record<string, string>): string[] {
  return Object.entries(files).filter(([f, h]) => {
    const abs = path.join(root, f);
    return !isFile(abs) || (h !== '' && fileSha256(abs) !== h);
  }).map(([f]) => f);
}

/** 缓存目录里的产物被改动或删除：整个目录移到旁边保留（不删除），然后按未命中重做。 */
function quarantine(p: Project, dir: string, bad: string[], stage: string): Diagnostic {
  const moved = `${dir}.damaged-${Date.now()}`;
  renameSync(dir, moved);
  return { code: 'cache_damaged', severity: 'warning', stage, message: `缓存产物被改动或缺失（${bad.slice(0, 3).join(', ')}${bad.length > 3 ? ' …' : ''}），已移到 ${rel(p.root, moved)} 并重新生成` };
}

// ---------------- frames / range ----------------

export function resolveTick(spec: string | number, duration: number): number {
  if (typeof spec === 'number') return check(spec);
  const s = spec.trim();
  if (s === 'end') return duration;
  let m = /^(-?[\d.]+)s$/.exec(s);
  if (m) return check(Number(m[1]) * 20);
  m = /^(-?[\d.]+)%$/.exec(s);
  if (m) return check((Number(m[1]) / 100) * duration);
  m = /^(-?[\d.]+)t?$/.exec(s);
  if (m) return check(Number(m[1]));
  throw new ToolError('usage', `时间 "${spec}" 写法不对：用 tick 数、"2.5s"、"50%" 或 "end"`);
  function check(t: number): number {
    if (!Number.isFinite(t) || t < 0 || t > duration) throw new ToolError('out_of_range', `时间 ${spec} 超出 [0, ${duration}] tick`, EXIT.USAGE);
    return Math.round(t * 1000) / 1000;
  }
}

export interface FramesResult {
  ok: boolean;
  frameKey: string;
  dir?: string;
  frames: { tick: number; file: string; sha256: string; particles: number; blank: boolean; cache: 'hit' | 'miss' }[];
  diagnostics: Diagnostic[];
}

export function frames(run: Run, s: SceneResult, v: ValidateResult, output: string, ticks: number[]): FramesResult {
  const p = run.project;
  const t0 = Date.now();
  const tc = be.toolchain();
  be.requireBackend('studio');
  const st = settings(p.manifest.outputs[output]);
  const frameSettings = { width: st.width, height: st.height, msaa: st.msaa, particles: st.particles, particleBlend: st.particleBlend };
  const key = keyOf({ stage: 'frames', scene: s.sceneSha, inputs: v.inputsSha256, settings: frameSettings, studio: tc.studio.sha256 });
  const label = `${s.variant}.${s.shot}.${output}`;
  const dir = p.outDir('frames', `${label}@${short(key)}`);
  const idxFile = path.join(dir, 'frames.json');
  const idx = tryReadJson<{ label: string; key: string; settings: unknown; scene: string; ticks: Record<string, any> }>(idxFile) ?? { label, key, settings: frameSettings, scene: s.sceneSha!, ticks: {} };
  const want = [...new Set(ticks.map((t) => fmtTick(t)))];
  const missing = want.filter((t) => !idx.ticks[t] || !isFile(path.join(dir, idx.ticks[t].file)));
  if (missing.length) {
    const tmp = p.stateDir('tmp', `png-${process.pid}-${Date.now()}`);
    ensureDir(tmp);
    const r = be.studio(['png', run.rel(s.sceneFile!), '--at', missing.join(','), '--out', run.rel(tmp), ...frameFlags(st)], { cwd: p.root });
    if (!r.ok) {
      rmSync(tmp, { recursive: true, force: true });
      run.record({ stage: 'frames', target: label, key, cache: 'miss', ok: false, ms: Date.now() - t0 });
      return { ok: false, frameKey: key, frames: [], diagnostics: be.backendErrors(r, 'frames').map((e) => enrich(e, run.diag('render', { map: s.map, scene: s.scene }))) };
    }
    ensureDir(dir);
    for (const f of r.json.files ?? []) {
      const t = fmtTick(Number(f.tick));
      const name = `t${t.replace('.', '_')}.png`;
      renameSync(path.resolve(p.root, f.path), path.join(dir, name));
      idx.ticks[t] = { file: name, sha256: f.sha256, particles: f.particles, blank: f.blank };
    }
    rmSync(tmp, { recursive: true, force: true });
    writeJson(idxFile, idx);
  }
  const out = want.map((t) => ({ tick: Number(t), file: run.rel(path.join(dir, idx.ticks[t].file)), sha256: idx.ticks[t].sha256, particles: idx.ticks[t].particles, blank: idx.ticks[t].blank, cache: (missing.includes(t) ? 'miss' : 'hit') as 'hit' | 'miss' }));
  run.record({ stage: 'frames', target: label, key, cache: missing.length ? 'miss' : 'hit', ok: true, ms: Date.now() - t0, detail: `${want.length - missing.length} hit / ${missing.length} rendered` });
  return { ok: true, frameKey: key, dir: run.rel(dir), frames: out, diagnostics: [] };
}

export function clip(run: Run, s: SceneResult, v: ValidateResult, output: string, from: number, to: number): { ok: boolean; file?: string; frames?: FramesResult; ticks?: number[]; diagnostics: Diagnostic[]; cache?: string } {
  const p = run.project;
  const st = settings(p.manifest.outputs[output]);
  if (to <= from) throw new ToolError('usage', `range 需要 to > from（得到 ${from}..${to}）`);
  const step = 20 / st.fps;
  const ticks: number[] = [];
  for (let i = 0; ; i++) {
    const t = Math.round((from + i * step) * 1000) / 1000;
    if (t > to + 1e-9) break;
    ticks.push(t);
  }
  if (ticks.length > 2400) throw new ToolError('usage', `片段帧数 ${ticks.length} 超过 2400，请缩短区间或用 mode=full`);
  const fr = frames(run, s, v, output, ticks);
  if (!fr.ok) return { ok: false, diagnostics: fr.diagnostics };
  const tc = be.toolchain();
  be.requireBackend('ffmpeg');
  const t0 = Date.now();
  const key = keyOf({ stage: 'clip', frames: fr.frameKey, ticks, fps: st.fps, ffmpeg: tc.ffmpeg.version });
  const label = `${s.variant}.${s.shot}.${output}`;
  const file = p.outDir('clips', `${label}@${short(key)}`, `clip_${fmtTick(from)}-${fmtTick(to)}.mp4`);
  if (isFile(file)) {
    run.record({ stage: 'clip', target: label, key, cache: 'hit', ok: true, ms: Date.now() - t0 });
    return { ok: true, file: run.rel(file), frames: fr, ticks, diagnostics: [], cache: 'hit' };
  }
  const seq = mkdtempSync(p.stateDir('tmp') + path.sep + 'seq-');
  fr.frames.forEach((f, i) => symlinkSync(path.join(p.root, f.file), path.join(seq, `f${String(i).padStart(5, '0')}.png`)));
  ensureDir(path.dirname(file));
  const tmpOut = file + '.partial.mp4';
  const r = be.ffmpeg(['-framerate', String(st.fps), '-i', path.join(seq, 'f%05d.png'), '-c:v', 'libx264', '-pix_fmt', 'yuv420p', '-threads', '1', '-bitexact', '-movflags', '+faststart', tmpOut]);
  rmSync(seq, { recursive: true, force: true });
  if (!r.ok) {
    rmSync(tmpOut, { force: true });
    run.record({ stage: 'clip', target: label, key, cache: 'miss', ok: false, ms: Date.now() - t0 });
    return { ok: false, diagnostics: [{ code: 'encode_failed', severity: 'error', stage: 'clip', message: r.stderr.slice(-800) }] };
  }
  renameSync(tmpOut, file);
  writeJson(path.join(path.dirname(file), 'clip.json'), { label, from, to, fps: st.fps, ticks: ticks.length, frames: fr.dir, encoder: 'ffmpeg libx264 (frames from studio png)', scene: s.sceneSha });
  run.record({ stage: 'clip', target: label, key, cache: 'miss', ok: true, ms: Date.now() - t0, detail: `${ticks.length} frames` });
  return { ok: true, file: run.rel(file), frames: fr, ticks, diagnostics: [], cache: 'miss' };
}

// ---------------- export ----------------

/** 导出视图使用的规范机位：机位只影响预览（camera.control 需 Mod，静态相机为 preview_only），不进入导出内容。 */
export const CANONICAL_CAMERA = { eye: [0, 6, 14], target: [0, 1, 0], fov: 60 };

export interface ExportResult {
  ok: boolean;
  status: 'exported' | 'blocked' | 'invalid' | 'unavailable';
  key: string;
  packageDir?: string;
  delivery?: Record<string, unknown>;
  /** 可机读交付摘要（逐层结论、实际实体/模型、降级、文件指针）。 */
  contents?: Record<string, unknown>;
  blocked?: { feature: string; action: string }[];
  diagnostics: Diagnostic[];
  cache: 'hit' | 'miss';
  layerSupport?: { mode: LayerMode; source: string };
}

export function exportPackage(run: Run, c: ContentResult): ExportResult {
  const p = run.project;
  const t0 = Date.now();
  const ex = p.manifest.export;
  if (!ex) {
    const targets = (p.load(MANIFEST).value as any).targets ?? {};
    return {
      ok: false, status: 'unavailable', key: '', cache: 'miss',
      diagnostics: [{ code: 'export_not_configured', severity: 'error', stage: 'export', message: 'tickstage.project.json 未启用 targets.vanillaFx', suggestion: '启用 targets.vanillaFx', fix: { tool: 'patch_json', args: { project: run.projectArg, file: MANIFEST, ops: [{ op: 'set', pointer: '/targets', value: { ...targets, vanillaFx: { ...targets.vanillaFx, enabled: true } } }] }, effect: '添加导出配置' } }],
    };
  }
  const fx = be.requireBackend('studioFx');
  const scene = c.scene!;
  const body = serializeScene(scene, CANONICAL_CAMERA);
  const viewSha = sha256(body);
  const accept = (ex.accept ?? []).map((a) => ({ feature: a.feature, action: a.action, reason: a.reason }));
  // 分层能力只认后端自报：capabilities.layers（新版）/ 没有该字段（旧版，按约定回退）/ 不可用（阻断）
  const plan = planLayers(scene, accept, layerSupport(deliveryCaps()));
  const keyParts = exportKeyParts({ view: viewSha, accept, namespace: ex.namespace, target: ex.target, studioFx: fx.sha256, layerMode: plan.support.mode });
  const label = c.variant;
  const ctxL = run.diag('validate', { map: c.map, scene, variant: c.variant });
  const layerDiag = (q: LayerProblem): Diagnostic => {
    const d = enrich({ code: q.code, pointer: q.pointer, message: q.message, hint: q.hint, severity: q.severity }, ctxL);
    return { ...d, stage: 'export', suggestion: q.hint, ...(q.feature ? { feature: q.feature } : {}), ...(q.acceptEntry ? { acceptEntry: q.acceptEntry } : {}) };
  };
  const fail = (key: string, status: 'blocked' | 'invalid', diagnostics: Diagnostic[], blocked: { feature: string; action: string }[], detail: string, tmp?: string): ExportResult => {
    if (tmp) rmSync(tmp, { recursive: true, force: true });
    run.record({ stage: 'export', target: label, key, cache: 'miss', ok: false, ms: Date.now() - t0, detail });
    return { ok: false, status, key, blocked, diagnostics, cache: 'miss', layerSupport: { mode: plan.support.mode, source: plan.support.source } };
  };
  const preKey = keyOf(keyParts);
  const planBlockers = plan.problems.filter((q) => q.kind !== 'warning');
  const planWarnings = plan.problems.filter((q) => q.kind === 'warning').map(layerDiag);
  const layerBlocked = planBlockers.filter((q) => q.acceptEntry).map((q) => q.acceptEntry!);
  if (planBlockers.some((q) => q.kind === 'invalid') || (plan.items.length && plan.support.mode === 'unknown')) {
    const invalid = planBlockers.some((q) => q.kind === 'invalid');
    return fail(preKey, invalid ? 'invalid' : 'blocked', [...planBlockers.map(layerDiag), ...planWarnings], layerBlocked, invalid ? 'invalid (layers)' : 'blocked (layer capability unknown)');
  }
  const viewFile = p.stateDir('export-views', `${viewSha.slice(0, 16)}.json`);
  if (!isFile(viewFile)) writeAtomic(viewFile, body);
  const vr = be.studio(['validate', run.rel(viewFile)], { cwd: p.root });
  if (!vr.ok) {
    run.record({ stage: 'export', target: c.variant, key: preKey, cache: 'miss', ok: false, ms: Date.now() - t0, detail: 'content invalid' });
    return { ok: false, status: 'invalid', key: preKey, diagnostics: be.backendErrors(vr, 'validate').map((e) => enrich({ ...e, severity: 'error' }, ctxL)), cache: 'miss' };
  }
  const tmp = mkdtempSync(path.join(ensureTmp(p), 'export-'));
  const srcDir = path.join(tmp, 'source');
  const args = ['from-scene', viewFile, '--out', srcDir, '--namespace', ex.namespace];
  // 合成场景里分层引用是相对 .studio-agent/scenes 改写的：显式给出基准目录，不依赖 export-views 与它同深度
  if (plan.support.mode === 'reported' && plan.items.length) {
    ensureDir(p.stateDir('scenes'));
    args.push('--layer-base', p.stateDir('scenes'));
  }
  if (plan.forward.length) args.push('--accept', plan.forward.join(','));
  const r1 = be.studioFx(args, { cwd: p.root });
  // 读取阶段就失败（stage=layers，例如资源缺失）时后端不给逐层结论，只报它自己的错误
  const rec = r1.ok || Array.isArray(r1.json?.layers) ? reconcileReport(scene, plan, r1.json) : { records: [], problems: [] };
  const layerEntities = Object.fromEntries(rec.records.filter((r) => r.entities.length).map((r) => [r.id, r.entities.length]));
  const ctx = run.diag('export', { map: c.map, scene, variant: c.variant, layerEntities });
  const handled = new Set(planBlockers.map((q) => q.feature).filter(Boolean));
  if (!r1.ok) {
    const errs = be.backendErrors(r1, 'export');
    const diags = errs.map((e) => {
      if (e.code === 'out_of_range' && e.pointer === '/models') {
        return enrich({ code: 'export_no_model', message: `打包器：${e.message}（没有 displays，也没有被导出的 item-fx 分层，导出包至少需要一个模型）`, hint: '加一个 displays 元素（会成为物品展示实体），或加一条后端可导出的分层（capabilities 的 targets 导出 layers.example）；纯粒子作品目前导不出包' }, ctx);
      }
      return enrich(e, ctx);
    }).filter((d) => !(d.code === 'capability_blocked' && handled.has(d.feature as string)));
    const blocked = [...layerBlocked, ...diags.filter((d) => d.code === 'capability_blocked' && d.acceptEntry).map((d) => d.acceptEntry as { feature: string; action: string })];
    const invalid = rec.problems.some((q) => q.kind === 'invalid');
    return fail(preKey, blocked.length && !invalid ? 'blocked' : 'invalid', [...planBlockers.map(layerDiag), ...rec.problems.map(layerDiag), ...diags, ...planWarnings], blocked, blocked.length ? 'blocked' : 'invalid', tmp);
  }
  if (planBlockers.length || rec.problems.length) {
    const invalid = rec.problems.some((q) => q.kind === 'invalid') || planBlockers.some((q) => q.kind === 'invalid');
    return fail(preKey, invalid ? 'invalid' : 'blocked', [...planBlockers.map(layerDiag), ...rec.problems.map(layerDiag), ...planWarnings], invalid ? [] : layerBlocked, invalid ? 'invalid (layer report)' : 'blocked (layers)', tmp);
  }
  // 键含各层后端报告的输入哈希（层 JSON + 引用资源内容）与结论：改依赖不会命中旧包
  const key = exportKey(keyParts, rec.records);
  const pkgRoot = p.outDir('packages', `${label}@${short(key)}`);
  const deliveryFile = path.join(pkgRoot, 'delivery.json');
  const prev = tryReadJson<any>(deliveryFile);
  const notes: Diagnostic[] = [...planWarnings];
  if (prev?.status === 'exported' && prev.formatVersion >= 2) {
    // 命中前复核：文件哈希之外，delivery.json 的视图/意图/逐层结论须与本次一致，包须通过独立复核（delivery.json 本身不在 files 里）
    const filesBad = damaged(pkgRoot, Object.fromEntries((prev.files ?? []).map((f: any) => [f.path, f.sha256])));
    const bad = filesBad.length ? filesBad : recheckHit(run, pkgRoot, prev, { view: viewSha, accept, namespace: ex.namespace, target: ex.target, variant: label, records: rec.records });
    if (!bad.length) {
      rmSync(tmp, { recursive: true, force: true });
      run.record({ stage: 'export', target: label, key, cache: 'hit', ok: true, ms: Date.now() - t0 });
      const unusedHit = Array.isArray(prev.degrade?.unused) ? unusedDegradeProblem(prev.degrade, prev.layers ?? []) : undefined;
      return { ok: true, status: 'exported', key, packageDir: run.rel(pkgRoot), delivery: prev, contents: packageContents(run.rel(pkgRoot), prev, packageFacts(pkgRoot)), diagnostics: [exportReport(prev), ...(unusedHit ? [layerDiag(unusedHit)] : []), ...notes], cache: 'hit', layerSupport: prev.layerSupport };
    }
    notes.push(quarantine(p, pkgRoot, bad, 'export'));
  } else if (existsSync(pkgRoot)) {
    notes.push(quarantine(p, pkgRoot, ['delivery.json'], 'export'));
  }
  const fxPath = r1.json.fx as string;
  const pkgDir = path.join(tmp, 'package');
  const r2 = be.studioFx(['build', fxPath, '--out', pkgDir], { cwd: p.root });
  if (!r2.ok) return fail(key, 'invalid', be.backendErrors(r2, 'export').map((e) => enrich(e, ctx)), [], 'build failed', tmp);
  const r3 = be.studioFx(['verify', pkgDir], { cwd: p.root });
  if (!r3.ok) return fail(key, 'invalid', be.backendErrors(r3, 'export').map((e) => enrich(e, ctx)), [], 'verify failed', tmp);
  // 实际产物核对：包内实体 = 展示体 + 已导出分层实例；省略的分层不得进包
  const facts = packageFacts(tmp);
  const nDisplays = Array.isArray(scene.displays) ? scene.displays.length : 0;
  const pkgProblems = facts ? checkPackage(facts, rec.records, nDisplays, plan.support.mode) : [{ code: 'layer_export_mismatch', severity: 'error' as const, kind: 'invalid' as const, message: '读不到包内播放文件（package/effects/*.fxp.json 应恰好 1 个）', hint: '后端产物结构与约定不符' }];
  if (pkgProblems.length) return fail(key, 'invalid', pkgProblems.map(layerDiag), [], 'package mismatch', tmp);
  const degrade = splitDegrade(accept, facts!, plan.support.mode);
  const unused = unusedDegradeProblem(degrade, rec.records);
  ensureDir(path.dirname(pkgRoot));
  renameSync(tmp, pkgRoot);
  const files = listFiles(pkgRoot).filter((f) => f !== 'delivery.json').map((f) => ({ path: f, sha256: fileSha256(path.join(pkgRoot, f)) }));
  const layerIds = new Set(rec.records.flatMap((r) => r.entities));
  const layerNote = (r: LayerRecord) => r.decision === 'omitted'
    ? `已按 targets.vanillaFx.accept 的 ${r.feature}:omit 省略（后端 decision=omitted${r.reason ? `，原因：${r.reason}` : ''}）：交付包里没有该层的实体、模型与资源`
    : `后端判定为空层（decision=empty${r.reason ? `：${r.reason}` : ''}），不进包`;
  const delivery = {
    format: 'studio-agent-delivery', formatVersion: 2,
    status: 'exported',
    levels: {
      validated: true,
      exported: true,
      packageVerified: true,
      inGameVerified: false,
    },
    note: '包已由 studio-fx verify 独立复核（哈希、ZIP、播放文件、引用闭合），分层结论与包内实体逐个核对；没有在真实客户端/服务器上验证过。',
    target: ex.target,
    namespace: ex.namespace,
    variant: c.variant,
    sceneId: scene.id,
    contentSha: c.contentSha,
    exportViewSha256: viewSha,
    accepted: ex.accept ?? [],
    layerSupport: { mode: plan.support.mode, source: plan.support.source },
    layers: rec.records,
    entities: {
      total: facts!.entities.length,
      displays: facts!.entities.filter((id) => !layerIds.has(id)),
      layers: Object.fromEntries(rec.records.filter((r) => r.entities.length).map((r) => [r.id, r.entities])),
    },
    models: facts!.models,
    degrade,
    exported: rec.records.filter((r) => r.decision === 'exported' || r.decision === 'approximated').map((r) => ({ what: `x-layers ${r.kind}（${r.id}）`, entities: r.entities, itemModels: r.itemModels, approximations: r.approximations.map((a) => a.feature) })),
    notExported: [
      { what: 'shots（机位与相机动画）', reason: '导出目标没有镜头控制（camera.control 需要客户端 Mod，静态相机属 preview_only）；导出视图使用规范机位，包内 preview 场景的相机不是作品机位' },
      { what: 'environment.sky/ground 颜色', reason: 'preview.environment：只在预览中生效' },
      ...rec.records.filter((r) => r.decision === 'omitted' || r.decision === 'empty').map((r) => ({ what: `x-layers ${r.kind}（${r.id}）`, reason: layerNote(r) })),
      ...(plan.support.mode === 'legacy' ? plan.items.map((it) => ({ what: `x-layers ${it.kind}（${it.ids.join(', ')}）`, reason: `旧版打包器不读取分层（${plan.support.source}），已按 targets.vanillaFx.accept 的 ${it.feature}:omit 省略；包内实体已核对只含展示体` })) : []),
    ],
    resourcePack: r2.json.resourcePack,
    verify: r3.json.summary,
    files,
    toolchain: { studioFx: fx.sha256, agent: AGENT_VERSION },
    verifyCommand: 'verify_package（或 studio-fx verify <package>）',
  };
  writeJson(deliveryFile, delivery);
  run.record({ stage: 'export', target: label, key, cache: 'miss', ok: true, ms: Date.now() - t0 });
  // 后端的 degrade_unused 由 accept_unused 统一给出（来自交付记录，缓存命中时同样出现）
  const backendWarnings = (r1.json.warnings ?? []).filter((w: any) => w.code !== 'degrade_unused').map((w: any) => enrich({ ...w, severity: 'warning' }, ctx));
  return { ok: true, status: 'exported', key, packageDir: run.rel(pkgRoot), delivery, contents: packageContents(run.rel(pkgRoot), delivery, packageFacts(pkgRoot)), diagnostics: [exportReport(delivery), ...(unused ? [layerDiag(unused)] : []), ...notes, ...backendWarnings], cache: 'miss', layerSupport: delivery.layerSupport };
}

/** 导出键的固定部分；目录名 <variant>@<键前 10 位>。report 用同一组字段核对包目录与它的 delivery.json 是否自洽。 */
export function exportKeyParts(o: { view: string; accept: AcceptEntry[]; namespace: string; target: string; studioFx?: string; layerMode?: string }): Record<string, unknown> {
  return { stage: 'export', keyVersion: 3, view: o.view, accept: o.accept.map((a) => ({ feature: a.feature, action: a.action, reason: a.reason })), namespace: o.namespace, target: o.target, studioFx: o.studioFx, layerMode: o.layerMode };
}

/** 键含各层后端报告的输入哈希（层 JSON + 引用资源内容）与结论：改依赖不会命中旧包。 */
export function exportKey(parts: Record<string, unknown>, layers: Pick<LayerRecord, 'scenePointer' | 'id' | 'kind' | 'decision' | 'inputSha256'>[]): string {
  return keyOf({ ...parts, layers: layers.map((r) => [r.scenePointer, r.id, r.kind, r.decision, r.inputSha256 ?? null]) });
}

const layerFacts = (r: any) => [r.scenePointer, r.id, r.kind, r.requested, r.decision, r.inputSha256 ?? null, [...(r.entities ?? [])].sort()];

/** 缓存命中时的复核；返回不一致项（空 = 可以命中）。 */
function recheckHit(run: Run, pkgRoot: string, prev: any, expect: { view: string; accept: AcceptEntry[]; namespace: string; target: string; variant: string; records: LayerRecord[] }): string[] {
  const out: string[] = [];
  if (prev.exportViewSha256 !== expect.view || prev.variant !== expect.variant) out.push('delivery.json（导出视图/变体与本次不符）');
  const diff = acceptDiff(prev.accepted, expect.accept);
  if (diff.onlyRecorded.length || diff.onlyCurrent.length || prev.namespace !== expect.namespace || prev.target !== expect.target) out.push('delivery.json（accepted/namespace/target 与本次 export 配置不符）');
  if (stableStringify((prev.layers ?? []).map(layerFacts)) !== stableStringify(expect.records.map(layerFacts))) out.push('delivery.json（逐层结论与本次后端报告不符）');
  if (!out.length) {
    const i = inspectPackage(run, pkgRoot, prev);
    if (!i.ok) out.push(...i.diagnostics.filter((d) => d.severity === 'error').map((d) => `${d.code}：${d.message.slice(0, 100)}`));
  }
  return out;
}

/** 交付事实摘要（info 诊断）：工具返回值里能直接看到包内实体、模型与各层结论，与 delivery.json 同源。 */
function exportReport(d: any): Diagnostic {
  const layers: LayerRecord[] = Array.isArray(d.layers) ? d.layers : [];
  const text = layers.map((l) => `${l.id}=${l.decision}${l.entities.length ? `（${l.entities.length} 个实体）` : ''}`).join('，');
  return {
    code: 'export_contents', severity: 'info', stage: 'export',
    message: `包内实体 ${d.entities?.total ?? '?'} 个：展示体 ${d.entities?.displays?.length ?? '?'}${layers.length ? `；分层 ${text}` : ''}（分层能力来源：${d.layerSupport?.source ?? '?'}）`,
    layerSupport: d.layerSupport, entities: d.entities, models: d.models, degrade: d.degrade,
    layers: layers.map((l) => ({ id: l.id, kind: l.kind, requested: l.requested, decision: l.decision, inputSha256: l.inputSha256, resources: l.resources, entities: l.entities, itemModels: l.itemModels, approximations: l.approximations.map((a) => a.feature) })),
  };
}

function ensureTmp(p: Project): string {
  const d = p.stateDir('tmp');
  ensureDir(d);
  return d;
}

export function listFiles(dir: string): string[] {
  const out: string[] = [];
  const walk = (d: string) => {
    for (const e of readdirSync(d, { withFileTypes: true }).sort((a, b) => a.name.localeCompare(b.name))) {
      const q = path.join(d, e.name);
      if (e.isDirectory()) walk(q);
      else if (e.isFile()) out.push(rel(dir, q));
    }
  };
  walk(dir);
  return out;
}

export function verifyPackage(run: Run, pkgRel: string): { ok: boolean; checks: Record<string, unknown>; diagnostics: Diagnostic[]; contents: Record<string, unknown> } {
  const pkgRoot = run.project.resolve(pkgRel);
  const delivery = tryReadJson<any>(path.join(pkgRoot, 'delivery.json'));
  if (!delivery) throw new ToolError('not_a_package', `${pkgRel} 下没有 delivery.json`, EXIT.USAGE);
  const i = inspectPackage(run, pkgRoot, delivery);
  return { ok: i.ok, checks: i.checks, diagnostics: i.diagnostics, contents: packageContents(run.rel(pkgRoot), delivery, i.facts) };
}

/** 包的独立复核（只读）：登记文件哈希、多余文件、studio-fx verify、交付说明与包内实际内容逐项核对。 */
export function inspectPackage(run: Run, pkgRoot: string, delivery: any): { ok: boolean; checks: Record<string, unknown>; diagnostics: Diagnostic[]; facts?: PackageFacts } {
  const p = run.project;
  const mismatches: unknown[] = [];
  for (const f of delivery.files ?? []) {
    const abs = path.join(pkgRoot, f.path);
    const got = isFile(abs) ? fileSha256(abs) : 'missing';
    if (got !== f.sha256) mismatches.push({ path: f.path, expected: f.sha256, got });
  }
  const extra = listFiles(pkgRoot).filter((f) => f !== 'delivery.json' && !(delivery.files ?? []).some((x: any) => x.path === f));
  be.requireBackend('studioFx');
  const r = be.studioFx(['verify', path.join(pkgRoot, 'package')], { cwd: p.root });
  const claims = deliveryClaims(pkgRoot, delivery);
  const ok = r.ok && mismatches.length === 0 && extra.length === 0 && claims.problems.length === 0;
  const diags: Diagnostic[] = [];
  for (const m of mismatches) diags.push({ code: 'hash_mismatch', severity: 'error', stage: 'verify', message: `文件被改动：${JSON.stringify(m)}` });
  for (const e of extra) diags.push({ code: 'unexpected_file', severity: 'error', stage: 'verify', message: `包里多了未登记的文件 ${e}` });
  for (const q of claims.problems) diags.push({ code: q.code, severity: 'error', stage: 'verify', message: q.message, suggestion: q.hint });
  if (!r.ok) diags.push(...be.backendErrors(r, 'verify').map((e) => enrich(e, run.diag('export'))));
  return { ok, facts: packageFacts(pkgRoot), checks: { delivery: { files: (delivery.files ?? []).length, mismatches: mismatches.length, extra: extra.length }, layers: claims.checks, studioFxVerify: { ok: r.ok, exitCode: r.exitCode, summary: r.json?.summary }, inGameVerified: false }, diagnostics: diags };
}

/** 交付说明（分层结论、实体、模型、「已省略」）与包内实际内容（播放文件 + 源草稿）逐项核对。 */
function deliveryClaims(pkgRoot: string, delivery: any): { checks: Record<string, unknown>; problems: { code: string; message: string; hint: string }[] } {
  const facts = packageFacts(pkgRoot);
  const problems: { code: string; message: string; hint: string }[] = [];
  if (!facts) return { checks: { checked: false, reason: '读不到 package/effects/*.fxp.json' }, problems: [{ code: 'layer_export_mismatch', message: '读不到包内播放文件，无法核对交付说明', hint: '包结构被改动' }] };
  const sort = (a: string[]) => [...a].sort().join('\n');
  if (delivery.formatVersion >= 2 && Array.isArray(delivery.layers)) {
    const recs = delivery.layers as LayerRecord[];
    for (const q of checkPackage(facts, recs, delivery.entities?.displays?.length, delivery.layerSupport?.mode)) problems.push(q);
    const recorded = [...(delivery.entities?.displays ?? []), ...Object.values<string[]>(delivery.entities?.layers ?? {}).flat()];
    if (sort(recorded) !== sort(facts.entities)) problems.push({ code: 'delivery_claim_mismatch', message: `delivery.json 记录的实体（${recorded.length}）与包内实际实体（${facts.entities.length}：${facts.entities.slice(0, 8).join(', ')}）不一致`, hint: '交付说明与包不符，重新 export' });
    if (sort(delivery.models ?? []) !== sort(facts.models)) problems.push({ code: 'delivery_claim_mismatch', message: '交付说明记录的模型与包内播放文件的 models 不一致', hint: '重新 export' });
    const dg = delivery.degrade;
    if (dg && Array.isArray(dg.applied) && facts.applied) {
      const claimed = dg.applied.filter((a: any) => !(delivery.layerSupport?.mode === 'legacy' && String(a.feature).startsWith('layer.'))).map((a: any) => a.feature);
      if (sort(claimed) !== sort(facts.applied)) problems.push({ code: 'delivery_claim_mismatch', message: `交付说明记录的已应用降级（${claimed.join(', ') || '无'}）与播放文件 notes（${facts.applied.join(', ') || '无'}）不一致`, hint: '说明与实际不符，重新 export' });
    }
    for (const rc of recs) {
      const dl = facts.draftLayers?.find((x) => x.scenePointer === rc.scenePointer);
      const omitted = rc.decision === 'omitted' || rc.decision === 'empty';
      if (!dl) problems.push({ code: 'delivery_claim_mismatch', message: `源草稿里找不到分层 ${rc.scenePointer}（${rc.id}）`, hint: '重新 export' });
      else if (omitted !== (dl.status === 'unexported' || dl.status === 'empty')) problems.push({ code: 'delivery_claim_mismatch', message: `交付说明写分层 ${rc.id} 为 ${rc.decision}，源草稿里它的 status=${dl.status}`, hint: '说明与实际不符，不能交付' });
      else if (rc.inputSha256 && dl.inputSha256 && rc.inputSha256 !== dl.inputSha256) problems.push({ code: 'delivery_claim_mismatch', message: `分层 ${rc.id} 的输入哈希与源草稿不一致`, hint: '重新 export' });
    }
    return { checks: { checked: true, format: 2, entities: facts.entities.length, models: facts.models.length, layers: recs.map((x) => ({ id: x.id, decision: x.decision, entities: x.entities.length })) }, problems };
  }
  // formatVersion 1：没有逐层记录。核对 notExported 里「x-layers … 已省略」是否属实
  const claimed = (Array.isArray(delivery.notExported) ? delivery.notExported : []).filter((x: any) => /^x-layers /.test(String(x?.what)));
  const ids = new Set(claimed.flatMap((x: any) => (/（(.*)）/.exec(String(x.what))?.[1] ?? '').split(/,\s*/)));
  const draftDisplays = facts.draftEntities?.length;
  for (const dl of facts.draftLayers ?? []) {
    if (ids.has(String(dl.id)) && dl.status !== 'unexported') {
      problems.push({ code: 'delivery_claim_mismatch', message: `delivery.json 的 notExported 写分层 ${dl.id} 已省略，但源草稿里它的 status=${dl.status}，包内实体 ${facts.entities.length} 个（${facts.entities.join(', ')}），展示体只有 ${draftDisplays ?? '?'} 个：说明与实际不符`, hint: '旧版 studio-agent 生成的说明不可信：用当前版本重新 export（会按后端报告逐层核对）' });
    }
  }
  if (claimed.length && draftDisplays !== undefined && facts.entities.length > draftDisplays && !problems.length) {
    problems.push({ code: 'delivery_claim_mismatch', message: `delivery.json 声称分层已省略，但包内实体 ${facts.entities.length} 个多于展示体 ${draftDisplays} 个`, hint: '用当前版本重新 export' });
  }
  return { checks: { checked: true, format: delivery.formatVersion ?? 1, entities: facts.entities.length, draftDisplays, claimedOmitted: [...ids].filter(Boolean) }, problems };
}

// ---------------- 版本 ↔ 交付包绑定（report 用，只读） ----------------

export type BindingStatus = 'verified' | 'not_exported' | 'rejected' | 'ambiguous' | 'unverifiable';

export interface BindingProblem { code: string; message: string }

export interface PackageBinding {
  /** verified：恰好一个包逐项对上且独立复核通过；其他取值都不算已导出。 */
  status: BindingStatus;
  package?: string;
  reason: string;
  basis: Record<string, unknown>;
  contents?: Record<string, unknown>;
  candidates: { package: string; ok: boolean; problems: BindingProblem[] }[];
  inGameVerified: false;
}

interface Dep { layer: string; role: string; sha256: string }
const depLine = (d: Dep) => `${d.layer}\0${d.role}\0${d.sha256}`;
const sameDeps = (a: Dep[], b: Dep[]) => a.map(depLine).sort().join('\n') === b.map(depLine).sort().join('\n');
const short12 = (s: unknown) => (typeof s === 'string' ? s.slice(0, 12) : String(s));
const EXPORTED_DECISIONS = new Set(['exported', 'approximated']);
const BUILD_HINT_FX = be.BUILD_HINTS.studioFx;

/** 版本渲染时的分层依赖：便携包清单（哈希须与版本记录一致）里的 references。 */
function versionDependencies(p: Project, rec: Pick<VersionRecord, 'portable' | 'artifactSha256'>): Dep[] | undefined {
  const m = rec.portable?.manifest;
  if (!m) return undefined;
  const abs = path.join(p.root, m);
  const expected = rec.portable?.manifestSha256 ?? rec.artifactSha256?.[m];
  if (!expected || !isFile(abs) || fileSha256(abs) !== expected) return undefined;
  const refs = tryReadJson<any>(abs)?.references;
  if (!Array.isArray(refs)) return undefined;
  return refs.filter((r: any) => r?.layer !== undefined && r?.role && typeof r?.sha256 === 'string').map((r: any) => ({ layer: String(r.layer), role: String(r.role), sha256: String(r.sha256) }));
}

/**
 * 找出与某个渲染版本对应的交付包。只有逐项核对都通过的包才算：
 *   导出视图（版本内容 + 规范机位；纯改机位的版本共用）、变体、当前 export 配置（target/namespace/accept 含原因与 omit 意图）、
 *   逐层记录覆盖版本场景的每条 x-layers、依赖哈希（导出层的资源 = 版本渲染时的依赖；依赖未变时由 studio-fx 重新计算各层 inputSha256 与结论）、
 *   目录名 = 由它自己的 delivery.json 复算的导出键、包内实际实体数 = 版本展示体 + 导出层实例，以及独立复核（文件哈希 + studio-fx verify + 说明与包内容）。
 * 不按目录顺序、时间或单个 contentSha 选择；多个都通过时报 ambiguous。只读：不导出、不建包，临时草稿用完即删。
 */
export function bindPackage(run: Run, rec: VersionRecord): PackageBinding {
  return bindScene(run, rec);
}

/** 未出片也可独立复核当前导出。只取调用方检查过的包目录，不借用历史版本依赖。 */
export function bindCurrentExport(run: Run, variant: string, view: string, candidates: string[]): PackageBinding {
  return bindScene(run, { variant, versionId: 'current', keys: { scene: view, inputs: '' } }, candidates);
}

type BindingScene = Pick<VersionRecord, 'versionId' | 'variant' | 'portable' | 'artifactSha256'> & { keys: Pick<VersionRecord['keys'], 'scene' | 'inputs'> };

function bindScene(run: Run, rec: BindingScene, current?: string[]): PackageBinding {
  const p = run.project;
  const ex = p.manifest.export;
  const binding = (status: BindingStatus, reason: string, basis: Record<string, unknown>, candidates: PackageBinding['candidates'] = [], extra: Partial<PackageBinding> = {}): PackageBinding => ({ status, reason, basis, candidates, inGameVerified: false, ...extra });
  const dir = p.outDir('packages');
  const names = current ?? (isDir(dir) ? readdirSync(dir).filter((n) => !n.includes('.damaged-') && isDir(path.join(dir, n))).sort() : []);
  const cands = names
    .map((n) => ({ n, rel: rel(p.root, p.outDir('packages', n)), root: path.join(dir, n), d: tryReadJson<any>(path.join(dir, n, 'delivery.json')) }))
    .filter((c) => c.n.startsWith(`${rec.variant}@`) || c.d?.variant === rec.variant);
  const basis: Record<string, unknown> = { version: rec.versionId, variant: rec.variant };
  if (!cands.length) return binding('not_exported', `没有变体 ${rec.variant} 的交付包`, basis);

  const sceneFile = p.stateDir(current ? 'export-views' : 'scenes', `${rec.keys.scene.slice(0, 16)}.json`);
  if (!isFile(sceneFile) || fileSha256(sceneFile) !== rec.keys.scene) {
    return binding('unverifiable', `版本 ${rec.versionId} 的合成场景缺失或被改动（.studio-agent/scenes）：无法确定它的导出视图，不能把任何包绑定到它`, basis, cands.map((c) => ({ package: c.rel, ok: false, problems: [{ code: 'missing_scene', message: '版本场景不可用，未核对' }] })));
  }
  const scene = JSON.parse(readFileSync(sceneFile, 'utf8'));
  delete scene.camera;
  const view = sha256(serializeScene(scene, CANONICAL_CAMERA));
  const sceneLayers: any[] = Array.isArray(scene['x-layers']) ? scene['x-layers'] : [];
  const nDisplays = Array.isArray(scene.displays) ? scene.displays.length : 0;
  basis.exportViewSha256 = view;
  basis.intent = ex ? { target: ex.target, namespace: ex.namespace, accept: (ex.accept ?? []).length, layerOmit: [...omittedLayerFeatures(ex.accept)] } : null;

  // 依赖：版本渲染时（便携包清单）与现在（studio validate 重新哈希）
  let vDeps: Dep[] | undefined;
  let depState: 'none' | 'same' | 'changed' | 'unknown' = 'none';
  let depSource = '场景没有 x-layers';
  if (sceneLayers.length) {
    vDeps = versionDependencies(p, rec);
    let cur: Dep[] | undefined;
    let curInputs: string | undefined;
    if (be.toolchain().studio.available) {
      const r = be.studio(['validate', run.rel(sceneFile)], { cwd: p.root });
      if (r.ok && Array.isArray(r.json?.dependencies)) {
        cur = r.json.dependencies.map((d: any) => ({ layer: String(d.layer), role: String(d.role), sha256: String(d.sha256) }));
        curInputs = r.json.inputsSha256;
      }
    }
    if (current && cur) {
      vDeps = cur;
      basis.inputsSha256 = curInputs;
    } else if (!vDeps && cur && curInputs === rec.keys.inputs) vDeps = cur;
    depSource = vDeps ? (rec.portable ? '版本便携包清单 references（渲染时）' : '版本 inputsSha256 与当前依赖一致') : '版本没有可信的渲染时依赖记录（无便携包清单或清单哈希不符），当前依赖也与版本记录不一致或不可读';
    depState = vDeps && cur ? (sameDeps(vDeps, cur) ? 'same' : 'changed') : 'unknown';
  }
  basis.dependencies = { state: depState, source: depSource, ...(vDeps ? { version: vDeps.map((d) => `${d.layer}/${d.role}=${short12(d.sha256)}`) } : {}) };

  const omitSet = omittedLayerFeatures(ex?.accept);
  const fxNow = be.toolchain().studioFx;
  const curFx = fxNow.available ? fxNow.sha256 : undefined;
  const curMode = layerSupport(fxNow.available ? deliveryCaps() : undefined).mode;
  basis.toolchain = { studioFx: curFx ? short12(curFx) : 'unavailable', layerMode: curMode };
  if (!curFx) return binding('unverifiable', `studio-fx 不可用（${fxNow.hint ?? BUILD_HINT_FX}）：无法独立复核任何包，不标为已导出`, basis, cands.map((c) => ({ package: c.rel, ok: false, problems: [{ code: 'unavailable', message: 'studio-fx 不可用，未核对' }] })));
  const keyAgent = (d: any) => exportKey(exportKeyParts({ view: d.exportViewSha256, accept: normAccept(d.accepted), namespace: d.namespace, target: d.target, studioFx: d.toolchain?.studioFx, layerMode: d.layerSupport?.mode }), Array.isArray(d.layers) ? d.layers : []);

  // 第一轮：只读 delivery.json 与版本场景即可判定的项
  const results = cands.map((c) => {
    const problems: BindingProblem[] = [];
    const d = c.d;
    const add = (code: string, message: string) => problems.push({ code, message });
    if (!d) add('delivery_unreadable', 'delivery.json 缺失或不是 JSON');
    else if (d.status !== 'exported') add('not_exported_status', `delivery.json status=${d.status}`);
    else if (!(d.formatVersion >= 2) || !Array.isArray(d.layers)) add('delivery_format_legacy', `formatVersion=${d.formatVersion ?? '?'}：没有逐层记录与导出视图依据（旧版 studio-agent 生成），无法确认它与该版本一致；用当前版本重新 export`);
    else {
      if (d.variant !== rec.variant) add('variant_mismatch', `包是变体 ${d.variant}`);
      if (c.n !== `${d.variant}@${short(keyAgent(d))}`) add('delivery_key_mismatch', `目录名与它自己的 delivery.json 复算出的导出键不符：包被复制/改名，或 delivery.json 被改动，或由不同版本的 studio-agent 生成`);
      if (d.exportViewSha256 !== view) add('content_mismatch', `导出视图 ${short12(d.exportViewSha256)} ≠ 该版本 ${short12(view)}：包来自别的内容（其他版本或改动前/后的内容）`);
      if (!ex) add('intent_mismatch', '项目当前没有 export 配置');
      else {
        if (d.target !== ex.target || d.namespace !== ex.namespace) add('target_mismatch', `包的 target/namespace（${d.target}/${d.namespace}）≠ 当前 ${ex.target}/${ex.namespace}`);
        const diff = acceptDiff(d.accepted, ex.accept);
        if (diff.onlyRecorded.length || diff.onlyCurrent.length) add('intent_mismatch', `targets.vanillaFx.accept 与当前不一致：包多 [${diff.onlyRecorded.join('; ')}]，当前多 [${diff.onlyCurrent.join('; ')}]`);
        else if (stableStringify(normAccept(d.accepted)) !== stableStringify(normAccept(ex.accept))) add('intent_mismatch', 'targets.vanillaFx.accept 条目相同但顺序不同：导出键区分顺序，按当前顺序 export 会得到另一个包（尚未导出）');
      }
      // 当前 export 会用的构建与分层模式：不同则现在导出得到的是另一个包
      if (curFx && d.toolchain?.studioFx !== curFx) add('toolchain_mismatch', `包由另一份 studio-fx 构建（${short12(d.toolchain?.studioFx)} ≠ 当前 ${short12(curFx)}）：重新 export 后再核对`);
      if (d.layerSupport?.mode !== curMode) add('toolchain_mismatch', `包的分层能力模式 ${d.layerSupport?.mode} ≠ 当前 studio-fx 的 ${curMode}`);
      const recs: LayerRecord[] = d.layers;
      if (d.layerSupport?.mode === 'legacy') {
        if (recs.length) add('layer_record_mismatch', 'legacy 包不应有逐层结论');
        const kept = sceneLayers.map((l) => layerFeature(String(l?.kind ?? 'unknown'))).filter((f) => !omitSet.has(f));
        if (kept.length) add('layer_record_mismatch', `旧版打包器不带出分层，但当前意图没有省略 ${[...new Set(kept)].join(', ')}`);
      } else {
        sceneLayers.forEach((l, i) => {
          const ptr = `/x-layers/${i}`;
          const r = recs.filter((x) => x.scenePointer === ptr);
          if (r.length !== 1) return add('layer_record_mismatch', `版本场景的分层 ${ptr}（${l?.id}）在包里有 ${r.length} 条记录`);
          const x = r[0];
          const want = omitSet.has(layerFeature(String(l?.kind))) ? 'omit' : 'export';
          if (x.id !== String(l?.id ?? i) || x.kind !== String(l?.kind)) add('layer_record_mismatch', `${ptr} 记录为 ${x.kind}/${x.id}，版本场景是 ${l?.kind}/${l?.id}`);
          if (x.requested !== want) add('intent_mismatch', `分层 ${x.id}：包按 ${x.requested} 导出，当前意图是 ${want}`);
          if (x.decision === 'omitted' ? x.requested !== 'omit' : EXPORTED_DECISIONS.has(x.decision) ? x.requested !== 'export' : x.decision !== 'empty') add('layer_record_mismatch', `分层 ${x.id}：请求 ${x.requested} 与结论 ${x.decision} 矛盾`);
          if (EXPORTED_DECISIONS.has(x.decision)) {
            const res: Dep[] = (x.resources ?? []).map((q) => ({ layer: x.id, role: q.role, sha256: q.sha256 }));
            if (!vDeps) add('dependencies_unknown', `分层 ${x.id} 已导出，但版本渲染时的依赖无从确认（${depSource}）`);
            else if (!sameDeps(res, vDeps.filter((v) => v.layer === x.id))) add('dependency_mismatch', `分层 ${x.id} 的资源 ${res.map((q) => `${q.role}=${short12(q.sha256)}`).join(', ') || '无'} ≠ 版本渲染时 ${vDeps.filter((v) => v.layer === x.id).map((q) => `${q.role}=${short12(q.sha256)}`).join(', ') || '无'}`);
          } else if (depState !== 'same') {
            add('dependencies_unverifiable', `分层 ${x.id} 为 ${x.decision}，包只记录了后端 inputSha256；${depState === 'changed' ? '版本渲染后依赖已改' : '依赖状态无法确认'}，无法复算版本当时的值`);
          }
        });
        const extra = recs.filter((x) => !sceneLayers.some((_, i) => x.scenePointer === `/x-layers/${i}`));
        if (extra.length) add('layer_record_mismatch', `包记录了版本场景里没有的分层 ${extra.map((x) => x.scenePointer).join(', ')}`);
      }
    }
    return { c, problems };
  });

  // 第二轮：依赖未变时由 studio-fx 按当前意图重新计算各层结论与 inputSha256（与 export 同一调用形状，草稿写临时目录用完即删）
  const needRecompute = results.some((x) => !x.problems.length && x.c.d.layerSupport?.mode !== 'legacy' && x.c.d.layers.length) && depState === 'same';
  if (needRecompute) {
    const re = recomputeLayers(run, sceneFile, scene, ex!);
    for (const x of results) {
      if (x.problems.length || x.c.d.layerSupport?.mode === 'legacy') continue;
      for (const r of x.c.d.layers as LayerRecord[]) {
        const now = re.layers?.find((q: any) => q?.scenePointer === r.scenePointer);
        if (!now) x.problems.push({ code: 'dependencies_unverifiable', message: `无法由 studio-fx 重新计算分层 ${r.id}：${re.reason ?? '后端没有给出该层结论'}` });
        else if (now.inputSha256 !== r.inputSha256) x.problems.push({ code: 'dependency_mismatch', message: `分层 ${r.id} 的 inputSha256 ${short12(r.inputSha256)} ≠ 现在重新计算的 ${short12(now.inputSha256)}（层 JSON 或引用资源已改）` });
        else if (String(now.decision) !== r.decision) x.problems.push({ code: 'layer_record_mismatch', message: `分层 ${r.id}：包里为 ${r.decision}，按当前意图与后端重新计算为 ${now.decision}` });
      }
    }
  }

  // 第三轮：前两轮都通过的包做独立复核，并按版本场景核对包内实际实体
  const checked = results.map(({ c, problems }) => {
    let contents: Record<string, unknown> | undefined;
    if (!problems.length) {
      const i = inspectPackage(run, c.root, c.d);
      for (const d of i.diagnostics.filter((q) => q.severity === 'error')) problems.push({ code: d.code, message: `独立复核失败：${d.message.slice(0, 200)}` });
      if (i.facts) for (const q of checkPackage(i.facts, c.d.layers, nDisplays, c.d.layerSupport?.mode)) problems.push({ code: q.code, message: `按版本场景核对：${q.message.slice(0, 200)}` });
      if (!problems.length) contents = packageContents(c.rel, c.d, i.facts);
    }
    return { package: c.rel, ok: !problems.length, problems, contents };
  });

  const ok = checked.filter((x) => x.ok);
  const LIMIT = 12;
  const listed = checked.slice(0, LIMIT).map((x) => ({ package: x.package, ok: x.ok, problems: x.problems.slice(0, 6) }));
  const out = (status: BindingStatus, reason: string, extra: Partial<PackageBinding> = {}) => binding(status, reason, { ...basis, ...(checked.length > LIMIT ? { candidatesOmitted: checked.length - LIMIT } : {}) }, listed, extra);
  if (ok.length === 1) {
    if (depState === 'changed') basis.notes = ['该版本渲染后分层依赖已改：包对应的是版本渲染时的依赖，不是当前文件；交付当前内容需重新 render + export'];
    return out('verified', `包 ${ok[0].package} 与版本 ${rec.versionId} 逐项对上并通过独立复核（仍未在游戏内验证）`, { package: ok[0].package, contents: ok[0].contents });
  }
  if (ok.length > 1) return out('ambiguous', `有 ${ok.length} 个包都对得上（${ok.map((x) => x.package).join(', ')}），无法唯一确定：不标为已导出`);
  const first = checked.map((x) => `${x.package}：${x.problems[0]?.code}`).slice(0, 4).join('；');
  return out('rejected', `没有与该版本一致的包（${first}）；report 不自动导出，需要时调用 export`);
}

function recomputeLayers(run: Run, sceneFile: string, scene: Record<string, any>, ex: { namespace: string; accept?: AcceptEntry[] }): { layers?: any[]; reason?: string } {
  const p = run.project;
  if (!be.toolchain().studioFx.available) return { reason: 'studio-fx 不可用' };
  const plan = planLayers(scene, normAccept(ex.accept), layerSupport(deliveryCaps()));
  const tmp = mkdtempSync(path.join(ensureTmp(p), 'bind-'));
  try {
    const args = ['from-scene', run.rel(sceneFile), '--out', path.join(tmp, 'source'), '--namespace', ex.namespace];
    if (plan.support.mode === 'reported') args.push('--layer-base', p.stateDir('scenes'));
    if (plan.forward.length) args.push('--accept', plan.forward.join(','));
    const r = be.studioFx(args, { cwd: p.root });
    if (!Array.isArray(r.json?.layers)) return { reason: `studio-fx from-scene 没有返回逐层结论（退出码 ${r.exitCode}）` };
    return { layers: r.json.layers };
  } finally {
    rmSync(tmp, { recursive: true, force: true });
  }
}

// ---------------- versions ----------------

export function listVersions(p: Project): VersionRecord[] {
  const d = p.outDir('versions');
  if (!isDir(d)) return [];
  return readdirSync(d)
    .filter((n) => !n.includes('.damaged-'))
    .map((n) => tryReadJson<VersionRecord>(path.join(d, n, 'version.json')))
    .filter((x): x is VersionRecord => !!x)
    .sort((a, b) => a.versionId.localeCompare(b.versionId));
}

export function findVersion(p: Project, ref: string): VersionRecord {
  const all = listVersions(p);
  if (ref === 'selected') {
    const sel = tryReadJson<{ selected?: string }>(p.outDir('selection.json'));
    if (!sel?.selected) throw new ToolError('nothing_selected', '还没有选定版本：先用 select', EXIT.USAGE);
    ref = sel.selected;
  }
  const exact = all.find((v) => v.versionId === ref);
  if (exact) return exact;
  const pref = all.filter((v) => v.versionId.startsWith(ref) || v.label === ref);
  if (pref.length === 1) return pref[0];
  throw new ToolError(pref.length ? 'ambiguous_version' : 'unknown_version', pref.length ? `"${ref}" 匹配多个版本：${pref.map((v) => v.versionId).join(', ')}` : `找不到版本 "${ref}"（versions 工具列出全部）`, EXIT.USAGE, { candidates: (pref.length ? pref : all).map((v) => v.versionId).slice(0, 20) });
}

export { existsSync };
export { centroid };
