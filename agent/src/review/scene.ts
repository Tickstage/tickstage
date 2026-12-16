import { randomUUID } from 'node:crypto';
import { copyFileSync, mkdirSync, mkdtempSync, renameSync, rmSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import * as be from '../backend.ts';
import { measureTick } from '../iterate-metrics.ts';
import { readPng } from '../png.ts';
import { EXIT, ToolError, readJson } from '../util.ts';
import { checkTicks, diagnostics, type Request, type ReviewResult } from './shared.ts';

type Doc = Record<string, any>;
type Pose = { eye: number[]; target: number[]; fov: number; keyframes?: unknown[] };

function standalone(layer: Doc, durationTicks: number): Doc {
  return {
    version: 1, id: 'review', seed: 1, durationTicks,
    camera: { eye: [0, 3, 6], target: [0, 1, 0], fov: 50 },
    environment: { sky: [.1, .13, .24], ground: [.2, .24, .3], groundY: 0 },
    blocks: [], emitters: [], 'x-layers': [layer],
  };
}

function prepare(r: Request, tmp: string, events: string): Doc {
  const { manifest, project, warnings } = r;
  if (r.model) {
    if (!Object.hasOwn(manifest.models ?? {}, r.model)) throw new ToolError('unknown_model', '没有模型 ' + r.model);
    const spec = manifest.models[r.model];
    const model = readJson<Doc>(project.resolve(spec.bbmodel));
    const anim = model.animations?.find((a: Doc) => a.name === r.clip);
    if (r.clip && !anim) throw new ToolError('unknown_clip', '模型没有动画 ' + r.clip, EXIT.USAGE, { clips: model.animations?.map((a: Doc) => a.name) ?? [] });
    if (spec.materialTracks) warnings.add('独立模型预览不包含 materialTracks 材质轨道');
    const layer = {
      kind: 'model', id: r.model, model: spec.bbmodel, scale: spec.scale ?? 1,
      yawDeg: spec.forward === '-z' ? 180 : 0, play: anim ? [{ animation: r.clip, mode: 'once' }] : [],
    };
    return standalone(layer, anim ? Math.max(1, Math.ceil(anim.length * 20 - 1e-8)) : 40);
  }
  const id = r.fx!;
  if (!Object.hasOwn(manifest.fx ?? {}, id)) throw new ToolError('unknown_fx', '没有特效 ' + id);
  const file = path.join(tmp, 'fx.json');
  const report = be.native('project', ['materialize', project.root, '--fx', id, '--out', file]);
  if (!report.ok) throw new ToolError('invalid_project', '特效物化失败 ' + diagnostics(report.errors).join(', '), EXIT.INVALID, report);
  for (const msg of diagnostics(report.warnings)) warnings.add(msg);
  const data = readJson<Doc>(file);
  if (report.materialTracks) warnings.add('独立特效预览不包含 materialTracks 材质轨道');
  if (report.kind === 'scene') return data;
  if (report.kind === 'vanilla' && data.particles?.length) {
    const position = [0, data.anchor?.yOffset ?? 0, 0];
    writeFileSync(events, JSON.stringify({
      format: 'studio-fx-vanilla-particles', formatVersion: 1,
      events: data.particles.map((p: Doc) => ({ ...p, tick: 0, position })),
    }), { flag: 'wx' });
    warnings.add('原版粒子使用预览贴图，在原点触发一次，预览 40 tick，不含声音');
    return standalone({ kind: 'vanilla-particles', id, events: path.basename(events), seed: r.seed ?? 1 }, 40);
  }
  throw new ToolError('unsupported_fx', id + ' 没有独立画面接口，支持 scene、model 和含粒子的 vanilla');
}

// 用绑定姿态和播放轨道中的位移、缩放估算取景范围。最终是否碰边以渲染像素为准。
function modelCamera(r: Request, layer: Doc): Pose {
  const bb = readJson<Doc>(r.project.resolve(layer.model));
  const min = [Infinity, Infinity, Infinity], max = [-Infinity, -Infinity, -Infinity];
  for (const cube of bb.elements ?? []) {
    if (!cube.from || !cube.to) continue;
    for (let i = 0; i < 3; i++) {
      min[i] = Math.min(min[i], cube.from[i], cube.to[i]);
      max[i] = Math.max(max[i], cube.from[i], cube.to[i]);
    }
  }
  let move = 0, zoom = 1;
  for (const anim of bb.animations ?? []) {
    if (!layer.director && !layer.play?.some((item: Doc) => item.animation === anim.name)) continue;
    for (const track of Object.values<Doc>(anim.animators ?? {})) {
      for (const key of track.keyframes ?? []) for (const p of key.data_points ?? []) {
        const v = [p.x, p.y, p.z].map(Number);
        if (!v.every(Number.isFinite)) continue;
        if (key.channel === 'position') move = Math.max(move, Math.hypot(...v));
        if (key.channel === 'scale') zoom = Math.max(zoom, ...v.map(Math.abs));
      }
    }
  }
  const unit = (layer.scale ?? 1) / 16;
  const sign = layer.yawDeg === 180 ? -1 : 1;
  const center = min.map((lo, i) => (lo + max[i]) * .5 * unit * (i === 1 ? 1 : sign));
  if (!center.every(Number.isFinite)) throw new ToolError('model_bounds', '没有可用于取景的模型立方体');
  const span = min.map((lo, i) => max[i] - lo);
  const radius = Math.max(.25, (Math.hypot(...span) / 2 * zoom + move) * unit);
  const distance = radius * 2.75 / Math.min(1, r.width / r.height);
  return pose(center, distance, 0, span[1] < Math.max(span[0], span[2]) / 2 ? 48 : 12, 50);
}

function pose(target: number[], d: number, yaw: number, elevation: number, fov: number): Pose {
  const a = yaw * Math.PI / 180, b = elevation * Math.PI / 180;
  const direction = [Math.sin(a) * Math.cos(b), Math.sin(b), Math.cos(a) * Math.cos(b)];
  return { target, eye: direction.map((x, i) => target[i] + d * x), fov };
}

function camera(r: Request, scene: Doc, view: string): Pose {
  const source: Pose = scene.camera;
  const shots = r.manifest.preview?.shots ?? {};
  if (Object.hasOwn(shots, view) && shots[view] !== 'source') {
    const shot = shots[view];
    return typeof shot === 'string' ? readJson<Pose>(r.project.resolve(shot)) : shot.camera;
  }
  if (view === 'source' || shots[view] === 'source') return source;
  const { eye, target, fov } = source;
  const distance = Math.hypot(...eye.map((x, i) => x - target[i]));
  if (view === 'orbit') {
    const keyframes = Array.from({ length: 25 }, (_, i) => ({ tick: scene.durationTicks * i / 24, ...pose(target, distance, i * 15, 24, fov) }));
    return { ...pose(target, distance, 0, 24, fov), keyframes };
  }
  if (['front', 'side', 'top'].includes(view)) return pose(target, distance, view === 'side' ? 90 : 0, view === 'top' ? 89.9 : 10, fov);
  throw new ToolError('bad_camera', '没有镜头 ' + view + '，可用 source、front、side、top、orbit 或 preview.shots 中的名称');
}

function batch(r: Request, file: string, scene: Doc, ticks: number[], out: string) {
  writeFileSync(file, JSON.stringify(scene));
  mkdirSync(out);
  const res = be.studio(['png', file, '--at', ticks.join(','), '--out', out, '--size', r.width + 'x' + r.height, '--fps', '20'], { cwd: r.project.root });
  if (!res.ok || !res.json?.ok) {
    const errors = be.backendErrors(res, 'png');
    throw new ToolError(errors[0]?.code ?? 'render_failed', diagnostics(errors).join(', '), EXIT.RUNTIME, { errors });
  }
  for (const msg of diagnostics(res.json.warnings)) r.warnings.add(msg);
  for (const layer of res.json.layers ?? []) for (const msg of diagnostics(layer.limits)) r.warnings.add(msg);
  const files = new Map<number, Doc>();
  for (const f of res.json.files ?? []) files.set(f.tick, f);
  for (const t of ticks) if (!files.has(t)) throw new ToolError('missing_frame', '没有返回 tick ' + t);
  return { files, inputsSha256: res.json.inputsSha256, sceneSha256: res.json.sceneSha256 };
}

export function sceneFrames(r: Request): ReviewResult {
  const tmp = mkdtempSync(path.join(r.dir, 'batch-'));
  // 层引用相对物化场景解析，临时 JSON 必须与隔离副本的清单同级。
  const file = path.join(r.project.root, 'review-' + randomUUID() + '.json');
  const events = file + '.events.json';
  try {
    const scene = prepare(r, tmp, events);
    const isModel = !!r.model || r.manifest.fx[r.fx!].kind === 'model';
    if (isModel) {
      scene.camera = modelCamera(r, scene['x-layers'][0]);
      scene.environment.groundHalfExtent = 0;
      scene.environment.clouds = false;
    }
    if (r.seed !== undefined) scene.seed = r.seed;
    const duration = scene.durationTicks;
    const sample = r.fx && r.manifest.fx[r.fx].kind === 'vanilla' ? 2 : Math.floor(duration / 2);
    const ticks = checkTicks(r.ticks ?? [sample], duration);
    const views = r.views ?? ['source'];
    if (r.video && duration > 2400) throw new ToolError('too_long', '预览视频最多 2400 帧');
    const frames: ReviewResult['frames'] = [], evidence: Doc[] = [];
    let video: string | undefined;
    be.requireBackend('studio');
    if (r.video) be.requireBackend('ffmpeg');
    for (const [index, view] of views.entries()) {
      const shot = { ...scene, camera: camera(r, scene, view) };
      const movie = r.video && !index;
      const samples = movie ? Array.from({ length: duration }, (_, t) => t) : ticks;
      const full = batch(r, file, shot, samples, path.join(tmp, 'full-' + index));
      const bg = { ...shot, blocks: [], emitters: [], displays: [], 'x-layers': [] };
      const moving = shot.camera.keyframes?.length;
      const refs = batch(r, file, bg, moving ? ticks : [ticks[0]], path.join(tmp, 'env-' + index));
      const fixedRef = moving ? undefined : readPng(refs.files.get(ticks[0])!.path);
      const metrics = [];
      for (const tick of ticks) {
        const f = full.files.get(tick)!;
        const ref = fixedRef ?? readPng(refs.files.get(tick)!.path);
        const img = readPng(f.path);
        if (img.width !== r.width || img.height !== r.height) throw new ToolError('bad_output', '静帧尺寸不符');
        const { coverage, border, bbox } = measureTick(tick, img, ref, ref);
        if (f.blank || !coverage) r.warnings.add(view + ' T' + tick + ' 疑似空白帧，未检测到明显前景');
        if (border > 0) r.warnings.add(view + ' T' + tick + ' 前景进入画面边缘 3%，可能切边');
        const dest = path.join(r.dir, index + '-t' + tick + '.png');
        copyFileSync(f.path, dest);
        frames.push({ path: dest, tick, view });
        metrics.push({ tick, sha256: f.sha256, coverage, border, ...(bbox && { bbox }) });
      }
      evidence.push({ view, camera: shot.camera, inputsSha256: full.inputsSha256 ?? null, sceneSha256: full.sceneSha256, metrics });
      if (movie) {
        const seq = path.join(tmp, 'seq');
        mkdirSync(seq);
        for (const tick of samples) renameSync(full.files.get(tick)!.path, path.join(seq, tick + '.png'));
        video = path.join(r.dir, 'preview.mp4');
        const res = be.ffmpeg(['-framerate', '20', '-i', '%d.png', '-c:v', 'libx264', '-pix_fmt', 'yuv420p', '-movflags', '+faststart', video], { cwd: seq });
        if (!res.ok) throw new ToolError('encode_failed', res.stderr.slice(-1000), EXIT.RUNTIME);
      }
    }
    return {
      frames, warnings: [], durationTicks: duration, seed: scene.seed, evidence,
      ...(r.model ? { model: r.model, clip: r.clip ?? null } : { fx: r.fx }),
      ...(video && { video, videoView: views[0], videoFrames: duration }),
    };
  } finally {
    rmSync(file, { force: true });
    rmSync(events, { force: true });
    rmSync(tmp, { recursive: true, force: true });
  }
}
