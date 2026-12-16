import { isAsyncFunction } from 'node:util/types';
import type { Vec3 } from '../types.ts';
import { buildAtlas } from './atlas.ts';
import type { AtlasBox } from './atlas.ts';
import { makeClip } from './model-animation.ts';
import type { ClipWriter } from './model-animation.ts';
import { checkId, checkObject, invalid, rotation, uuid, vec } from './model-common.ts';

export interface ModelAsset {
  id: string;
  bbmodel: Record<string, unknown>;
  effectOnly?: boolean;
  actions?: Record<string, unknown>;
  forward?: '+z' | '-z';
  scale?: number;
  hitbox?: Record<string, unknown>;
}

export interface ModelOptions extends Omit<ModelAsset, 'id' | 'bbmodel'> {
  seed?: number;
  /** 图集边长上限，交由 buildAtlas 检查。 */
  atlas?: number;
}

type Box = AtlasBox & {
  origin?: Vec3;
  rotation?: Vec3;
} & (
  | { from: Vec3; to: Vec3; center?: never; size?: never }
  | { center: Vec3; size: Vec3; from?: never; to?: never }
);

interface BoneWriter {
  /** 方块 ID 在本骨骼内唯一。省略 origin 时绕骨骼枢轴旋转。 */
  box(id: string, box: Box): BoneWriter;
  /** 挂点按全模型名称引用，位置使用绑定姿态下的模型坐标。 */
  locator(id: string, locator: Vec3 | { position: Vec3; rotation?: Vec3 }): BoneWriter;
}

export interface ModelWriter {
  /** 静态枢轴为模型绝对坐标（16 单位/格），角度制。父骨骼可以稍后声明。 */
  bone(id: string, bone: { origin: Vec3; parent?: string; rotation?: Vec3 }): BoneWriter;
  /** 20 tick/秒。位置为父空间增量，旋转为静态角增量，缩放为倍率。 */
  clip(id: string, durationTicks: number, options?: { loop?: boolean }): ClipWriter;
}

interface Group {
  name: string;
  uuid: string;
  origin: Vec3;
  rotation: Vec3;
  visibility: true;
  export: true;
  children: (string | Group)[];
}

function bounds(path: string, box: Box) {
  let from: Vec3, to: Vec3;
  if (box.center !== undefined || box.size !== undefined) {
    if (box.from !== undefined || box.to !== undefined) invalid(path, '不能混用 center/size 与 from/to');
    const center = vec(path + '/center', box.center!);
    const size = vec(path + '/size', box.size!);
    if (size.some(n => n <= 0)) invalid(path + '/size', '各轴尺寸必须为正');
    from = vec(path + '/from', center.map((n, i) => n - size[i] / 2) as Vec3);
    to = vec(path + '/to', center.map((n, i) => n + size[i] / 2) as Vec3);
  } else {
    from = vec(path + '/from', box.from!);
    to = vec(path + '/to', box.to!);
  }
  if (from.some((n, i) => Math.fround(n) >= Math.fround(to[i]))) invalid(path, '模型精度下 from 各轴必须小于 to');
  return { from, to };
}

function hierarchy(model: string, groups: Map<string, Group>, parents: Map<string, string>) {
  const roots: Group[] = [];
  for (const [name, group] of groups) {
    const path = `${model}/bone/${name}/parent`;
    const chain = new Set([name]);
    for (let p = parents.get(name); p !== undefined; p = parents.get(p)) {
      if (!groups.has(p)) invalid(path, `父骨骼不存在：${p}`);
      if (chain.has(p)) invalid(path, `骨骼循环引用：${[...chain, p].join(' → ')}`);
      chain.add(p);
      // serde_json 默认最多 127 层容器，骨骼每级含一个对象及一个 children 数组。
      if (chain.size > 62) invalid(path, '骨骼层级过深');
    }
    const parent = parents.get(name);
    if (parent === undefined) roots.push(group);
    else groups.get(parent)!.children.push(group);
  }
  return roots;
}

// 只复制 JSON 数据，避免回调、循环引用或非有限数在后续序列化时被静默丢弃。
function metadata(path: string, value: Record<string, unknown>) {
  checkObject(path, value);
  const seen = new Set<object>();
  function copy(at: string, data: unknown): unknown {
    if (data === null || typeof data === 'string' || typeof data === 'boolean' || Number.isFinite(data)) return data;
    if (typeof data !== 'object' || seen.has(data)) invalid(at, '需要无环 JSON 数据');
    seen.add(data);
    let result;
    if (Array.isArray(data)) {
      result = Array.from(data, (v, i) => copy(`${at}[${i}]`, v));
    } else {
      const proto = Object.getPrototypeOf(data);
      if (proto !== Object.prototype && proto !== null) invalid(at, '需要普通 JSON 对象');
      result = Object.fromEntries(Object.entries(data).map(([k, v]) => [k, copy(`${at}/${k}`, v)]));
    }
    seen.delete(data);
    return result;
  }
  return copy(path, value) as Record<string, unknown>;
}

// 保留图集诊断（含冲突来源、像素坐标和 cause），再补上作者使用的逻辑名称。
function bakeAtlas(model: string, boxes: (AtlasBox & { path: string })[], options: ModelOptions) {
  try {
    return buildAtlas(boxes, { seed: options.seed, maxSize: options.atlas });
  } catch (error) {
    if (error instanceof Error && 'details' in error && error.details && typeof error.details === 'object'
        && 'path' in error.details && typeof error.details.path === 'string') {
      const path = error.details.path;
      const modelPath = path.startsWith('boxes[')
        ? path.replace(/^boxes\[(\d+)\]/, (_, i) => boxes[i].path)
        : `${model}/${path === 'maxSize' ? 'atlas' : path}`;
      Object.assign(error.details, { modelPath });
      error.message = `${modelPath}: ${error.message}`;
    }
    throw error;
  }
}

/** 同步展开作者函数。角色和独立特效共用同一份 bbmodel，朝向和比例交给项目层处理。 */
export function model(id: string, draw: (m: ModelWriter) => void, opts: ModelOptions = {}): ModelAsset {
  checkId(`model/${id}`, id);
  checkObject(id, opts);
  const { effectOnly, actions, forward, scale, hitbox } = opts;
  if (effectOnly !== undefined && typeof effectOnly !== 'boolean') invalid(id + '/effectOnly', '需要布尔值');
  if (forward !== undefined && forward !== '+z' && forward !== '-z') invalid(id + '/forward', '朝向应为 +z 或 -z');
  if (scale !== undefined && (!Number.isFinite(scale) || !Number.isFinite(Math.fround(scale)) || Math.fround(scale) <= 0)) {
    invalid(id + '/scale', '需要有限正数');
  }

  const groups = new Map<string, Group>();
  const parents = new Map<string, string>();
  const locators = new Set<string>();
  const clips = new Map<string, ReturnType<typeof makeClip>>();
  const boxes: (AtlasBox & { path: string })[] = [];
  const elements: Record<string, unknown>[] = [];
  let drawing = true;
  function checkDrawing(path: string) {
    if (!drawing) invalid(path, '只能在 draw 内写入模型');
  }

  function bone(name: string, spec: Parameters<ModelWriter['bone']>[1]): BoneWriter {
    const path = `${id}/bone/${name}`;
    checkDrawing(path);
    checkId(path, name);
    checkObject(path, spec);
    if (groups.has(name)) invalid(path, '骨骼 ID 重复');
    if (groups.size >= 4096) invalid(path, '最多 4096 个骨骼');
    if (spec.parent !== undefined) {
      checkId(path + '/parent', spec.parent);
      parents.set(name, spec.parent);
    }
    const group: Group = {
      name, uuid: uuid(path), origin: vec(path + '/origin', spec.origin), rotation: rotation(path, spec.rotation),
      visibility: true, export: true, children: [],
    };
    groups.set(name, group);
    const cubes = new Set<string>();
    function add(key: string, part: string, element: Record<string, unknown>) {
      checkDrawing(key);
      if (elements.length >= 16384) invalid(key, '最多 16384 个模型元素');
      const uid = uuid(key);
      elements.push({ name: part, uuid: uid, ...element });
      group.children.push(uid);
    }
    const writer: BoneWriter = {
      box(part, box) {
        const key = `${path}/box/${part}`;
        checkId(key, part);
        checkObject(key, box);
        if (cubes.has(part)) invalid(key, '方块 ID 重复');
        if (box.paint === undefined) invalid(key + '/paint', '缺少默认涂色');
        const origin = box.origin === undefined ? group.origin : vec(key + '/origin', box.origin);
        add(key, part, { type: 'cube', ...bounds(key, box), origin, rotation: rotation(key, box.rotation) });
        cubes.add(part);
        // Capture per-call UV and transform state. The tile itself is immutable
        // and shared intentionally so callbacks and deduplication keep identity.
        const faces = box.faces;
        if (faces !== undefined) checkObject(key + '/faces', faces);
        const snapshot = faces && Object.fromEntries(Object.entries(faces).map(([side, face]) => {
          if (!face || typeof face !== 'object' || !('tile' in face)) return [side, face];
          return [side, { ...face, ...(Array.isArray(face.uv) && { uv: [...face.uv] }) }];
        }));
        boxes.push({ path: key, paint: box.paint, faces: snapshot });
        return writer;
      },
      locator(part, locator) {
        const key = `${id}/locator/${part}`;
        checkId(key, part);
        if (locators.has(part)) invalid(key, '挂点 ID 重复');
        const point = Array.isArray(locator) ? { position: locator } : locator;
        checkObject(key, point);
        add(key, part, { type: 'locator', position: vec(key + '/position', point.position), rotation: rotation(key, point.rotation) });
        locators.add(part);
        return writer;
      },
    };
    return writer;
  }
  function clip(name: string, duration: number, options: { loop?: boolean } = {}) {
    const path = `${id}/clip/${name}`;
    checkDrawing(path);
    checkId(path, name);
    if (clips.has(name)) invalid(path, '动画 ID 重复');
    if (clips.size >= 512) invalid(path, '最多 512 个动画');
    const result = makeClip(id, name, duration, options);
    clips.set(name, result);
    return result.writer;
  }

  if (typeof draw !== 'function' || isAsyncFunction(draw)) invalid(id, 'draw 必须是同步函数');
  try {
    const result: unknown = draw({ bone, clip });
    if (result instanceof Promise) invalid(id, 'draw 必须同步执行');
  } catch (cause) {
    if (cause instanceof Error && 'code' in cause && typeof cause.code === 'string') throw cause;
    invalid(id, `draw 失败：${String(cause)}`, cause);
  } finally {
    drawing = false;
  }
  const outliner = hierarchy(id, groups, parents);
  const animations = Array.from(clips.values(), c => c.bake(groups));
  if (!boxes.length) invalid(id, '模型至少需要一个方块');
  const { size, faces, source } = bakeAtlas(id, boxes, opts);
  let i = 0;
  for (const element of elements) if (element.type === 'cube') element.faces = faces[i++];
  const resolution = { width: size, height: size };
  const textures = [{ id: '0', name: id + '.png', uuid: uuid(id + '/texture'), ...resolution, uv_width: size, uv_height: size, source }];
  const bbmodel = {
    meta: { format_version: '4.10', model_format: 'free', box_uv: false },
    name: id, resolution, elements, outliner, textures, animations,
  };
  const asset: ModelAsset = { id, bbmodel };
  if (effectOnly !== undefined) asset.effectOnly = effectOnly;
  if (actions !== undefined) asset.actions = metadata(id + '/actions', actions);
  if (forward !== undefined) asset.forward = forward;
  if (scale !== undefined) asset.scale = scale;
  if (hitbox !== undefined) asset.hitbox = metadata(id + '/hitbox', hitbox);
  return asset;
}
