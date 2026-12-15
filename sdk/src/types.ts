// 与 studio/docs/scene.md（studio-core v1）对齐。必填字段即 v1 最低格式；可选字段为 core 支持的扩展。
export type Vec3 = [number, number, number];
/** sRGB 编码值，每分量 0..1（等同 CSS rgb()/255） */
export type RGB = [number, number, number];

export const SCENE_VERSION = 1;
export const TICKS_PER_SECOND = 20;
export const EMITTER_KINDS = ['ring', 'burst', 'spiral', 'trail'] as const;
export type EmitterKind = (typeof EMITTER_KINDS)[number];
export const EASES = ['linear', 'step', 'smooth'] as const;
export type Ease = (typeof EASES)[number];

export interface CameraPose {
  eye: Vec3;
  target: Vec3;
  /** 垂直视场角，单位度，1..170 */
  fov: number;
}

export interface CameraKey extends CameraPose {
  tick: number;
  ease?: Ease;
}

export interface Camera extends CameraPose {
  /** 扩展：存在时覆盖静态值 */
  keyframes?: CameraKey[];
}

export interface Environment {
  sky: RGB;
  ground: RGB;
  /** 扩展：无限地面平面高度，默认 0，参与粒子碰撞 */
  groundY?: number;
  /** 晴天时间与显示亮度。未指定时间时保留作者的环境配色。 */
  timeOfDay?: number;
  gamma?: number;
  clouds?: boolean;
  groundMaterial?: 'stone' | 'stone_bricks' | 'deepslate_bricks' | 'solid';
  /** 预览地面半宽。0 隐藏，不改变碰撞平面。 */
  groundHalfExtent?: number;
}

export interface Block {
  /** 中心点 */
  position: Vec3;
  size: Vec3;
  color: RGB;
  id?: string;
  collide?: boolean;
  /** 方块发光等级，0 到 15。 */
  lightEmission?: number;
}

export interface MotionKey {
  /** 绝对 tick（场景时间），可为小数，严格递增 */
  tick: number;
  /** 叠加到 position 的偏移 */
  offset: Vec3;
  ease?: Ease;
}

export interface Emitter {
  kind: EmitterKind;
  /** 起始 tick（含） */
  start: number;
  /** 结束 tick（不含） */
  end: number;
  position: Vec3;
  color: RGB;
  /** 每 tick 生成数量，可为小数（core 按累计取整） */
  count: number;
  radius: number;
  /** 方块/tick */
  speed: number;
  /** 粒子寿命，整数 tick */
  lifetime: number;
  size: number;
  /** 方块/tick²，正值向下，负值上浮 */
  gravity: number;
  // ---- core 扩展（可选） ----
  id?: string;
  drag?: number;
  collide?: boolean;
  bounce?: number;
  friction?: number;
  axis?: Vec3;
  /** 每秒转数 */
  spin?: number;
  /** 沿 axis 的初速度，方块/tick */
  rise?: number;
  arms?: number;
  colorEnd?: RGB;
  sizeEnd?: number;
  alphaEnd?: number;
  /** 挂到 displays[].id：position/motion 变为展示体局部坐标，axis 随展示体旋转 */
  attach?: string;
  motion?: MotionKey[];
}

/** 展示体某一时刻的位姿；M = T(translation)·Rz·Ry·Rx·S(scale) */
export interface DisplayPose {
  /** 世界坐标中心 */
  translation: Vec3;
  /** 欧拉角（度），R = Rz·Ry·Rx；关键帧间逐分量线性插值，0→720 即转两圈。默认 [0,0,0] */
  rotation?: Vec3;
  /** 每轴 [-1024,1024]，0 合法（缩成看不见）。默认 [1,1,1] */
  scale?: Vec3;
}

export interface DisplayKey extends DisplayPose {
  /** 绝对 tick，可为小数，严格递增，[0, 2×maxDurationTicks] */
  tick: number;
  /** 本帧到下一帧的插值 */
  ease?: Ease;
}

/** 扩展：可动的长方体（不参与碰撞），可作为发射器挂点 */
export interface Display {
  id: string;
  color: RGB;
  /** 模型基础尺寸，每轴 (0,1024]，默认 [1,1,1] */
  size?: Vec3;
  keyframes: DisplayKey[];
}

export interface Scene {
  version: 1;
  id: string;
  seed: number;
  durationTicks: number;
  camera: Camera;
  environment: Environment;
  blocks: Block[];
  emitters: Emitter[];
  /** 扩展：展示体，≤ LIMITS.maxDisplays */
  displays?: Display[];
  /** core 忽略；SDK 写入来源信息（效果、变体、参数、阶段） */
  meta?: unknown;
}

export interface SceneIssue {
  /** 稳定的机器可读错误码；场景类错误码与 studio-core 一致（snake_case） */
  code: string;
  severity: 'error' | 'warning';
  /** 出错字段，与 core 同风格：emitters[3].end、camera.fov；空串表示整体 */
  path: string;
  message: string;
  value?: unknown;
  /** 修复提示 */
  hint?: string;
  /** 产生该字段的脚本调用位置 file:line:col（仅 SDK 构建时可用） */
  source?: string;
  /** 与此条同 code、同来源而被折叠省略的条数 */
  more?: number;
}
