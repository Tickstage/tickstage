export type Vec3 = [number, number, number];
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
  fov: number;
}

export interface CameraKey extends CameraPose {
  tick: number;
  ease?: Ease;
}

export interface Camera extends CameraPose {
  keyframes?: CameraKey[];
}

export interface Environment {
  sky: RGB;
  ground: RGB;
  groundY?: number;
  timeOfDay?: number;
  gamma?: number;
  clouds?: boolean;
  groundMaterial?: 'stone' | 'stone_bricks' | 'deepslate_bricks' | 'solid';
  groundHalfExtent?: number;
}

export interface Block {
  position: Vec3;
  size: Vec3;
  color: RGB;
  id?: string;
  collide?: boolean;
  lightEmission?: number;
}

export interface MotionKey {
  tick: number;
  offset: Vec3;
  ease?: Ease;
}

export interface Emitter {
  kind: EmitterKind;
  start: number;
  end: number;
  position: Vec3;
  color: RGB;
  count: number;
  radius: number;
  speed: number;
  lifetime: number;
  size: number;
  gravity: number;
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
  attach?: string;
  motion?: MotionKey[];
}

export interface DisplayPose {
  translation: Vec3;
  rotation?: Vec3;
  scale?: Vec3;
}

export interface DisplayKey extends DisplayPose {
  tick: number;
  ease?: Ease;
}

export interface Display {
  id: string;
  color: RGB;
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
  displays?: Display[];
  meta?: unknown;
}

export interface SceneIssue {
  code: string;
  severity: 'error' | 'warning';
  path: string;
  message: string;
  value?: unknown;
  hint?: string;
  source?: string;
  more?: number;
}
