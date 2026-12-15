/**
 * schema 工具的自描述内容。场景字段范围摘自 docs/scene.md（core 才是权威，最终以 validate 为准）。
 */
import { ERROR_CATALOG } from './diagnose.ts';
import { EXPORT_TARGET, PROJECT_SCHEMA } from './project.ts';

const vec3 = { type: 'array', items: { type: 'number' }, minItems: 3, maxItems: 3 };
const color = { type: 'array', items: { type: 'number', minimum: 0, maximum: 1 }, minItems: 3, maxItems: 3, description: 'sRGB 0..1' };
const ease = { enum: ['linear', 'step', 'smooth'], description: '从该帧到下一帧的缓动' };

export const SCENE_PARTS = {
  environment: {
    type: 'object', required: ['sky', 'ground'],
    properties: { sky: color, ground: color, groundY: { type: 'number', default: 0, description: '地面高度，以下为实心并参与粒子碰撞' } },
  },
  camera: {
    type: 'object', required: ['eye', 'target', 'fov'],
    properties: {
      eye: vec3, target: vec3, fov: { type: 'number', minimum: 1, maximum: 170, description: '垂直视场角（度）' },
      keyframes: { type: 'array', items: { type: 'object', required: ['tick', 'eye', 'target', 'fov'], properties: { tick: { type: 'number', minimum: 0 }, eye: vec3, target: vec3, fov: { type: 'number' }, ease } }, description: '运镜；存在时覆盖静态值' },
    },
  },
  block: {
    type: 'object', required: ['position', 'size', 'color'],
    properties: { position: { ...vec3, description: '中心' }, size: { ...vec3, description: '每轴 (0,1024]' }, color, id: { type: 'string' }, collide: { type: 'boolean', default: true } },
  },
  emitter: {
    type: 'object',
    required: ['kind', 'start', 'end', 'position', 'color', 'count', 'radius', 'speed', 'lifetime', 'size', 'gravity'],
    properties: {
      kind: { enum: ['ring', 'burst', 'spiral', 'trail'] },
      id: { type: 'string', description: '唯一；变体 set 可用 /emitters/@<id>/字段 引用' },
      start: { type: 'integer', minimum: 0, description: 'tick，含' },
      end: { type: 'integer', description: 'tick，不含；start < end ≤ durationTicks' },
      position: vec3, color,
      count: { type: 'number', minimum: 0, maximum: 1000, description: '每 tick 数量，可为小数' },
      radius: { type: 'number', minimum: 0, maximum: 256 },
      speed: { type: 'number', minimum: 0, maximum: 8, description: '方块/tick' },
      lifetime: { type: 'integer', minimum: 1, maximum: 1200 },
      size: { type: 'number', exclusiveMinimum: 0, maximum: 16 },
      gravity: { type: 'number', minimum: -1, maximum: 1, description: '正值向下' },
      drag: { type: 'number', minimum: 0, exclusiveMaximum: 1, default: 0.02 },
      collide: { type: 'boolean', default: true }, bounce: { type: 'number', minimum: 0, maximum: 1 }, friction: { type: 'number', minimum: 0, maximum: 1 },
      axis: vec3, spin: { type: 'number', minimum: -20, maximum: 20, description: '转/秒' }, rise: { type: 'number', minimum: -8, maximum: 8 },
      arms: { type: 'integer', minimum: 1, maximum: 64 },
      colorEnd: color, sizeEnd: { type: 'number', exclusiveMinimum: 0, maximum: 16 }, alphaEnd: { type: 'number', minimum: 0, maximum: 1 },
      attach: { type: 'string', description: '展示体 id；position 变为其局部坐标' },
      motion: { type: 'array', items: { type: 'object', required: ['tick', 'offset'], properties: { tick: { type: 'number' }, offset: vec3, ease } } },
    },
  },
  display: {
    type: 'object', required: ['id', 'color', 'keyframes'],
    description: '可动长方体（导出时成为物品展示实体模型）。不参与碰撞，可作挂点。',
    properties: {
      id: { type: 'string' }, color, size: { ...vec3, default: [1, 1, 1] },
      keyframes: { type: 'array', minItems: 1, maxItems: 1024, items: { type: 'object', required: ['tick', 'translation'], properties: { tick: { type: 'number', minimum: 0 }, translation: vec3, rotation: { ...vec3, description: '欧拉角（度），逐分量线性插值' }, scale: vec3, ease } } },
    },
  },
};

export const BASE_FRAGMENT = {
  description: 'fx.<id>.base 指向的场景主体，相机放在 preview.shots',
  type: 'object',
  required: ['seed', 'durationTicks', 'environment'],
  properties: {
    version: { const: 1 },
    seed: { type: 'integer', minimum: 0 },
    durationTicks: { type: 'integer', minimum: 1, maximum: 72000, description: '20 tick = 1 秒' },
    environment: SCENE_PARTS.environment,
    camera: { ...SCENE_PARTS.camera, description: '可选：机位写 "source" 时使用' },
    blocks: { type: 'array', items: SCENE_PARTS.block },
    emitters: { type: 'array', items: SCENE_PARTS.emitter },
    displays: { type: 'array', items: SCENE_PARTS.display },
    'x-layers': { type: 'array', description: '分层轨道（model / item-fx / spatial-fx / choreography，以 capabilities.modules 为准）；引用的项目内文件进入缓存键' },
    meta: { type: 'object' },
  },
};

export const INCLUDE_FRAGMENT = {
  description: 'fx.<id>.include / preview.fxVariants.<v>.include 指向的片段：只能含这些数组，合成时按顺序追加',
  type: 'object', additionalProperties: false,
  properties: { blocks: BASE_FRAGMENT.properties.blocks, emitters: BASE_FRAGMENT.properties.emitters, displays: BASE_FRAGMENT.properties.displays, 'x-layers': BASE_FRAGMENT.properties['x-layers'], note: { type: 'string' } },
};

export const STATUS_VOCABULARY = {
  invalid: '校验没通过（core/SDK/清单报错）；diagnostics 给出文件、字段、tick 与修复建议',
  unavailable: '能力或后端不可用：能力未接入，或所需 jar/二进制缺失、runtime 未配置（如 studio-ai 策略的 StudioAi runtime、director render 的 studio-director 或 GPU）；不会假装成功',
  preview: '离线 GPU 预览已生成（studio-render，近似 Minecraft 观感，未与实机逐像素比对）',
  blocked: '导出被能力校验拦下：目标平台不支持某些能力，需要显式 accept 或修改内容',
  exported: '交付包已生成并通过 studio-fx verify 的独立复核（哈希、ZIP、播放文件、引用闭合）',
  in_game_verified: '在真实客户端/服务器上确认过。本工具从不设置此状态，只能由实机验证流程提供证据',
  valid: 'validate 通过（还没有渲染）',
  planned: 'render dryRun：只列出将生成/命中的版本，没有执行',
  failed: '单个渲染/取帧/片段目标在后端执行时失败；diagnostics 给出原因',
  usage: '调用参数或引用不对（未知版本、时间越界、路径越出工作区、旧版本的分层依赖已变等），没有产生任何产物',
  error: '后端进程异常或工具内部错误；不代表内容有问题，附 stderr',
};

export const TIME_SPEC = {
  description: '时间写法：数字 = tick（20 tick = 1 秒，可为小数）；"2.5s"；"50%"（占 durationTicks）；"end"',
  examples: [0, 40, '2.5s', '50%', 'end'],
};

export const POINTER_SPEC = {
  description: '变体 set/remove 与 patch_json 使用 JSON Pointer。set/remove 作用在合成后的场景上，并支持 @<id> 段按元素 id 选取数组元素',
  examples: { '/emitters/@sparks/count': 12, '/environment/sky': [0.1, 0.1, 0.2], '/displays/@lantern/keyframes/1/translation': [0, 3, 0], '/durationTicks': 160 },
  patchJsonOps: [{ op: 'set', pointer: '/emitters/0/end', value: 120 }, { op: 'remove', pointer: '/emitters/2' }, { op: 'append', pointer: '/emitters', value: { kind: 'ring' } }],
};

export function topics(exportCapabilities?: unknown): Record<string, unknown> {
  return {
    project: { file: 'tickstage.project.json', schema: PROJECT_SCHEMA },
    base: BASE_FRAGMENT,
    include: INCLUDE_FRAGMENT,
    scene: { note: '合成后交给 studio-core 的 v1 场景字段与范围（以 validate 为准）', parts: SCENE_PARTS },
    variant: PROJECT_SCHEMA.properties.preview.properties.fxVariants,
    shot: { ...PROJECT_SCHEMA.properties.preview.properties.shots, camera: SCENE_PARTS.camera, note: '换机位只重渲，不重跑内容合成、仿真统计与导出' },
    output: { ...PROJECT_SCHEMA.properties.preview.properties.outputs, defaults: { size: '1280x720', fps: 30, msaa: 4, codec: 'libx264（逐字节可重现）', particles: true, particleBlend: 'alpha' }, note: '换输出格式只重渲' },
    export: { config: PROJECT_SCHEMA.properties.targets.properties.vanillaFx, target: EXPORT_TARGET, capabilities: exportCapabilities ?? '调用 capabilities 获取（来自 studio-fx capabilities）', requirement: '场景至少要有一个 displays 元素（打包器至少需要一个模型）' },
    time: TIME_SPEC,
    pointer: POINTER_SPEC,
    errors: ERROR_CATALOG,
    statuses: STATUS_VOCABULARY,
    version: {
      description: '每个渲染版本 = 变体 × 机位 × 输出，按缓存键命名 <variant>.<shot>.<output>@<key10>，目录 out/versions/<id>/，永不覆盖',
      fields: ['versionId', 'label', 'variant', 'shot', 'output', 'status', 'keys{content,scene,inputs,render}', 'toolchain', 'settings', 'workDir', 'artifacts{preview,cover,filmstrip,scene}', 'report', 'stats', 'warnings', 'sources[]'],
    },
    delivery: {
      description: 'export 产出的 out/packages/<variant>@<key10>/：package/（resourcepack.zip、effects/*.fxp.json、preview/*.scene.json、manifest.json）+ source/（fx 源、模型、贴图）+ delivery.json（文件哈希、能力确认、未导出项、各级验证状态）',
      levels: { validated: 'core 校验通过', exported: '包已生成', packageVerified: 'studio-fx verify 复核通过', inGameVerified: '恒为 false（本工具不做实机验证）' },
      reportBinding: 'delivery.json 的 levels 是生成时的自述；report 的 levels.exported/packageVerified 只在 packageBinding.status=verified（包与该版本的导出视图、当前意图、逐层依赖、目录键、实际实体/模型都对上且独立复核通过，且唯一）时为 true',
    },
  };
}
