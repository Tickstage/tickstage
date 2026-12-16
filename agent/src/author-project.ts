/** 新工程和成组修订在私有候选目录校验。唯一持久输入是正常的 v1 清单与拆分文件。 */
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, rmdirSync } from 'node:fs';
import path from 'node:path';
import { buildModel, MODEL_INPUT } from './author-model.ts';
import { native } from './backend.ts';
import { directorDeps } from './combat-direct.ts';
import { checkBbmodelText } from './combat-direct-actors.ts';
import { CombatProject, projectDiagnostics } from './combat-project.ts';
import { applyOps, validateTool } from './combat-tools.ts';
import { parseWithPositions } from './jsonpos.ts';
import { MANIFEST, Project } from './project.ts';
import type { ToolDef, ToolEnv, ToolOutput } from './tools.ts';
import { EXIT, ToolError, ensureDir, fileSha256, isDir, isFile, readJson, rel, sha256, stableStringify, writeAtomic, writeJson } from './util.ts';

const TABLES = ['statuses', 'skills', 'mobs', 'drops', 'encounters'];
const VISUALS = 'director/visuals.json';
const ID = { type: 'string', pattern: '^[a-z0-9][a-z0-9_.-]{0,63}$' };
const PROJECT = { type: 'string', minLength: 1 };
const EDIT = {
  type: 'object', additionalProperties: false, required: ['path'], oneOf: [{ required: ['value'] }, { required: ['ops'] }],
  properties: {
    path: { type: 'string', description: '工程内已有源文件或全新 .json / .bbmodel 文件' },
    value: { description: '整体写入 JSON 值' },
    ops: { type: 'array', minItems: 1, items: {
      type: 'object', additionalProperties: false, required: ['op', 'pointer'],
      properties: { op: { enum: ['set', 'remove', 'append'] }, pointer: { type: 'string', pattern: '^/', description: 'JSON Pointer，数组支持 @id 段' }, value: {} },
    } },
  },
};
const CHANGES = {
  models: { type: 'array', items: MODEL_INPUT, description: '按 id 新建或重绘模型；同名动画与几何整体替换' },
  fx: { type: 'object', propertyNames: ID, additionalProperties: { type: 'object' }, description: '按 id 登记或替换 FX。model 示例 {"flare":{"kind":"model","bbmodel":"models/ray.bbmodel","durationTicks":20,"play":[{"animation":"burst","mode":"once"}]}}' },
  combat: { type: 'object', additionalProperties: false, description: '各表按 id 新增或完整替换一条定义，保留原文件与声明顺序。字段见 project_schema。',
    properties: Object.fromEntries(TABLES.map((t) => [t, { type: 'array', items: { type: 'object', required: ['id'], properties: { id: ID } } }])) },
  edits: { type: 'array', items: EDIT, description: '最后按顺序修改任意拆分 JSON、清单、镜头、模型；如 {"path":"combat/mobs/stag.json","ops":[{"op":"set","pointer":"/hp","value":220}]}' },
  note: { type: 'string', maxLength: 1000 }, strict: { type: 'boolean', description: '工程警告也阻止提交' },
};

function inputSchema(properties: Record<string, any>, required: string[]) {
  return { type: 'object', additionalProperties: false, properties, required };
}

export function initial(args: any): Record<string, any> {
  const shot = 'director/shots/auto.json';
  const stage = 'director/stage.json';
  return {
    [MANIFEST]: {
      format: 'tickstage.project', version: 1, id: args.id, namespace: args.namespace ?? 'stage', title: args.title ?? args.id,
      packageVersion: '1.0.0', minecraft: '1.21.11', models: {}, fx: {}, combat: {},
      targets: { studioCombat: { enabled: true, accept: [] } },
      preview: {
        policies: { builtin: { kind: 'builtin' } }, encounterVariants: { base: {} },
        fxVariants: { base: {} }, shots: { source: 'source' }, outputs: { preview: { size: '640x360', fps: 20 } },
        director: { visuals: VISUALS, stage, shots: { auto: shot } }, defaults: { policy: 'builtin', variant: 'base', shot: 'auto' },
      },
    },
    [shot]: { format: 'studio.director.shot', version: 1, id: 'auto', camera: { mode: 'auto' }, particles: true, hud: true, output: { width: 960, height: 540, fps: 20 } },
    [stage]: { format: 'studio.director.stage', version: 1, id: 'courtyard', baseY: 64, bounds: [-32, -32, 32, 32], floorDepth: 2, seed: 7,
      features: [
        { kind: 'fill', min: [-16, -16], max: [16, 16], height: 64, material: 'tile' },
        { kind: 'fill', min: [-2, -2], max: [2, 2], height: 64, material: 'rune' },
        ...[[-17, -17], [-17, 17], [17, -17], [17, 17]].map((at) => ({ kind: 'pillar', at, height: 6, material: 'stone' })),
      ] },
    [VISUALS]: { format: 'studio.director.visuals', version: 1, actors: { byModel: {}, default: { archetype: 'humanoid' } }, fx: {},
      defaults: { hit: [{ kind: 'sparks', anchor: 'targetChest', duration: 6 }] },
      'x-autoBindings': { actors: [], fx: [] } },
  };
}

/** 只替换新建工程中标明由工具维护的绑定。手工工程没有 x-autoBindings，保持其美术配置。 */
export function bindDirector(doc: any, vis: any) {
  const auto = vis['x-autoBindings'];
  if (!Array.isArray(auto.actors) || !Array.isArray(auto.fx) || !vis.actors?.byModel || !vis.fx) {
    throw new ToolError('director_invalid', '自动绑定需要 actors.byModel、fx 和 x-autoBindings 数组', EXIT.INVALID);
  }
  for (const key of auto.actors) delete vis.actors.byModel[key];
  for (const key of auto.fx) delete vis.fx[key];
  auto.actors = [];
  auto.fx = [];
  const warnings: string[] = [];
  for (const [id, model] of Object.entries<any>(doc.models ?? {})) {
    if (!model?.bbmodel) continue;
    const key = model.legacyKey ?? doc.namespace + ':' + id;
    const actions = Object.fromEntries(Object.entries<any>(model.actions ?? {}).map(([a, v]) => [a, v?.anim ?? v]));
    vis.actors.byModel[key] = {
      archetype: 'model', model: '../' + model.bbmodel, scale: model.scale ?? 1, sidecar: model.materialTracks ? '../' + model.materialTracks : undefined,
      tagColor: model.director?.tagColor, rig: { actions, events: model.director?.events, locators: model.director?.locators },
    };
    auto.actors.push(key);
  }
  for (const [key, fx] of Object.entries<any>(doc.fx ?? {})) {
    if (fx?.kind !== 'model' || !fx.play?.[0]?.animation) continue;
    const at = fx.anchor?.at ?? 'actor';
    const anchor = at === 'target' ? 'targetFeet' : at === 'point' ? 'pos' : 'actorFeet';
    const clip = fx.play[0];
    vis.fx[key] = [{ kind: 'model', path: '../' + fx.bbmodel, animation: clip.animation, duration: fx.durationTicks,
      scale: fx.scale ?? 1, anchor, lift: fx.anchor?.yOffset ?? 0 }];
    auto.fx.push(key);
    if (fx.play.length > 1 || clip.startTick || clip.stopTick || clip.speed !== undefined || clip.weight !== undefined || fx.anchor?.followYaw || String(at).startsWith('bone:')) {
      warnings.push(key + ' 导演事件预览仅绑定首个片段与基础锚点，复杂播放参数、骨骼定位和朝向需核对交付效果');
    }
  }
  return warnings;
}

/** 同一个特效在多个时机/锚点复用时，Rust 会生成 #1 等实际回放键。 */
export function bindEventAnchors(stage: string, doc: any, vis: any, warnings: string[], replayKeys?: Set<string>) {
  const auto = vis['x-autoBindings'];
  if (!auto.fx.length && !replayKeys) return;
  const description = native('project', ['describe', stage]);
  if (!description.ok) return; // 统一在 validate 中返回原生诊断。
  const used = new Map<string, string>();
  for (const encounter of description.combat.encounters) {
    for (const variant of [undefined, ...Object.keys(doc.preview.encounterVariants ?? {})]) {
      const r = native('project', ['materialize', stage, '--encounter', encounter.id, ...(variant ? ['--variant', variant] : []),
        '--out', path.join(stage, '.studio-agent/binding-input.json')]);
      if (!r.ok && replayKeys) throw new ToolError('binding_failed', '无法生成导演事件绑定 ' + encounter.id, EXIT.INVALID, { variant, diagnostics: r.errors });
      if (!r.ok) continue;
      for (const [key, ref] of Object.entries<any>(r.fxBindings.bindings)) {
        replayKeys?.add(key);
        const id = key.split('#')[0];
        if (!auto.fx.includes(id)) continue;
        // 纯数据工程允许作者单独指定某个回放键（例如 pulse#1）。
        if (replayKeys && Object.hasOwn(vis.fx, key) && !auto.fx.includes(key)) continue;
        const anchor = ref.at === 'target' ? 'targetFeet' : ref.at === 'point' ? 'pos' : 'actorFeet';
        const value = [{ ...vis.fx[id][0], anchor, lift: ref.yOffset }];
        const signature = JSON.stringify(value);
        if (used.has(key) && used.get(key) !== signature) {
          warnings.push(key + ' 在不同遭遇或变体中使用不同锚点，导演采用首次绑定');
          continue;
        }
        if (!used.has(key) && (ref.at === 'bone' || ref.followYaw)) warnings.push(key + ' 的导演事件使用基础锚点，未模拟骨骼或随动朝向');
        used.set(key, signature);
        vis.fx[key] = value;
        if (!auto.fx.includes(key)) auto.fx.push(key);
      }
    }
  }
}

export function sourcePath(root: string, file: string) {
  if (typeof file !== 'string' || /[\\:\0]/.test(file) || file.split('/').some((part) => !part || part.startsWith('.') || /^(out|node_modules)$/i.test(part))) {
    throw new ToolError('path_reserved', '只能使用工程内规范的源文件相对路径 ' + file);
  }
  return path.join(root, file);
}

function snapshot(root: string, stage?: string): Record<string, string> {
  const hashes: Record<string, string> = {};
  const walk = (dir: string) => {
    for (const entry of readdirSync(dir, { withFileTypes: true })) {
      if (entry.name.startsWith('.') || /^(out|node_modules)$/i.test(entry.name)) continue;
      const file = path.join(dir, entry.name);
      const name = rel(root, file);
      if (entry.isDirectory()) walk(file);
      else if (entry.isFile()) {
        if (stage) {
          const dest = sourcePath(stage, name);
          ensureDir(path.dirname(dest));
          copyFileSync(file, dest);
        }
        hashes[name] = fileSha256(file);
      } else throw new ToolError('unsafe_source', '工程修订不跟随符号链接 ' + name);
    }
  };
  walk(root);
  return hashes;
}

function applyChanges(stage: string, args: any, create: boolean) {
  const changed = new Set<string>();
  const get = (file: string) => readJson<any>(sourcePath(stage, file));
  function put(file: string, value: any) {
    if (!/\.(json|bbmodel)$/i.test(file)) throw new ToolError('write_denied', '只写 JSON 和 bbmodel 数据');
    const dest = sourcePath(stage, file);
    if (/\.bbmodel$/i.test(file)) {
      const { issues } = checkBbmodelText(JSON.stringify(value, null, 2) + '\n');
      if (issues.length) throw new ToolError('bbmodel_invalid', file, EXIT.INVALID, { issues });
    }
    writeJson(dest, value);
    changed.add(file);
  }
  if (create) for (const [file, value] of Object.entries(initial(args))) put(file, value);
  const doc = get(MANIFEST);
  const unique = new Set<string>();
  const once = (key: string) => {
    if (unique.has(key)) throw new ToolError('duplicate_id', key, EXIT.INVALID);
    unique.add(key);
  };
  for (const model of args.models ?? []) {
    once('models/' + model.id);
    const existing = doc.models?.[model.id];
    const bbmodel = existing?.bbmodel ?? 'models/' + model.id + '.bbmodel';
    put(bbmodel, buildModel(model));
    if (!model.effectOnly) {
      doc.models ??= {};
      doc.models[model.id] = { ...existing, bbmodel, actions: model.actions ?? existing?.actions ?? {} };
    }
  }
  if (args.fx) doc.fx = { ...doc.fx, ...args.fx };
  for (const [table, defs] of Object.entries<any[]>(args.combat ?? {})) {
    doc.combat ??= {};
    const files: string[] = doc.combat[table] ??= [];
    for (const def of defs) {
      once(table + '/' + def.id);
      let updated = false;
      for (const file of files) {
        const old = get(file);
        const array = Array.isArray(old);
        const list = array ? old : [old];
        const index = list.findIndex((v: any) => v.id === def.id);
        if (index < 0) continue;
        list[index] = def;
        put(file, array ? list : def);
        updated = true;
        break;
      }
      if (!updated) {
        const file = 'combat/' + table + '/' + def.id + '.json';
        if (existsSync(sourcePath(stage, file))) throw new ToolError('file_exists', file);
        files.push(file);
        put(file, def);
      }
    }
  }
  if (args.models || args.combat || args.fx) put(MANIFEST, doc);
  for (const edit of args.edits ?? []) {
    if (!edit.ops) put(edit.path, edit.value);
    else {
      if (edit.ops.some((o: any) => o.op !== 'remove' && !Object.hasOwn(o, 'value'))) throw new ToolError('patch_failed', 'set/append 需要 value');
      if (!isFile(sourcePath(stage, edit.path))) throw new ToolError('file_missing', edit.path);
      const result = applyOps(get(edit.path), edit.ops);
      if ('error' in result) throw new ToolError('patch_failed', result.error, EXIT.INVALID, { index: result.index, file: edit.path });
      put(edit.path, result.doc);
    }
  }
  const updated = get(MANIFEST);
  let previewWarnings: string[] = [];
  if (updated?.preview?.director?.visuals === VISUALS && isFile(sourcePath(stage, VISUALS))) {
    const vis = get(VISUALS);
    if (vis?.['x-autoBindings']) {
      previewWarnings = bindDirector(updated, vis);
      put(VISUALS, vis);
      bindEventAnchors(stage, updated, vis, previewWarnings);
      put(VISUALS, vis);
    }
  }
  return { changed: [...changed], previewWarnings };
}

export function validateProject(root: string, env: ToolEnv, strict = false): ToolOutput {
  const result = native('project', ['describe', root]);
  const p = CombatProject.openRaw(root, env.ws);
  if (!result.ok) return { exitCode: EXIT.INVALID, data: { ok: false, status: 'invalid', diagnostics: projectDiagnostics(p, result.errors), warnings: result.warnings } };
  const warnings = result.warnings ?? [];
  const diagnostics: any[] = [];
  const encounters = [];
  let combatOk = true;
  for (const e of result.combat.encounters) {
    const v = validateTool({ project: root, encounter: e.id, variants: '*', policies: '*' }, env);
    combatOk &&= v.data.ok;
    encounters.push({ id: e.id, variants: v.data.targets.map((t: any) => ({ variant: t.variant, status: t.status })), policies: v.data.policies });
    diagnostics.push(...v.data.diagnostics);
    if (encounters.length === 1) diagnostics.push(...directorDeps(CombatProject.open(root, env.ws, e.id)).diagnostics);
  }
  const ok = combatOk && !(strict && warnings.length) && !diagnostics.some((d) => d.severity === 'error' || strict && d.severity === 'warning');
  return { exitCode: ok ? EXIT.OK : EXIT.INVALID, data: {
    ok, status: ok ? 'valid' : 'invalid', encounters, diagnostics, warnings, sources: sha256(stableStringify(result.inputHashes)),
    models: Object.keys(result.manifest.models ?? {}), fx: Object.keys(result.manifest.fx ?? {}),
    definitions: Object.fromEntries(Object.entries<any[]>(result.combat).map(([k, items]) => [k, items.map((x) => x.id)])),
  } };
}

function author(args: any, env: ToolEnv, create: boolean): ToolOutput {
  const root = CombatProject.locate(path.resolve(env.cwd, create ? args.dir : args.project), env.ws);
  const existed = existsSync(root);
  if (create && existed && (!isDir(root) || readdirSync(root).some((file) => path.join(root, file) !== env.traceFile))) throw new ToolError('dir_not_empty', '只在空目录创建工程');
  if (!create) Project.openRaw(root, env.ws);
  ensureDir(root);
  const stage = mkdtempSync(path.join(root, '.candidate-'));
  try {
    const before = snapshot(root, stage);
    const { changed, previewWarnings } = applyChanges(stage, args, create);
    const checked = validateProject(stage, env, args.strict);
    if (!checked.data.ok) return { ...checked, data: { ...checked.data, written: false } };
    const files = changed.filter((file) => fileSha256(sourcePath(stage, file)) !== before[file]);
    const data = { ...checked.data, project: rel(env.cwd, root) || '.', files, previewWarnings };
    if (args.dryRun || !files.length) return { exitCode: EXIT.OK, data: { ...data, status: args.dryRun ? 'checked' : 'unchanged', written: false } };
    const lock = path.join(root, '.author-lock');
    try { mkdirSync(lock); } catch { throw new ToolError('project_busy', '工程正在提交修订，请重试'); }
    const undo = new Map<string, Buffer | undefined>();
    try {
      if (stableStringify(snapshot(root)) !== stableStringify(before)) throw new ToolError('stale_source', '校验期间源文件发生变化，请重新读取');
      for (const file of files.sort((a, b) => Number(a === MANIFEST) - Number(b === MANIFEST))) {
        const dest = sourcePath(root, file);
        undo.set(dest, existsSync(dest) ? readFileSync(dest) : undefined);
        writeAtomic(dest, readFileSync(sourcePath(stage, file)));
      }
      const revision = CombatProject.openRaw(root, env.ws).recordRevision({ op: create ? 'create' : 'apply', files, sources: data.sources, note: args.note });
      return { exitCode: EXIT.OK, data: { ...data, status: create ? 'created' : 'written', written: true, revision, next: ['project_validate', 'encounter_simulate', 'project_balance', 'project_compile'] } };
    } catch (e) {
      for (const [file, old] of undo) if (old) writeAtomic(file, old); else rmSync(file, { force: true });
      throw e;
    } finally { rmdirSync(lock); }
  } finally {
    rmSync(stage, { recursive: true, force: true });
    if (!existed && !readdirSync(root).length) rmdirSync(root);
  }
}

/** 原始文件工具仍可写草稿，但已登记的战斗定义要和批量改稿一样先过全工程校验。 */
export function editDefinition(args: any, env: ToolEnv): ToolOutput | undefined {
  const file = args.file ?? args.path;
  if (typeof file !== 'string' || !/\.json$/i.test(file)) return;
  const p = Project.openRaw(path.resolve(env.cwd, args.project), env.ws);
  const resolved = p.resolve(file, true);
  const doc = p.load(MANIFEST).value as any;
  const paths = Object.values<string[]>(doc?.combat ?? {}).flat();
  if (!paths.some((f) => typeof f === 'string' && p.resolve(f) === resolved)) return;
  if ((args.content === undefined) === (args.ops === undefined)) throw new ToolError('usage', 'content 与 ops 二选一');
  const edit: any = { path: rel(p.root, resolved), ops: args.ops };
  if (!edit.ops) {
    try { edit.value = parseWithPositions(args.content).value; }
    catch (e) { throw new ToolError('json_syntax', String(e), EXIT.INVALID); }
  }
  const r = author({ project: args.project, edits: [edit], note: args.note }, env, false);
  return { ...r, data: { ...r.data, path: file, sha256: fileSha256(resolved) } };
}

// Small, complete request so a client can discover required links without browsing the repository.
const GUIDE = {
  units: '世界坐标以格为单位，舞台中心 [0,64,0]。模型每格 16 单位，角度用度，时间每秒 20 tick。以下仅演示字段与引用，按需求设计自己的骨骼、外观、动画与战斗。',
  create: { dir: 'duel', id: 'duel' },
  apply: {
    project: 'duel',
    models: [{ id: 'bell', bones: [{ name: 'body', origin: [0, 12, 0], cubes: [{ from: [-6, 2, -6], to: [6, 22, 6], color: '#dc9237' }] }],
      animations: [{ name: 'sway', durationTicks: 16, frames: [0, 8, 16].map((tick) => ({ bone: 'body', channel: 'rotation', tick, value: [0, 0, tick === 8 ? 35 : 0] })) }],
      actions: { cast: 'sway' } }],
    fx: { clang: { kind: 'model', bbmodel: 'models/bell.bbmodel', play: [{ animation: 'sway', mode: 'once' }], durationTicks: 16, anchor: { at: 'target' } } },
    combat: {
      skills: [
        { id: 'peal', target: 'enemy', range: 8, cooldownTicks: 45, windupTicks: 12, fx: { release: 'clang' }, effects: [{ type: 'damage', amount: 4 }] },
        { id: 'echo', target: 'enemy', range: 6, cooldownTicks: 20, effects: [{ type: 'damage', amount: 7 }] },
      ],
      mobs: [{ id: 'keeper', role: 'boss', defaultTeam: 'keepers', hp: 70, model: 'bell', drops: 'gift', vanillaBase: { entityType: 'minecraft:iron_golem' },
        abilities: ['peal'], phases: [{ id: 'low' }, { id: 'high', hpBelow: 0.5, transitionTicks: 12 }], brain: { rules: [{ ability: 'peal' }] } }],
      drops: [{ id: 'gift', attribution: 'all_contributors', delivery: 'inventory', entries: [{ mode: 'chance', chance: 1, item: { material: 'minecraft:bell', amount: 1 } }] }],
      encounters: [{ id: 'duel', seed: 7, maxTicks: 900, arena: { shape: 'circle', center: [0, 64, 0], radius: 12 }, live: { damageMode: 'core', allowVanillaWeaponDamage: true },
        actors: [
          { kind: 'player_slot', id: 'player', team: 'party', role: 'scout', hp: 60, pos: [0, 64, -2], abilities: ['echo'], primaryAbility: 'echo', brain: { rules: [{ ability: 'echo' }] } },
          { kind: 'mob', id: 'boss', mobRef: 'keeper', pos: [0, 64, 2] },
        ] }],
    },
  },
  steps: [
    'project_create(create) → project_apply(apply) → project_validate。新增定义默认 combat/<表>/<id>.json，edits 支持文件内的 JSON Pointer 与 @id。',
    '技能专属模型在 models 中设 effectOnly:true。注册 fx 后用 skill.fx.release 或 hit 引用。导演自动绑定基础模型事件。复杂锚点、时间轴和朝向还需核对编译与实机表现。',
    'encounter_simulate → encounter_query 取 release tick → encounter_direct 指定 run、mode=still、tick、camera。render 指定 fx、mode=frames 和 ticks 可单看特效。',
    'project_balance seeds=[1,2,3] → project_apply 改稿 → project_balance against=报告 id。encounter_diff 可取 paired 中同种子的两份 runId。',
    'project_compile mode=check targets=["studio-combat"]。确认降级后将 acceptTemplate 中的理由填实，传入 accept、mode=compile；delivery 可再 verify。',
  ],
};

export const AUTHOR_TOOLS: ToolDef[] = [
  { name: 'project_schema', title: '统一工程格式', writes: 'none',
    description: '先用 topic=guide 读取最小可运行请求。查看创作格式。各表为原生 v1 定义；可用 definition 仅取 $defs 中某一个结构。model-builder 是生成原创 bbmodel 的便捷格式。',
    inputSchema: inputSchema({ topic: { enum: ['guide', 'project', 'mob', 'skill', 'drop', 'status', 'encounter', 'fx-ref', 'model-builder'] }, definition: { type: 'string' } }, []),
    handler: ({ topic = 'project', definition }) => {
      if (topic === 'guide') return { exitCode: EXIT.OK, data: { ok: true, topic, ...structuredClone(GUIDE) } };
      const schema = topic === 'model-builder' ? MODEL_INPUT : native('project', ['schema', topic]);
      if (definition && !Object.hasOwn(schema.$defs ?? {}, definition)) throw new ToolError('unknown_definition', definition, EXIT.USAGE, { definitions: Object.keys(schema.$defs ?? {}) });
      return { exitCode: EXIT.OK, data: { ok: true, topic, schema: definition ? schema.$defs[definition] : schema } };
    } },
  { name: 'project_create', title: '从零创建统一工程', writes: 'project',
    description: '在空目录创建不含示例素材的 v1 工程，配有可编辑的导演舞台、镜头和模型绑定。可同时提供模型、特效与战斗定义，或随后 project_apply。场地中心 [0,64,0]。',
    inputSchema: inputSchema({ dir: PROJECT, id: ID, namespace: { type: 'string', pattern: '^[a-z0-9_]{2,32}$' }, title: { type: 'string' }, ...CHANGES }, ['dir', 'id']),
    handler: (args, env) => author(args, env, true) },
  { name: 'project_apply', title: '校验并提交整组修订', writes: 'project',
    description: '按 models、fx、combat、edits 顺序编辑拆分文件。提交前校验整份候选工程和全部遭遇，失败时保留原文件。dryRun 仅检查。read_file 读取源文件，note 记入修订。',
    inputSchema: inputSchema({ project: PROJECT, ...CHANGES, dryRun: { type: 'boolean' } }, ['project']),
    handler: (args, env) => author(args, env, false) },
  { name: 'project_validate', title: '校验统一工程', writes: 'outputs',
    description: '检查统一工程全部引用、模型、素材、场景和战斗定义，物化每个遭遇及其变体后用 core 校验，返回定义索引和定位。编译能力另用 project_compile。',
    inputSchema: inputSchema({ project: PROJECT, strict: { type: 'boolean' } }, ['project']),
    handler: (args, env) => validateProject(Project.openRaw(path.resolve(env.cwd, args.project), env.ws).root, env, args.strict) },
];
