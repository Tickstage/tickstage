/**
 * encounter_direct 出片（combat/director render/still）在真实后端上的测试：
 * 依赖闭包与错误路径、只计划、真出片（seed342 tick1563 双倒下）、多机位、缓存（换机位只画新机位、改资产只重画、战斗不重算、产物被改重画）、
 * web 作品目录（用 web/lib/scan.mjs 只读扫描）、单帧。GPU 不可用时出片用例跳过并注明原因。
 */
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { existsSync, mkdirSync, readFileSync, readdirSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import { before, describe, test } from 'node:test';
import { combatToolchain, probeDirector } from '../src/combat-backend.ts';
import { replaySource } from '../src/combat-direct.ts';
import { COMBAT_EXAMPLES_DIR } from '../src/combat-tools.ts';
import { readPng } from '../src/png.ts';
import { STUDIO, tmpWorkspace, tool } from './helpers.ts';

const ctc = combatToolchain();
const canCore = ctc.java.available && ctc.core.available;
const probe = probeDirector();
const canPlan = canCore && !!probe.available;
const canRender = canPlan && !!probe.renderAvailable;
const skipPlan = canPlan ? false : 'combat/core 或 studio-director 缺失';

let ws: string;
const T = (project: string) => (name: string, args: Record<string, unknown> = {}) => tool(ws, name, { project, ...args });
const sha = (f: string) => createHash('sha256').update(readFileSync(f)).digest('hex');

function create(dir: string, example = 'prism-trial') {
  const r = tool(ws, 'encounter_create', { dir, example });
  assert.equal(r.exitCode, 0, JSON.stringify(r.data));
  return T(dir);
}

/** visuals 里 kind=model 的 path 指针（不在测试里写死行号）。 */
function modelPathPointer(visuals: any): string {
  let found: string | undefined;
  const walk = (v: any, ptr: string) => {
    if (found) return;
    if (Array.isArray(v)) v.forEach((x, i) => walk(x, `${ptr}/${i}`));
    else if (v && typeof v === 'object') {
      if (v.kind === 'model' && typeof v.path === 'string') found = `${ptr}/path`;
      for (const [k, x] of Object.entries(v)) walk(x, `${ptr}/${k}`);
    }
  };
  walk(visuals, '');
  assert.ok(found, 'visuals 里应有 kind=model');
  return found!;
}

let gpuOk: boolean | string = canRender ? true : 'studio-director 没有 render/still';

before(() => {
  ws = tmpWorkspace('dir-');
});

describe('导演依赖', () => {
  test('范例的导演依赖闭包都在范例目录内，且与仓库原件逐字节一致', { skip: skipPlan }, () => {
    for (const ex of ['prism-trial', 'bramble-skirmish']) {
      const r = tool(ws, 'encounter_create', { dir: `closure-${ex}`, example: ex });
      assert.equal(r.exitCode, 0, JSON.stringify(r.data));
      const deps = r.data.director.deps;
      assert.equal(deps.ok, true, `${ex}: ${JSON.stringify(deps.diagnostics)}`);
      for (const f of deps.files) {
        const inExample = path.join(COMBAT_EXAMPLES_DIR, ex, f.path);
        assert.ok(existsSync(inExample), `${ex}/${f.path} 应随范例提供`);
        const original = ['examples/models', 'examples/choreography'].map((d) => path.join(STUDIO, d, path.basename(f.path))).find(existsSync);
        assert.ok(original, `${f.path} 应能在仓库原件里找到`);
        assert.equal(sha(inExample), sha(original!), `${f.path} 与原件不一致`);
        assert.equal(sha(path.join(ws, `closure-${ex}`, f.path)), sha(original!), `encounter_create 应原样复制 ${f.path}`);
      }
    }
    const pt = tool(ws, 'encounter_create', { dir: 'closure-check', example: 'prism-trial' }).data.director.deps.files.map((f: any) => f.path);
    assert.deepEqual(pt, ['choreography/star_rite.json', 'models/prism_ward.bbmodel']);
  });

  test('丢失 / 错名 / 隐藏 / 越界 / 产物目录 / 绝对路径 / 类型不符 / 贴图未内嵌：拒绝出片并定位到 visuals 行列', { skip: skipPlan }, () => {
    const P = create('deps-bad');
    const run = P('encounter_simulate', { seed: 7 }).data.runId;
    const visuals = JSON.parse(readFileSync(path.join(ws, 'deps-bad/director/visuals.json'), 'utf8'));
    const ptr = modelPathPointer(visuals);
    const original = '../models/prism_ward.bbmodel';
    mkdirSync(path.join(ws, 'deps-bad/.cache'), { recursive: true });
    writeFileSync(path.join(ws, 'deps-bad/.cache/prism_ward.bbmodel'), readFileSync(path.join(ws, 'deps-bad/models/prism_ward.bbmodel')));
    const flat = JSON.parse(readFileSync(path.join(ws, 'deps-bad/models/prism_ward.bbmodel'), 'utf8'));
    flat.textures = flat.textures.map((t: any) => ({ ...t, source: '', path: 'textures/prism.png' }));
    writeFileSync(path.join(ws, 'deps-bad/models/flat.bbmodel'), JSON.stringify(flat));
    const caseInsensitive = existsSync(path.join(ws, 'deps-bad/models/PRISM_WARD.bbmodel'));
    const cases: [string, string[]][] = [
      ['../models/prism_wrd.bbmodel', ['dep_missing']],
      ['../models/Prism_Ward.bbmodel', caseInsensitive ? ['dep_case_mismatch'] : ['dep_missing']],
      ['../.cache/prism_ward.bbmodel', ['dep_hidden']],
      ['../../prism_ward.bbmodel', ['dep_outside_project']],
      ['../out/prism_ward.bbmodel', ['dep_reserved']],
      ['/tmp/prism_ward.bbmodel', ['dep_bad_path']],
      ['../choreography/star_rite.json', ['dep_bad_kind']],
      ['../models/flat.bbmodel', ['dep_texture_not_embedded']],
    ];
    for (const [value, codes] of cases) {
      assert.equal(P('encounter_write', { path: 'director/visuals.json', ops: [{ op: 'set', pointer: ptr, value }] }).data.status, 'written');
      const d = P('encounter_direct', { run, mode: 'render', dryRun: true });
      assert.equal(d.data.status, 'invalid', `${value}: ${JSON.stringify(d.data).slice(0, 400)}`);
      const got = d.data.deps.diagnostics.filter((x: any) => x.severity === 'error').map((x: any) => x.code);
      for (const c of codes) assert.ok(got.includes(c), `${value}: 期望 ${c}，得到 ${got}`);
      const diag = d.data.deps.diagnostics.find((x: any) => codes.includes(x.code));
      assert.equal(diag.source.file, 'director/visuals.json');
      assert.ok(diag.source.line > 0 && diag.source.column > 0, '应定位到行列');
      // still 同样拒绝；plan 不加载资产，照常出分镜但带上依赖诊断
      assert.equal(P('encounter_direct', { run, mode: 'still', tick: 100, dryRun: true }).data.status, 'invalid');
      const plan = P('encounter_direct', { run });
      assert.equal(plan.data.status, 'directed');
      assert.equal(plan.data.deps.ok, false);
    }
    const missing = (() => {
      P('encounter_write', { path: 'director/visuals.json', ops: [{ op: 'set', pointer: ptr, value: '../models/prism_wrd.bbmodel' }] });
      return P('encounter_direct', { run, mode: 'render', dryRun: true }).data.deps.diagnostics.find((x: any) => x.code === 'dep_missing');
    })();
    assert.match(missing.hint, /models\/prism_ward\.bbmodel/, '错名给出项目内的近似文件');
    // 删掉项目里的模型后，提示仓库原件（不允许用占位物顶替）
    P('encounter_write', { path: 'director/visuals.json', ops: [{ op: 'set', pointer: ptr, value: '../assets/prism_ward.bbmodel' }] });
    const d2 = P('encounter_direct', { run, mode: 'render', dryRun: true });
    assert.ok(d2.data.deps.diagnostics.some((x: any) => x.code === 'dep_missing' && /prism_ward/.test(x.hint)));
    P('encounter_write', { path: 'director/visuals.json', ops: [{ op: 'set', pointer: ptr, value: original }] });
    assert.equal(P('encounter_direct', { run, mode: 'render', dryRun: true }).data.status, 'planned');
  });

  test('参数校验：未知角色给建议、相机缺 actor、区间越界、慢放倍率、still 缺 tick、outDir 规则', { skip: skipPlan }, () => {
    const P = create('args');
    const run = P('encounter_simulate', { seed: 342 }).data.runId;
    const bad = (args: Record<string, unknown>, code: string) => {
      const r = P('encounter_direct', { run, mode: 'render', dryRun: true, ...args });
      assert.equal(r.data.ok, false, JSON.stringify(args));
      assert.equal(r.data.errors[0].code, code, `${JSON.stringify(args)} → ${JSON.stringify(r.data.errors)}`);
      return r;
    };
    assert.match(bad({ camera: { mode: 'follow', actor: 'bindr' } }, 'unknown_actor').data.errors[0].message, /binder/);
    bad({ camera: { mode: 'third_person' } }, 'bad_camera');
    bad({ camera: { mode: 'fixed', eye: [0, 70, 0] } }, 'bad_camera');
    bad({ range: { fromTick: 900, toTick: 100 } }, 'bad_range');
    bad({ range: { fromTick: 0, toTick: 99999 } }, 'bad_range');
    bad({ focus: { tick: 99999 } }, 'bad_range');
    bad({ slowmo: [{ fromTick: 10, toTick: 20, rate: 0 }] }, 'bad_slowmo');
    bad({ output: { width: 641 } }, 'bad_output');
    bad({ camera: { mode: 'auto' }, cameras: [{ mode: 'overview' }] }, 'usage');
    assert.equal(P('encounter_direct', { run, mode: 'still', dryRun: true }).data.errors[0].code, 'usage');
    assert.equal(P('encounter_direct', { run, mode: 'render', outDir: 'args/director/x' }).data.errors[0].code, 'path_reserved');
    assert.equal(P('encounter_direct', { run, mode: 'render', outDir: 'args/out/encounter/runs/x' }).data.errors[0].code, 'path_reserved', '不能发布进运行/缓存目录');
    assert.equal(P('encounter_direct', { run, mode: 'render', outDir: '/tmp/x' }).data.errors[0].code, 'outside_workspace');
    assert.equal(P('encounter_direct', { run, mode: 'plan', outDir: 'out/x' }).data.status, 'usage');
  });
});

describe('出片（GPU）', () => {
  let P: ReturnType<typeof T>;
  let run: string;
  const focus = { tick: 1563 };
  const small = { width: 320, height: 180, fps: 20 };

  test('只计划：director plan 给帧数与片长，不调 GPU、不写出片产物', { skip: skipPlan }, () => {
    P = create('render');
    const sim = P('encounter_simulate', { seed: 342 });
    run = sim.data.runId;
    assert.equal(sim.data.outcome.durationTicks, 1564);
    const deaths = P('encounter_query', { run, types: ['death'], from: 1563, to: 1563 }).data.items.map((e: any) => e.actor).sort();
    assert.deepEqual(deaths, ['binder', 'colossus'], 'seed342 在 tick1563 双倒下');
    const d = P('encounter_direct', { run, mode: 'render', dryRun: true, focus, output: small, cameras: [{ mode: 'auto' }, { mode: 'orbit', actor: 'binder', label: 'orbit' }] });
    assert.equal(d.exitCode, 0, JSON.stringify(d.data));
    assert.equal(d.data.status, 'planned');
    assert.equal(d.data.takes.length, 2);
    for (const t of d.data.takes) {
      assert.equal(t.cache, 'miss');
      assert.ok(t.frames > 0 && t.seconds > 0);
      assert.deepEqual(t.range, { fromTick: 1523, toTick: 1611 });
    }
    assert.ok(!existsSync(path.join(ws, 'render/out/encounter/director', run)) || !readdirSync(path.join(ws, 'render/out/encounter/director', run)).some((n) => n.startsWith('render.')));
  });

  test('真出片：seed342 tick1563 双倒下，多机位，视频帧数经 ffprobe 核对，作品目录过 web 扫描', { skip: skipPlan || (canRender ? false : String(gpuOk)) }, async (t) => {
    const r = P('encounter_direct', { run, mode: 'render', focus, output: small, slowmo: [{ fromTick: 1555, toTick: 1570, rate: 0.25 }], cameras: [{ mode: 'auto' }, { mode: 'orbit', actor: 'binder', label: 'orbit' }], outDir: 'gallery-1' });
    if (r.data.status === 'unavailable' && r.data.errors?.[0]?.code === 'gpu_unavailable') {
      gpuOk = 'GPU 不可用';
      t.skip('GPU 不可用（director 报 gpu_unavailable）');
      return;
    }
    assert.equal(r.exitCode, 0, JSON.stringify(r.data).slice(0, 2000));
    assert.equal(r.data.status, 'directed');
    assert.equal(r.data.simulation.recomputed, false);
    assert.deepEqual(r.data.cache, { hit: 0, rendered: 2 });
    for (const t of r.data.takes) {
      assert.equal(t.video.verified, true, `${t.take} ffprobe 帧数应一致`);
      assert.equal(t.video.frames, t.video.ffprobeFrames);
      assert.ok(t.video.bytes > 0);
      const km = t.keyMoments.find((k: any) => k.tick === 1563);
      assert.ok(km, `${t.take} 应报告 T1563 关键时刻`);
      assert.deepEqual(km.victims.map((v: string) => v.split('←')[0]).sort(), ['binder', 'colossus']);
      assert.equal(t.eventSync.checked, t.eventSync.active);
      assert.equal(typeof t.assets, 'object', '报告片段内的资产事件覆盖（可能为空：这段没有资产事件）');
    }
    const auto = r.data.takes.find((t: any) => t.take === 'auto');
    assert.equal(auto.keyMoments.find((k: any) => k.tick === 1563).pass, true, 'auto 机位在击倒当帧应同框');
    // 作品目录：web 约定 + 如实标注
    const work = path.join(ws, 'gallery-1', 'auto');
    const rep = JSON.parse(readFileSync(path.join(work, 'report.json'), 'utf8'));
    assert.equal(rep.version, 1);
    assert.equal(rep.status, 'preview');
    assert.equal(rep.source.replayKind, 'simulation');
    assert.equal(rep.render.exported, false);
    assert.equal(rep.render.inGame, false);
    assert.equal(rep.verification, undefined);
    assert.equal(rep.render.verified, undefined);
    assert.equal(existsSync(path.join(work, 'scene.json')), false, '不写 scene.json（不是可重放的 studio 场景）');
    for (const f of Object.values<string>(rep.artifacts)) assert.ok(existsSync(path.join(work, f)), f);
    assert.equal(sha(path.join(work, 'replay.json')), sha(path.join(ws, 'render/out/encounter/runs', run, 'replay.json')));
    const strip = readPng(path.join(work, 'filmstrip.png'));
    const n = rep.stats.filmstrip.ticks.length;
    assert.ok(n >= 2 && strip.width % n === 0, '单行等分');
    assert.equal(strip.height, 144);
    assert.ok(rep.stats.filmstrip.replayTicks.some((t: number) => Math.abs(t - 1563) < 1), '请求的 tick 在胶片条里');
    assert.ok(Math.abs(rep.durationTicks - (rep.stats.frames / rep.fps) * 20) < 0.02, 'durationTicks 按视频时间');
    for (const f of ['report.json', 'director.report.json']) assert.ok(!readFileSync(path.join(work, f), 'utf8').includes(ws), `${f} 不含本机路径`);
    const { scanLibrary, publicEntry } = await import('../../web/lib/scan.mjs');
    const lib = await scanLibrary([path.join(ws, 'gallery-1')]);
    assert.equal(lib.entries.length, 2);
    for (const e of lib.entries.map(publicEntry)) {
      assert.equal(e.state, 'preview');
      assert.equal(e.hasPreview, true);
      assert.equal(e.exported, false);
      assert.equal(e.verification.verified, false);
      assert.ok(Array.isArray(e.keyframeTicks) && e.keyframeTicks.length >= 2, '关键帧可点击');
      assert.deepEqual(e.notes, [], JSON.stringify(e.notes));
    }
  });

  test('缓存：同参命中（可再发布）；换一个机位只画新机位；改编排资产只重画、战斗命中；产物被改则重画', { skip: skipPlan || (canRender ? false : String(gpuOk)) }, (t) => {
    if (gpuOk !== true) {
      t.skip(String(gpuOk));
      return;
    }
    const base = { run, mode: 'render', focus, output: small, slowmo: [{ fromTick: 1555, toTick: 1570, rate: 0.25 }] };
    const again = P('encounter_direct', { ...base, cameras: [{ mode: 'auto' }, { mode: 'orbit', actor: 'binder', label: 'orbit' }], outDir: 'gallery-2' });
    assert.deepEqual(again.data.cache, { hit: 2, rendered: 0 });
    assert.equal(readdirSync(path.join(ws, 'gallery-2')).length, 2);
    assert.equal(P('encounter_direct', { ...base, outDir: 'gallery-2' }).data.errors[0].code, 'dir_not_empty', '不覆盖已有目录');
    const swap = P('encounter_direct', { ...base, cameras: [{ mode: 'auto' }, { mode: 'third_person', actor: 'starcaller' }] });
    assert.equal(swap.exitCode, 0, JSON.stringify(swap.data).slice(0, 1500));
    assert.deepEqual(swap.data.takes.map((t: any) => [t.take, t.cache]), [['auto', 'hit'], ['auto-third_person-starcaller', 'miss']]);
    assert.equal(P('encounter_simulate', { seed: 342 }).data.cache, 'hit');
    // 间接依赖变化：编排资产
    assert.equal(P('encounter_write', { path: 'choreography/star_rite.json', ops: [{ op: 'set', pointer: '/meta/note', value: '依赖变更测试' }] }).data.status, 'written');
    const dep = P('encounter_direct', { ...base, camera: { mode: 'auto' } });
    assert.deepEqual(dep.data.takes.map((t: any) => t.cache), ['miss']);
    assert.notEqual(dep.data.takes[0].key, again.data.takes[0].key);
    const sim = P('encounter_simulate', { seed: 342 });
    assert.equal(sim.data.cache, 'hit', '改资产不重算战斗');
    assert.equal(sim.data.runId, run);
    // 产物被改：识别、改名保留、重画
    const mp4 = path.join(ws, 'render', dep.data.takes[0].video.file);
    writeFileSync(mp4, Buffer.from('not a video'));
    const fixed = P('encounter_direct', { ...base, camera: { mode: 'auto' } });
    assert.equal(fixed.data.takes[0].cache, 'damaged-rerender');
    assert.ok(readdirSync(path.dirname(path.dirname(mp4))).some((n) => n.includes('.damaged-')));
  });

  test('单帧：tick1563 关粒子两个机位，PNG 尺寸与可见性', { skip: skipPlan || (canRender ? false : String(gpuOk)) }, (t) => {
    if (gpuOk !== true) {
      t.skip(String(gpuOk));
      return;
    }
    const s = P('encounter_direct', { run, mode: 'still', tick: 1563, particles: false, output: { width: 320, height: 180 }, cameras: [{ mode: 'auto' }, { mode: 'overview' }] });
    assert.equal(s.exitCode, 0, JSON.stringify(s.data).slice(0, 1500));
    for (const t of s.data.takes) {
      assert.equal(t.particles, false);
      const img = readPng(path.join(ws, 'render', t.image));
      assert.deepEqual([img.width, img.height], [320, 180]);
      assert.ok(t.visibility && t.visibility.subjects > 0 && t.visibility.visible > 0 && !t.visibility.blank, JSON.stringify(t.visibility));
    }
    assert.deepEqual(P('encounter_direct', { run, mode: 'still', tick: 1563, particles: false, output: { width: 320, height: 180 }, cameras: [{ mode: 'auto' }, { mode: 'overview' }] }).data.takes.map((t: any) => t.cache), ['hit', 'hit']);
  });
});

describe('作品说明的回放来源（纯函数，不需要后端）', () => {
  const BUILTIN_NOTE = /combat\/core simulate（内置数据驱动策略）/;

  test('builtin / utility / studio-ai 各写各的来源，studio-ai 带配置、绑定、指纹、后端与账本', () => {
    const b = replaySource({ policyKind: 'builtin' });
    assert.deepEqual([b.policyKind, b.backend, b.runtime], ['builtin', 'combat/core simulate', undefined]);
    assert.match(b.note, BUILTIN_NOTE);
    const u = replaySource({ policyKind: 'utility' });
    assert.deepEqual([u.policyKind, u.backend, u.runtime], ['utility', 'bridge-core BridgeMain run', undefined]);
    assert.match(u.note, /BridgeMain/);
    assert.doesNotMatch(u.note, BUILTIN_NOTE);
    const bindings = { actors: { warden: 'warden-first/warden.json', colossus: 'core' }, templates: { lumen_sprite: 'profiles/lumen-sprite.json' }, defaultPolicy: 'none' };
    const s = replaySource({
      policyKind: 'studio-ai',
      versions: { aiRuntime: '9b4ca233d1c9e1ea', aiRuntimeSource: 'env', fingerprint: 'b95770bfb93e599d' },
      runtime: { config: 'ai/x/x.runtime.json', bindings, set: ['warden.options.x.weight=1'] },
      artifacts: { ledger: { file: 'decisions.json', sha256: 'f'.repeat(64) } },
    });
    assert.equal(s.policyKind, 'studio-ai');
    assert.equal(s.backend, 'StudioAi run');
    assert.match(s.note, /StudioAi run，配置 ai\/x\/x\.runtime\.json/);
    assert.doesNotMatch(s.note, BUILTIN_NOTE);
    assert.doesNotMatch(s.note, /BridgeMain/);
    const { ledger, ...rest } = s.runtime as any;
    assert.deepEqual(rest, { config: 'ai/x/x.runtime.json', bindings, fingerprint: 'b95770bfb93e599d', backendSha256: '9b4ca233d1c9e1ea', backendSource: 'env', set: ['warden.options.x.weight=1'] });
    assert.deepEqual([ledger.file, ledger.sha256], ['decisions.json', 'f'.repeat(16)]);
  });

  test('旧记录缺 runtime / versions / 账本：不抛错，仍标 studio-ai，字段为 null', () => {
    const s = replaySource({ policyKind: 'studio-ai' });
    assert.equal(s.policyKind, 'studio-ai');
    assert.equal(s.backend, 'StudioAi run');
    assert.doesNotMatch(s.note, BUILTIN_NOTE);
    assert.deepEqual(s.runtime, { config: null, bindings: null, fingerprint: null, backendSha256: null, backendSource: null, set: undefined, ledger: null });
  });

  test('未知或缺失的 policyKind：如实写未核实，不兜底成内置策略', () => {
    for (const rec of [{ policyKind: 'future-kind' }, {}, undefined]) {
      const x = replaySource(rec);
      assert.equal(x.backend, 'unknown');
      assert.match(x.note, /来源未核实/);
      assert.doesNotMatch(x.note, BUILTIN_NOTE);
    }
    assert.equal(replaySource({ policyKind: 'future-kind' }).policyKind, 'future-kind');
    assert.equal(replaySource({}).policyKind, 'unknown');
  });
});
