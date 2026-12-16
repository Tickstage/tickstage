import { synchronous } from './synchronous.ts';
// 层级节点（rig）：在 SDK 里直接表达父子变换、绕 pivot 开合、多层嵌套、挂点跟随与批量错峰。
// 任意 tick 都按真实层级求世界位姿（worldAt），构建结束时自适应烘焙成 scene v1 的 displays 关键帧，
// core 预览与 Paper 交付共用同一份 JSON，运行核心无需改动。约定见 docs/rig-authoring.md。
import { eulerToMatrix, mulMat3, rotateVec } from './display.ts';
import type { Mat3 } from './display.ts';
import { clamp, ease as EASE } from './math.ts';
import type { Easing } from './math.ts';
import { sourceFromStack } from './source.ts';
import { TICKS_PER_SECOND } from './types.ts';
import type { DisplayPose, RGB, SceneIssue, Vec3 } from './types.ts';

// ---------- 四元数 [x, y, z, w]（与 packer / JOML 同序），单位四元数表示旋转 ----------
export type Quat = [number, number, number, number];
const D = Math.PI / 180;
const I3: Mat3 = [[1, 0, 0], [0, 1, 0], [0, 0, 1]];

/** 绕 axis（无需单位化）转 deg 度，右手定则 */
export function quatFromAxisAngle(axis: Vec3, deg: number): Quat {
  const n = Math.hypot(axis[0], axis[1], axis[2]);
  if (!(n > 1e-12)) throw new Error('quatFromAxisAngle: axis 不能为零向量');
  const h = (deg * D) / 2;
  const s = Math.sin(h) / n;
  return [axis[0] * s, axis[1] * s, axis[2] * s, Math.cos(h)];
}

/** Hamilton 积 a⊗b：先作用 b 再作用 a，与 mulMat3(A, B) 对应 */
export function quatMul(a: Quat, b: Quat): Quat {
  return [
    a[3] * b[0] + b[3] * a[0] + a[1] * b[2] - a[2] * b[1],
    a[3] * b[1] + b[3] * a[1] + a[2] * b[0] - a[0] * b[2],
    a[3] * b[2] + b[3] * a[2] + a[0] * b[1] - a[1] * b[0],
    a[3] * b[3] - a[0] * b[0] - a[1] * b[1] - a[2] * b[2],
  ];
}

export function quatNormalize(q: Quat): Quat {
  const n = Math.hypot(q[0], q[1], q[2], q[3]);
  if (!(n > 1e-12)) throw new Error('quatNormalize: 零四元数');
  return [q[0] / n, q[1] / n, q[2] / n, q[3] / n];
}

export function quatToMatrix(q: Quat): Mat3 {
  const [x, y, z, w] = quatNormalize(q);
  return [
    [1 - 2 * (y * y + z * z), 2 * (x * y - z * w), 2 * (x * z + y * w)],
    [2 * (x * y + z * w), 1 - 2 * (x * x + z * z), 2 * (y * z - x * w)],
    [2 * (x * z - y * w), 2 * (y * z + x * w), 1 - 2 * (x * x + y * y)],
  ];
}

/** 旋转矩阵 → 单位四元数（w ≥ 0） */
export function matrixToQuat(m: Mat3): Quat {
  const tr = m[0][0] + m[1][1] + m[2][2];
  let q: Quat;
  if (tr > 0) {
    const s = Math.sqrt(tr + 1) * 2;
    q = [(m[2][1] - m[1][2]) / s, (m[0][2] - m[2][0]) / s, (m[1][0] - m[0][1]) / s, s / 4];
  } else if (m[0][0] > m[1][1] && m[0][0] > m[2][2]) {
    const s = Math.sqrt(1 + m[0][0] - m[1][1] - m[2][2]) * 2;
    q = [s / 4, (m[0][1] + m[1][0]) / s, (m[0][2] + m[2][0]) / s, (m[2][1] - m[1][2]) / s];
  } else if (m[1][1] > m[2][2]) {
    const s = Math.sqrt(1 + m[1][1] - m[0][0] - m[2][2]) * 2;
    q = [(m[0][1] + m[1][0]) / s, s / 4, (m[1][2] + m[2][1]) / s, (m[0][2] - m[2][0]) / s];
  } else {
    const s = Math.sqrt(1 + m[2][2] - m[0][0] - m[1][1]) * 2;
    q = [(m[0][2] + m[2][0]) / s, (m[1][2] + m[2][1]) / s, s / 4, (m[1][0] - m[0][1]) / s];
  }
  q = quatNormalize(q);
  return q[3] < 0 ? [-q[0], -q[1], -q[2], -q[3]] : q;
}

export const quatFromEuler = (deg: Vec3): Quat => matrixToQuat(eulerToMatrix(deg));

/** 最短弧 slerp（与 Minecraft 客户端 / packer 的 bake::slerp 一致） */
export function quatSlerp(a: Quat, b: Quat, u: number): Quat {
  let d = a[0] * b[0] + a[1] * b[1] + a[2] * b[2] + a[3] * b[3];
  let bb = b;
  if (d < 0) {
    d = -d;
    bb = [-b[0], -b[1], -b[2], -b[3]];
  }
  let wa = 1 - u;
  let wb = u;
  if (1 - d > 1e-6) {
    const th = Math.acos(Math.min(1, d));
    const s = Math.sin(th);
    wa = Math.sin((1 - u) * th) / s;
    wb = Math.sin(u * th) / s;
  }
  return quatNormalize([wa * a[0] + wb * bb[0], wa * a[1] + wb * bb[1], wa * a[2] + wb * bb[2], wa * a[3] + wb * bb[3]]);
}

/** 两个旋转矩阵之间的夹角（度，0..180） */
export function rotationAngleDeg(a: Mat3, b: Mat3): number {
  let tr = 0;
  for (let i = 0; i < 3; i++) for (let j = 0; j < 3; j++) tr += a[i][j] * b[i][j];
  return Math.acos(clamp((tr - 1) / 2, -1, 1)) / D;
}

/** 绕 axis 转 deg 度的矩阵（Rodrigues），右手定则 */
export const axisAngleMatrix = (axis: Vec3, deg: number): Mat3 => quatToMatrix(quatFromAxisAngle(axis, deg));

const wrap = (prev: number, v: number) => v + 360 * Math.round((prev - v) / 360);

/**
 * 矩阵 → 欧拉角（度，R = Rz·Ry·Rx），并在等价解中挑最接近 prev 的一组：
 * 两组互等解 (x,y,z) 与 (x+180, 180−y, z+180)、各分量整圈平移、万向锁（局部 X 轴指向 ±世界 Z）时
 * 只确定 x∓z，保持 x = prev.x。用于把连续旋转展开成连续欧拉轨迹（多圈不回绕）。
 */
export function matrixToEulerNear(m: Mat3, prev?: Vec3): Vec3 {
  const sy = clamp(-m[2][0], -1, 1);
  const cy = Math.hypot(m[2][1], m[2][2]);
  const cands: Vec3[] = [];
  if (cy > 1e-7) {
    const x = Math.atan2(m[2][1], m[2][2]) / D;
    const y = Math.atan2(sy, cy) / D;
    const z = Math.atan2(m[1][0], m[0][0]) / D;
    cands.push([x, y, z], [x + 180, 180 - y, z + 180]);
  } else {
    const x = prev ? prev[0] : 0;
    if (sy > 0) cands.push([x, 90, x - Math.atan2(m[0][1], m[0][2]) / D]);
    else cands.push([x, -90, Math.atan2(-m[0][1], -m[0][2]) / D - x]);
  }
  if (!prev) {
    const c = cands[0];
    return [wrap(0, c[0]), wrap(0, c[1]), wrap(0, c[2])];
  }
  let best = cands[0];
  let bestD = Infinity;
  for (const c of cands) {
    const u: Vec3 = [wrap(prev[0], c[0]), wrap(prev[1], c[1]), wrap(prev[2], c[2])];
    const d = Math.max(Math.abs(u[0] - prev[0]), Math.abs(u[1] - prev[1]), Math.abs(u[2] - prev[2]));
    if (d < bestD) {
      bestD = d;
      best = u;
    }
  }
  return best;
}

// ---------- 时间与错峰工具（输入均为绝对 tick，可为小数） ----------
type EaseName = keyof typeof EASE;
const easeFn = (e?: EaseName | Easing): Easing => (typeof e === 'function' ? e : e ? EASE[e] : EASE.linear);

/** tick 在窗口 [start, end] 内的进度 0..1（夹紧），可加缓动 */
export function progress(tick: number, start: number, end: number, e?: EaseName | Easing): number {
  return easeFn(e)(end > start ? clamp((tick - start) / (end - start)) : tick >= end ? 1 : 0);
}

/**
 * 批量错峰：n 个对象共享窗口 [start, end]，第 i 个的起点后移 i/(n−1)·spread·(end−start)，
 * 各自用时 (1−spread)·(end−start)。spread ∈ [0,1)：0 = 齐动，越大越像波浪。返回第 i 个的进度 0..1。
 */
export function stagger(tick: number, i: number, n: number, start: number, end: number, spread = 0.5, e?: EaseName | Easing): number {
  const span = end - start;
  const sp = clamp(spread, 0, 0.999);
  const s0 = start + (n > 1 ? i / (n - 1) : 0) * sp * span;
  return progress(tick, s0, s0 + (1 - sp) * span, e);
}

/** 匀速累计角（度）：每秒 degPerSec 度，从 start tick 起算；不取模，多圈连续 */
export const spinDeg = (tick: number, degPerSec: number, start = 0): number => ((tick - start) / TICKS_PER_SECOND) * degPerSec;

/**
 * 分段曲线：points = [[tick, value, ease?], …]，ease 描述从该点到下一点（math.ts 的 ease 名或函数）。
 * 早于首点取首点、晚于末点取末点。返回 (tick) => value。
 */
export function curve(points: readonly (readonly [number, number, (EaseName | Easing)?])[]): (tick: number) => number {
  if (points.length === 0) throw new Error('curve(): 至少需要一个点');
  for (let i = 1; i < points.length; i++) if (!(points[i][0] > points[i - 1][0])) throw new Error(`curve(): 第 ${i} 个点的 tick 必须大于前一个`);
  return (tick: number) => {
    if (tick <= points[0][0]) return points[0][1];
    for (let i = 1; i < points.length; i++) {
      const [t1, v1] = points[i];
      if (tick <= t1) {
        const [t0, v0, e] = points[i - 1];
        return v0 + (v1 - v0) * easeFn(e)((tick - t0) / (t1 - t0));
      }
    }
    return points[points.length - 1][1];
  };
}

// ---------- 层级模型 ----------

/**
 * 节点局部位姿（相对父节点坐标系）。局部矩阵：
 *   M_local = T(translation) · T(pivot) · R · S(scale) · T(−pivot)，R = R_orient · R_spin
 * - R_orient 来自 rotation（欧拉角，度，R = Rz·Ry·Rx）或 quat，二选一，默认不转；
 * - spin 绕节点自身局部轴（作用在 rotation 之前），deg 不取模，可多圈；
 * - pivot 是节点局部坐标里的铰点：旋转/缩放绕它进行，铰点本身落在父坐标 translation + pivot；
 * - scale 可为数或 Vec3，允许 0 与负值（镜像）。
 */
export interface LocalPose {
  translation?: Vec3;
  rotation?: Vec3;
  quat?: Quat;
  spin?: { axis: Vec3; deg: number };
  scale?: Vec3 | number;
  pivot?: Vec3;
}

/** 父级继承方式：rotation 'full'（默认）| 'yaw'（只跟随父级绕世界 Y 的朝向）| 'none'（只跟随位置）；scale 默认 true */
export interface Inherit {
  rotation?: 'full' | 'yaw' | 'none';
  scale?: boolean;
}

export interface NodeOptions {
  /** 父节点句柄或同一 rig 内的节点 id（可先引用后声明）；省略为世界根 */
  parent?: RigNode | string;
  /** 局部位姿：常量，或 (tick) => LocalPose（tick 为绝对 tick，可为小数） */
  pose?: LocalPose | ((tick: number) => LocalPose);
  inherit?: Inherit;
}

export interface PartOptions extends NodeOptions {
  color: RGB;
  /** 长方体基础尺寸，默认 [1,1,1]；盒子以节点原点为中心 */
  size?: Vec3;
  /** 输出的展示体 id，默认 `<rig>.<node>` */
  displayId?: string;
}

/** 世界位姿：world = T(translation) · R(rotation) · S(scale)，盒子角点 = T + R·(scale ∘ size ∘ c)，c ∈ {±½}³ */
export interface WorldPose {
  translation: Vec3;
  rotation: Mat3;
  scale: Vec3;
}

export interface RigOptions {
  /** 烘焙区间 [start, end]（整 tick），默认 [0, durationTicks]；区间外 core 保持首/末帧 */
  start?: number;
  end?: number;
  /** 容差：position 为盒子 8 个角点的最大偏差（方块），rotationDeg 为姿态夹角（度）。默认 0.02 / 2（与 packer 烘焙容差一致） */
  tolerance?: { position?: number; rotationDeg?: number };
  /** 每个部件的关键帧预算，默认且最多 LIMITS.maxKeyframesPerTrack（1024） */
  maxKeysPerPart?: number;
  /** 每 tick 的误差检查点数，默认 4（检查 1/4 tick 处） */
  checksPerTick?: number;
}

export interface RigErrorStat {
  position: number;
  rotationDeg: number;
  part?: string;
  tick?: number;
}

export interface RigPartReport {
  node: string;
  displayId: string;
  keys: number;
  preview: RigErrorStat;
  slerp: RigErrorStat;
  /** 相邻关键帧间最大姿态变化（度）；> 120 时 packer 会自动拆段（entity.rotation_split） */
  maxStepRotationDeg: number;
}

export interface RigReport {
  id: string;
  span: [number, number];
  nodes: number;
  parts: number;
  depth: number;
  tolerance: { position: number; rotationDeg: number };
  maxKeysPerPart: number;
  checksPerTick: number;
  keys: number;
  /** core 预览语义（欧拉角逐分量线性插值）下，相对真实层级的最大误差 */
  preview: RigErrorStat;
  /** 关键帧间按四元数最短弧插值（客户端语义）的最大误差 */
  slerp: RigErrorStat;
  partsDetail: RigPartReport[];
}

export class RigNode {
  readonly id: string;
  readonly rig: Rig;
  readonly parentRef?: RigNode | string;
  readonly pose: LocalPose | ((tick: number) => LocalPose);
  readonly inherit: Required<Inherit>;
  readonly part?: { color: RGB; size: Vec3; displayId: string };
  readonly source?: string;

  constructor(rig: Rig, id: string, o: NodeOptions, part: RigNode['part'], source: string | undefined) {
    this.rig = rig;
    this.id = id;
    this.parentRef = o.parent;
    this.pose = o.pose ?? {};
    this.inherit = { rotation: o.inherit?.rotation ?? 'full', scale: o.inherit?.scale ?? true };
    this.part = part;
    this.source = source;
  }

  /** 部件对应的展示体 id（可作为发射器 attach）；纯分组节点为 undefined */
  get displayId(): string | undefined {
    return this.part?.displayId;
  }

  /** 任意 tick 的世界位姿（真实层级求值，不经过烘焙） */
  worldAt(tick: number): WorldPose {
    return this.rig.worldAt(this, tick);
  }

  /** 节点局部坐标中的点在 tick 时的世界坐标（挂点） */
  pointAt(tick: number, local: Vec3 = [0, 0, 0]): Vec3 {
    const w = this.worldAt(tick);
    const p = rotateVec(w.rotation, [local[0] * w.scale[0], local[1] * w.scale[1], local[2] * w.scale[2]]);
    return [w.translation[0] + p[0], w.translation[1] + p[1], w.translation[2] + p[2]];
  }
}

/** 层级求值中的结构性错误（循环、未知父级、剪切、非有限值、非法位姿） */
export class RigError extends Error {
  readonly code: string;
  readonly node: RigNode;
  readonly tick?: number;
  readonly hint?: string;
  constructor(code: string, node: RigNode, message: string, tick?: number, hint?: string) {
    super(message);
    this.code = code;
    this.node = node;
    this.tick = tick;
    this.hint = hint;
  }
}

/** rig 烘焙时向构建器写展示体的最小接口（由 SceneBuilder 实现） */
export interface RigHost {
  readonly duration: number;
  bakedDisplay(id: string, color: RGB, size: Vec3, source: string | undefined): { append(tick: number, pose: DisplayPose, source: string | undefined): unknown };
}

interface LocalEval {
  t: Vec3;
  r: Mat3;
  s: Vec3;
}

const isFiniteVec = (v: unknown, n = 3): boolean => Array.isArray(v) && v.length === n && v.every((x) => typeof x === 'number' && Number.isFinite(x));
const transpose = (m: Mat3): Mat3 => [[m[0][0], m[1][0], m[2][0]], [m[0][1], m[1][1], m[2][1]], [m[0][2], m[1][2], m[2][2]]];
const diag = (s: Vec3): Mat3 => [[s[0], 0, 0], [0, s[1], 0], [0, 0, s[2]]];
const mul3 = (a: Vec3, b: Vec3): Vec3 => [a[0] * b[0], a[1] * b[1], a[2] * b[2]];
const add3 = (a: Vec3, b: Vec3): Vec3 => [a[0] + b[0], a[1] + b[1], a[2] + b[2]];
const sub3 = (a: Vec3, b: Vec3): Vec3 => [a[0] - b[0], a[1] - b[1], a[2] - b[2]];

/** 父级旋转里绕世界 Y 的朝向（局部 +X 在水平面的投影；+X 竖直时改用 +Z） */
function yawMatrix(r: Mat3): Mat3 {
  let th: number;
  if (Math.hypot(r[0][0], r[2][0]) > 1e-6) th = Math.atan2(-r[2][0], r[0][0]);
  else th = Math.atan2(r[0][2], r[2][2]);
  const c = Math.cos(th);
  const s = Math.sin(th);
  return [[c, 0, s], [0, 1, 0], [-s, 0, c]];
}

/**
 * 一组层级节点。s.rig(id, opts) 创建；构建结束时自动烘焙（每个部件一个展示体）。
 */
export class Rig {
  readonly id: string;
  readonly opts: RigOptions;
  readonly source?: string;
  readonly nodes = new Map<string, RigNode>();
  readonly order: RigNode[] = [];
  readonly issues: SceneIssue[] = [];
  report?: RigReport;
  private host: RigHost;
  private baked = false;

  constructor(host: RigHost, id: string, opts: RigOptions, source: string | undefined) {
    this.host = host;
    this.id = id;
    this.opts = opts;
    this.source = source;
  }

  get partCount(): number {
    return this.order.filter((n) => n.part).length;
  }

  /** 分组 / 骨骼节点：不可见，只提供坐标系 */
  node(id: string, o: NodeOptions = {}): RigNode {
    return this.add(id, o, undefined);
  }

  /** 可见部件：节点 + 以节点原点为中心的长方体，烘焙为一个展示体 */
  part(id: string, o: PartOptions): RigNode {
    const size: Vec3 = o.size ? [...o.size] : [1, 1, 1];
    return this.add(id, o, { color: [...o.color], size, displayId: o.displayId ?? `${this.id}.${id}` });
  }

  private add(id: string, o: NodeOptions, part: RigNode['part']): RigNode {
    const source = sourceFromStack(new Error().stack);
    const n = new RigNode(this, id, o, part, source);
    if (this.baked) throw new Error(`rig "${this.id}" 已烘焙，不能再添加节点 "${id}"`);
    if (this.nodes.has(id)) {
      this.issues.push({ code: 'rig_duplicate_id', severity: 'error', path: this.path(id), message: `rig "${this.id}" 中节点 id "${id}" 重复`, source });
    } else this.nodes.set(id, n);
    this.order.push(n);
    return n;
  }

  private path(node: string): string {
    return `rigs.${this.id}.${node}`;
  }

  /** 内部：解析父级（字符串引用在本 rig 内查找） */
  parentOf(n: RigNode): RigNode | undefined {
    const p = n.parentRef;
    if (p === undefined) return undefined;
    if (typeof p !== 'string') return p;
    const found = this.nodes.get(p);
    if (!found) {
      const known = [...this.nodes.keys()].slice(0, 8).join(', ');
      throw new RigError('rig_unknown_parent', n, `节点 "${n.id}" 的父级 "${p}" 不存在于 rig "${this.id}"`, undefined, known ? `已有节点: ${known}` : undefined);
    }
    return found;
  }

  /** 内部：节点局部变换（已折算 pivot） */
  local(n: RigNode, tick: number): LocalEval {
    const p = typeof n.pose === 'function' ? synchronous('rig.pose', n.pose(tick)) : n.pose;
    const bad = (what: string, v?: unknown) => new RigError('rig_invalid_pose', n, `节点 "${n.id}" 在 tick ${tick} 的 ${what} 非法${v === undefined ? '' : `: ${JSON.stringify(v)}`}`, tick);
    if (typeof p !== 'object' || p === null) throw bad('pose（应为对象）', p);
    const t = p.translation ?? [0, 0, 0];
    const pv = p.pivot ?? [0, 0, 0];
    const sc = p.scale ?? 1;
    const s: Vec3 = typeof sc === 'number' ? [sc, sc, sc] : sc;
    if (!isFiniteVec(t)) throw new RigError('rig_nonfinite', n, `节点 "${n.id}" 在 tick ${tick} 的 translation 不是有限三维向量: ${JSON.stringify(t)}`, tick);
    if (!isFiniteVec(pv)) throw new RigError('rig_nonfinite', n, `节点 "${n.id}" 在 tick ${tick} 的 pivot 不是有限三维向量: ${JSON.stringify(pv)}`, tick);
    if (!isFiniteVec(s)) throw new RigError('rig_nonfinite', n, `节点 "${n.id}" 在 tick ${tick} 的 scale 不是有限值: ${JSON.stringify(sc)}`, tick);
    if (p.rotation !== undefined && p.quat !== undefined) throw bad('rotation 与 quat（只能二选一）');
    let r: Mat3 = I3;
    if (p.rotation !== undefined) {
      if (!isFiniteVec(p.rotation)) throw new RigError('rig_nonfinite', n, `节点 "${n.id}" 在 tick ${tick} 的 rotation 不是有限三维向量: ${JSON.stringify(p.rotation)}`, tick);
      r = eulerToMatrix(p.rotation);
    } else if (p.quat !== undefined) {
      if (!isFiniteVec(p.quat, 4) || Math.hypot(...p.quat) < 1e-9) throw bad('quat（应为非零有限 [x,y,z,w]）', p.quat);
      r = quatToMatrix(p.quat);
    }
    if (p.spin !== undefined) {
      if (!isFiniteVec(p.spin.axis) || Math.hypot(...p.spin.axis) < 1e-9 || !Number.isFinite(p.spin.deg)) throw bad('spin（axis 应为非零向量，deg 为有限数）', p.spin);
      r = mulMat3(r, axisAngleMatrix(p.spin.axis, p.spin.deg));
    }
    // T(t)·T(pv)·R·S·T(−pv) 的平移部分 = t + pv − R·(S∘pv)
    const tl = sub3(add3(t, pv), rotateVec(r, mul3(s, pv)));
    return { t: tl, r, s: [...s] };
  }

  /** 任意 tick 的世界位姿；结构性错误抛 RigError */
  worldAt(node: RigNode | string, tick: number): WorldPose {
    const n = typeof node === 'string' ? this.nodes.get(node) : node;
    if (!n) throw new Error(`rig "${this.id}" 中没有节点 "${String(node)}"`);
    return evalWorld(n, tick, new Map(), new Set());
  }

  /** 解析父级并检查循环；返回节点深度（根 = 1） */
  private topology(): Map<RigNode, number> {
    const depth = new Map<RigNode, number>();
    const visit = (n: RigNode, stack: RigNode[]): number => {
      const known = depth.get(n);
      if (known !== undefined) return known;
      if (stack.includes(n)) {
        const loop = [...stack.slice(stack.indexOf(n)), n].map((x) => x.id).join(' → ');
        throw new RigError('rig_cycle', n, `rig "${this.id}" 父子关系成环：${loop}`, undefined, '父子关系必须是一棵树；检查 parent 引用');
      }
      const p = n.rig.parentOf(n);
      const d = p ? visit(p, [...stack, n]) + 1 : 1;
      depth.set(n, d);
      return d;
    };
    for (const n of this.order) {
      try {
        visit(n, []);
      } catch (e) {
        if (!(e instanceof RigError)) throw e;
        this.pushError(e);
        depth.set(n, -1);
      }
    }
    return depth;
  }

  private pushError(e: RigError): void {
    if (this.issues.some((i) => i.code === e.code && i.path === this.pathOf(e.node))) return;
    this.issues.push({
      code: e.code,
      severity: 'error',
      path: this.pathOf(e.node),
      message: e.message,
      ...(e.tick !== undefined ? { value: e.tick } : {}),
      ...(e.hint ? { hint: e.hint } : {}),
      source: e.node.source ?? this.source,
    });
  }

  private pathOf(n: RigNode): string {
    return `rigs.${n.rig.id}.${n.id}`;
  }

  /** 烘焙：构建结束时由 SceneBuilder 调用一次 */
  bake(): void {
    if (this.baked) return;
    this.baked = true;
    const host = this.host;
    const a = Math.round(this.opts.start ?? 0);
    const b = Math.round(this.opts.end ?? host.duration);
    const tolPos = this.opts.tolerance?.position ?? 0.02;
    const tolRot = this.opts.tolerance?.rotationDeg ?? 2;
    const Q = Math.round(this.opts.checksPerTick ?? 4);
    const budget = Math.round(this.opts.maxKeysPerPart ?? MAX_TRACK_KEYS);
    const bad = (msg: string, value: unknown) => this.issues.push({ code: 'rig_options', severity: 'error', path: `rigs.${this.id}`, message: msg, value, source: this.source });
    if (!(a >= 0) || !(b >= a)) bad(`rig "${this.id}" 烘焙区间 [${a}, ${b}] 非法`, [a, b]);
    if (!(tolPos > 0) || !(tolRot > 0)) bad('tolerance.position 与 tolerance.rotationDeg 必须为正数', this.opts.tolerance);
    if (!(Q >= 1 && Q <= 16)) bad('checksPerTick 应为 1..16 的整数', this.opts.checksPerTick);
    if (!(budget >= 1 && budget <= MAX_TRACK_KEYS)) bad(`maxKeysPerPart 应为 1..${MAX_TRACK_KEYS}`, this.opts.maxKeysPerPart);
    const samples = (b - a) * Q * this.partCount;
    if (samples > MAX_BAKE_SAMPLES) {
      bad(`rig "${this.id}" 烘焙采样 ${samples}（区间 ${b - a} tick × ${Q} 检查点/tick × ${this.partCount} 部件）超过 ${MAX_BAKE_SAMPLES}`, samples);
      this.issues[this.issues.length - 1].hint = '降低 checksPerTick、缩短 start/end 区间，或拆成多个 rig';
    }
    const depth = this.topology();
    const parts = this.order.filter((n) => n.part && (depth.get(n) ?? -1) > 0 && this.nodes.get(n.id) === n);
    const report: RigReport = {
      id: this.id,
      span: [a, b],
      nodes: this.order.length,
      parts: this.partCount,
      depth: Math.max(0, ...depth.values()),
      tolerance: { position: tolPos, rotationDeg: tolRot },
      maxKeysPerPart: budget,
      checksPerTick: Q,
      keys: 0,
      preview: { position: 0, rotationDeg: 0 },
      slerp: { position: 0, rotationDeg: 0 },
      partsDetail: [],
    };
    this.report = report;
    if (this.issues.some((i) => i.code === 'rig_options')) return;
    if (this.partCount === 0) {
      this.issues.push({ code: 'rig_empty', severity: 'warning', path: `rigs.${this.id}`, message: `rig "${this.id}" 没有可见部件（rig.part），不会产生展示体`, source: this.source });
      return;
    }

    // 1) 在 1/Q tick 网格上按真实层级求世界位姿（同一时刻共享祖先求值）
    const G = (b - a) * Q;
    const truth = new Map<RigNode, WorldPose[]>();
    const failed = new Set<RigNode>();
    for (const p of parts) truth.set(p, new Array(G + 1));
    for (let k = 0; k <= G; k++) {
      const tick = a + k / Q;
      const memo = new Map<RigNode, WorldPose>();
      for (const p of parts) {
        if (failed.has(p)) continue;
        try {
          truth.get(p)![k] = evalWorld(p, tick, memo, new Set());
        } catch (e) {
          if (!(e instanceof RigError)) throw e;
          this.pushError(e);
          failed.add(p);
        }
      }
    }

    // 2) 每个部件：连续欧拉轨迹 + 误差驱动的关键帧选择
    for (const p of parts) {
      if (failed.has(p)) continue;
      const res = fitPart(p, truth.get(p)!, a, Q, tolPos, tolRot, budget);
      for (const i of res.issues) this.issues.push({ ...i, path: this.pathOf(p), source: p.source ?? this.source });
      const track = host.bakedDisplay(p.part!.displayId, p.part!.color, p.part!.size, p.source ?? this.source);
      for (const k of res.keys) track.append(a + k / Q, { translation: res.T[k], rotation: res.E[k], scale: res.S[k] }, p.source ?? this.source);
      const pr: RigPartReport = {
        node: p.id,
        displayId: p.part!.displayId,
        keys: res.keys.length,
        preview: res.preview,
        slerp: res.slerp,
        maxStepRotationDeg: r4(res.maxStepRot),
      };
      report.partsDetail.push(pr);
      report.keys += res.keys.length;
      for (const m of ['preview', 'slerp'] as const) {
        const agg = report[m];
        const cur = pr[m];
        if (cur.position > agg.position) Object.assign(agg, { position: cur.position, part: p.id, tick: cur.tick });
        if (cur.rotationDeg > agg.rotationDeg) agg.rotationDeg = cur.rotationDeg;
      }
    }
  }
}

const MAX_TRACK_KEYS = 1024;
/** 相邻关键帧允许的最大姿态差（度），留出余量避免最短弧在 180° 处二义 */
const MAX_KEY_STEP_DEG = 170;
/** 单个 rig 的真值采样上限（区间 × 检查密度 × 部件数），约束内存与耗时 */
const MAX_BAKE_SAMPLES = 4_000_000;
const r4 = (x: number) => Math.round(x * 1e4) / 1e4;

function evalWorld(n: RigNode, tick: number, memo: Map<RigNode, WorldPose>, stack: Set<RigNode>): WorldPose {
  const hit = memo.get(n);
  if (hit) return hit;
  if (stack.has(n)) throw new RigError('rig_cycle', n, `rig "${n.rig.id}" 父子关系成环（经过 "${n.id}"）`, undefined, '父子关系必须是一棵树；检查 parent 引用');
  stack.add(n);
  const parent = n.rig.parentOf(n);
  const l = n.rig.local(n, tick);
  let w: WorldPose;
  if (!parent) w = { translation: l.t, rotation: l.r, scale: l.s };
  else {
    const pw = evalWorld(parent, tick, memo, stack);
    const rEff = n.inherit.rotation === 'none' ? I3 : n.inherit.rotation === 'yaw' ? yawMatrix(pw.rotation) : pw.rotation;
    const sEff: Vec3 = n.inherit.scale ? pw.scale : [1, 1, 1];
    // R_eff·S_eff·R_l·S_l = (R_eff·R_l)·(R_lᵀ·S_eff·R_l)·S_l；中间项必须是对角阵，否则是剪切，T·R·S 无法表示
    const dm = mulMat3(mulMat3(transpose(l.r), diag(sEff)), l.r);
    const off = Math.max(Math.abs(dm[0][1]), Math.abs(dm[0][2]), Math.abs(dm[1][2]));
    const mag = Math.max(1, Math.abs(sEff[0]), Math.abs(sEff[1]), Math.abs(sEff[2]));
    if (off > 1e-6 * mag) {
      throw new RigError(
        'rig_shear',
        n,
        `节点 "${n.id}" 在 tick ${r4(tick)} 产生剪切：父级非均匀缩放 ${JSON.stringify(sEff.map(r4))} 与本节点旋转不对齐（非对角分量 ${off.toExponential(2)}），T·R·S 展示体无法表示`,
        tick,
        '把非均匀缩放放在叶子部件自身（不要让带子节点的分组做非均匀缩放），或让子节点旋转与父级缩放轴对齐，或设 inherit.scale=false',
      );
    }
    w = {
      translation: add3(pw.translation, rotateVec(rEff, mul3(sEff, l.t))),
      rotation: mulMat3(rEff, l.r),
      scale: [dm[0][0] * l.s[0], dm[1][1] * l.s[1], dm[2][2] * l.s[2]],
    };
  }
  if (!isFiniteVec(w.translation) || !isFiniteVec(w.scale)) throw new RigError('rig_nonfinite', n, `节点 "${n.id}" 在 tick ${r4(tick)} 的世界位姿出现非有限值`, tick);
  stack.delete(n);
  memo.set(n, w);
  return w;
}

interface FitResult {
  keys: number[];
  T: Vec3[];
  E: Vec3[];
  S: Vec3[];
  preview: RigErrorStat;
  slerp: RigErrorStat;
  maxStepRot: number;
  issues: Omit<SceneIssue, 'path'>[];
}

/** 按 8 个角点求两个位姿的最大偏差（方块） */
function cornerError(t1: Vec3, r1: Mat3, s1: Vec3, t2: Vec3, r2: Mat3, s2: Vec3, half: Vec3): number {
  let m = 0;
  for (const cx of [-1, 1])
    for (const cy of [-1, 1])
      for (const cz of [-1, 1]) {
        const c: Vec3 = [cx * half[0], cy * half[1], cz * half[2]];
        const p1 = add3(t1, rotateVec(r1, mul3(s1, c)));
        const p2 = add3(t2, rotateVec(r2, mul3(s2, c)));
        const d = Math.hypot(p1[0] - p2[0], p1[1] - p2[1], p1[2] - p2[2]);
        if (d > m) m = d;
      }
  return m;
}

const lerp3 = (x: Vec3, y: Vec3, u: number): Vec3 => [x[0] + (y[0] - x[0]) * u, x[1] + (y[1] - x[1]) * u, x[2] + (y[2] - x[2]) * u];

function fitPart(p: RigNode, truth: WorldPose[], a: number, Q: number, tolPos: number, tolRot: number, budget: number): FitResult {
  const G = truth.length - 1;
  const half: Vec3 = [p.part!.size[0] / 2, p.part!.size[1] / 2, p.part!.size[2] / 2];
  const issues: FitResult['issues'] = [];
  const T = truth.map((w) => w.translation);
  const S = truth.map((w) => w.scale);
  const R = truth.map((w) => w.rotation);
  // 连续欧拉轨迹：每个 1/Q tick 取最接近上一点的等价解，多圈旋转自然展开
  const E: Vec3[] = new Array(G + 1);
  let jump = 0;
  let jumpAt = 0;
  for (let k = 0; k <= G; k++) {
    E[k] = matrixToEulerNear(R[k], k > 0 ? E[k - 1] : undefined);
    if (k > 0) {
      const d = Math.max(...E[k].map((v, i) => Math.abs(v - E[k - 1][i])));
      if (d > jump) {
        jump = d;
        jumpAt = k;
      }
    }
  }
  if (jump > 90) {
    issues.push({
      code: 'rig_undersampled',
      severity: 'error',
      message: `部件 "${p.id}" 在 tick ${r4(a + jumpAt / Q)} 附近 1/${Q} tick 内欧拉角变化 ${r4(jump)}°，转速超出可连续展开的范围`,
      value: a + jumpAt / Q,
      hint: '降低该时段的转速，或提高 checksPerTick',
    });
  }
  const Qt = R.map(matrixToQuat);
  const visible = (s: Vec3) => Math.max(Math.abs(s[0] * half[0]), Math.abs(s[1] * half[1]), Math.abs(s[2] * half[2])) > 1e-4;
  type SegErr = { e: number; at: number; pPos: number; pRot: number; sPos: number; sRot: number; atP: number };
  const segErr = (i0: number, i1: number): SegErr => {
    const out: SegErr = { e: 0, at: -1, pPos: 0, pRot: 0, sPos: 0, sRot: 0, atP: -1 };
    for (let k = i0 + 1; k < i1; k++) {
      const u = (k - i0) / (i1 - i0);
      const t = lerp3(T[i0], T[i1], u);
      const s = lerp3(S[i0], S[i1], u);
      const rp = eulerToMatrix(lerp3(E[i0], E[i1], u));
      const rs = quatToMatrix(quatSlerp(Qt[i0], Qt[i1], u));
      const pPos = cornerError(T[k], R[k], S[k], t, rp, s, half);
      const sPos = cornerError(T[k], R[k], S[k], t, rs, s, half);
      const vis = visible(S[k]) || visible(s);
      const pRot = vis ? rotationAngleDeg(R[k], rp) : 0;
      const sRot = vis ? rotationAngleDeg(R[k], rs) : 0;
      const e = Math.max(pPos / tolPos, sPos / tolPos, pRot / tolRot, sRot / tolRot);
      if (pPos > out.pPos) {
        out.pPos = pPos;
        out.atP = k;
      }
      out.pRot = Math.max(out.pRot, pRot);
      out.sPos = Math.max(out.sPos, sPos);
      out.sRot = Math.max(out.sRot, sRot);
      if (e > out.e) {
        out.e = e;
        out.at = k;
      }
    }
    // 相邻关键帧姿态差接近 180° 时最短弧方向不确定：即使误差恰好达标也强制再分
    if (rotationAngleDeg(R[i0], R[i1]) >= MAX_KEY_STEP_DEG && visible(S[i0]) && i1 - i0 > Q) {
      out.e = Math.max(out.e, 1.5);
      if (out.at < 0) out.at = Math.round((i0 + i1) / 2);
    }
    return out;
  };

  // 静止部件：一帧即可
  let constant = true;
  for (let k = 1; k <= G && constant; k++) {
    if (cornerError(T[k], R[k], S[k], T[0], R[0], S[0], half) > tolPos * 0.25 || (visible(S[k]) && rotationAngleDeg(R[k], R[0]) > tolRot * 0.25)) constant = false;
  }
  if (constant || G === 0) {
    return { keys: [0], T, E, S, preview: { position: 0, rotationDeg: 0 }, slerp: { position: 0, rotationDeg: 0 }, maxStepRot: 0, issues };
  }

  // 误差驱动的分裂：从首尾两帧开始，反复在最差区段的最大误差处（取整 tick）插帧
  const keys = [0, G];
  const segs: SegErr[] = [segErr(0, G)];
  let stuck = false;
  for (;;) {
    let worst = -1;
    for (let i = 0; i < segs.length; i++) {
      if (segs[i].e > 1 && (worst < 0 || segs[i].e > segs[worst].e) && keys[i + 1] - keys[i] > Q) worst = i;
    }
    if (worst < 0) break;
    if (keys.length >= budget) {
      stuck = true;
      break;
    }
    const i0 = keys[worst];
    const i1 = keys[worst + 1];
    let at = Math.round(segs[worst].at / Q) * Q;
    if (at <= i0 || at >= i1) at = i0 + Math.max(1, Math.round((i1 - i0) / Q / 2)) * Q;
    keys.splice(worst + 1, 0, at);
    segs.splice(worst, 1, segErr(i0, at), segErr(at, i1));
  }

  const preview: RigErrorStat = { position: 0, rotationDeg: 0 };
  const slerp: RigErrorStat = { position: 0, rotationDeg: 0 };
  let worstE = 0;
  let worstAt = 0;
  let unsplittable = false;
  segs.forEach((s, i) => {
    if (s.pPos > preview.position) Object.assign(preview, { position: s.pPos, tick: r4(a + s.atP / Q) });
    preview.rotationDeg = Math.max(preview.rotationDeg, s.pRot);
    slerp.position = Math.max(slerp.position, s.sPos);
    slerp.rotationDeg = Math.max(slerp.rotationDeg, s.sRot);
    if (s.e > worstE) {
      worstE = s.e;
      worstAt = s.at;
      unsplittable = keys[i + 1] - keys[i] <= Q;
    }
  });
  for (const st of [preview, slerp]) {
    st.position = r4(st.position);
    st.rotationDeg = r4(st.rotationDeg);
  }
  let maxStepRot = 0;
  for (let i = 1; i < keys.length; i++) maxStepRot = Math.max(maxStepRot, rotationAngleDeg(R[keys[i - 1]], R[keys[i]]));
  if (worstE > 1) {
    const what = `预览误差 ${preview.position} 方块 / ${preview.rotationDeg}°，最短弧误差 ${slerp.position} 方块 / ${slerp.rotationDeg}°，容差 ${tolPos} 方块 / ${tolRot}°`;
    if (stuck) {
      issues.push({
        code: 'rig_budget',
        severity: 'error',
        message:
          preview.position <= tolPos && slerp.position <= tolPos && preview.rotationDeg <= tolRot && slerp.rotationDeg <= tolRot
            ? `部件 "${p.id}" 用满 ${budget} 个关键帧，误差已在容差内，但仍有相邻关键帧姿态差 ≥ ${MAX_KEY_STEP_DEG}°（tick ${r4(a + worstAt / Q)} 附近），最短弧插值方向不确定：${what}`
            : `部件 "${p.id}" 用满 ${budget} 个关键帧仍超出容差（最差在 tick ${r4(a + worstAt / Q)}）：${what}`,
        value: { keys: keys.length, budget, tick: r4(a + worstAt / Q) },
        hint: '提高 maxKeysPerPart（≤1024），或显式放宽 tolerance，或缩短烘焙区间 / 降低运动频率',
      });
    } else if (unsplittable) {
      issues.push({
        code: 'rig_undersampled',
        severity: 'error',
        message: `部件 "${p.id}" 在 tick ${r4(a + worstAt / Q)} 处即使每 tick 一帧仍超出容差：${what}`,
        value: r4(a + worstAt / Q),
        hint: '整 tick 关键帧无法表达这段运动（太快或有跳变）；降低该时段的速度、避免位姿瞬切，或显式放宽 tolerance',
      });
    }
  }
  return { keys, T, E, S, preview, slerp, maxStepRot, issues };
}
