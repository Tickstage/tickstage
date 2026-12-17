// Read-only bridge. The caller owns a fresh scratch directory. Never import a
// workspace module or use a project path as an executable or working directory.
import { copyFileSync, existsSync, lstatSync, realpathSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import { native } from '../agent/src/backend.ts';
import { changes, digest, MANIFEST, tree } from '../agent/src/revisions.ts';
import { fileSha256, readJson } from '../agent/src/util.ts';

type Data = Record<string, any>;
type Subject = { kind: string, id: string, take?: string };
const [root, id, scratch, selection, runs] = process.argv.slice(2);

// Unlike make, opening a missing revision must never create out/ or revisions/.
function snapshot() {
  if (!/^[a-f0-9]{64}$/.test(id)) throw Error('无效的版本号');
  const dir = path.join(root, 'out', 'revisions', id);
  for (const d of [path.join(root, 'out'), path.dirname(dir), dir]) {
    if (!lstatSync(d).isDirectory()) throw Error('版本目录不能是链接');
  }
  const file = path.join(dir, 'revision.json');
  if (!lstatSync(file).isFile()) throw Error('版本清单必须是普通文件');
  const meta = readJson<Data>(file);
  if (digest(meta) !== id) throw Error('版本清单已被修改');
  const support = Object.fromEntries(Object.entries<string>(meta.inputs).filter(([k]) => k.startsWith('native/') || k === 'views.json'));
  const diff = [
    ...changes(support, tree(path.join(dir, 'support'))),
    ...changes(meta.outputs, tree(path.join(dir, 'project'), 'all', scratch)),
    ...changes(meta.outputs, tree(scratch, 'project')),
  ];
  if (diff.length) throw Error('快照文件不匹配 · ' + diff[0].file);
  return meta.outputs;
}

function local(file: string) {
  const abs = path.resolve(scratch, file);
  if (!abs.startsWith(scratch + path.sep)) throw Error('文件超出快照范围');
  return abs;
}

function subjects(m: Data) {
  const list: Subject[] = [];
  for (const [id, fx] of Object.entries<Data>(m.fx ?? {})) {
    if (fx.kind === 'script' || Object.hasOwn(fx, 'script')) throw Error('快照包含脚本特效，已拒绝运行');
    if (['scene', 'model'].includes(fx.kind) || fx.kind === 'vanilla' && fx.particles?.length) list.push({ kind: 'fx', id });
  }
  for (const [id, spec] of Object.entries<Data>(m.models ?? {})) {
    list.push({ kind: 'model', id });
    for (const clip of readJson<Data>(local(spec.bbmodel)).animations ?? []) list.push({ kind: 'model', id, take: clip.name });
  }
  const shots = Object.keys(m.preview?.director?.shots ?? {});
  const preferred = m.preview?.defaults?.shot;
  if (shots.includes(preferred)) shots.unshift(...shots.splice(shots.indexOf(preferred), 1));
  for (const file of m.combat?.encounters ?? []) {
    const doc = readJson<Data>(local(file));
    for (const e of Array.isArray(doc) ? doc : [doc]) {
      for (const take of shots) list.push({ kind: 'encounter', id: e.id, take });
    }
  }
  return list;
}

// A matching inspect run can supply the replay even in the standalone app.
// Ignore absolute paths from result.json. Bind the local copy to its SHA.
function replayFromRun(name: string, subject: Subject) {
  if (!/^run-[\w-]+$/.test(name)) return;
  const dir = path.join(root, 'out', 'runs', name);
  const file = path.join(dir, 'result.json');
  if (realpathSync(file) !== file || !lstatSync(file).isFile()) return;
  const r = readJson<Data>(file), p = r.preview;
  if (!r.ok || r.revision !== id || p?.encounter !== subject.id || !/^[\w@-][\w.@-]*$/.test(p.runId)) return;
  const src = path.join(dir, 'project/out/encounter/runs', p.runId, 'replay.json');
  if (!existsSync(src) || realpathSync(src) !== src || !lstatSync(src).isFile()) return;
  const replay = local('desktop.replay.json');
  copyFileSync(src, replay);
  if (fileSha256(replay) !== p.replaySha256) throw Error('回放哈希不匹配，请重新 inspect');
  const doc = readJson<Data>(replay);
  if (doc.format !== 'studio.replay' || doc.id !== subject.id || doc.durationTicks !== p.durationTicks || doc.seed !== p.seed) {
    throw Error('回放与运行记录不一致，请重新 inspect');
  }
  return { replay, duration: doc.durationTicks, seed: doc.seed };
}

async function encounter(m: Data, s: Subject) {
  const d = m.preview.director;
  const src = { visuals: local(d.visuals), stage: local(d.stage), shot: local(d.shots[s.take!]) };
  const evidence = JSON.parse(runs)?.[s.id];
  const cached = replayFromRun(evidence, s);
  if (cached) return { ...src, ...cached, evidence };
  if (!existsSync(path.resolve(import.meta.dirname, '../agent/src/tools.ts'))) {
    throw Error('请先在源码仓库执行 ./stage inspect <工作区> --encounter ' + s.id + '，然后重试');
  }
  const { callTool, toolEnv } = await import('../agent/src/tools.ts');
  const { data, exitCode } = callTool('encounter_simulate', { project: '.', encounter: s.id }, toolEnv(scratch));
  if (exitCode || !data.ok) throw Error(data.errors?.[0]?.message ?? data.diagnostics?.[0]?.message ?? '遭遇模拟失败');
  return { ...src, replay: local(data.replay.file), duration: data.outcome.durationTicks, seed: data.seed };
}

function standalone(layer: Data, durationTicks: number) {
  return { version: 1, id: layer.id, seed: 1, durationTicks, blocks: [], emitters: [], 'x-layers': [layer],
    camera: { eye: [0, 3, 6], target: [0, 1, 0], fov: 50 },
    environment: { sky: [.1, .13, .24], ground: [.2, .24, .3], groundY: 0 } };
}

// Include animated translation and scale so a ring assembled from overlapping
// parts at rest also fits when fully expanded.
function frameModel(scene: Data) {
  const layer = scene['x-layers'][0], bb = readJson<Data>(local(layer.model));
  const lo = [Infinity, Infinity, Infinity], hi = lo.map(x => -x);
  for (const b of bb.elements ?? []) for (const p of [b.from, b.to]) {
    if (p) for (let i = 0; i < 3; i++) {
      lo[i] = Math.min(lo[i], p[i]);
      hi[i] = Math.max(hi[i], p[i]);
    }
  }
  let move = 0, scale = 1;
  for (const a of bb.animations ?? []) {
    if (!layer.play?.some((p: Data) => p.animation === a.name)) continue;
    for (const bone of Object.values<Data>(a.animators ?? {})) for (const key of bone.keyframes ?? []) {
      for (const { x, y, z } of key.data_points ?? []) {
        const v = [x, y, z].map(Number);
        if (!v.every(Number.isFinite)) continue;
        if (key.channel === 'position') move = Math.max(move, Math.hypot(...v));
        if (key.channel === 'scale') scale = Math.max(scale, ...v.map(Math.abs));
      }
    }
  }
  const unit = (layer.scale ?? 1) / 16;
  const target = lo.map((x, i) => (x + hi[i]) * .5 * unit * (i !== 1 && layer.yawDeg === 180 ? -1 : 1));
  if (!target.every(Number.isFinite)) throw Error('模型缺少可取景的立方体');
  const span = hi.map((v, i) => v - lo[i]);
  const distance = 2.75 * Math.max(.25, (Math.hypot(...span) * .5 * scale + move) * unit);
  const angle = (span[1] < Math.max(span[0], span[2]) / 2 ? 48 : 12) * Math.PI / 180;
  scene.camera = { target, eye: [target[0], target[1] + distance * Math.sin(angle), target[2] + distance * Math.cos(angle)], fov: 50 };
  Object.assign(scene.environment, { groundHalfExtent: 0, clouds: false });
}

function sceneFor(m: Data, s: Subject) {
  const spec = m[s.kind === 'model' ? 'models' : 'fx'][s.id];
  let scene: Data;
  if (s.kind === 'model') {
    const clip = readJson<Data>(local(spec.bbmodel)).animations?.find((c: Data) => c.name === s.take);
    scene = standalone({ kind: 'model', id: s.id, model: spec.bbmodel, scale: spec.scale ?? 1,
      yawDeg: spec.forward === '-z' ? 180 : 0, play: clip ? [{ animation: s.take, mode: 'once' }] : [] },
      clip ? Math.max(1, Math.ceil(clip.length * 20 - 1e-8)) : 40);
  } else {
    const file = local('desktop.scene.json');
    if (existsSync(file)) throw Error('临时场景路径冲突');
    const r = native('project', ['materialize', scratch, '--fx', s.id, '--out', file]);
    if (!r.ok) throw Error(r.errors?.[0]?.message ?? '特效物化失败');
    scene = readJson<Data>(file);
    if (r.kind === 'vanilla') {
      const position = [0, scene.anchor?.yOffset ?? 0, 0], events = 'desktop.events.json';
      writeFileSync(local(events), JSON.stringify({ format: 'studio-fx-vanilla-particles', formatVersion: 1,
        events: scene.particles.map((p: Data) => ({ ...p, position, tick: 0 })) }), { flag: 'wx' });
      scene = standalone({ kind: 'vanilla-particles', id: s.id, events, seed: 1 }, 40);
    } else if (r.kind !== 'scene') throw Error('特效没有独立画面');
  }
  if (s.kind === 'model' || spec.kind === 'model') frameModel(scene);
  return { scene, sample: spec.kind === 'vanilla' ? 2 : Math.floor(scene.durationTicks / 2),
    note: spec.kind === 'vanilla' ? '粒子单次触发 · 无声音' : spec.materialTracks ? '未预览材质轨道' : '' };
}

let list: Subject[] = [];
try {
  const outputs = snapshot();
  const m = readJson<Data>(local(MANIFEST));
  if (m.format !== 'tickstage.project' || m.version !== 1 || m.source?.kind === 'script' || m.source?.kind === 'ts' || m.source?.script) throw Error('只接受纯数据版本');
  list = subjects(m);
  const want: Subject = JSON.parse(selection);
  const subject = list.find(s => (!want.kind || s.kind === want.kind) && (!want.id || want.id === s.id) && (!want.take || want.take === s.take));
  if (!subject) throw Error('版本中找不到可预览的内容 ' + [want.kind, want.id, want.take].filter(Boolean).join(' '));
  const data = subject.kind === 'encounter' ? await encounter(m, subject) : sceneFor(m, subject);
  console.log(JSON.stringify({ title: m.title ?? m.id, subject, list, outputs, ...data }));
} catch (err) {
  console.log(JSON.stringify({ list, error: (err as Error).message }));
}
