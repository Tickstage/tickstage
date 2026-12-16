// 与 studio-core 联调：用 core 自己的 studio-sim 校验 SDK 产物。二进制不存在时跳过（不在此处触发 cargo 构建）。
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { buildEffect, displayPoseAt, loadEffect, STUDIO_ROOT, validateScene, variantNames } from '../src/index.ts';
import type { Effect, ParamInput } from '../src/index.ts';

const SIM = process.env.STUDIO_SIM ?? path.join(STUDIO_ROOT, 'target/debug/studio-sim');
const FIXTURES = path.join(STUDIO_ROOT, 'fixtures/core');
const skipSim = existsSync(SIM) ? false : `未找到 ${SIM}（可用 STUDIO_SIM 指定）`;
const skipFixtures = existsSync(FIXTURES) ? false : `未找到 ${FIXTURES}`;
const tmp = mkdtempSync(path.join(tmpdir(), 'mcfx-core-'));
process.on('exit', () => rmSync(tmp, { recursive: true, force: true }));

const sim = (...args: string[]) => spawnSync(SIM, args, { encoding: 'utf8' });

function extremes(e: Effect): ParamInput[] {
  return (['min', 'max'] as const).map((pick) => {
    const params: ParamInput = {};
    for (const [k, spec] of Object.entries(e.params)) {
      if ((spec.type === 'number' || spec.type === 'int') && spec[pick] !== undefined) params[k] = spec[pick]!;
      if (spec.type === 'bool') params[k] = pick === 'max';
    }
    return params;
  });
}

test('core 接受所有作品 × 变体 × 极值参数（validate --strict）且状态哈希可重现', { skip: skipSim }, async () => {
  for (const id of ['frost-bloom', 'nebula-rite', 'copper-bell']) {
    const { effect } = await loadEffect(id);
    const jobs = [...variantNames(effect!).map((variant) => ({ variant })), ...extremes(effect!).map((params) => ({ params }))];
    for (const job of jobs) {
      const r = buildEffect(effect!, { seed: 3, ...job });
      assert.equal(r.ok, true, `${id} ${JSON.stringify(job)}: ${JSON.stringify(r.errors)}`);
      const file = path.join(tmp, `${r.manifest.sceneId}.json`);
      writeFileSync(file, r.json!);
      const v = sim('validate', file, '--strict');
      assert.equal(v.status, 0, `${id} ${JSON.stringify(job)} core 拒绝:\n${v.stdout}${v.stderr}`);
      assert.equal(JSON.parse(v.stdout).ok, true);
    }
    const r = buildEffect(effect!, { seed: 3 });
    const file = path.join(tmp, `${id}.hash.json`);
    writeFileSync(file, r.json!);
    const h1 = sim('hash', file);
    const h2 = sim('hash', file);
    assert.equal(h1.status, 0, h1.stderr);
    assert.equal(h1.stdout, h2.stdout);
  }
});

test('core 仿真每个阶段都有可见粒子', { skip: skipSim }, async () => {
  for (const id of ['frost-bloom', 'nebula-rite', 'copper-bell']) {
    const { effect } = await loadEffect(id);
    const r = buildEffect(effect!);
    const file = path.join(tmp, `${id}.stats.json`);
    writeFileSync(file, r.json!);
    const out = sim('stats', file, '--every', '1');
    assert.equal(out.status, 0, out.stderr);
    const visible = new Map<number, number>();
    for (const m of out.stdout.matchAll(/tick\s+(\d+)\s+visible\s+(\d+)/g)) visible.set(Number(m[1]), Number(m[2]));
    for (const ph of r.manifest.phases) {
      let max = 0;
      for (let t = ph.start; t < ph.end; t++) max = Math.max(max, visible.get(t) ?? 0);
      assert.ok(max > 20, `${id} 阶段 ${ph.name} 可见粒子峰值仅 ${max}`);
    }
  }
});

test('SDK 校验器与 core 夹具结论一致（有效/无效、错误码、路径）', { skip: skipFixtures }, () => {
  for (const f of ['minimal.json', 'showcase.json']) {
    const v = validateScene(JSON.parse(readFileSync(path.join(FIXTURES, f), 'utf8')));
    assert.equal(v.ok, true, `${f}: ${JSON.stringify(v.errors)}`);
  }
  const expected: Record<string, { valid: boolean; errors: { code: string; path: string }[]; warnings: { code: string; path: string }[] }> = JSON.parse(
    readFileSync(path.join(FIXTURES, 'invalid/expected.json'), 'utf8'),
  );
  for (const [file, exp] of Object.entries(expected)) {
    const v = validateScene(JSON.parse(readFileSync(path.join(FIXTURES, 'invalid', file), 'utf8')));
    assert.equal(v.ok, exp.valid, `${file}: ${JSON.stringify(v.errors)}`);
    for (const e of exp.errors) {
      assert.ok(
        v.errors.some((x) => x.code === e.code && x.path === e.path),
        `${file}: 期望 ${e.code} @ ${e.path}，SDK 给出 ${JSON.stringify(v.errors.map((x) => [x.code, x.path]))}`,
      );
    }
    for (const w of exp.warnings) {
      assert.ok(v.warnings.some((x) => x.code === w.code && x.path === w.path), `${file}: 期望警告 ${w.code} @ ${w.path}`);
    }
  }
});

// ---------- 与 core 二进制逐条对照：上限、预算、displays、attach、零粒子、逐帧采样 ----------

type CoreReport = { ok: boolean; errors?: { code: string; path: string }[]; warnings?: { code: string; path: string }[] };
function coreValidate(scene: unknown, name: string): CoreReport {
  const file = path.join(tmp, `${name}.json`);
  writeFileSync(file, typeof scene === 'string' ? scene : JSON.stringify(scene));
  const v = sim('validate', file, '--strict');
  assert.ok(v.status === 0 || v.status === 1, `${name}: core 退出码 ${v.status}\n${v.stderr}`);
  return JSON.parse(v.stdout);
}
const pairsOf = (xs: { code: string; path: string }[] = []) => xs.map((x) => `${x.code}@${x.path}`).sort();

/** SDK 与 core 结论一致：ok 相同；core 的每条 (code, path) 都出现在 SDK 结果里 */
function assertAgree(scene: unknown, name: string): { sdk: ReturnType<typeof validateScene>; core: CoreReport } {
  const core = coreValidate(scene, name);
  const sdk = validateScene(scene, { collapse: false });
  const sdkOk = sdk.ok && sdk.warnings.every((w) => w.code !== 'unknown_field');
  assert.equal(sdkOk, core.ok, `${name}: SDK ok=${sdkOk} ${pairsOf(sdk.errors)} / core ok=${core.ok} ${pairsOf(core.errors)}`);
  const mine = new Set([...pairsOf(sdk.errors), ...pairsOf(sdk.warnings)]);
  for (const p of pairsOf(core.errors)) assert.ok(mine.has(p), `${name}: core 报 ${p}，SDK 给出 ${[...mine]}`);
  return { sdk, core };
}

const minimalFixture = () => JSON.parse(readFileSync(path.join(FIXTURES, 'minimal.json'), 'utf8'));
const showcase = () => JSON.parse(readFileSync(path.join(FIXTURES, 'showcase.json'), 'utf8'));
const skipBoth = skipSim || skipFixtures;

test('发射器上限：257 / 4096 通过、4097 拒绝，SDK 与 core 一致', { skip: skipBoth }, () => {
  for (const n of [257, 4096, 4097]) {
    const s = minimalFixture();
    const e = { ...s.emitters[0], start: 0, end: 1, count: 1, lifetime: 1 };
    s.emitters = Array.from({ length: n }, () => ({ ...e }));
    const { sdk, core } = assertAgree(s, `emitters-${n}`);
    assert.equal(core.ok, n <= 4096, `${n}`);
    if (n > 4096) assert.deepEqual(pairsOf(sdk.errors), ['limit_exceeded@emitters']);
  }
});

test('超碰撞预算：SDK 与 core 都在 blocks 报 limit_exceeded；关闭 collide 后都通过', { skip: skipBoth }, () => {
  const s = minimalFixture();
  s.durationTicks = 5000;
  s.blocks = Array.from({ length: 22 }, () => ({ position: [0, 0, 0], size: [20, 2, 20], color: [0.5, 0.5, 0.5] }));
  s.emitters = [{ ...s.emitters[0], start: 0, end: 5000, count: 190, lifetime: 1000 }];
  const { core } = assertAgree(s, 'collision-over');
  assert.deepEqual(pairsOf(core.errors), ['limit_exceeded@blocks']);
  const all = s.blocks;
  s.blocks = all.slice(0, 21);
  assert.equal(assertAgree(s, 'collision-under').core.ok, true);
  s.blocks = all;
  s.emitters[0].collide = false;
  assert.equal(assertAgree(s, 'collision-off').core.ok, true);
});

test('displays / attach / 关键帧 / id 的差分用例：SDK 与 core 结论与错误位置一致', { skip: skipBoth }, () => {
  const key = (tick: number, x = 0) => ({ tick, translation: [x, 1, 0] });
  const mutations: [string, (s: Record<string, any>) => void][] = [
    ['ok', () => {}],
    ['attach-missing', (s) => (s.emitters[0].attach = 'ghost')],
    ['attach-not-string', (s) => (s.emitters[0].attach = 7)],
    ['attach-with-bad-display', (s) => ((s.emitters[0].attach = 'ghost'), (s.displays[0].color = [3, 0, 0]))],
    ['display-dup', (s) => s.displays.push({ ...s.displays[0] })],
    ['display-bad-id', (s) => (s.displays[0].id = 'a b')],
    ['display-long-id', (s) => (s.displays[0].id = 'x'.repeat(129))],
    ['display-no-keys', (s) => (s.displays[0].keyframes = [])],
    ['display-unordered', (s) => (s.displays[0].keyframes = [key(5), key(5, 1)])],
    ['display-tick-max', (s) => (s.displays[0].keyframes = [key(0), key(144000)])],
    ['display-tick-over', (s) => (s.displays[0].keyframes = [key(0), key(144000.5)])],
    ['display-scale-zero', (s) => (s.displays[0].keyframes[0].scale = [0, -2, 1024])],
    ['display-scale-over', (s) => (s.displays[0].keyframes[0].scale = [0, 0, 1024.5])],
    ['display-rot-over', (s) => (s.displays[0].keyframes[0].rotation = [100001, 0, 0])],
    ['display-size-zero', (s) => (s.displays[0].size = [0, 1, 1])],
    ['display-unknown-field', (s) => (s.displays[0].colour = [1, 1, 1])],
    ['display-key-unknown-field', (s) => (s.displays[0].keyframes[0].rot = [1, 1, 1])],
    ['display-bad-ease', (s) => (s.displays[0].keyframes[0].ease = 'cubic')],
    ['display-ease-type', (s) => (s.displays[0].keyframes[0].ease = 1)],
    ['displays-256', (s) => (s.displays = Array.from({ length: 256 }, (_, i) => ({ ...s.displays[0], id: `d${i}` })))],
    ['displays-257', (s) => (s.displays = Array.from({ length: 257 }, (_, i) => ({ ...s.displays[0], id: `d${i}` })))],
    ['track-1025', (s) => (s.displays[0].keyframes = Array.from({ length: 1025 }, (_, i) => key(i)))],
    [
      'keyframes-total-65537',
      (s) => {
        s.displays = Array.from({ length: 64 }, (_, d) => ({ id: `d${d}`, color: [1, 1, 1], keyframes: Array.from({ length: 1024 }, (_, i) => key(i)) }));
        s.emitters[0].motion = [{ tick: 0, offset: [0, 0, 0] }];
        s.camera.keyframes = [{ tick: 0, eye: [0, 5, 10], target: [0, 0, 0], fov: 60 }];
      },
    ],
    ['emitter-id-bad', (s) => (s.emitters[0].id = 'a/b')],
    ['emitter-id-dup', (s) => s.emitters.push({ ...s.emitters[0], id: s.emitters[0].id ?? 'e' }) && (s.emitters[0].id = s.emitters[1].id)],
    ['block-id-free', (s) => (s.blocks[0].id = 'any id at all!')],
    ['scene-id-bad', (s) => (s.id = '')],
    ['end-zero', (s) => (s.emitters[0].end = 0)],
    ['start-over-duration', (s) => ((s.emitters[0].start = s.durationTicks + 1), (s.emitters[0].end = s.durationTicks))],
    ['version-missing', (s) => delete s.version],
    ['kind-type', (s) => (s.emitters[0].kind = 3)],
  ];
  for (const [name, mutate] of mutations) {
    const s = minimalFixture();
    s.displays = [{ id: 'gear', color: [0.8, 0.6, 0.2], keyframes: [key(0), key(20, 2)] }];
    s.emitters[0].attach = 'gear';
    mutate(s);
    assertAgree(s, `diff-${name}`);
  }
});

test('零粒子纯展示体：showcase 去掉发射器后 SDK 零警告且 core 通过；真正空场景仍提示 no_emitters', { skip: skipBoth }, () => {
  const full = assertAgree(showcase(), 'showcase');
  assert.deepEqual(full.sdk.warnings, []);
  const s = showcase();
  s.emitters = [];
  const { sdk, core } = assertAgree(s, 'no-particles');
  assert.equal(core.ok, true);
  assert.deepEqual(sdk.warnings, [], JSON.stringify(sdk.warnings));
  s.displays = [];
  const empty = assertAgree(s, 'empty');
  assert.deepEqual(empty.sdk.warnings.map((w) => w.code), ['no_emitters']);
});

test('超大输入：SDK 与 core 都报 input_too_large', { skip: skipSim }, () => {
  const s = minimalFixture();
  s['x-pad'] = 'x'.repeat(8 * 1024 * 1024);
  const text = JSON.stringify(s);
  const core = coreValidate(text, 'too-large');
  assert.deepEqual(pairsOf(core.errors), ['input_too_large@']);
  const file = path.join(tmp, 'too-large.json');
  const cli = spawnSync(process.execPath, [path.join(STUDIO_ROOT, 'sdk/src/cli.ts'), 'validate', file], { encoding: 'utf8' });
  assert.equal(cli.status, 1);
  assert.deepEqual(pairsOf(JSON.parse(cli.stdout).errors), ['input_too_large@']);
});

test('星盘：各变体与极值通过 core；断点逐帧采样与 SDK 求值一致，并可检验展开、运转、收束', { skip: skipSim }, async () => {
  const { effect } = await loadEffect('star-astrolabe');
  const jobs = [...variantNames(effect!).map((variant) => ({ variant })), ...extremes(effect!).map((params) => ({ params }))];
  for (const job of jobs) {
    const r = buildEffect(effect!, { seed: 3, ...job });
    assert.equal(r.ok, true, JSON.stringify(r.errors));
    const core = coreValidate(r.json!, `astro-${r.manifest.sceneId}-${JSON.stringify("params" in job ? job.params : {}).length}`);
    assert.equal(core.ok, true, `${JSON.stringify(job)}: ${JSON.stringify(core.errors)}`);
  }

  const r = buildEffect(effect!);
  const scene = r.scene!;
  const file = path.join(tmp, 'astro.json');
  writeFileSync(file, r.json!);
  const h1 = sim('hash', file);
  assert.equal(h1.status, 0, h1.stderr);
  assert.equal(sim('hash', file).stdout, h1.stdout);

  type DI = { id: string; translation: number[]; rotation: number[]; scale: number[] };
  const frame = (tick: number): Map<string, DI> => {
    const f = sim('frame', file, '--tick', String(tick));
    assert.equal(f.status, 0, f.stderr);
    const parsed = JSON.parse(f.stdout);
    assert.equal(parsed.particles.length, 0);
    return new Map((parsed.displays as DI[]).map((d) => [d.id, d]));
  };
  const near = (a: number[], b: number[], eps: number) => a.every((v, i) => Math.abs(v - b[i]) <= eps * Math.max(1, Math.abs(b[i])));

  // 断点：首帧、小数 tick、关键帧上、关键帧前一瞬、阶段边界、末帧
  const frames = new Map<number, Map<string, DI>>();
  for (const t of [0, 0.5, 4, 7.99, 90, 137.3, 250, 319.75, 320]) {
    const f = frame(t);
    frames.set(t, f);
    assert.equal(f.size, scene.displays!.length);
    for (const d of scene.displays!) {
      const want = displayPoseAt(d, t);
      const got = f.get(d.id)!;
      for (const k of ['translation', 'rotation', 'scale'] as const) {
        assert.ok(near(got[k], want[k], 1e-5), `tick ${t} ${d.id}.${k}: core ${got[k]} SDK ${want[k]}`);
      }
    }
  }

  const C = [0, 7, 0];
  const dist = (p: number[]) => Math.hypot(p[0] - C[0], p[1] - C[1], p[2] - C[2]);
  const segs = scene.displays!.filter((d) => d.id.startsWith('ring'));
  const radiusOf = (id: string) => [2.3, 3.2, 4.1, 5.0][Number(/^ring(\d)/.exec(id)![1])];
  // 展开前：所有环段缩为 0、位于中心
  for (const d of segs) {
    const g = frames.get(0)!.get(d.id)!;
    assert.ok(Math.max(...g.scale.map(Math.abs)) < 1e-6 && dist(g.translation) < 1e-6, `${d.id} 开场应收拢`);
  }
  // 展开完成（运转开始）：每段都在本环半径上、比例为 1
  for (const d of segs) {
    const g = frames.get(90)!.get(d.id)!;
    assert.ok(Math.abs(dist(g.translation) - radiusOf(d.id)) < 0.05, `${d.id} tick 90 半径 ${dist(g.translation)}`);
    assert.ok(near(g.scale, [1, 1, 1], 1e-4), `${d.id} tick 90 scale ${g.scale}`);
  }
  // 运转：在非关键帧 tick 上检查环段沿环移动、半径保持
  const a = frame(122);
  const b = frame(198);
  for (const d of segs) {
    const pa = a.get(d.id)!.translation;
    const pb = b.get(d.id)!.translation;
    assert.ok(Math.hypot(pa[0] - pb[0], pa[1] - pb[1], pa[2] - pb[2]) > 0.3, `${d.id} 运转段应移动`);
    assert.ok(Math.abs(dist(pb) - radiusOf(d.id)) < 0.08, `${d.id} 运转半径 ${dist(pb)}`);
  }
  // 极值参数（最快、最大倾角）在非关键帧 tick：环段长轴（局部 z）沿切向、厚度轴（局部 y）沿径向
  const fast = buildEffect(effect!, { params: { rings: 4, density: 1.2, speed: 2, tilt: 1.3 } });
  writeFileSync(file, fast.json!);
  for (const t of [101.5, 173, 230.5]) {
    const f = sim('frame', file, '--tick', String(t));
    assert.equal(f.status, 0, f.stderr);
    for (const d of JSON.parse(f.stdout).displays as (DI & { model: number[] })[]) {
      if (!d.id.startsWith('ring')) continue;
      const radial = d.translation.map((v, i) => v - C[i]);
      const unit = (v: number[]) => v.map((x) => x / Math.hypot(...v));
      const dot = (u: number[], v: number[]) => u.reduce((acc, x, i) => acc + x * v[i], 0);
      const ru = unit(radial);
      assert.ok(Math.abs(dot(unit(d.model.slice(8, 11)), ru)) < 0.1, `tick ${t} ${d.id} 长轴偏离切向`);
      assert.ok(Math.abs(dot(unit(d.model.slice(4, 7)), ru)) > 0.99, `tick ${t} ${d.id} 厚度轴偏离径向`);
    }
  }
  writeFileSync(file, r.json!);

  // 收束：所有部件缩为 0，只留缩小的内核
  const end = frames.get(320)!;
  for (const [id, g] of end) {
    if (id === 'core') assert.ok(g.scale[0] > 0.2 && g.scale[0] < 0.5, `core 末帧 ${g.scale}`);
    else assert.ok(Math.max(...g.scale.map(Math.abs)) < 1e-3, `${id} 末帧应收拢 ${g.scale}`);
  }
});
