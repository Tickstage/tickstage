import { synchronous } from '../synchronous.ts';
import { TICKS_PER_SECOND } from '../types.ts';
import type { Vec3 } from '../types.ts';
import { LIMITS } from '../validate.ts';
import { checkId, checkObject, invalid, uuid, vec } from './model-common.ts';

type Channel = 'position' | 'rotation' | 'scale';
type Interpolation = 'linear' | 'step' | 'catmullrom';
type Key = [tick: number, value: Vec3, interpolation?: Interpolation];

export interface ClipWriter {
  /** 绝对整 tick，允许在片段长度 D 放置结束键。重复调用可追加不同时间的键。 */
  track(bone: string, channel: Channel, keys: Key[]): ClipWriter;
  /** 闭区间采样，步长为正整 tick。最后一步不足 step 时也精确取到终点，fraction 为 1。 */
  sample(bone: string, channel: Channel, range: [number, number], step: number,
    fn: (tick: number, fraction: number) => Vec3): ClipWriter;
}

type Track = { bone: string; channel: Channel; path: string; keys: Map<number, Key> };

// 仅在写 bbmodel 时转换一次。原生采样会恢复这三个分量的符号，再叠加绑定姿态。
// 直接保留欧拉角的累计度数，避免四元数最短弧或取模抹去圈数。
function frame(track: Track, [tick, [x, y, z], interpolation = 'linear']: Key) {
  const { path, channel } = track;
  if (channel !== 'scale' && x !== 0) x = -x;
  if (channel === 'rotation' && y !== 0) y = -y;
  return { uuid: uuid(`${path}/${tick}`), channel, time: tick / TICKS_PER_SECOND, interpolation, data_points: [{ x, y, z }] };
}

export function makeClip(model: string, id: string, duration: number, options: { loop?: boolean }) {
  const path = `${model}/clip/${id}`;
  checkObject(path, options);
  const { loop = false } = options;
  if (typeof loop !== 'boolean') invalid(path + '/loop', '需要布尔值');
  if (!Number.isInteger(duration) || duration < 1 || duration > LIMITS.maxDurationTicks) {
    invalid(path + '/durationTicks', `需要 1..${LIMITS.maxDurationTicks} 的整 tick`);
  }

  const tracks = new Map<string, Track>();
  let baked = false;
  function getTrack(bone: string, channel: Channel): Track {
    if (baked) invalid(path, '动画已烘焙');
    const key = `${path}/${bone}/${channel}`;
    checkId(key, bone);
    if (!['position', 'rotation', 'scale'].includes(channel)) invalid(key, '未知动画通道');
    if (!tracks.has(key)) tracks.set(key, { bone, channel, path: key, keys: new Map() });
    return tracks.get(key)!;
  }
  function checkTick(track: Track, tick: number) {
    if (!Number.isInteger(tick) || tick < 0 || tick > duration) {
      invalid(`${track.path}/${tick}`, `需要 0..${duration} 的整 tick`);
    }
  }
  function append(track: Track, tick: number, value: Vec3, interp: Interpolation = 'linear') {
    const at = `${track.path}/${tick}`;
    if (track.keys.has(tick)) invalid(at, '关键帧重复');
    // 对齐 studio_model::limits::MAX_KEYFRAMES_PER_CHANNEL
    if (track.keys.size >= 4096) invalid(at, '每通道最多 4096 个关键帧');
    if (!['linear', 'step', 'catmullrom'].includes(interp)) invalid(at, '未知插值方式');
    track.keys.set(tick, [tick, vec(at, value), interp]);
  }

  const writer: ClipWriter = {
    track(bone, channel, keys) {
      const track = getTrack(bone, channel);
      if (!Array.isArray(keys) || keys.length === 0) invalid(track.path, '至少需要一个关键帧');
      for (const [i, key] of keys.entries()) {
        if (!Array.isArray(key) || key.length < 2 || key.length > 3) invalid(`${track.path}/keys[${i}]`, '需要 [tick, Vec3, 插值方式?]');
        checkTick(track, key[0]);
        append(track, ...key);
      }
      return writer;
    },
    sample(bone, channel, range, step, fn) {
      const track = getTrack(bone, channel);
      if (!Array.isArray(range) || range.length !== 2) invalid(track.path, '需要 [起始 tick, 结束 tick]');
      const [start, end] = range;
      checkTick(track, start);
      checkTick(track, end);
      if (start >= end) invalid(track.path, '采样起点应早于终点');
      if (!Number.isSafeInteger(step) || step <= 0) invalid(track.path + '/step', '步长应为正整 tick');
      for (let tick = start; ; tick = Math.min(tick + step, end)) {
        let value: Vec3;
        try {
          value = synchronous('clip.sample', fn(tick, (tick - start) / (end - start)));
        } catch (cause) {
          invalid(`${track.path}/${tick}`, `采样失败：${String(cause)}`, cause);
        }
        append(track, tick, value);
        if (tick === end) break;
      }
      return writer;
    },
  };

  function bake(bones: ReadonlyMap<string, { uuid: string }>) {
    baked = true;
    if (!tracks.size) invalid(path, '动画至少需要一个轨道');
    const animators: Record<string, { name: string; type: 'bone'; keyframes: ReturnType<typeof frame>[] }> = {};
    for (const track of tracks.values()) {
      const bone = bones.get(track.bone);
      if (!bone) invalid(track.path, '骨骼不存在');
      const animator = animators[bone.uuid] ??= { name: track.bone, type: 'bone', keyframes: [] };
      for (const key of track.keys.values()) animator.keyframes.push(frame(track, key));
    }
    for (const a of Object.values(animators)) {
      a.keyframes.sort((l, r) => l.time - r.time || (l.channel === r.channel ? 0 : l.channel < r.channel ? -1 : 1));
    }
    return { name: id, uuid: uuid(path), loop: loop ? 'loop' : 'once', length: duration / TICKS_PER_SECOND, snapping: TICKS_PER_SECOND, animators };
  }
  return { writer, bake };
}
