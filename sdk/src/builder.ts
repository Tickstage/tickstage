import { synchronous } from './synchronous.ts';
import { unwrapEuler } from './display.ts';
import { clamp } from './math.ts';
import { Rig, RigNode } from './rig.ts';
import type { RigOptions } from './rig.ts';
import { Rng } from './rng.ts';
import { sourceFromStack } from './source.ts';
import { TICKS_PER_SECOND } from './types.ts';
import type { Block, Camera, Display, DisplayKey, DisplayPose, Ease, Emitter, EmitterKind, Environment, MotionKey, RGB, Scene, SceneIssue, Vec3 } from './types.ts';

export type Val<T> = T | ((t: number) => T);

export interface EmitterProps {
  position?: Vec3;
  color?: RGB;
  count?: number;
  radius?: number;
  speed?: number;
  lifetime?: number;
  size?: number;
  gravity?: number;
  id?: string;
  drag?: number;
  collide?: boolean;
  bounce?: number;
  friction?: number;
  axis?: Vec3;
  spin?: number;
  rise?: number;
  arms?: number;
  colorEnd?: RGB;
  sizeEnd?: number;
  alphaEnd?: number;
  attach?: string | DisplayTrack | RigNode;
  motion?: MotionKey[];
}

export interface EmitOptions extends EmitterProps {
  start: number;
  end?: number;
  duration?: number;
}

type Animatable = 'color' | 'count' | 'radius' | 'speed' | 'lifetime' | 'size' | 'gravity' | 'spin' | 'rise' | 'colorEnd' | 'sizeEnd' | 'alphaEnd';

export type AnimateOptions = Omit<EmitterProps, Animatable | 'position' | 'motion'> & {
  start: number;
  end: number;
  position?: Val<Vec3>;
  keys?: number;
  ease?: Ease;
  segments?: number;
} & { [K in Animatable]?: Val<NonNullable<EmitterProps[K]>> };

export const EMITTER_DEFAULTS = {
  position: [0, 0, 0] as Vec3,
  color: [1, 1, 1] as RGB,
  count: 2,
  radius: 0.5,
  speed: 0.1,
  lifetime: 30,
  size: 0.15,
  gravity: 0,
};

const EXTENSION_KEYS = ['id', 'drag', 'collide', 'bounce', 'friction', 'axis', 'spin', 'rise', 'arms', 'colorEnd', 'sizeEnd', 'alphaEnd', 'attach', 'motion'] as const;

export interface PhaseInfo {
  name: string;
  start: number;
  end: number;
}

export class Phase implements PhaseInfo {
  readonly name: string;
  readonly start: number;
  readonly end: number;
  constructor(name: string, start: number, end: number) {
    this.name = name;
    this.start = start;
    this.end = end;
  }
  get length(): number {
    return this.end - this.start;
  }
  at(frac: number): number {
    return Math.round(this.start + this.length * frac);
  }
  every(step: number, fn: (tick: number, i: number, frac: number) => void): void {
    const n = Math.max(1, Math.ceil(this.length / step));
    for (let i = 0; i < n; i++) synchronous('phase.every', fn(Math.round(this.start + i * step), i, n === 1 ? 0 : i / (n - 1)));
  }
}

function callerSource(): string | undefined {
  return sourceFromStack(new Error().stack);
}

export interface DisplayOptions {
  color: RGB;
  size?: Vec3;
  keyframes?: DisplayKey[];
}

export interface PathOptions {
  step?: number;
  keys?: number;
  ease?: Ease;
  unwrap?: boolean;
}

export class DisplayTrack {
  readonly id: string;
  readonly color: RGB;
  readonly size?: Vec3;
  readonly keyframes: DisplayKey[] = [];
  readonly keySources: (string | undefined)[] = [];

  constructor(id: string, color: RGB, size?: Vec3) {
    this.id = id;
    this.color = color;
    this.size = size;
  }

  get lastTick(): number | undefined {
    return this.keyframes.at(-1)?.tick;
  }

  key(tick: number, pose: DisplayPose, ease?: Ease): this {
    return this.push(tick, pose, ease, callerSource());
  }

  hold(tick: number, ease?: Ease): this {
    const last = this.keyframes.at(-1);
    if (!last) throw new Error(`display "${this.id}": hold() 之前需要至少一个关键帧`);
    return this.push(tick, last, ease, callerSource());
  }

  path(start: number, end: number, fn: (t: number) => DisplayPose, o: PathOptions = {}): this {
    const src = callerSource();
    const span = end - start;
    const n = Math.max(2, Math.round(o.keys ?? Math.ceil(Math.abs(span) / Math.max(1e-6, o.step ?? 4)) + 1));
    for (let j = 0; j < n; j++) {
      const t = j / (n - 1);
      const tick = start + span * t;
      const pose = synchronous('display.path', fn(t));
      const prev = this.keyframes.at(-1);
      if (prev && r(prev.tick) === r(tick)) {
        this.keyframes.pop();
        this.keySources.pop();
      }
      const before = this.keyframes.at(-1);
      const rotation = pose.rotation && before?.rotation && o.unwrap !== false ? unwrapEuler(before.rotation, pose.rotation) : pose.rotation;
      this.push(tick, { ...pose, rotation }, j < n - 1 ? o.ease : undefined, src);
    }
    return this;
  }

  append(tick: number, pose: DisplayPose, source: string | undefined): this {
    return this.push(tick, pose, undefined, source);
  }

  private push(tick: number, pose: DisplayPose, ease: Ease | undefined, source: string | undefined): this {
    const k: DisplayKey = { tick, translation: [...pose.translation] };
    if (pose.rotation) k.rotation = [...pose.rotation];
    if (pose.scale) k.scale = [...pose.scale];
    if (ease && ease !== 'linear') k.ease = ease;
    this.keyframes.push(k);
    this.keySources.push(source);
    return this;
  }
}

export class SceneBuilder {
  readonly id: string;
  readonly seed: number;
  readonly duration: number;
  readonly rng: Rng;
  readonly phases: PhaseInfo[] = [];

  private cam?: Camera;
  private env?: Environment;
  private blocks: Block[] = [];
  private emitters: Emitter[] = [];
  private displays: DisplayTrack[] = [];
  private rigList: Rig[] = [];
  private notes: SceneIssue[] = [];
  readonly blockSources: (string | undefined)[] = [];
  readonly emitterSources: (string | undefined)[] = [];
  readonly displaySources: (string | undefined)[] = [];
  private dropped = 0;
  private droppedSource?: string;
  private clamped = 0;
  private clampedSource?: string;

  constructor(id: string, seed: number, durationTicks: number, rng: Rng) {
    this.id = id;
    this.seed = seed;
    this.duration = durationTicks;
    this.rng = rng;
  }

  get emitterCount(): number {
    return this.emitters.length;
  }

  get displayCount(): number {
    return this.displays.length + this.rigList.reduce((n, r) => (r.report ? n : n + r.partCount), 0);
  }

  get rigs(): readonly Rig[] {
    return this.rigList;
  }

  get displayTracks(): readonly DisplayTrack[] {
    return this.displays;
  }

  seconds(s: number): number {
    return Math.round(s * TICKS_PER_SECOND);
  }

  beat(bpm: number): number {
    return (60 * TICKS_PER_SECOND) / bpm;
  }

  camera(c: Camera): this {
    this.cam = { eye: [...c.eye], target: [...c.target], fov: c.fov };
    if (c.keyframes) this.cam.keyframes = c.keyframes.map((k) => ({ ...k, eye: [...k.eye], target: [...k.target] }));
    return this;
  }

  environment(e: Environment): this {
    this.env = { sky: this.col(e.sky), ground: this.col(e.ground) };
    if (e.groundY !== undefined) this.env.groundY = e.groundY;
    if (e.timeOfDay !== undefined) this.env.timeOfDay = e.timeOfDay;
    if (e.gamma !== undefined) this.env.gamma = e.gamma;
    if (e.clouds !== undefined) this.env.clouds = e.clouds;
    if (e.groundMaterial !== undefined) this.env.groundMaterial = e.groundMaterial;
    if (e.groundHalfExtent !== undefined) this.env.groundHalfExtent = e.groundHalfExtent;
    return this;
  }

  block(b: Block): this {
    const out: Block = { position: [...b.position], size: [...b.size], color: this.col(b.color) };
    if (b.id !== undefined) out.id = b.id;
    if (b.collide !== undefined) out.collide = b.collide;
    if (b.lightEmission !== undefined) out.lightEmission = b.lightEmission;
    this.blocks.push(out);
    this.blockSources.push(callerSource());
    return this;
  }

  box(min: Vec3, max: Vec3, color: RGB, extra: Pick<Block, 'id' | 'collide' | 'lightEmission'> = {}): this {
    return this.block({
      position: [(min[0] + max[0]) / 2, (min[1] + max[1]) / 2, (min[2] + max[2]) / 2],
      size: [Math.abs(max[0] - min[0]), Math.abs(max[1] - min[1]), Math.abs(max[2] - min[2])],
      color,
      ...extra,
    });
  }

  display(id: string, o: DisplayOptions): DisplayTrack {
    const d = new DisplayTrack(id, this.col(o.color), o.size ? [...o.size] : undefined);
    for (const k of o.keyframes ?? []) d.key(k.tick, k, k.ease);
    this.displays.push(d);
    this.displaySources.push(callerSource());
    return d;
  }

  rig(id: string, opts: RigOptions = {}): Rig {
    if (this.rigList.some((r) => r.id === id)) {
      this.notes.push({ code: 'rig_duplicate_id', severity: 'error', path: `rigs.${id}`, message: `rig id "${id}" 重复`, source: callerSource() });
    }
    const r = new Rig(this, id, opts, callerSource());
    this.rigList.push(r);
    return r;
  }

  bakedDisplay(id: string, color: RGB, size: Vec3, source: string | undefined): DisplayTrack {
    const sz = size[0] === 1 && size[1] === 1 && size[2] === 1 ? undefined : ([...size] as Vec3);
    const d = new DisplayTrack(id, this.col(color), sz);
    this.displays.push(d);
    this.displaySources.push(source);
    return d;
  }

  finalize(): this {
    for (const r of this.rigList) {
      if (r.report) continue;
      r.bake();
      this.notes.push(...r.issues);
    }
    return this;
  }

  phase(name: string, start: number, end: number, fn?: (ph: Phase) => void): Phase {
    const ph = new Phase(name, Math.round(start), Math.round(end));
    if (ph.end <= ph.start || ph.start < 0 || ph.end > this.duration) {
      this.notes.push({
        code: 'phase_range',
        severity: 'error',
        path: `phases[${this.phases.length}]`,
        message: `阶段 "${name}" 范围 [${ph.start},${ph.end}) 非法或超出 durationTicks=${this.duration}`,
        source: callerSource(),
      });
    }
    this.phases.push({ name: ph.name, start: ph.start, end: ph.end });
    if (fn) synchronous('scene.phase', fn(ph));
    return ph;
  }

  emit(kind: EmitterKind, o: EmitOptions): this {
    const start = Math.round(o.start);
    const end = Math.round(o.end ?? o.start + (o.duration ?? 1));
    const count = r(o.count ?? EMITTER_DEFAULTS.count);
    if (!(count > 0) || end <= start) {
      if (Number.isFinite(count) && Number.isFinite(end - start)) {
        this.dropped++;
        this.droppedSource ??= callerSource();
        return this;
      }
    }
    const d = EMITTER_DEFAULTS;
    const e: Emitter = {
      kind,
      start,
      end,
      position: [...(o.position ?? d.position)],
      color: this.col(o.color ?? d.color),
      count,
      radius: o.radius ?? d.radius,
      speed: o.speed ?? d.speed,
      lifetime: Math.max(1, Math.round(o.lifetime ?? d.lifetime)),
      size: o.size ?? d.size,
      gravity: o.gravity ?? d.gravity,
    };
    for (const k of EXTENSION_KEYS) {
      const v = o[k];
      if (v === undefined) continue;
      if (k === 'colorEnd') e.colorEnd = this.col(v as RGB);
      else if (k === 'attach') {
        if (v instanceof RigNode) {
          if (v.displayId) e.attach = v.displayId;
          else {
            this.notes.push({
              code: 'rig_attach_no_geometry',
              severity: 'error',
              path: `emitters[${this.emitters.length}].attach`,
              message: `attach 指向 rig 分组节点 "${v.rig.id}.${v.id}"，它没有展示体`,
              hint: '挂到该节点下的某个 rig.part，或用 node.pointAt(tick) 求世界坐标后写成 motion',
              source: callerSource(),
            });
            e.attach = `${v.rig.id}.${v.id}`;
          }
        } else e.attach = typeof v === 'string' ? v : (v as DisplayTrack).id;
      }
      else if (k === 'axis') e.axis = [...(v as Vec3)];
      else if (k === 'motion') e.motion = (v as MotionKey[]).map((m) => ({ ...m, offset: [...m.offset] }));
      else (e as unknown as Record<string, unknown>)[k] = v;
    }
    this.emitters.push(e);
    this.emitterSources.push(callerSource());
    return this;
  }

  ring(o: EmitOptions): this {
    return this.emit('ring', o);
  }
  burst(o: EmitOptions): this {
    return this.emit('burst', o);
  }
  spiral(o: EmitOptions): this {
    return this.emit('spiral', o);
  }
  trail(o: EmitOptions): this {
    return this.emit('trail', o);
  }

  animate(kind: EmitterKind, o: AnimateOptions): this {
    const start = Math.round(o.start);
    const end = Math.round(o.end);
    const total = end - start;
    if (total <= 0) return this.emit(kind, { start, end });
    const fnKeys = (Object.keys(o) as (keyof AnimateOptions)[]).filter((k) => k !== 'position' && typeof o[k] === 'function');
    const segs = Math.max(1, Math.min(total, Math.round(o.segments ?? (fnKeys.length ? 4 : 1))));
    const keys = Math.max(2, Math.round(o.keys ?? 12));
    const at = <T>(v: Val<T> | undefined, t: number): T | undefined => (typeof v === 'function' ? synchronous('emitter', (v as (t: number) => T)(t)) : v);
    const pos = (t: number): Vec3 => at(o.position, t) ?? EMITTER_DEFAULTS.position;
    const moving = typeof o.position === 'function';
    const { start: _s, end: _e, position: _p, keys: _k, ease: _ea, segments: _sg, ...rest } = o;

    for (let i = 0; i < segs; i++) {
      const s0 = Math.round(start + (i * total) / segs);
      const s1 = Math.round(start + ((i + 1) * total) / segs);
      const t0 = (s0 - start) / total;
      const t1 = (s1 - start) / total;
      const mid = (t0 + t1) / 2;
      const props: EmitOptions = { start: s0, end: s1 };
      for (const [k, v] of Object.entries(rest)) (props as unknown as Record<string, unknown>)[k] = at(v as Val<unknown>, mid);
      if (rest.id !== undefined && segs > 1) props.id = `${rest.id}.${i}`;
      const origin = pos(t0);
      props.position = origin;
      if (moving) {
        const n = Math.max(2, Math.round((keys - 1) / segs) + 1);
        props.motion = [];
        for (let j = 0; j < n; j++) {
          const f = j / (n - 1);
          const p = pos(t0 + (t1 - t0) * f);
          props.motion.push({ tick: r(s0 + (s1 - s0) * f), offset: [p[0] - origin[0], p[1] - origin[1], p[2] - origin[2]], ease: o.ease ?? 'linear' });
        }
      }
      this.emit(kind, props);
    }
    return this;
  }

  repeat(start: number, times: number, interval: number, fn: (tick: number, i: number, frac: number) => void): this {
    for (let i = 0; i < times; i++) synchronous('scene.repeat', fn(Math.round(start + i * interval), i, times === 1 ? 0 : i / (times - 1)));
    return this;
  }

  private col(c: RGB): RGB {
    const out: RGB = [c[0], c[1], c[2]];
    for (let i = 0; i < 3; i++) {
      const x = out[i];
      if (Number.isFinite(x) && (x < 0 || x > 1)) {
        out[i] = clamp(x);
        this.clamped++;
        this.clampedSource ??= callerSource();
      }
    }
    return out;
  }

  issues(): SceneIssue[] {
    this.finalize();
    const out = [...this.notes];
    if (!this.cam) {
      out.push({ code: 'missing_camera', severity: 'error', path: 'camera', message: '未设置相机', hint: '调用 s.camera({eye,target,fov})' });
    }
    if (!this.env) {
      out.push({ code: 'missing_environment', severity: 'error', path: 'environment', message: '未设置环境', hint: '调用 s.environment({sky,ground})' });
    }
    if (this.dropped > 0) {
      out.push({
        code: 'emitter_dropped',
        severity: 'warning',
        path: 'emitters',
        message: `${this.dropped} 个发射器因 count<=0 或 end<=start（取整后）被丢弃`,
        source: this.droppedSource,
      });
    }
    if (this.clamped > 0) {
      out.push({
        code: 'color_clamped',
        severity: 'warning',
        path: '',
        message: `${this.clamped} 个颜色分量超出 0..1，已截断`,
        source: this.clampedSource,
      });
    }
    return out;
  }

  toScene(meta?: unknown): Scene {
    this.finalize();
    const cam = this.cam ?? { eye: [0, 0, 0] as Vec3, target: [0, 0, 0] as Vec3, fov: 0 };
    const env = this.env ?? { sky: [0, 0, 0] as RGB, ground: [0, 0, 0] as RGB };
    const camera: Camera = { eye: r3(cam.eye), target: r3(cam.target), fov: r(cam.fov) };
    if (cam.keyframes) {
      camera.keyframes = cam.keyframes.map((k) => ({ tick: r(k.tick), eye: r3(k.eye), target: r3(k.target), fov: r(k.fov), ...(k.ease ? { ease: k.ease } : {}) }));
    }
    const environment: Environment = { ...env, sky: r3(env.sky), ground: r3(env.ground) };
    if (env.groundY !== undefined) environment.groundY = r(env.groundY);
    const scene: Scene = {
      version: 1,
      id: this.id,
      seed: this.seed,
      durationTicks: this.duration,
      camera,
      environment,
      blocks: this.blocks.map((b) => ({ ...b, position: r3(b.position), size: r3(b.size), color: r3(b.color) })),
      emitters: this.emitters.map(roundEmitter),
    };
    if (this.displays.length) scene.displays = this.displays.map(roundDisplay);
    if (meta !== undefined) scene.meta = meta;
    return scene;
  }
}

function roundEmitter(e: Emitter): Emitter {
  const out: Emitter = {
    kind: e.kind,
    start: e.start,
    end: e.end,
    position: r3(e.position),
    color: r3(e.color),
    count: r(e.count),
    radius: r(e.radius),
    speed: r(e.speed),
    lifetime: e.lifetime,
    size: r(e.size),
    gravity: r(e.gravity),
  };
  for (const k of EXTENSION_KEYS) {
    const v = e[k];
    if (v === undefined) continue;
    if (k === 'colorEnd' || k === 'axis') out[k] = r3(v as number[]);
    else if (k === 'motion') out.motion = (v as MotionKey[]).map((m) => ({ tick: r(m.tick), offset: r3(m.offset), ...(m.ease ? { ease: m.ease } : {}) }));
    else if (typeof v === 'number') (out as unknown as Record<string, unknown>)[k] = r(v);
    else (out as unknown as Record<string, unknown>)[k] = v;
  }
  return out;
}

function roundDisplay(d: DisplayTrack): Display {
  const keyframes = d.keyframes.map((k) => {
    const o: DisplayKey = { tick: r(k.tick), translation: r3(k.translation) };
    if (k.rotation) o.rotation = r3(k.rotation);
    if (k.scale) o.scale = r3(k.scale);
    if (k.ease) o.ease = k.ease;
    return o;
  });
  return d.size ? { id: d.id, color: r3(d.color), size: r3(d.size), keyframes } : { id: d.id, color: r3(d.color), keyframes };
}

export function r(x: number): number {
  if (typeof x !== 'number' || !Number.isFinite(x)) return x;
  const v = Math.round(x * 1e4) / 1e4;
  return v === 0 ? 0 : v;
}
const r3 = (v: readonly number[]): [number, number, number] => [r(v[0]), r(v[1]), r(v[2])];
