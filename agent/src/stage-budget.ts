/** Read-only measurements of validated v1 data. Never invoke author code or a backend. */
import { constants, lstatSync, readFileSync, readdirSync } from 'node:fs';
import path from 'node:path';
import { MANIFEST, requireStage } from './revisions.ts';
import { EXIT, ToolError } from './util.ts';

type Doc = Record<string, any>;
export type BudgetReport = ReturnType<typeof authorBudget> | ReturnType<typeof deliveryBudget>;

// Only open named inputs. A lexical containment test alone would follow directory links.
function reader(dir: string) {
  const root = path.resolve(dir);
  requireStage(lstatSync(root).isDirectory(), 'unsafe_entry', root);
  const ignored = new Set(['.studio-agent', '.cache', '.git', 'node_modules']);
  function entry(rel: string, directory = false) {
    requireStage(typeof rel === 'string' && !/[\\:\0]/.test(rel), 'unsafe_entry', String(rel));
    const parts = rel.split('/');
    let file = root;
    for (const [i, name] of parts.entries()) {
      requireStage(name && name !== '.' && name !== '..' && !ignored.has(name), 'unsafe_entry', rel);
      file = path.join(file, name);
      const stat = lstatSync(file);
      const expectDir = directory || i < parts.length - 1;
      requireStage(expectDir ? stat.isDirectory() : stat.isFile() && stat.nlink === 1, 'unsafe_entry', rel);
    }
    return file;
  }
  function json(rel: string): Doc {
    const text = readFileSync(entry(rel), { encoding: 'utf8', flag: constants.O_RDONLY | constants.O_NOFOLLOW });
    let doc;
    try { doc = JSON.parse(text); }
    catch { throw new ToolError('json_syntax', rel, EXIT.INVALID, { file: rel }); }
    requireStage(doc && typeof doc === 'object' && !Array.isArray(doc), 'budget_mismatch', rel);
    return doc;
  }
  function dirs(rel?: string) {
    const names: string[] = [];
    for (const e of readdirSync(rel ? entry(rel, true) : root, { withFileTypes: true })) {
      if (ignored.has(e.name)) continue;
      requireStage(!e.isSymbolicLink(), 'unsafe_entry', e.name);
      if (e.isDirectory()) names.push(e.name);
    }
    return names.sort();
  }
  return { json, dirs, size: (rel: string) => lstatSync(entry(rel)).size };
}

function texture(t: Doc) {
  // UV resolution and declared width need not match the embedded image.
  const data = typeof t?.source === 'string' && /^data:image\/png[^,]*;base64,/i.test(t.source)
    ? Buffer.from(t.source.slice(t.source.indexOf(',') + 1), 'base64') : null;
  if (!data || data.length < 24 || data.toString('hex', 0, 16) !== '89504e470d0a1a0a0000000d49484452') return null;
  const width = data.readUInt32BE(16), height = data.readUInt32BE(20);
  return { width, height, pngBytes: data.length, estimatedRgba8Bytes: width * height * 4 };
}

function modelStats(file: string, doc: Doc) {
  const elements: Doc[] = doc.elements ?? [];
  const groups = new Set((doc.groups ?? []).map((g: Doc) => g.uuid));
  // 4.x uses inline groups. 5.x can reference a leaf group by UUID.
  const pending = [...(doc.outliner ?? [])];
  let bones = 0;
  while (pending.length) {
    const node = pending.pop();
    if (typeof node === 'string') {
      if (groups.has(node)) bones++;
    } else if (node && typeof node === 'object') {
      bones++;
      for (const child of node.children ?? []) pending.push(child);
    }
  }
  const animations: Doc[] = doc.animations ?? [];
  const clips = animations.map(clip => ({
    name: clip.name ?? null,
    keyframes: Object.values<Doc>(clip.animators ?? {}).reduce((n, a) => n + (a.keyframes?.length ?? 0), 0),
  }));
  const textures = ((doc.textures ?? []) as Doc[]).map(texture);
  return { file, cubes: elements.filter(e => (e.type ?? 'cube') === 'cube').length,
    meshes: elements.filter(e => e.type === 'mesh').length,
    locators: elements.filter(e => e.type === 'locator' || e.type === 'null_object').length,
    bones, clips, keyframes: clips.reduce((n, c) => n + c.keyframes, 0), textures };
}

function effectStats(spec: Doc, json: (file: string) => Doc) {
  const kind: string = spec.kind;
  if (kind === 'model') return { kind, modelFiles: [spec.bbmodel as string], durationTicks: spec.durationTicks };
  if (kind === 'vanilla') return { kind, modelFiles: [], particleSpecs: spec.particles?.length ?? 0,
    sounds: spec.sounds?.length ?? 0 };
  requireStage(kind === 'scene' || kind === 'source', 'unsupported_fx', 'Expected data FX, got ' + kind);
  const source = kind === 'source';
  const files: string[] = source ? [spec.source] : [spec.base, ...(spec.include ?? [])];
  const modelFiles: string[] = [];
  let blocks = 0, displays = 0, emitters = 0, keyframes = 0, layers = 0, durationTicks;
  for (const file of files) {
    const doc = json(file);
    durationTicks ??= doc.durationTicks;
    const items = (source ? doc.entities : doc.displays) ?? [];
    const particles = (source ? doc.particles : doc.emitters) ?? [];
    blocks += doc.blocks?.length ?? 0;
    displays += items.length;
    emitters += particles.length;
    for (const d of items) keyframes += d.keyframes?.length ?? 0;
    for (const p of particles) keyframes += p.motion?.length ?? 0;
    for (const layer of (source ? doc.layers : doc['x-layers']) ?? []) {
      layers++;
      if (layer.kind !== 'model' || (source && (layer.status ?? 'export') !== 'export')) continue;
      const ref = layer.model;
      requireStage(typeof ref === 'string' && !path.posix.isAbsolute(ref), 'unsafe_entry', file);
      // Nested paths are relative to the fragment. reader rejects any surviving traversal.
      modelFiles.push(path.posix.join(path.posix.dirname(file), ref));
    }
  }
  return { kind, modelFiles, files, durationTicks: durationTicks ?? null, blocks, displays, emitters, layers, keyframes };
}

export function authorBudget(projectDir: string) {
  const { json } = reader(projectDir);
  const project = json(MANIFEST);
  const models = Object.entries<Doc>(project.models ?? {}).map(([id, m]) => ({ id, file: m.bbmodel as string }));
  const fx = Object.entries<Doc>(project.fx ?? {}).map(([id, spec]) => ({ id, ...effectStats(spec, json) }));
  const files = new Set([...models.map(m => m.file), ...fx.flatMap(f => f.modelFiles)]);
  const bbmodels = [...files].sort().map(file => modelStats(file, json(file)));
  const textures = bbmodels.flatMap(m => m.textures);
  const sum = (key: 'cubes' | 'meshes' | 'bones' | 'keyframes') => bbmodels.reduce((n, m) => n + m[key], 0);
  const configured = project.targets?.studioCombat?.limits?.maxPartsPerActor;
  return {
    summary: { models: models.length, fx: fx.length, bbmodels: bbmodels.length,
      cubes: sum('cubes'), meshes: sum('meshes'), bones: sum('bones'), modelKeyframes: sum('keyframes'),
      textures: textures.length, displayEntities: 'unknown' },
    models, fx, bbmodels,
    embeddedPngBytes: textures.reduce((n, t) => n + (t?.pngBytes ?? 0), 0),
    estimatedRgba8Bytes: textures.includes(null) ? null : textures.reduce((n, t) => n + t!.estimatedRgba8Bytes, 0),
    limits: { maxPartsPerActor: { value: configured ?? 24, source: configured == null
      ? 'combat/actor-pack/src/manifest.rs Limits::default' : MANIFEST + '#/targets/studioCombat/limits/maxPartsPerActor' } },
    scope: '统计基础 FX，引用的 bbmodel 按路径去重。模型关键帧含未播放动画，不含外部材质轨道。场景只计声明的展示体、块、轨道与分层。'
      + '贴图按内嵌 PNG 计，RGBA8 按每像素四字节估算。角色部件和特效实体以交付包为准。',
  };
}

function targetBudget(input: ReturnType<typeof reader>, projectId: string, target: string) {
  const root = projectId + '/' + target + '/';
  const json = (file: string) => input.json(root + file);
  const report = json('compile-report.json');
  requireStage(report.projectId === projectId && report.target === target, 'budget_mismatch', root);
  const names = new Map<string, string>();
  let actors: { id: string; parts: number; file: string }[] | null = null;
  let sessionLimit = null;
  if (target === 'studio-combat') {
    const base = 'plugins/StudioCombat/projects/' + projectId + '/';
    const index = base + 'actor-pack/actors.json';
    const pack = json(index);
    sessionLimit = { value: pack.limits.maxEntitiesPerSession, source: index + '#/limits/maxEntitiesPerSession' };
    actors = pack.actors.map((actor: Doc) => {
      const file = base + 'actor-pack/' + actor.rig;
      const rig = json(file);
      requireStage(rig.id === actor.id && Array.isArray(rig.parts), 'budget_mismatch', file);
      return { id: actor.id, parts: rig.parts.length, file };
    });
    for (const [key, binding] of Object.entries<Doc>(json(base + 'fx-bindings.json').bindings)) {
      names.set(binding.effectId, key.split('#')[0]);
    }
  } else {
    for (const [id, effectId] of Object.entries<string>(report.output.effects)) names.set(effectId, id);
  }
  // Bindings can repeat or be absent. Count each playback in the verified file index exactly once.
  const fx = Object.keys(report.files).filter(f => f.endsWith('.fxp.json')).sort().map(file => {
    const playback = json(file);
    requireStage(playback.format === 'studio-fx-playback' && playback.formatVersion === 1
      && Array.isArray(playback.entities), 'budget_mismatch', file);
    const effectId: string = playback.effect.id;
    let ops = 0, peakOpsPerTick = 0;
    for (const tick of playback.timeline) {
      ops += tick.ops.length;
      peakOpsPerTick = Math.max(peakOpsPerTick, tick.ops.length);
    }
    return { id: names.get(effectId) ?? effectId, effectId, file, displayEntities: playback.entities.length,
      durationTicks: playback.durationTicks as number, ops, peakOpsPerTick };
  });
  return { projectId, target, actors, fx, resourcePackBytes: input.size(root + 'resourcepack.zip'),
    limits: { maxEntitiesPerSession: sessionLimit, maxDisplayEntitiesPerFx: {
      value: 64, source: 'delivery/packer/src/playback.rs MAX_PLAYBACK_ENTITIES (v1)' } } };
}

export function deliveryBudget(deliveryDir: string) {
  const input = reader(deliveryDir);
  const targets = input.dirs().flatMap(id => input.dirs(id)
    .filter(t => t === 'studio-combat' || t === 'vanilla-fx').map(t => targetBudget(input, id, t)));
  const summary = targets.map(({ projectId, target, actors, fx, resourcePackBytes }) => ({
    projectId, target, resourcePackBytes,
    mostPartsPerActor: actors?.length ? Math.max(...actors.map(a => a.parts)) : null,
    mostDisplayEntitiesPerFx: fx.length ? Math.max(...fx.map(f => f.displayEntities)) : null,
  }));
  return {
    summary: { status: targets.length ? 'measured' : 'unknown', targets: summary, multiplayer: 'unknown' },
    targets,
    scope: '只统计 studio-combat 和 vanilla-fx。每角色按 rig 部件计，每次特效按播放文件实体实例计，未绑定的特效使用交付 ID，'
      + '资源包按各目标 ZIP 字节计。未测同屏峰值、多人负载或实机性能。',
  };
}
