/** 将可信入口已经展开的纯数据写成 v1 工程。候选目录由调用者隔离，发布前还需 validateProject。 */
import { realpathSync, rmSync } from 'node:fs';
import path from 'node:path';
import { planFiles, rawModel } from './author-data-files.ts';
import { bindDirector, bindEventAnchors, initial } from './author-project.ts';
import { native } from './backend.ts';
import { directorDeps } from './combat-direct.ts';
import { ACTOR_GROUPS } from './combat-direct-actors.ts';
import { CombatProject } from './combat-project.ts';
import { MANIFEST } from './project.ts';
import { EXIT, ToolError, writeJson } from './util.ts';

type Data = Record<string, unknown>;
type ModelAsset = {
  id: string; bbmodel: Data | string; effectOnly?: boolean; actions?: Data;
  forward?: '+z' | '-z'; scale?: number; hitbox?: Data;
};
const tables = ['skills', 'mobs', 'statuses', 'drops', 'encounters'] as const;
export interface Draft {
  id: string; namespace?: string; title?: string;
  models?: ModelAsset[]; fx?: Record<string, Data>;
  combat?: Partial<Record<typeof tables[number], Data[]>>;
  targets?: Data; preview?: Data; stage?: Data; visuals?: Data; shots?: Record<string, Data>;
  files?: Data;
}

function invalid(message: string): never {
  throw new ToolError('draft_invalid', message, EXIT.INVALID);
}
function object(value: unknown, field: string): Record<string, any> {
  if (!value || typeof value !== 'object' || Array.isArray(value)) invalid(field + ' 应为对象');
  return value as Record<string, any>;
}
function fields(value: unknown, allowed: readonly string[], field: string) {
  for (const key of Object.keys(object(value, field))) {
    if (!allowed.includes(key)) invalid(field + ' 未知字段 ' + key);
  }
}
function id(value: unknown, field: string): asserts value is string {
  if (typeof value !== 'string' || !/^[a-z0-9][a-z0-9_.-]{0,63}$/.test(value)) invalid(field + ' 需要有效的 v1 ID');
}
function entries(value: unknown, field: string) {
  return Object.entries(value === undefined ? {} : object(value, field));
}
function definitions(value: unknown, field: string): Record<string, any>[] {
  if (value === undefined) return [];
  if (!Array.isArray(value)) invalid(field + ' 应为对象数组');
  const seen = new Set<string>();
  return value.map((item, i) => {
    const def = object(item, field + '[' + i + ']');
    id(def.id, field + '[' + i + '].id');
    if (seen.has(def.id)) throw new ToolError('duplicate_id', field + '/' + def.id, EXIT.INVALID);
    seen.add(def.id);
    return def;
  });
}

function directorDoc(kind: string, base: Data, value: unknown) {
  const doc = { ...base, ...object(value, kind) };
  if (doc.format !== 'studio.director.' + kind || doc.version !== 1) invalid(kind + ' 需要 studio.director.' + kind + ' v1');
  return doc;
}

function prepareDirector(draft: Draft, generated: Record<string, any>, warnings: string[]) {
  const doc = generated[MANIFEST];
  const preview = doc.preview;
  const director = preview.director;
  const baseShot = generated[director.shots.auto];
  if (draft.preview !== undefined) {
    const custom = object(draft.preview, 'preview');
    doc.preview = { ...preview, ...custom, director };
    for (const key of ['defaults', 'policies', 'encounterVariants', 'fxVariants', 'shots', 'outputs']) {
      if (custom[key] !== undefined) doc.preview[key] = { ...preview[key], ...object(custom[key], 'preview.' + key) };
    }
  }
  if (draft.stage !== undefined) generated[director.stage] = directorDoc('stage', generated[director.stage], draft.stage);
  for (const [key, shot] of entries(draft.shots, 'shots')) {
    id(key, 'shots');
    const file = 'director/shots/' + key + '.json';
    director.shots[key] = file;
    generated[file] = directorDoc('shot', { ...baseShot, id: key }, shot);
  }

  // 可以复用已有清单的 preview，但不能让它把新生成的导演文件换成另一套。
  if (draft.preview?.director !== undefined) {
    const input = object(draft.preview.director, 'preview.director');
    fields(input, ['visuals', 'stage', 'shots'], 'preview.director');
    for (const key of ['visuals', 'stage']) {
      if (input[key] !== undefined && input[key] !== director[key]) invalid('preview.director.' + key + ' 与生成路径冲突');
    }
    for (const [key, file] of entries(input.shots, 'preview.director.shots')) {
      if (file !== director.shots[key]) invalid('preview.director.shots.' + key + ' 与生成路径冲突');
    }
  }

  const vis = generated[director.visuals];
  warnings.push(...bindDirector(doc, vis));
  const auto = vis['x-autoBindings'];
  for (const key of auto.actors) {
    const model = doc.models[key.slice(doc.namespace.length + 1)];
    if (model.forward === '-z') vis.actors.byModel[key].rig.facing = 180;
  }
  // v1 的 play: [] 是静态模型，导演的 model 基元也允许不指定动画。
  for (const [key, fx] of Object.entries<any>(doc.fx)) {
    if (fx.kind !== 'model' || !Array.isArray(fx.play) || fx.play.length) continue;
    const at = fx.anchor?.at;
    vis.fx[key] = [{ kind: 'model', path: '../' + fx.bbmodel, duration: fx.durationTicks, scale: fx.scale ?? 1,
      anchor: at === 'target' ? 'targetFeet' : at === 'point' ? 'pos' : 'actorFeet', lift: fx.anchor?.yOffset ?? 0 }];
    auto.fx.push(key);
  }
  if (draft.visuals !== undefined) {
    const custom = object(draft.visuals, 'visuals');
    const actors = custom.actors === undefined ? {} : object(custom.actors, 'visuals.actors');
    const byModel = actors.byModel === undefined ? {} : object(actors.byModel, 'visuals.actors.byModel');
    const fx = custom.fx === undefined ? {} : object(custom.fx, 'visuals.fx');
    for (const group of ACTOR_GROUPS) {
      for (const [key, look] of entries(actors[group], 'visuals.actors.' + group)) {
        const field = 'visuals.actors.' + group + '.' + key;
        if (typeof object(look, field).archetype !== 'string') invalid(field + ' 缺少 archetype');
      }
    }
    for (const [key, prims] of Object.entries(fx)) {
      if (!Array.isArray(prims) || prims.some(p => typeof p?.kind !== 'string')) invalid('visuals.fx.' + key + ' 应为导演基元数组');
    }
    // 手写项按键优先，自动绑定只维护其余项，不能丢掉 byId、技能、阶段或手写特效。
    generated[director.visuals] = {
      ...directorDoc('visuals', vis, custom),
      actors: { ...vis.actors, ...actors, byModel: { ...vis.actors.byModel, ...byModel } },
      fx: { ...vis.fx, ...fx },
      'x-autoBindings': { actors: auto.actors.filter((k: string) => !Object.hasOwn(byModel, k)),
        fx: auto.fx.filter((k: string) => !Object.hasOwn(fx, k)) },
    };
  }
  return director;
}

function finishDirector(dir: string, doc: any, vis: any, warnings: string[]) {
  const keys = new Set<string>();
  if (doc.combat.encounters?.length && Object.keys(doc.fx).length) {
    try { bindEventAnchors(dir, doc, vis, warnings, keys); }
    finally { rmSync(path.join(dir, '.studio-agent'), { recursive: true, force: true }); }
    for (const key of keys) {
      if (Object.hasOwn(vis.fx, key)) continue;
      const base = key.split('#')[0];
      if (Object.hasOwn(vis.fx, base)) vis.fx[key] = vis.fx[base];
      else warnings.push(key + ' 未绑定导演特效，事件预览仅按技能或默认基元绘制');
    }
    writeJson(path.join(dir, doc.preview.director.visuals), vis);
  }
  // validateProject 在没有遭遇时不会检查导演文件。这里也拒绝会静默回退的动画绑定。
  const p = CombatProject.openRaw(dir, { roots: [realpathSync(dir)], trustedScriptRoots: [] });
  p.manifest = { ...doc, ...doc.preview };
  const deps = directorDeps(p);
  if (!deps.ok || deps.diagnostics.some(d => ['dep_animation_missing', 'dep_actor_anim_missing'].includes(d.code))) {
    throw new ToolError('director_invalid', '导演依赖无效', EXIT.INVALID, { diagnostics: deps.diagnostics });
  }
  if (!doc.combat.encounters?.length) warnings.push(...deps.diagnostics.map(d => d.message));
}

export function materialize(draft: Draft, dir: string, assets: string): { warnings: unknown[]; [key: string]: unknown } {
  if (!path.isAbsolute(dir) || !path.isAbsolute(assets)) invalid('dir 和 assets 必须是绝对路径');
  const plan = planFiles(dir);
  fields(draft, ['id', 'namespace', 'title', 'models', 'fx', 'combat', 'targets', 'preview', 'stage', 'visuals', 'shots', 'files'], 'draft');
  id(draft.id, 'id');
  if (draft.title !== undefined && typeof draft.title !== 'string') invalid('title 应为字符串');
  if (draft.namespace !== undefined && typeof draft.namespace !== 'string') invalid('namespace 应为字符串');
  const generated = initial(draft);
  const doc = generated[MANIFEST];
  if (!/^[a-z0-9_]{2,32}$/.test(doc.namespace) || doc.namespace === 'minecraft') invalid('namespace 不是可用的 v1 命名空间');
  if (draft.targets !== undefined) doc.targets = object(draft.targets, 'targets');
  const unregistered = new Set<string>();
  for (const asset of definitions(draft.models, 'models')) {
    fields(asset, ['id', 'bbmodel', 'effectOnly', 'actions', 'forward', 'scale', 'hitbox'], 'models/' + asset.id);
    const { id, effectOnly = false, bbmodel, ...options } = asset;
    if (typeof effectOnly !== 'boolean') invalid('models/' + id + '.effectOnly 应为布尔值');
    const file = 'models/' + id + '.bbmodel';
    if (typeof bbmodel === 'string') plan.add(file, rawModel(assets, bbmodel), true);
    else plan.add(file, object(bbmodel, file));
    if (effectOnly) unregistered.add(file);
    else doc.models[id] = { bbmodel: file, actions: {}, ...options };
  }
  for (const [key, value] of entries(draft.fx, 'fx')) {
    id(key, 'fx');
    const fx = object(value, 'fx/' + key);
    if (fx.kind === 'script' || Object.hasOwn(fx, 'script')) throw new ToolError('script_untrusted', '快照不允许脚本特效 ' + key);
    if (!['model', 'scene', 'source', 'vanilla'].includes(fx.kind)) invalid('fx/' + key + ' 未知的特效类型');
    doc.fx[key] = fx;
  }
  if (draft.combat !== undefined) fields(draft.combat, tables, 'combat');
  for (const table of tables) {
    const defs = draft.combat?.[table];
    if (defs === undefined) continue;
    doc.combat[table] = definitions(defs, 'combat/' + table).map(def => {
      const file = 'combat/' + table + '/' + def.id + '.json';
      plan.add(file, def);
      return file;
    });
  }
  const warnings: string[] = [];
  const director = prepareDirector(draft, generated, warnings);
  for (const [file, data] of Object.entries(generated)) plan.add(file, data);
  for (const [file, data] of entries(draft.files, 'files')) {
    plan.add(file, data);
    if (/\.bbmodel$/i.test(file)) unregistered.add(file);
  }
  plan.write();
  finishDirector(dir, doc, generated[director.visuals], warnings);
  for (const fx of Object.values<any>(doc.fx)) if (fx.kind === 'model') unregistered.delete(fx.bbmodel);
  if (unregistered.size) {
    // scene 的 x-layers 和手写导演也能引用模型，以原生加载器实际读取的依赖为准。
    const result = native('project', ['describe', dir]);
    if (!result.ok) throw new ToolError('project_invalid', '工程引用无效', EXIT.INVALID, { diagnostics: result.errors });
    for (const file of unregistered) if (!Object.hasOwn(result.inputHashes, file)) {
      throw new ToolError('orphan_model', '未引用的模型 ' + file, EXIT.INVALID, { file });
    }
  }
  return { warnings };
}
