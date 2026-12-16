import { synchronous } from './synchronous.ts';
import { unwrapEuler } from './display.ts';
import { clamp } from './math.ts';
import { Rig, RigNode } from './rig.ts';
import type { RigOptions } from './rig.ts';
import { Rng } from './rng.ts';
import { sourceFromStack } from './source.ts';
import { TICKS_PER_SECOND } from './types.ts';
import type { Block, Camera, Display, DisplayKey, DisplayPose, Ease, Emitter, EmitterKind, Environment, MotionKey, RGB, Scene, SceneIssue, Vec3 } from './types.ts';

/** 定值，或随归一化进度 t(0..1) 变化的函数 */
export type Val<T> = T | ((t: number) => T);

/** 发射器属性；全部可选，未给出的必填项取 EMITTER_DEFAULTS，扩展项不写入 JSON */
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
  /** 挂点：展示体 id、s.display() 句柄或 rig 部件节点（rig.part）；position/motion 随之变为展示体局部坐标 */
  attach?: string | DisplayTrack | RigNode;
  motion?: MotionKey[];
}

/** start 为绝对 tick；end（不含）与 duration 二选一，都省略时持续 1 tick */
export interface EmitOptions extends EmitterProps {
  start: number;
  end?: number;
  duration?: number;
}

type Animatable = 'color' | 'count' | 'radius' | 'speed' | 'lifetime' | 'size' | 'gravity' | 'spin' | 'rise' | 'colorEnd' | 'sizeEnd' | 'alphaEnd';

export type AnimateOptions = Omit<EmitterProps, Animatable | 'position' | 'motion'> & {
  start: number;
  end: number;
  /** 位置路径：t∈[0,1] → 世界坐标。编译成 motion 关键帧，不额外消耗发射器 */
  position?: Val<Vec3>;
  /** 每段的位置关键帧数，默认 12（含首尾） */
  keys?: number;
  /** 关键帧之间的插值，默认 linear（缓动应写进 position 函数；smooth 会在每个关键帧处减速） */
  ease?: Ease;
  /**
   * 段数。只有位置变化时默认 1（一个发射器）；有其它属性随 t 变化时默认 4。
   * 每段消耗 1 个发射器（上限见 LIMITS.maxEmitters），属性取段中点的值。
   */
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
  /** 阶段内相对进度 frac(0..1) 对应的绝对 tick */
  at(frac: number): number {
    return Math.round(this.start + this.length * frac);
  }
  /** 每隔 step tick 调用一次 fn(tick, i, frac) */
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
  /** 模型基础尺寸，默认 [1,1,1]（不写出） */
  size?: Vec3;
  keyframes?: DisplayKey[];
}

export interface PathOptions {
  /** 采样间隔（tick），默认 4；与 keys 二选一 */
  step?: number;
  /** 采样点数（含首尾），≥ 2 */
  keys?: number;
  /** 采样点之间的插值，默认 linear；缓动请写进 fn */
  ease?: Ease;
  /** 把旋转展开为连续角度（避免 179°→-179° 反转一圈），默认 true */
  unwrap?: boolean;
}

/**
 * 展示体句柄：s.display() 返回，按时间顺序追加关键帧。
 * 关键帧 tick 必须严格递增；违反时由校验器报 invalid_order，并定位到追加它的脚本行。
 */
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

  /** 追加关键帧；ease 描述从这一帧到下一帧的插值 */
  key(tick: number, pose: DisplayPose, ease?: Ease): this {
    return this.push(tick, pose, ease, callerSource());
  }

  /** 在 tick 处重复上一帧的位姿（保持不动到 tick，之后再开始下一段运动） */
  hold(tick: number, ease?: Ease): this {
    const last = this.keyframes.at(-1);
    if (!last) throw new Error(`display "${this.id}": hold() 之前需要至少一个关键帧`);
    return this.push(tick, last, ease, callerSource());
  }

  /**
   * 把位姿函数 fn(t)，t∈[0,1] 采样成 [start,end] 上的关键帧。
   * 首个采样点与上一帧同 tick 时覆盖上一帧，因此多段 path 可以首尾相接。
   */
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

  /** 以指定来源追加线性关键帧（rig 烘焙用） */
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

/**
 * 场景构建器：效果脚本通过它声明相机、环境、方块和发射器。
 * 所有时间均为绝对 tick（20 tick = 1 秒）。
 */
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

  /** 已声明的展示体数，含尚未烘焙的 rig 部件 */
  get displayCount(): number {
    return this.displays.length + this.rigList.reduce((n, r) => (r.report ? n : n + r.partCount), 0);
  }

  /** 已声明的 rig（烘焙后 report 可用） */
  get rigs(): readonly Rig[] {
    return this.rigList;
  }

  /** 已声明的展示体（含关键帧来源），供诊断定位 */
  get displayTracks(): readonly DisplayTrack[] {
    return this.displays;
  }

  seconds(s: number): number {
    return Math.round(s * TICKS_PER_SECOND);
  }

  /** 给定 BPM 时一拍的 tick 数（可为小数，循环中再取整） */
  beat(bpm: number): number {
    return (60 * TICKS_PER_SECOND) / bpm;
  }

  /** 静态相机；可带 keyframes 做运镜（存在时 core 以关键帧为准） */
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

  /** 以两个角点定义方块 */
  box(min: Vec3, max: Vec3, color: RGB, extra: Pick<Block, 'id' | 'collide' | 'lightEmission'> = {}): this {
    return this.block({
      position: [(min[0] + max[0]) / 2, (min[1] + max[1]) / 2, (min[2] + max[2]) / 2],
      size: [Math.abs(max[0] - min[0]), Math.abs(max[1] - min[1]), Math.abs(max[2] - min[2])],
      color,
      ...extra,
    });
  }

  /**
   * 声明展示体：可动的长方体（不参与碰撞，不消耗粒子预算），可作发射器挂点。
   * 返回句柄，用 .key()/.hold()/.path() 追加关键帧；没有关键帧的展示体会被校验器拒绝。
   */
  display(id: string, o: DisplayOptions): DisplayTrack {
    const d = new DisplayTrack(id, this.col(o.color), o.size ? [...o.size] : undefined);
    for (const k of o.keyframes ?? []) d.key(k.tick, k, k.ease);
    this.displays.push(d);
    this.displaySources.push(callerSource());
    return d;
  }

  /**
   * 层级节点组：rig.node()/rig.part() 声明父子树，位姿可为 (tick) => LocalPose。
   * 构建结束时自动按真实层级自适应烘焙为展示体关键帧（每个 part 一个展示体），误差与预算写入 manifest.rigs。
   * 约定（坐标轴、旋转正向、欧拉顺序、pivot、继承）见 docs/rig-authoring.md。
   */
  rig(id: string, opts: RigOptions = {}): Rig {
    if (this.rigList.some((r) => r.id === id)) {
      this.notes.push({ code: 'rig_duplicate_id', severity: 'error', path: `rigs.${id}`, message: `rig id "${id}" 重复`, source: callerSource() });
    }
    const r = new Rig(this, id, opts, callerSource());
    this.rigList.push(r);
    return r;
  }

  /** 由 rig 烘焙调用：创建一个展示体轨道，诊断来源指向部件声明处 */
  bakedDisplay(id: string, color: RGB, size: Vec3, source: string | undefined): DisplayTrack {
    const sz = size[0] === 1 && size[1] === 1 && size[2] === 1 ? undefined : ([...size] as Vec3);
    const d = new DisplayTrack(id, this.col(color), sz);
    this.displays.push(d);
    this.displaySources.push(source);
    return d;
  }

  /** 烘焙所有尚未烘焙的 rig（buildEffect 在 build() 之后调用；可提前手动调用） */
  finalize(): this {
    for (const r of this.rigList) {
      if (r.report) continue;
      r.bake();
      this.notes.push(...r.issues);
    }
    return this;
  }

  /** 声明命名阶段（写入 meta/manifest，供调试和时间轴查看）；fn 可选，立即执行 */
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
      // 循环里经常算出 0 个粒子或零长度区间，直接丢弃并汇总成一条警告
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
      // core 要求整数寿命 ≥ 1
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
            // v1 的挂点必须是展示体；纯分组节点没有载体（缩成 0 的隐形展示体会把局部坐标压扁），不代为生成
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

  /**
   * 随时间变化的发射器。
   * - position 给函数 → 编译为 motion 关键帧（移动的光源、彗尾），只占 1 个发射器；
   * - 其它属性给函数 → 把 [start,end) 切成 segments 段，每段 1 个发射器，属性取段中点值；
   *   各段的位置关键帧首尾相接，轨迹仍连续。
   */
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

  /** 从 start 起每隔 interval tick 触发一次，共 times 次 */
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

  /** 构建期间累积的诊断（不含 schema 校验）；会先烘焙未烘焙的 rig */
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

/** 固定键序 + 统一 4 位小数：消除浮点噪声，保证跨机器字节一致 */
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

/** 保留 4 位小数；-0 归一为 0；非有限值原样保留交给校验器报告 */
export function r(x: number): number {
  if (typeof x !== 'number' || !Number.isFinite(x)) return x;
  const v = Math.round(x * 1e4) / 1e4;
  return v === 0 ? 0 : v;
}
const r3 = (v: readonly number[]): [number, number, number] => [r(v[0]), r(v[1]), r(v[2])];
