import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import { test, type TestContext } from 'node:test';
import { buildModel } from '../src/author-model.ts';
import { paths, toolchain } from '../src/backend.ts';
import { combatToolchain, probeDirector } from '../src/combat-backend.ts';
import { readPng } from '../src/png.ts';
import { MANIFEST } from '../src/project.ts';
import { locate } from '../src/review/encounter.ts';
import { review, type ReviewOptions } from '../src/review/frames.ts';
import { callTool, toolEnv } from '../src/tools.ts';
import { fileSha256, writeJson } from '../src/util.ts';

const base = { format: 'tickstage.project', version: 1, id: 'glass', namespace: 'glass', packageVersion: '1.0.0', minecraft: '1.21.11' };
const size = '192x108';
const tc = toolchain();
const needGPU = tc.studio.available && tc.project.available ? false : '需要本机 studio 与 tickstage-project';
const needVideo = needGPU || (!tc.ffmpeg.available && '需要 ffmpeg');

function workspace(t: TestContext) {
  const parent = path.resolve(import.meta.dirname, '../../out');
  mkdirSync(parent, { recursive: true });
  const root = mkdtempSync(path.join(parent, 'stage-review-'));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const project = path.join(root, 'project');
  const render = (options: ReviewOptions = {}) => review(project, mkdtempSync(path.join(root, 'run-')), { size, ...options });
  return { project, render, root, manifest: (fields: object) => writeJson(path.join(project, MANIFEST), { ...base, ...fields }) };
}

function videoFrames(file: string): number {
  assert.ok(path.isAbsolute(file));
  return Number(execFileSync(paths.ffprobe, ['-v', 'error', '-select_streams', 'v:0', '-count_frames', '-show_entries', 'stream=nb_read_frames', '-of', 'csv=p=0', file], { encoding: 'utf8' }).trim());
}

test('按施法者、技能、事件类型和序号精确定位，不将目标或命中当成发包刻', () => {
  const cast = { tick: 12, actor: 'bell', ability: 'wave', type: 'cast' };
  const events = [cast, { ...cast, type: 'hit' }, { ...cast, actor: 'mist', target: 'bell' }, { ...cast, tick: 42 }];
  assert.equal(locate(events, 'bell:wave:cast:2').tick, 42);
  for (const suffix of ['0', '-1', '2.2', '1:2', '']) assert.throws(() => locate(events, 'bell:wave:cast:' + suffix), { code: 'bad_event' });
  assert.throws(() => locate(events, 'bell:wave:release:1'), { code: 'event_not_found' });
});

test('拒绝脚本、越界路径、冲突选择与无效参数', t => {
  const { project, render, manifest } = workspace(t);
  manifest({ fx: { test: { kind: 'script', script: 'do-not-run.ts' } } });
  const marker = path.join(project, 'ran');
  writeFileSync(path.join(project, 'do-not-run.ts'), "import { writeFileSync } from 'node:fs'; writeFileSync(" + JSON.stringify(marker) + ", 'yes')");
  assert.throws(() => render(), { code: 'script_untrusted' });
  assert.equal(existsSync(marker), false);
  manifest({});
  assert.throws(() => render(), { code: 'no_visual_asset' });
  assert.throws(() => render({ clip: 'idle' }), { code: 'invalid_argument' });
  assert.throws(() => render({ model: 'a', fx: 'b' }), { code: 'invalid_argument' });
  assert.throws(() => render({ model: 'a', ticks: [] }), { code: 'bad_range' });
  assert.throws(() => render({ model: 'a', size: '100x79' }), { code: 'bad_output' });
  assert.throws(() => render({ model: 'a', views: ['../fake'] }), { code: 'bad_camera' });
  manifest({ models: { bad: { bbmodel: '../elsewhere.bbmodel' } } });
  assert.throws(() => render(), { code: 'path_outside_project' });
});

test('纯场景保留镜头轨道，静帧、批量与同刻单张逐字节一致，提示空白和切边', { skip: needGPU }, t => {
  const { project, manifest, render } = workspace(t);
  manifest({ fx: { stage: { kind: 'scene', base: 'stage.json' } } });
  const scene = {
    seed: 19, durationTicks: 8,
    camera: { eye: [0, 1, 4], target: [0, 1, 0], fov: 50, keyframes: [
      { tick: 0, eye: [0, 1, 4], target: [0, 1, 0], fov: 50 },
      { tick: 8, eye: [4, 1, 0], target: [0, 1, 0], fov: 50 },
    ] },
    environment: { sky: [.1, .2, .4], ground: [.2, .3, .1] },
    blocks: [{ position: [0, 1, 0], size: [12, .5, .25], color: [1, .3, .1] }], emitters: [],
  };
  const file = path.join(project, 'stage.json');
  writeJson(file, scene);
  const batch = render({ views: ['source', 'side', 'top'], ticks: [0, 4] });
  assert.equal(batch.frames.length, 6);
  assert.deepEqual(JSON.parse(JSON.stringify(batch)), batch);
  assert.match(batch.warnings.join(' '), /切边/);
  assert.notEqual(fileSha256(batch.frames[0].path), fileSha256(batch.frames[1].path));
  assert.ok(readPng(batch.sheet!).height > 3 * 108);
  const single = render();
  assert.equal(single.frames[0].tick, 4);
  assert.equal(fileSha256(single.frames[0].path), fileSha256(batch.frames[1].path));
  writeJson(file, { ...scene, blocks: [] });
  assert.match(render().warnings.join(' '), /空白/);
  assert.throws(() => render({ ticks: [8] }), { code: 'bad_range' });
  assert.throws(() => render({ views: ['unknown'] }), { code: 'bad_camera' });
  assert.deepEqual(readdirSync(project).sort(), [MANIFEST, 'stage.json'].sort());
});

test('无遭遇的模型、动画、独立 FX 和视频，结束键不额外占一帧', { skip: needVideo }, t => {
  const { project, manifest, render } = workspace(t);
  const bbmodel = 'models/glass.bbmodel';
  const file = path.join(project, bbmodel);
  writeJson(file, buildModel({
    id: 'glass', bones: [{ name: 'root', origin: [0, 8, 0], cubes: [{ from: [-8, 0, -2], to: [8, 16, 2], color: '#f08822' }] }],
    animations: [{ name: 'turn', durationTicks: 8, frames: [0, 8].map(tick => ({ tick, bone: 'root', channel: 'rotation', value: [0, tick * 15, 0] })) }],
  }));
  const hash = fileSha256(file);
  manifest({ models: { glass: { bbmodel } } });
  const still = render();
  assert.equal(still.frames.length, 1);
  assert.deepEqual(still.warnings, []);
  assert.throws(() => render({ model: 'glass', clip: 'missing' }), { code: 'unknown_clip' });
  const batch = render({ model: 'glass', clip: 'turn', ticks: [0, 3, 7], views: ['front', 'orbit'], video: true });
  assert.equal(videoFrames(batch.video!), 8);
  assert.equal(batch.frames.length, 6);
  assert.ok(batch.frames.every(f => path.isAbsolute(f.path) && readPng(f.path).width === 192));
  assert.notEqual(fileSha256(batch.frames[0].path), fileSha256(batch.frames[1].path));
  assert.equal(fileSha256(batch.frames[4].path), fileSha256(render({ model: 'glass', clip: 'turn', ticks: [3], views: ['orbit'] }).frames[0].path));
  manifest({ fx: { flare: { kind: 'model', bbmodel, durationTicks: 8, play: [{ animation: 'turn', mode: 'once' }] } } });
  const fx = render({ fx: 'flare', ticks: [3], views: ['front'] });
  assert.deepEqual(readFileSync(fx.frames[0].path), readFileSync(batch.frames[1].path));
  assert.equal(fileSha256(file), hash);
  assert.deepEqual(JSON.parse(JSON.stringify(batch)), batch);
});

test('原版粒子可单独取帧，纯声音缺少画面时明确报错', { skip: needGPU }, t => {
  const { manifest, render } = workspace(t);
  manifest({ fx: {
    mist: { kind: 'vanilla', particles: [{ particle: 'minecraft:cloud', count: 15 }], anchor: { at: 'actor', yOffset: 1 } },
    bell: { kind: 'vanilla', sounds: [{ sound: 'minecraft:block.bell.use' }] },
  } });
  assert.match(render().warnings.join(' '), /原版粒子/);
  assert.throws(() => render({ fx: 'bell' }), { code: 'unsupported_fx' });
});

const combat = combatToolchain();
test('同一真实回放按第二次事件取前后帧，多机位静帧复用缓存，短片覆盖首尾', {
  skip: needVideo || (!(combat.java.available && combat.core.available && probeDirector().renderAvailable) && '需要 Java、core 和带渲染的导演'),
}, t => {
  const { root, render } = workspace(t);
  const actor = (id: string, z: number) => ({
    kind: 'player_slot', id, role: 'scout', team: id, pos: [0, 64, z], hp: 80,
    primaryAbility: 'pulse', abilities: ['pulse'], brain: { rangeMax: 4, rules: [{ ability: 'pulse' }] },
  });
  const created = callTool('project_create', { dir: 'project', id: 'glass', combat: {
    skills: [{ id: 'pulse', target: 'enemy', range: 8, windupTicks: 4, cooldownTicks: 16, effects: [{ type: 'damage', amount: 2 }] }],
    encounters: [{ id: 'garden', seed: 7, maxTicks: 100, arena: { shape: 'circle', center: [0, 64, 0], radius: 8 },
      actors: [actor('east', 1.5), actor('west', -1.5)] }],
  } }, toolEnv(root));
  assert.equal(created.exitCode, 0, JSON.stringify(created.data));
  const opts = { encounter: 'garden', event: 'east:pulse:cast:2', seed: 7 };
  const batch = render({ ...opts, ticks: [-1, 0, 4], views: ['front', 'top', 'orbit'], video: true });
  const start = Number(batch.eventTick);
  assert.ok(start > 0);
  assert.deepEqual(batch.frames.map(f => f.tick), Array(3).fill([start - 1, start, start + 4]).flat());
  assert.equal(videoFrames(batch.video!), 6);
  assert.deepEqual(JSON.parse(JSON.stringify(batch)), batch);
  const single = render({ ...opts, views: ['top'] });
  assert.equal(single.replaySha256, batch.replaySha256);
  assert.equal(fileSha256(single.frames[0].path), fileSha256(batch.frames[4].path));
  assert.throws(() => render({ ...opts, ticks: [-start - 1] }), { code: 'bad_range' });
});
