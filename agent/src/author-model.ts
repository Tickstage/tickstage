/** 用户给出几何、色板与关键帧。所有 UUID、纹理和时间转换可重现，无模板资产。 */
import { encodePng } from './png.ts';
import { EXIT, ToolError, sha256 } from './util.ts';

const vec = { type: 'array', items: { type: 'number' }, minItems: 3, maxItems: 3 };
const name = { type: 'string', pattern: '^[a-z][a-z0-9_]{0,47}$' };
const tick = { type: 'integer', minimum: 0, maximum: 72000 };
const cube = {
  type: 'object', additionalProperties: false, required: ['from', 'to', 'color'],
  properties: { from: vec, to: vec, color: { type: 'string', pattern: '^#[a-fA-F0-9]{6}$' }, name, rotation: vec, origin: vec },
};
const bone = {
  type: 'object', additionalProperties: false, required: ['name', 'origin'],
  properties: { name, parent: name, origin: vec, rotation: vec, cubes: { type: 'array', maxItems: 512, items: cube } },
};
const frame = {
  type: 'object', additionalProperties: false, required: ['bone', 'tick', 'channel', 'value'],
  properties: { bone: name, tick, channel: { enum: ['rotation', 'position', 'scale'] }, value: vec, interpolation: { enum: ['linear', 'catmullrom', 'step'] } },
};
const clip = {
  type: 'object', additionalProperties: false, required: ['name', 'durationTicks', 'frames'],
  properties: { name, durationTicks: { ...tick, minimum: 1 }, loop: { type: 'boolean' }, frames: { type: 'array', minItems: 1, maxItems: 4096, items: frame } },
};
export const MODEL_INPUT = {
  type: 'object', additionalProperties: false, required: ['id', 'bones'],
  description: '16 单位=1 格，20 tick=1 秒，角度制，骨骼按父→子填写。生成 models/<id>.bbmodel，默认注册角色。effectOnly 仅供 fx.<id>.bbmodel 引用。',
  properties: {
    id: name, bones: { type: 'array', minItems: 1, maxItems: 128, items: bone },
    animations: { type: 'array', items: clip, maxItems: 128 },
    effectOnly: { type: 'boolean' }, actions: { type: 'object', description: '如 {"idle":"idle","cast":"flare"}。也可用 {anim,mode}。' },
  },
};

export function buildModel(input: any) {
  const invalid = (message: string): never => { throw new ToolError('model_invalid', input.id + ' ' + message, EXIT.INVALID); };
  const uuid = (key: string) => {
    const h = sha256(input.id + '/' + key);
    return [h.slice(0, 8), h.slice(8, 12), '4' + h.slice(13, 16), '8' + h.slice(17, 20), h.slice(20, 32)].join('-');
  };
  const groups = new Map<string, any>();
  const elements: any[] = [];
  const outliner: any[] = [];
  const colors = new Map<string, number>();
  const rgba = new Uint8Array(64 * 64 * 4);
  for (const b of input.bones) {
    if (groups.has(b.name) || (b.parent && !groups.has(b.parent))) invalid('骨骼重复或父骨骼未定义 ' + b.name);
    const group = { name: b.name, uuid: uuid('bone/' + b.name), origin: b.origin, rotation: b.rotation ?? [0, 0, 0], visibility: true, export: true, children: [] as string[] };
    (b.parent ? groups.get(b.parent).children : outliner).push(group);
    groups.set(b.name, group);
    for (const c of b.cubes ?? []) {
      if (c.from.some((n: number, i: number) => n >= c.to[i])) invalid(b.name + ' 的 from 各轴应小于 to');
      const color = c.color.toLowerCase();
      if (!colors.has(color)) colors.set(color, colors.size);
      const slot = colors.get(color)!;
      if (slot >= 256) invalid('色板最多 256 色');
      const x = (slot % 16) * 4, y = Math.floor(slot / 16) * 4;
      const pixel = [1, 3, 5].map((i) => parseInt(color.slice(i, i + 2), 16));
      for (let row = y; row < y + 4; row++) for (let col = x; col < x + 4; col++) rgba.set([...pixel, 255], (row * 64 + col) * 4);
      const faces = Object.fromEntries(['north', 'south', 'east', 'west', 'up', 'down'].map((f) => [f, { texture: 0, uv: [x, y, x + 4, y + 4] }]));
      const id = uuid('cube/' + elements.length);
      elements.push({ name: c.name ?? b.name + '_' + elements.length, uuid: id, type: 'cube', from: c.from, to: c.to, origin: c.origin ?? b.origin, rotation: c.rotation ?? [0, 0, 0], faces });
      group.children.push(id);
    }
  }
  const clips = new Set<string>();
  const animations = (input.animations ?? []).map((a: any) => {
    if (clips.has(a.name)) invalid('动画名重复 ' + a.name);
    clips.add(a.name);
    const animators: Record<string, any> = {};
    const used = new Set<string>();
    for (const f of [...a.frames].sort((l, r) => l.tick - r.tick)) {
      const group = groups.get(f.bone);
      const key = [a.name, f.bone, f.channel, f.tick].join('/');
      if (!group || f.tick > a.durationTicks || used.has(key)) invalid('骨骼不存在、时间越界或关键帧重复 ' + key);
      used.add(key);
      const track = animators[group.uuid] ??= { name: f.bone, type: 'bone', keyframes: [] };
      const [x, y, z] = f.value;
      track.keyframes.push({ uuid: uuid(key), channel: f.channel, time: f.tick / 20, interpolation: f.interpolation ?? 'linear', data_points: [{ x, y, z }] });
    }
    return { name: a.name, uuid: uuid('clip/' + a.name), loop: a.loop ? 'loop' : 'once', length: a.durationTicks / 20, snapping: 20, animators };
  });
  const resolution = { width: 64, height: 64 };
  const source = 'data:image/png;base64,' + encodePng({ ...resolution, rgba }).toString('base64');
  const textures = [{ id: '0', name: input.id + '.png', uuid: uuid('texture'), ...resolution, uv_width: 64, uv_height: 64, source }];
  return { meta: { format_version: '4.10', model_format: 'free', box_uv: false }, name: input.id, resolution, elements, outliner, textures, animations };
}
