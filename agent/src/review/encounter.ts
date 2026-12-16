import { copyFileSync } from 'node:fs';
import path from 'node:path';
import { DIRECT_LIMITS, type DirectArgs } from '../combat-direct.ts';
import { scan, type ReplayIndex } from '../combat-replay.ts';
import { CombatProject } from '../combat-project.ts';
import { callTool, toolEnv } from '../tools.ts';
import { EXIT, ToolError, fileSha256, readJson } from '../util.ts';
import { checkTicks, diagnostics, type Request, type ReviewResult } from './shared.ts';

interface Event {
  tick: number;
  actor: string;
  ability: string;
  type: string;
}

export function locate(events: Iterable<Event>, spec: string): Event {
  const parts = spec.split(':');
  const [actor, ability, kind, nth] = parts;
  if (parts.length !== 4 || !actor || !ability || !kind || !/^[1-9]\d*$/.test(nth) || !Number.isSafeInteger(Number(nth))) {
    throw new ToolError('bad_event', 'event 应为 actor:ability:kind:nth，nth 从 1 开始');
  }
  let matches = 0;
  const ticks = [];
  for (const event of events) {
    if (event.actor !== actor || event.ability !== ability || event.type !== kind) continue;
    if (++matches === Number(nth)) return event;
    if (ticks.length < 20) ticks.push(event.tick);
  }
  throw new ToolError('event_not_found', '没有事件 ' + spec, EXIT.USAGE, { matches, ticks });
}

export function encounterFrames(r: Request): ReviewResult {
  const env = toolEnv(r.project.root);
  const { director, defaults, encounterId } = CombatProject.open(env.cwd, env.ws, r.encounter).manifest;
  if (!director || !Object.keys(director.shots).length) throw new ToolError('missing_director', '遭遇预览需要 preview.director 和至少一个镜头');
  const shot = defaults?.shot && Object.hasOwn(director.shots, defaults.shot) ? defaults.shot : Object.keys(director.shots)[0];
  const views = r.views ?? [shot];
  const call = (name: string, args: Record<string, unknown>) => {
    const result = callTool(name, { project: '.', encounter: encounterId, ...args }, env);
    const data = result.data as Record<string, any>;
    if (result.exitCode || !data.ok) {
      const errors = data.errors ?? data.diagnostics ?? [];
      throw new ToolError(errors[0]?.code ?? 'review_failed', name + ' 失败 ' + diagnostics(errors).join(', '), result.exitCode, { errors, status: data.status });
    }
    for (const msg of diagnostics([...(data.warnings ?? []), ...(data.deps?.diagnostics ?? [])])) r.warnings.add(msg);
    return data;
  };
  const sim = call('encounter_simulate', r.seed === undefined ? {} : { seed: r.seed });
  const runDir = path.dirname(r.project.resolve(sim.replay.file));
  const index = readJson<ReplayIndex>(path.join(runDir, 'index.json'));
  const duration = index.durationTicks;
  const event = r.event ? locate(scan(runDir, index.arrays.events, 0, duration), r.event) : undefined;
  const start = event?.tick ?? 0;
  const run = readJson<{ materialized: { file: string } }>(path.join(runDir, 'run.json'));
  const { arena } = readJson<{ arena: { center: number[]; radius?: number; width?: number; depth?: number } }>(
    r.project.resolve(run.materialized.file),
  );
  const radius = arena.radius ?? Math.hypot(arena.width ?? 0, arena.depth ?? 0) / 2;
  const ticks = checkTicks((r.ticks ?? [0]).map(t => t + start), duration);
  const generated = (view: string): NonNullable<DirectArgs['camera']> => {
    if (view === 'overview' || view === 'auto') return { label: view, mode: view };
    if (view === 'follow' && event) return { label: view, mode: view, actor: event.actor };
    if (!['front', 'side', 'top', 'orbit'].includes(view)) throw new ToolError('bad_camera', '未知遭遇镜头 ' + view, EXIT.USAGE, { shots: Object.keys(director.shots) });
    const [x, y, z] = arena.center;
    return {
      mode: 'orbit', label: view, yaw: view === 'side' ? 90 : 0,
      height: view === 'top' ? 89 : 18, orbitSpeed: view === 'orbit' ? 24 : 0,
      distance: (event ? 10 : Math.max(10, radius * 2.5)) / Math.min(1, r.width / r.height),
      ...(event ? { actor: event.actor } : { target: [x, y + 1, z] }),
    };
  };
  // 预设镜头保留原始轨道。自动生成的机位按同一回放刻分组，避免重复模拟。
  const groups: { names: string[]; args: Partial<DirectArgs> }[] = [];
  const builtins = [];
  for (const name of views) {
    if (Object.hasOwn(director.shots, name)) groups.push({ names: [name], args: { shot: name } });
    else builtins.push(name);
  }
  while (builtins.length) {
    const names = builtins.splice(0, DIRECT_LIMITS.maxTakes);
    groups.push({ names, args: { shot, cameras: names.map(generated), segments: [], hud: false } });
  }
  const common = { run: sim.runId, output: { width: r.width, height: r.height, fps: 20 } };
  const frames: ReviewResult['frames'] = [], evidence = [];
  for (const { names, args } of groups) for (const tick of ticks) {
    const data = call('encounter_direct', { ...common, ...args, mode: 'still', tick });
    for (const [i, view] of names.entries()) {
      const take = data.takes?.[i];
      if (!take?.image || take.tick !== tick || take.width !== r.width || take.height !== r.height) throw new ToolError('missing_frame', view + ' T' + tick + ' 导演静帧缺失或不匹配');
      const v = take.visibility;
      if (v?.blank || v?.visible === 0) r.warnings.add(view + ' T' + tick + ' 疑似空白帧或主体不可见');
      else if (v?.visible < v?.subjects) r.warnings.add(view + ' T' + tick + ' 部分主体不可见，可能遮挡或切边');
      const dest = path.join(r.dir, views.indexOf(view) + '-t' + tick + '.png');
      copyFileSync(r.project.resolve(take.image), dest);
      frames.push({ path: dest, tick, view });
      const actors = take.actors ? { ...take.actors, errors: take.actors.errors ?? [] } : null;
      evidence.push({ view, tick, sha256: fileSha256(dest), camera: take.camera, visibility: v ?? null, actors, cache: take.cache });
    }
  }
  frames.sort((a, b) => views.indexOf(a.view) - views.indexOf(b.view));
  const result: ReviewResult = {
    frames, warnings: [], evidence, encounter: encounterId, runId: sim.runId, seed: sim.seed,
    durationTicks: duration, replaySha256: index.replay.sha256, digest: sim.outcome.digest,
    ...(event && { event, eventTick: start }),
  };
  if (r.video) {
    const view = views[0];
    const args = Object.hasOwn(director.shots, view) ? { shot: view } : { shot, camera: generated(view), segments: [], hud: false };
    // 导演的 toTick 含端点，回放最后一帧是 durationTicks - 1。
    const range = ticks.length > 1 ? { fromTick: Math.min(...ticks), toTick: Math.max(...ticks) }
      : event || r.ticks ? { fromTick: Math.max(0, ticks[0] - 8), toTick: Math.min(duration - 1, ticks[0] + 48) }
      : { fromTick: 0, toTick: duration - 1 };
    const data = call('encounter_direct', { ...common, ...args, mode: 'render', range, autoSlowmo: false, slowmo: [] });
    const take = data.takes?.[0];
    if (!take?.video?.file) throw new ToolError('missing_video', '导演没有返回视频');
    if (take.video.verified !== true) r.warnings.add('导演没有确认视频解码帧数');
    for (const msg of diagnostics(take.diagnostics?.top)) r.warnings.add(msg);
    const video = path.join(r.dir, 'preview.mp4');
    copyFileSync(r.project.resolve(take.video.file), video);
    Object.assign(result, { video, videoView: view, range, videoFrames: take.video.frames, videoVerified: take.video.verified ?? null });
  }
  return result;
}
