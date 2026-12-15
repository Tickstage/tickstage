import { EASES, EMITTER_KINDS, SCENE_VERSION } from './types.ts';
import type { Block, Display, Emitter, SceneIssue } from './types.ts';

/**
 * studio-core 的资源上限镜像（crates/core/src/scene.rs `pub mod limits` 与 collision.rs），
 * 超出即 limit_exceeded。test/limits-sync.test.ts 逐项比对 core 源码，防止两份常量漂移。
 * warnPeakParticles 是 SDK 自有的软提醒阈值。
 */
export const LIMITS = {
  maxInputBytes: 8 * 1024 * 1024,
  maxDurationTicks: 72000,
  maxBlocks: 4096,
  maxEmitters: 4096,
  maxDisplays: 256,
  maxKeyframesPerTrack: 1024,
  maxKeyframesTotal: 65536,
  /** 关键帧 tick 上限 = 2 × maxDurationTicks */
  maxKeyTick: 144000,
  maxCountPerTick: 1000,
  maxLifetime: 1200,
  maxPeakEstimate: 200000,
  maxParticleSteps: 1e9,
  /** 碰撞粒子步数 × 碰撞查询密度 */
  maxCollisionWork: 2e10,
  /** collision.rs：网格边长与“大方块”判定 */
  collisionCell: 4,
  maxCellsPerBlock: 64,
  maxCoord: 1e6,
  maxSeed: Number.MAX_SAFE_INTEGER,
  maxIdLen: 128,
  warnPeakParticles: 20000,
};

export interface SceneStats {
  durationTicks: number;
  blocks: number;
  emitters: number;
  emittersByKind: Record<string, number>;
  /** 总生成粒子数 Σ count×(end-start) */
  totalParticles: number;
  /** 逐 tick 模拟的同屏粒子峰值（假设粒子活满 lifetime） */
  peakParticles: number;
  peakTick: number;
  /** core 的保守估算 Σ count·min(lifetime+1, end−start)，上限 LIMITS.maxPeakEstimate */
  peakEstimateCore: number;
  /** Σ count·(end−start)·lifetime，上限 LIMITS.maxParticleSteps */
  particleSteps: number;
  displays: number;
  /** 全场景关键帧（相机 + 展示体 + motion），上限 LIMITS.maxKeyframesTotal */
  keyframes: number;
  /** 碰撞工作量 = 碰撞粒子步数 × 查询密度，上限 LIMITS.maxCollisionWork */
  collisionWork: number;
  /** 每次轴向查询最多检测的方块数（大方块数 + 最挤网格格子），与 core World::query_density 一致 */
  collisionDensity: number;
}

export interface ValidationResult {
  ok: boolean;
  errors: SceneIssue[];
  warnings: SceneIssue[];
  stats?: SceneStats;
}

const ID_RE = new RegExp(`^[A-Za-z0-9._-]{1,${LIMITS.maxIdLen}}$`);
type Range = { min?: number; max?: number; minOpen?: boolean; maxOpen?: boolean; int?: boolean };
const COORD: Range = { min: -LIMITS.maxCoord, max: LIMITS.maxCoord };
const UNIT: Range = { min: 0, max: 1 };
const SIZE: Range = { min: 0, minOpen: true, max: 1024 };

type Shape = { req: string[]; opt: string[] };
const TOP = { req: ['version', 'id', 'seed', 'durationTicks', 'camera', 'environment', 'blocks', 'emitters'], opt: ['displays', 'meta'] };
const CAMERA = { req: ['eye', 'target', 'fov'], opt: ['keyframes'] };
const CAMERA_KEY = { req: ['tick', 'eye', 'target', 'fov'], opt: ['ease'] };
const ENV = { req: ['sky', 'ground'], opt: ['groundY', 'timeOfDay', 'gamma', 'clouds', 'groundHalfExtent', 'groundMaterial'] };
const BLOCK = { req: ['position', 'size', 'color'], opt: ['id', 'collide', 'lightEmission'] };
const DISPLAY = { req: ['id', 'color', 'keyframes'], opt: ['size'] };
const DISPLAY_KEY = { req: ['tick', 'translation'], opt: ['rotation', 'scale', 'ease'] };
const EMITTER = {
  req: ['kind', 'start', 'end', 'position', 'color', 'count', 'radius', 'speed', 'lifetime', 'size', 'gravity'],
  opt: ['id', 'drag', 'collide', 'bounce', 'friction', 'axis', 'spin', 'rise', 'arms', 'colorEnd', 'sizeEnd', 'alphaEnd', 'attach', 'motion'],
};
const MOTION_KEY = { req: ['tick', 'offset'], opt: ['ease'] };

const isNum = (v: unknown): v is number => typeof v === 'number' && Number.isFinite(v);
const fmt = (r: Range) =>
  `${r.min === undefined ? '(-∞' : `${r.minOpen ? '(' : '['}${r.min}`}, ${r.max === undefined ? '+∞)' : `${r.max}${r.maxOpen ? ')' : ']'}`}`;

class Checker {
  errors: SceneIssue[] = [];
  warnings: SceneIssue[] = [];
  keyframes = 0;

  err(code: string, path: string, message: string, value?: unknown, hint?: string): void {
    this.errors.push(issue(code, 'error', path, message, value, hint));
  }
  warn(code: string, path: string, message: string, value?: unknown, hint?: string): void {
    this.warnings.push(issue(code, 'warning', path, message, value, hint));
  }

  /** 检查对象形状：缺必填 → missing_field；未知键 → unknown_field 警告（x- 前缀忽略） */
  obj(v: unknown, path: string, shape: Shape): v is Record<string, unknown> {
    if (typeof v !== 'object' || v === null || Array.isArray(v)) {
      this.err('wrong_type', path, '应为对象', v);
      return false;
    }
    for (const k of Object.keys(v)) {
      if (!shape.req.includes(k) && !shape.opt.includes(k) && !k.startsWith('x-')) {
        this.warn('unknown_field', join(path, k), `未知字段 "${k}"，core 会忽略`, undefined, `允许: ${[...shape.req, ...shape.opt].join(', ')}；显式扩展请用 x- 前缀`);
      }
    }
    for (const k of shape.req) if (!(k in v)) this.err('missing_field', join(path, k), `缺少字段 "${k}"`);
    return true;
  }

  num(v: unknown, path: string, r: Range = {}): v is number {
    if (v === undefined) return false;
    if (!isNum(v)) {
      this.err('wrong_type', path, typeof v === 'number' ? '不是有限数值（NaN/Infinity）' : '应为数值', String(v), typeof v === 'number' ? '检查除零或未定义变量参与运算' : undefined);
      return false;
    }
    if (r.int && !Number.isInteger(v)) {
      this.err('not_integer', path, '应为整数', v, '用 Math.round 取整');
      return false;
    }
    const lo = r.min !== undefined && (r.minOpen ? v <= r.min : v < r.min);
    const hi = r.max !== undefined && (r.maxOpen ? v >= r.max : v > r.max);
    if (lo || hi) {
      this.err('out_of_range', path, `应在 ${fmt(r)}`, v);
      return false;
    }
    return true;
  }

  vec3(v: unknown, path: string, r: Range = COORD): v is [number, number, number] {
    if (v === undefined) return false;
    if (!Array.isArray(v) || v.length !== 3) {
      this.err('wrong_type', path, '应为长度 3 的数组 [x,y,z]', v);
      return false;
    }
    return v.map((x, i) => this.num(x, `${path}[${i}]`, r)).every(Boolean);
  }

  color(v: unknown, path: string): boolean {
    if (v === undefined) return false;
    const before = this.errors.length;
    const ok = this.vec3(v, path, UNIT);
    for (const e of this.errors.slice(before)) {
      if (e.code === 'out_of_range' && typeof e.value === 'number' && e.value > 1) e.hint = '颜色为 0..1 的 sRGB 值；若是 0..255，请改用 hex() 或除以 255';
    }
    return ok;
  }

  bool(v: unknown, path: string): void {
    if (v !== undefined && typeof v !== 'boolean') this.err('wrong_type', path, '应为布尔值', v);
  }

  str(v: unknown, path: string): v is string {
    if (typeof v !== 'string') {
      this.err('wrong_type', path, '应为字符串', v);
      return false;
    }
    return true;
  }

  ident(v: unknown, path: string): v is string {
    if (!this.str(v, path)) return false;
    if (!ID_RE.test(v)) {
      this.err('invalid_value', path, `id 应为 1..${LIMITS.maxIdLen} 个 [A-Za-z0-9._-] 字符`, v);
      return false;
    }
    return true;
  }

  ease(v: unknown, path: string): void {
    if (v !== undefined && this.str(v, path) && !(EASES as readonly unknown[]).includes(v)) this.err('invalid_value', path, `ease 应为 ${EASES.join('|')}`, v);
  }

  /** 列表：类型与条数上限。超限时与 core 一样只报 limit_exceeded，不再逐项校验 */
  list(v: unknown, path: string, max: number, what: string, hint?: string): unknown[] | undefined {
    if (!Array.isArray(v)) {
      this.err('wrong_type', path, '应为数组', v);
      return undefined;
    }
    if (v.length > max) {
      this.err('limit_exceeded', path, `${what} ${v.length} 超过 core 上限 ${max}`, v.length, hint);
      return undefined;
    }
    // 稀疏数组的空洞序列化后是 null，这里按 undefined 逐项报错而不是被 forEach 跳过
    return Array.from(v);
  }

  /** 关键帧轨道：1..maxKeyframesPerTrack 个，tick ∈ [0, maxKeyTick] 且严格递增 */
  track(v: unknown, path: string, shape: Shape, each: (k: Record<string, unknown>, p: string) => void): void {
    const keys = this.list(v, path, LIMITS.maxKeyframesPerTrack, '单轨关键帧', '降低采样密度（path 的 step/keys）或拆成多个展示体');
    if (!keys) return;
    if (keys.length === 0) {
      this.err('out_of_range', path, '关键帧轨道至少需要 1 个关键帧', 0);
      return;
    }
    this.keyframes += keys.length;
    let prev: number | undefined;
    keys.forEach((k, i) => {
      const p = `${path}[${i}]`;
      if (!this.obj(k, p, shape)) return;
      if (this.num(k.tick, `${p}.tick`, { min: 0, max: LIMITS.maxKeyTick })) {
        if (prev !== undefined && (k.tick as number) <= prev) this.err('invalid_order', `${p}.tick`, `关键帧 tick ${k.tick} 必须大于前一帧 ${prev}`, k.tick);
        prev = k.tick as number;
      }
      this.ease(k.ease, `${p}.ease`);
      each(k, p);
    });
  }
}

function join(path: string, key: string): string {
  return path ? `${path}.${key}` : key;
}

function issue(code: string, severity: SceneIssue['severity'], path: string, message: string, value?: unknown, hint?: string): SceneIssue {
  const out: SceneIssue = { code, severity, path, message };
  if (value !== undefined) out.value = value;
  if (hint !== undefined) out.hint = hint;
  return out;
}

/** 场景文本的 UTF-8 字节数超过 core 输入上限时返回 input_too_large（core 在解析前检查） */
export function checkInputSize(text: string): SceneIssue | undefined {
  const bytes = Buffer.byteLength(text, 'utf8');
  if (bytes <= LIMITS.maxInputBytes) return undefined;
  return issue('input_too_large', 'error', '', `场景 JSON ${bytes} 字节，超过 core 上限 ${LIMITS.maxInputBytes}`, bytes, '减少展示体关键帧采样密度、方块或发射器数量');
}

/**
 * 校验任意 JSON 值是否为合法 v1 场景。规则、错误码、路径与 studio-core 的 scene.rs 对齐
 * （含 displays、attach 引用、关键帧总量、粒子与碰撞预算）；输入字节数由 checkInputSize 单独检查。
 * 权威结论仍以 `studio-sim validate --strict` 为准。
 */
export function validateScene(scene: unknown, opts: { collapse?: boolean } = {}): ValidationResult {
  const fold = opts.collapse === false ? (x: SceneIssue[]) => x : (x: SceneIssue[]) => collapseIssues(x);
  const c = new Checker();
  const done = () => ({ ok: c.errors.length === 0, errors: fold(c.errors), warnings: fold(c.warnings) });
  if (typeof scene !== 'object' || scene === null || Array.isArray(scene)) {
    c.err('wrong_type', '', '应为对象', scene);
    return done();
  }
  // 与 core 一致：version 缺失或不是 1 时立即停止，只报这一条
  const version = (scene as Record<string, unknown>).version;
  if (version === undefined) {
    c.err('missing_field', 'version', '缺少字段 "version"');
    return done();
  }
  if (version !== SCENE_VERSION) {
    c.err('unsupported_version', 'version', `version 必须为 ${SCENE_VERSION}`, version);
    return done();
  }
  c.obj(scene, '', TOP);
  const s = scene as Record<string, unknown>;

  if (s.id !== undefined) c.ident(s.id, 'id');
  c.num(s.seed, 'seed', { int: true, min: 0, max: LIMITS.maxSeed });
  const durationOk = c.num(s.durationTicks, 'durationTicks', { int: true, min: 1, max: LIMITS.maxDurationTicks });
  const duration = durationOk ? (s.durationTicks as number) : undefined;

  const cam = s.camera as Record<string, unknown> | undefined;
  if (cam !== undefined && c.obj(cam, 'camera', CAMERA)) {
    const pose = (o: Record<string, unknown>, p: string) => {
      const a = c.vec3(o.eye, join(p, 'eye'));
      const b = c.vec3(o.target, join(p, 'target'));
      c.num(o.fov, join(p, 'fov'), { min: 1, max: 170 });
      if (a && b && Math.hypot(...(o.eye as number[]).map((x, i) => x - (o.target as number[])[i])) < 1e-9) {
        c.err('degenerate', join(p, 'target'), '相机 eye 与 target 重合');
      }
    };
    pose(cam, 'camera');
    if (cam.keyframes !== undefined) c.track(cam.keyframes, 'camera.keyframes', CAMERA_KEY, pose);
  }

  const env = s.environment as Record<string, unknown> | undefined;
  if (env !== undefined && c.obj(env, 'environment', ENV)) {
    c.color(env.sky, 'environment.sky');
    c.color(env.ground, 'environment.ground');
    if (env.groundY !== undefined) c.num(env.groundY, 'environment.groundY', COORD);
    if (env.timeOfDay !== undefined) c.num(env.timeOfDay, 'environment.timeOfDay', { int: true, min: 0, max: 24000 });
    if (env.gamma !== undefined) c.num(env.gamma, 'environment.gamma', UNIT);
    if (env.groundHalfExtent !== undefined) c.num(env.groundHalfExtent, 'environment.groundHalfExtent', { min: 0, max: 4096 });
    c.bool(env.clouds, 'environment.clouds');
    const materials = ['stone', 'stone_bricks', 'deepslate_bricks', 'solid'];
    if (env.groundMaterial !== undefined && c.str(env.groundMaterial, 'environment.groundMaterial') && !materials.includes(env.groundMaterial)) {
      c.err('invalid_value', 'environment.groundMaterial', `groundMaterial 应为 ${materials.join('|')}`, env.groundMaterial);
    }
  }

  const validBlocks: Block[] = [];
  const blocks = s.blocks === undefined ? undefined : c.list(s.blocks, 'blocks', LIMITS.maxBlocks, '方块数');
  blocks?.forEach((b, i) => {
    const p = `blocks[${i}]`;
    const before = c.errors.length;
    if (!c.obj(b, p, BLOCK)) return;
    c.vec3(b.position, `${p}.position`);
    c.vec3(b.size, `${p}.size`, SIZE);
    c.color(b.color, `${p}.color`);
    // core 对方块 id 只要求是字符串，不做格式与查重
    if (b.id !== undefined) c.str(b.id, `${p}.id`);
    c.bool(b.collide, `${p}.collide`);
    if (b.lightEmission !== undefined) c.num(b.lightEmission, `${p}.lightEmission`, { int: true, min: 0, max: 15 });
    if (c.errors.length === before) validBlocks.push(b as unknown as Block);
  });

  // displays 先于 emitters 解析：attach 只有在 displays 整体合法时才会报 unknown_reference（同 core）
  const displayIds = new Set<string>();
  const validDisplays: Display[] = [];
  let displaysOk = true;
  if (s.displays !== undefined) {
    const before = c.errors.length;
    const list = c.list(s.displays, 'displays', LIMITS.maxDisplays, '展示体数', '合并静止部件为方块（blocks），或把多个部件做成一个展示体');
    const ids = new Map<string, number>();
    list?.forEach((d, i) => {
      const p = `displays[${i}]`;
      const b0 = c.errors.length;
      if (!c.obj(d, p, DISPLAY)) return;
      if (d.id !== undefined && c.ident(d.id, `${p}.id`)) {
        if (ids.has(d.id)) c.err('duplicate_id', `${p}.id`, `展示体 id "${d.id}" 与 displays[${ids.get(d.id)}] 重复`, d.id);
        else ids.set(d.id, i);
      }
      c.color(d.color, `${p}.color`);
      if (d.size !== undefined) c.vec3(d.size, `${p}.size`, SIZE);
      if (d.keyframes !== undefined) {
        c.track(d.keyframes, `${p}.keyframes`, DISPLAY_KEY, (k, kp) => {
          c.vec3(k.translation, `${kp}.translation`);
          if (k.rotation !== undefined) c.vec3(k.rotation, `${kp}.rotation`, { min: -1e5, max: 1e5 });
          if (k.scale !== undefined) c.vec3(k.scale, `${kp}.scale`, { min: -1024, max: 1024 });
        });
      }
      if (c.errors.length === b0) validDisplays.push(d as unknown as Display);
    });
    displaysOk = list !== undefined && c.errors.length === before;
    if (displaysOk) for (const id of ids.keys()) displayIds.add(id);
  }

  const valid: Emitter[] = [];
  let emitterTotal = 0;
  const emitters =
    s.emitters === undefined
      ? undefined
      : c.list(s.emitters, 'emitters', LIMITS.maxEmitters, '发射器数', '用 motion 关键帧代替分段、减少 animate 的 segments，或降低循环次数');
  if (emitters) {
    emitterTotal = emitters.length;
    const ids = new Map<string, number>();
    const maxStart = duration ?? LIMITS.maxDurationTicks;
    emitters.forEach((e, i) => {
      const p = `emitters[${i}]`;
      const before = c.errors.length;
      if (!c.obj(e, p, EMITTER)) return;
      if (e.kind !== undefined && c.str(e.kind, `${p}.kind`) && !(EMITTER_KINDS as readonly unknown[]).includes(e.kind)) {
        c.err('invalid_value', `${p}.kind`, `kind 应为 ${EMITTER_KINDS.join('|')}`, e.kind);
      }
      const sOk = c.num(e.start, `${p}.start`, { int: true, min: 0, max: maxStart });
      let eOk = c.num(e.end, `${p}.end`, { int: true, min: 1, max: LIMITS.maxDurationTicks });
      if (eOk && duration !== undefined && (e.end as number) > duration) {
        c.err('out_of_range', `${p}.end`, `end 超出 durationTicks=${duration}`, e.end, '延长 durationTicks 或提前结束发射器');
        eOk = false;
      }
      if (sOk && eOk && (e.end as number) <= (e.start as number)) c.err('invalid_order', `${p}.end`, 'end 必须大于 start（end 不含）', { start: e.start, end: e.end });
      c.vec3(e.position, `${p}.position`);
      c.color(e.color, `${p}.color`);
      c.num(e.count, `${p}.count`, { min: 0, max: LIMITS.maxCountPerTick });
      c.num(e.radius, `${p}.radius`, { min: 0, max: 256 });
      c.num(e.speed, `${p}.speed`, { min: 0, max: 8 });
      c.num(e.lifetime, `${p}.lifetime`, { int: true, min: 1, max: LIMITS.maxLifetime });
      c.num(e.size, `${p}.size`, { min: 0, minOpen: true, max: 16 });
      c.num(e.gravity, `${p}.gravity`, { min: -1, max: 1 });
      // 扩展字段
      if (e.id !== undefined && c.ident(e.id, `${p}.id`)) {
        if (ids.has(e.id)) c.err('duplicate_id', `${p}.id`, `发射器 id "${e.id}" 与 emitters[${ids.get(e.id)}] 重复`, e.id);
        else ids.set(e.id, i);
      }
      if (e.drag !== undefined) c.num(e.drag, `${p}.drag`, { min: 0, max: 1, maxOpen: true });
      c.bool(e.collide, `${p}.collide`);
      if (e.bounce !== undefined) c.num(e.bounce, `${p}.bounce`, UNIT);
      if (e.friction !== undefined) c.num(e.friction, `${p}.friction`, UNIT);
      if (e.axis !== undefined && c.vec3(e.axis, `${p}.axis`) && Math.hypot(...e.axis) < 1e-9) c.err('degenerate', `${p}.axis`, 'axis 不能为零向量');
      if (e.spin !== undefined) c.num(e.spin, `${p}.spin`, { min: -20, max: 20 });
      if (e.rise !== undefined) c.num(e.rise, `${p}.rise`, { min: -8, max: 8 });
      if (e.arms !== undefined) c.num(e.arms, `${p}.arms`, { int: true, min: 1, max: 64 });
      if (e.colorEnd !== undefined) c.color(e.colorEnd, `${p}.colorEnd`);
      if (e.sizeEnd !== undefined) c.num(e.sizeEnd, `${p}.sizeEnd`, { min: 0, minOpen: true, max: 16 });
      if (e.alphaEnd !== undefined) c.num(e.alphaEnd, `${p}.alphaEnd`, UNIT);
      if (e.attach !== undefined && c.str(e.attach, `${p}.attach`) && displaysOk && !displayIds.has(e.attach)) {
        const known = [...displayIds].slice(0, 8).join(', ');
        c.err('unknown_reference', `${p}.attach`, `attach "${e.attach}" 不匹配任何 displays[].id`, e.attach, known ? `已有展示体: ${known}` : '场景没有展示体；先用 s.display(id, …) 声明');
      }
      if (e.motion !== undefined) c.track(e.motion, `${p}.motion`, MOTION_KEY, (k, kp) => c.vec3(k.offset, `${kp}.offset`));
      if (c.errors.length === before) valid.push(e as unknown as Emitter);
    });
  }
  if (c.keyframes > LIMITS.maxKeyframesTotal) {
    c.err('limit_exceeded', '', `全场景关键帧 ${c.keyframes} 超过 core 上限 ${LIMITS.maxKeyframesTotal}`, c.keyframes, '降低展示体 path 的采样密度（step/keys）');
  }

  let stats: SceneStats | undefined;
  if (duration !== undefined) {
    const raw = budget(valid, validBlocks);
    stats = computeStats(duration, Array.isArray(s.blocks) ? s.blocks.length : 0, valid, {
      displays: Array.isArray(s.displays) ? s.displays.length : 0,
      keyframes: c.keyframes,
      collisionWork: raw.collisionWork,
      collisionDensity: raw.density,
    });
    // 预算按未取整的原始值与上限比较（同 core）
    if (raw.peak > LIMITS.maxPeakEstimate) {
      c.err('limit_exceeded', 'emitters', `core 估算同屏粒子 ${raw.peak.toFixed(0)} 超过 ${LIMITS.maxPeakEstimate}`, raw.peak, '降低 count、lifetime 或发射时长');
    } else if (stats.peakParticles > LIMITS.warnPeakParticles) {
      c.warn('heavy_scene', 'emitters', `同屏粒子峰值约 ${stats.peakParticles}（tick ${stats.peakTick}），可能影响实时预览`);
    }
    if (raw.steps > LIMITS.maxParticleSteps) {
      c.err('limit_exceeded', 'emitters', `粒子步数 ${raw.steps.toExponential(3)} 超过 ${LIMITS.maxParticleSteps.toExponential()}`, raw.steps);
    } else if (raw.collisionWork > LIMITS.maxCollisionWork) {
      c.err(
        'limit_exceeded',
        'blocks',
        `碰撞工作量 ${raw.collisionWork.toExponential(3)}（碰撞粒子步数 ${raw.collidingSteps.toExponential(3)} × 查询密度 ${raw.density}）超过 ${LIMITS.maxCollisionWork.toExponential()}`,
        raw.collisionWork,
        '拆分大方块、减少重叠，或给不需要碰撞的方块/发射器设 collide: false',
      );
    }

    const displayCount = Array.isArray(s.displays) ? s.displays.length : 0;
    if (emitterTotal === 0 && displayCount === 0) {
      c.warn('no_emitters', 'emitters', '场景既没有发射器也没有展示体，画面只有静态方块', undefined, '添加发射器（s.burst 等）或展示体（s.display）');
    }
    const lastEmit = valid.reduce((m, e) => Math.max(m, e.end), 0);
    const lastKey = validDisplays.reduce((m, d) => Math.max(m, lastMovingTick(d)), 0);
    const last = Math.max(lastEmit, lastKey);
    if (last > 0 && last < duration * 0.5) {
      c.warn('long_tail', 'durationTicks', `最后的动态（发射或展示体运动）在 tick ${last} 就结束，场景后半段可能空白`, duration);
    }
  }

  return { ...done(), stats };
}

/** 展示体最后一次位姿变化的 tick（相邻关键帧位姿相同视为静止） */
function lastMovingTick(d: Display): number {
  const k = d.keyframes;
  for (let i = k.length - 1; i > 0; i--) {
    if (JSON.stringify(poseOf(k[i])) !== JSON.stringify(poseOf(k[i - 1]))) return k[i].tick;
  }
  return 0;
}
const poseOf = (k: Display['keyframes'][number]) => [k.translation, k.rotation ?? [0, 0, 0], k.scale ?? [1, 1, 1]];

/** core World::query_density 的镜像：大方块数 + 最挤网格格子的方块数（仅 collide 方块） */
export function collisionDensity(blocks: readonly Block[]): number {
  const cell = (v: number) => Math.floor(v / LIMITS.collisionCell);
  const grid = new Map<string, number>();
  let large = 0;
  let crowd = 0;
  for (const b of blocks) {
    if (b.collide === false) continue;
    const lo = b.position.map((p, i) => cell(p - b.size[i] * 0.5));
    const hi = b.position.map((p, i) => cell(p + b.size[i] * 0.5));
    const n = (hi[0] - lo[0] + 1) * (hi[1] - lo[1] + 1) * (hi[2] - lo[2] + 1);
    if (n > LIMITS.maxCellsPerBlock) {
      large++;
      continue;
    }
    for (let x = lo[0]; x <= hi[0]; x++)
      for (let y = lo[1]; y <= hi[1]; y++)
        for (let z = lo[2]; z <= hi[2]; z++) {
          const key = `${x},${y},${z}`;
          const v = (grid.get(key) ?? 0) + 1;
          grid.set(key, v);
          if (v > crowd) crowd = v;
        }
  }
  return large + crowd;
}

/** 与 scene.rs 相同的预算公式（未取整） */
function budget(emitters: readonly Emitter[], blocks: readonly Block[]) {
  let peak = 0;
  let steps = 0;
  let collidingSteps = 0;
  for (const e of emitters) {
    const span = e.end - e.start;
    peak += e.count * Math.min(e.lifetime + 1, span);
    const st = e.count * span * e.lifetime;
    steps += st;
    if (e.collide !== false) collidingSteps += st;
  }
  const density = collidingSteps > 0 ? Math.max(1, collisionDensity(blocks)) : 0;
  return { peak, steps, collidingSteps, density, collisionWork: collidingSteps * density };
}

/** 折叠同类问题（同 code + 同脚本位置或同路径模式），每类保留前 keep 条 */
export function collapseIssues(issues: readonly SceneIssue[], keep = 3): SceneIssue[] {
  const groups = new Map<string, SceneIssue[]>();
  for (const i of issues) {
    const key = `${i.code}|${i.source ?? i.path.replace(/\d+/g, '*')}`;
    const g = groups.get(key);
    if (g) g.push(i);
    else groups.set(key, [i]);
  }
  const out: SceneIssue[] = [];
  for (const g of groups.values()) {
    const kept = g.slice(0, keep).map((i) => ({ ...i }));
    if (g.length > keep) kept[kept.length - 1].more = g.length - keep;
    out.push(...kept);
  }
  return out;
}

/** 逐 tick 统计存活粒子（假设粒子活满 lifetime；小数 count 按 core 的累计取整） */
export function computeStats(
  durationTicks: number,
  blocks: number,
  emitters: readonly Emitter[],
  extra: { displays?: number; keyframes?: number; collisionWork?: number; collisionDensity?: number } = {},
): SceneStats {
  const byKind: Record<string, number> = { ring: 0, burst: 0, spiral: 0, trail: 0 };
  const horizon = durationTicks + LIMITS.maxLifetime + 2;
  const diff = new Float64Array(horizon + 1);
  let total = 0;
  let coreEstimate = 0;
  let steps = 0;
  for (const e of emitters) {
    byKind[e.kind] = (byKind[e.kind] ?? 0) + 1;
    const span = e.end - e.start;
    total += e.count * span;
    coreEstimate += e.count * Math.min(e.lifetime + 1, span);
    steps += e.count * span * e.lifetime;
    for (let s = e.start; s < e.end && s < horizon; s++) {
      const k = s - e.start;
      const n = Math.floor((k + 1) * e.count) - Math.floor(k * e.count);
      diff[s] += n;
      diff[Math.min(horizon, s + e.lifetime)] -= n;
    }
  }
  let alive = 0;
  let peak = 0;
  let peakTick = 0;
  for (let t = 0; t < horizon; t++) {
    alive += diff[t];
    if (alive > peak) {
      peak = alive;
      peakTick = t;
    }
  }
  return {
    durationTicks,
    blocks,
    emitters: emitters.length,
    emittersByKind: byKind,
    totalParticles: Math.round(total),
    peakParticles: Math.round(peak),
    peakTick,
    peakEstimateCore: Math.round(coreEstimate),
    particleSteps: Math.round(steps),
    displays: extra.displays ?? 0,
    keyframes: extra.keyframes ?? emitters.reduce((n, e) => n + (e.motion?.length ?? 0), 0),
    collisionWork: Math.round(extra.collisionWork ?? 0),
    collisionDensity: extra.collisionDensity ?? 0,
  };
}
