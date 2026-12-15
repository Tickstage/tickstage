// 预览/交付预算分离、validate 导出预检与 limit_exceeded 分类。
// 工作区放在 agent/.export-budget-test（隐藏目录，不与其他测试的 test-work 共用）；KEEP_TEST_WS=1 保留排查。
import { test, describe } from 'node:test';
import assert from 'node:assert/strict';
import { cpSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, realpathSync, rmSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import { callTool, defaultWorkspace } from '../src/tools.ts';
import { toolchain } from '../src/backend.ts';
import { enrich } from '../src/diagnose.ts';
import { DELIVERY_DEFAULTS, deliveryBudget, preflight, previewBudget } from '../src/export-budget.ts';
import { EXPORT_TARGET, SourceMap } from '../src/project.ts';

const STUDIO = path.resolve(import.meta.dirname, '../..');
const PACKER = path.join(STUDIO, 'delivery/packer/src');
const WS_BASE = path.join(STUDIO, 'agent', '.export-budget-test');

const made: string[] = [];
process.on('exit', () => {
  if (process.env.KEEP_TEST_WS) return;
  for (const d of made) if (d.startsWith(WS_BASE + path.sep)) rmSync(d, { recursive: true, force: true });
});
function workspace(): string {
  mkdirSync(WS_BASE, { recursive: true });
  const d = realpathSync(mkdtempSync(path.join(WS_BASE, 'ws-')));
  made.push(d);
  return d;
}
const tool = (cwd: string, name: string, args: Record<string, unknown> = {}) => callTool(name, args, { ws: defaultWorkspace(cwd, [cwd]), cwd });

// ---------------- 场景构造 ----------------

function display(i: number, moving = true) {
  const t = [((i % 16) - 8) * 0.3, 1 + Math.floor(i / 16) * 0.3, 0];
  const keyframes = [{ tick: 0, translation: t, rotation: [0, 0, 0], scale: [1, 1, 1] }];
  if (moving) keyframes.push({ tick: 20, translation: [t[0], t[1] + 0.5, t[2]], rotation: [0, 0, 0], scale: [1, 1, 1] });
  return { id: `petal-${Math.floor(i / 3)}-${'abc'[i % 3]}`, color: [0.2, 0.5, 0.7], size: [0.2, 0.05, 0.3], keyframes };
}
const EMITTERS = [
  { id: 'spray', kind: 'ring', start: 4, end: 30, position: [0, 1.4, 0], color: [0.9, 0.95, 1], count: 4, radius: 1, speed: 0, lifetime: 18, size: 0.1, gravity: 0 },
  { id: 'motes', kind: 'burst', start: 0, end: 40, position: [0, 1, 0], color: [1, 0.8, 0.4], count: 1, radius: 0.5, speed: 0, lifetime: 24, size: 0.08, gravity: 0 },
];

function scene(n: number, o: { particles?: boolean; staticCount?: number; layers?: unknown[]; extra?: Record<string, unknown> } = {}) {
  const s: Record<string, any> = { version: 1, id: 't', seed: 1, durationTicks: 40, displays: Array.from({ length: n }, (_, i) => display(i, i >= (o.staticCount ?? 0))), emitters: o.particles ? EMITTERS : [] };
  if (o.layers) s['x-layers'] = o.layers;
  return Object.assign(s, o.extra ?? {});
}

/** 与 engine 合成同形的源映射：displays 来自 scene/parts.json，emitters 来自 scene/fx.json。 */
function mapFor(s: Record<string, any>): SourceMap {
  const m = new SourceMap();
  m.add('', 'scene/base.json', '', 'base');
  s.displays.forEach((_: unknown, i: number) => m.add(`/displays/${i}`, 'scene/parts.json', `/displays/${i}`, 'include'));
  s.emitters.forEach((_: unknown, i: number) => m.add(`/emitters/${i}`, 'scene/fx.json', `/emitters/${i}`, 'include'));
  return m;
}

const budget = deliveryBudget(EXPORT_TARGET);
const pf = (s: Record<string, any>, extra: Partial<Parameters<typeof preflight>[0]> = {}) => preflight({ variant: 'v', scene: s, budget, configured: true, map: mapFor(s), ...extra });
const check = (r: ReturnType<typeof preflight>, key: string) => r.checks.find((c) => c.key === key)!;

// ---------------- 与后端常量同步 ----------------

function rustConsts(file: string): Map<string, number> {
  const out = new Map<string, number>();
  for (const m of readFileSync(file, 'utf8').matchAll(/^\s*pub\s+const\s+([A-Z_]+)\s*:\s*\w+\s*=\s*([\d_.]+)\s*;/gm)) out.set(m[1], Number(m[2].replace(/_/g, '')));
  return out;
}

describe('交付预算缺省值与打包器常量同步', { skip: !existsSync(path.join(PACKER, 'source.rs')) && '未找到打包器源码' }, () => {
  test('每项缺省值逐个等于 source.rs / playback.rs 常量', () => {
    const files: Record<string, Map<string, number>> = { 'source.rs': rustConsts(path.join(PACKER, 'source.rs')), 'playback.rs': rustConsts(path.join(PACKER, 'playback.rs')) };
    for (const l of DELIVERY_DEFAULTS[EXPORT_TARGET].limits) {
      for (const c of l.consts) {
        const [f, name] = c.split(':');
        const v = files[f]?.get(name);
        assert.notEqual(v, undefined, `打包器缺少 ${c}（改名或删除？）`);
        assert.equal(l.max, v, `${l.key}: 缺省 ${l.max} ≠ ${c}=${v}`);
      }
    }
    assert.equal(files['source.rs'].get('MAX_ENTITIES'), files['playback.rs'].get('MAX_PLAYBACK_ENTITIES'), '源文件实体上限与播放文件实体上限漂移');
  });
  test('缺省表的 target 与源格式版本对应打包器当前版本', () => {
    const cap = readFileSync(path.join(PACKER, 'capability.rs'), 'utf8');
    assert.equal(/pub const TARGET: &str = "([^"]+)"/.exec(cap)?.[1], EXPORT_TARGET);
    const src = readFileSync(path.join(PACKER, 'source.rs'), 'utf8');
    assert.equal(Number(/pub const SOURCE_VERSION: i64 = (\d+)/.exec(src)?.[1]), DELIVERY_DEFAULTS[EXPORT_TARGET].sourceVersion);
  });
});

describe('预算来源', () => {
  test('无后端公开值时用版本化缺省值并注明来源与范围', () => {
    const b = deliveryBudget(EXPORT_TARGET, { target: EXPORT_TARGET, features: [] });
    assert.equal(b.status, 'known');
    const e = b.limits.find((l) => l.key === 'entities')!;
    assert.equal(e.max, 64);
    assert.equal(e.source.kind, 'versioned-default');
    assert.match(e.source.ref, /MAX_ENTITIES/);
    assert.match(e.appliesTo, /displays/);
    assert.ok(b.notes.some((n) => /x-layers/.test(n) && /无法从场景静态得知/.test(n)));
  });
  test('后端 capabilities 公开 limits 时优先使用（按常量名或 key）', () => {
    const b = deliveryBudget(EXPORT_TARGET, { target: EXPORT_TARGET, limits: { MAX_ENTITIES: 32, particleSpecs: 10 } });
    const e = b.limits.find((l) => l.key === 'entities')!;
    assert.deepEqual([e.max, e.source.kind], [32, 'backend']);
    assert.equal(b.limits.find((l) => l.key === 'particleSpecs')!.max, 10);
    assert.equal(b.limits.find((l) => l.key === 'models')!.source.kind, 'versioned-default');
    const r = preflight({ variant: 'v', scene: scene(40), budget: b, configured: true });
    assert.equal(r.verdict, 'blocked');
    assert.equal(check(r, 'entities').over, 8);
  });
  test('后端目标与请求目标不同、或目标未知时不套用缺省值', () => {
    assert.equal(deliveryBudget(EXPORT_TARGET, { target: 'other-target' }).status, 'unknown');
    const u = deliveryBudget('bedrock-1.21');
    assert.equal(u.status, 'unknown');
    const r = preflight({ variant: 'v', scene: scene(72), budget: u, configured: true });
    assert.equal(r.verdict, 'unknown');
    assert.equal(r.checks.length, 0);
  });
  test('预览预算来自 SDK LIMITS，与交付预算分开', () => {
    const p = previewBudget();
    assert.equal(p.status, 'known');
    assert.equal(p.limits.displays.max, 256);
    assert.equal(previewBudget(null).status, 'unknown');
  });
});

// ---------------- 纯函数预检 ----------------

describe('导出预检：实体边界 × 有无粒子', () => {
  for (const n of [64, 65, 72, 256, 257]) {
    for (const particles of [false, true]) {
      test(`${n} 个展示体，${particles ? '有' : '无'}粒子`, () => {
        const r = pf(scene(n, { particles }));
        const e = check(r, 'entities');
        assert.equal(e.used, n);
        assert.equal(e.max, 64);
        if (n <= 64) {
          assert.equal(e.status, 'within');
          assert.equal(r.verdict, 'no_known_blocker');
          assert.equal(r.suggestions.length, 0);
          assert.match(r.note, /以 export 结果为准/);
        } else {
          assert.equal(e.status, 'exceeded');
          assert.equal(e.over, n - 64);
          assert.equal(r.verdict, 'blocked');
          const s = r.suggestions.find((x: any) => x.check === 'entities') as any;
          assert.match(s.need, new RegExp(`至少减少 ${n - 64} 个`));
          assert.ok(s.options.some((o: any) => o.action === 'reduce_displays' && o.byFile[0].file === 'scene/parts.json' && o.byFile[0].count === n));
          assert.match(s.notRelevant, /粒子/);
          assert.ok(!r.suggestions.some((x: any) => /emitter|particle/i.test(x.check)), '实体超限不应给粒子方案');
        }
        assert.equal(check(r, 'particleSpecs').status, 'within');
        assert.equal(check(r, 'particleSpecs').used, particles ? 2 : 0);
        assert.equal(check(r, 'models').status, n > 128 ? 'exceeded' : 'within');
        assert.deepEqual(r.notChecked.map((x: any) => x.key), ['playbackOps', 'playbackOpsPerTick']);
        const g = (e.contributors as any[])[0];
        assert.equal(g.file, 'scene/parts.json');
        assert.equal(g.count, n);
      });
    }
  }
});

describe('导出预检：不同方案', () => {
  test('全程不动的展示体给出 static_to_blocks，并注明交付里会消失', () => {
    const r = pf(scene(70, { staticCount: 10 }));
    const s = r.suggestions.find((x: any) => x.check === 'entities') as any;
    const o = s.options.find((x: any) => x.action === 'static_to_blocks');
    assert.equal(o.ids.length, 10);
    assert.match(o.tradeoff, /scene\.blocks=unsupported/);
    assert.ok(!pf(scene(70)).suggestions.some((x: any) => x.options.some((y: any) => y.action === 'static_to_blocks')));
  });
  test('x-layers 未确认省略：实体总额未知，不报「无已知阻碍」', () => {
    const r = pf(scene(10, { layers: [{ kind: 'item-fx', id: 'glow' }] }));
    assert.equal(check(r, 'entities').status, 'unknown');
    assert.match(check(r, 'entities').detail!, /亮度段\/循环轮次各占 1 个/);
    assert.match(check(r, 'entities').detail!, /尚未在 targets\.vanillaFx\.accept 确认/);
    assert.equal(r.verdict, 'unknown');
  });
  test('x-layers 已按 omit 确认：打包器仍可能烘焙分层实体，照样 unknown', () => {
    const r = pf(scene(10, { layers: [{ kind: 'item-fx', id: 'glow' }] }), { accept: [{ feature: 'layer.item_fx', action: 'omit' }] });
    assert.equal(check(r, 'entities').status, 'unknown');
    assert.doesNotMatch(check(r, 'entities').detail!, /尚未在 targets\.vanillaFx\.accept 确认/);
    assert.equal(r.verdict, 'unknown');
  });
  test('x-layers 存在但展示体本身已超限：确定 blocked', () => {
    const r = pf(scene(65, { layers: [{ kind: 'item-fx' }] }));
    assert.equal(check(r, 'entities').status, 'exceeded');
    assert.equal(r.verdict, 'blocked');
  });
  test('项目未配置 export：列出预算但不下结论', () => {
    const r = pf(scene(72), { configured: false });
    assert.equal(r.verdict, 'not_configured');
    assert.equal(check(r, 'entities').status, 'exceeded');
  });
  test('发射器条数、时长、单实体关键帧、motion、局部偏移各自独立判定', () => {
    const many = Array.from({ length: 1025 }, (_, i) => ({ ...EMITTERS[0], id: `e${i}` }));
    const r1 = pf(scene(3, { extra: { emitters: many } }));
    assert.equal(check(r1, 'particleSpecs').status, 'exceeded');
    assert.equal(check(r1, 'entities').status, 'within');
    assert.match((r1.suggestions[0] as any).notRelevant, /不是同屏粒子数/);

    const r2 = pf(scene(3, { extra: { durationTicks: 12001 } }));
    assert.deepEqual(r2.checks.filter((c) => c.status === 'exceeded').map((c) => c.key), ['durationTicks']);

    const s3 = scene(3);
    s3.displays[1].keyframes = Array.from({ length: 1025 }, (_, t) => ({ tick: t, translation: [0, 1, 0], rotation: [0, 0, 0], scale: [1, 1, 1] }));
    s3.durationTicks = 1100;
    const r3 = pf(s3);
    const k = check(r3, 'keyframesPerEntity');
    assert.equal(k.status, 'exceeded');
    assert.deepEqual((k.contributors as any[]).map((c) => [c.scene, c.count, c.source.file]), [['/displays/1/keyframes', 1025, 'scene/parts.json']]);

    const s4 = scene(2, { particles: true });
    s4.emitters = [{ ...EMITTERS[0], motion: Array.from({ length: 1100 }, (_, t) => ({ tick: t * 0.4, offset: [0, 0, 0] })) }];
    s4.durationTicks = 1000;
    // tick 取整后去重：0,0.4→0, 0.8→1 … 实际 ≤ 440 个，不超限
    assert.equal(check(pf(s4), 'motionKeyframesPerEmitter').status, 'within');

    const s5 = scene(2);
    s5.displays[0].keyframes[1].translation = [70, 1, 0];
    const r5 = pf(s5);
    assert.equal(check(r5, 'localOffset').status, 'exceeded');
    assert.equal((check(r5, 'localOffset').contributors as any[])[0].scene, '/displays/0/keyframes/1/translation');
  });
});

// ---------------- limit_exceeded 分类 ----------------

describe('limit_exceeded 分类', () => {
  const s = scene(72, { particles: true, extra: { blocks: [{ position: [0, 0, 0], size: [4, 1, 4], color: [1, 1, 1] }] } });
  s.emitters[1].collide = true;
  s.camera = { keyframes: [{ tick: 0 }, { tick: 10 }] };
  const project = { root: '/nowhere', where: (file: string, pointer: string) => ({ code: '', message: '', file, pointer, line: 1, column: 1 }) };
  const ctx = (stage: string) => ({ project, projectArg: 'p', stage, map: mapFor(s), scene: s, variant: 'v' }) as any;
  const run = (stage: string, raw: Record<string, unknown>) => enrich({ code: 'limit_exceeded', ...raw }, ctx(stage));

  test('复现：导出 /entities 72>64 → 实体，不再归因粒子', () => {
    const d = run('export', { pointer: '/entities', message: '数组长度 72 超过上限 64' });
    assert.deepEqual([d.limit.kind, d.limit.used, d.limit.max, d.limit.over, d.limit.scenePointer], ['export.entities', 72, 64, 8, '/displays']);
    assert.doesNotMatch(d.suggestion!, /粒子预算|降低 count/);
    assert.match(d.suggestion!, /至少减少 8 个展示体/);
    const c = d.contributors as any[];
    assert.ok(c.every((x) => x.file !== 'scene/fx.json' && !x.id?.startsWith?.('spray')), '不能列发射器');
    assert.deepEqual([c[0].file, c[0].count], ['scene/parts.json', 72]);
    assert.ok(c[0].byIdPrefix === undefined || c[0].byIdPrefix.every((g: any) => g.prefix.startsWith('petal')));
    assert.equal(d.source, undefined, '数组级指针不能回落到 base 文件');
  });
  test('导出 /models、/particles、/layers、/timeline', () => {
    assert.equal(run('export', { pointer: '/models', message: '数组长度 129 超过上限 128' }).limit.kind, 'export.models');
    const p = run('export', { pointer: '/particles', message: '数组长度 1025 超过上限 1024' });
    assert.equal(p.limit.kind, 'export.particle_specs');
    assert.match(p.suggestion!, /不是同屏粒子数/);
    assert.equal((p.contributors as any[])[0].file, 'scene/fx.json');
    assert.equal(run('export', { pointer: '/layers', message: '导出后共 80 个实体实例，超过插件上限 64（每个亮度段/循环轮次各占一个）' }).limit.kind, 'export.entity_instances');
    const t = run('export', { pointer: '/timeline', message: '指令总数 200001 超过上限 200000' });
    assert.deepEqual([t.limit.kind, t.limit.used], ['export.playback_ops', 200001]);
  });
  test('导出单元素指针映回源文件（via from-scene）', () => {
    const k = run('export', { pointer: '/entities/5/keyframes', message: '数组长度 1025 超过上限 1024' });
    assert.equal(k.limit.kind, 'export.entity_keyframes');
    assert.deepEqual(k.scene, { pointer: '/displays/5/keyframes' });
    assert.deepEqual([k.source!.file, k.source!.pointer, k.source!.via], ['scene/parts.json', '/displays/5/keyframes', 'from-scene']);
    const mo = run('export', { pointer: '/particles/1/motion', message: '数组长度 1025 超过上限 1024' });
    assert.deepEqual([mo.limit.kind, mo.source!.file, mo.limit.id], ['export.emitter_motion_keyframes', 'scene/fx.json', 'motes']);
  });
  test('core（预览）：展示体、峰值、步数、碰撞、关键帧总数、单轨', () => {
    const dsp = run('validate', { path: 'displays', message: '257 items, limit is 256' });
    assert.deepEqual([dsp.limit.kind, dsp.limit.scope, dsp.limit.used, dsp.limit.max], ['displays', 'preview', 257, 256]);
    const peak = run('validate', { path: 'emitters', message: 'estimated peak live particles 250000 exceeds 200000; lower count or lifetime' });
    assert.equal(peak.limit.kind, 'particles.peak');
    assert.equal((peak.contributors as any[])[0].id, 'spray');
    assert.match(peak.suggestion!, /count 或 lifetime/);
    const steps = run('validate', { path: 'emitters', message: 'estimated particle steps 2.000e9 exceeds 1e9' });
    assert.equal(steps.limit.kind, 'particles.steps');
    const col = run('validate', { path: 'blocks', message: 'collision work 3.000e10 (colliding particle steps 1.0e9 × 3 overlapping/large blocks) exceeds 2e10; split large blocks' });
    assert.equal(col.limit.kind, 'collision');
    assert.deepEqual((col.contributors as any[]).map((x) => x.id), ['motes'], '只列 collide 的发射器');
    const tot = run('validate', { path: '', message: '70000 keyframes in total, limit is 65536' });
    assert.equal(tot.limit.kind, 'keyframes.total');
    assert.equal((tot.contributors as any[])[0].scene, '/camera/keyframes');
    const tr = run('validate', { path: 'displays[2].keyframes', message: '1025 items, limit is 1024' });
    assert.deepEqual([tr.limit.kind, tr.source!.file], ['keyframes.track', 'scene/parts.json']);
    assert.equal(run('validate', { path: 'emitters', message: '4097 items, limit is 4096' }).limit.kind, 'emitters');
  });
  test('SDK 中文 message 同样分类', () => {
    const d = run('sdk', { path: 'displays', message: '展示体数 257 超过 core 上限 256' });
    assert.deepEqual([d.limit.kind, d.limit.used, d.limit.max], ['displays', 257, 256]);
    assert.equal(run('sdk', { path: '', message: '全场景关键帧 70000 超过 core 上限 65536' }).limit.kind, 'keyframes.total');
    // sdk/src/validate.ts 碰撞 message 原文
    const col = run('sdk', { path: 'blocks', message: '碰撞工作量 3.000e+10（碰撞粒子步数 1.000e+9 × 查询密度 30）超过 2e+10' });
    assert.deepEqual([col.limit.kind, col.limit.used, col.limit.max], ['collision', 3e10, 2e10]);
  });
  test('分不出类别时不附 contributors、不猜', () => {
    const d = run('validate', { path: 'meta', message: 'something too big' });
    assert.equal(d.limit.kind, 'other');
    assert.equal(d.contributors, undefined);
    const e = run('export', { pointer: '/sounds', message: '数组长度 1025 超过上限 1024' });
    assert.equal(e.limit.kind, 'export.other');
    assert.equal(e.contributors, undefined);
    // 指针像 displays，但 message 不是数组长度写法：不归为展示体条数
    assert.equal(run('validate', { path: 'displays', message: 'displays budget weird' }).limit.kind, 'other');
  });
  test('预览数组级诊断不回落到 base 文件', () => {
    const d = run('validate', { path: 'displays', message: '257 items, limit is 256' });
    assert.equal(d.source, undefined);
    assert.equal((d.contributors as any[])[0].file, 'scene/parts.json');
  });
  test('导出实体数与展示体数对不上：只报用量/上限，差额来源不猜', () => {
    const ls = { ...s, 'x-layers': [{ kind: 'item-fx', id: 'glow' }] };
    const d = enrich({ code: 'limit_exceeded', pointer: '/entities', message: '数组长度 80 超过上限 64' }, { ...ctx('export'), scene: ls });
    assert.equal(d.limit.kind, 'export.entities');
    assert.equal(d.limit.scenePointer, undefined);
    assert.equal(d.contributors, undefined);
    assert.equal(d.options, undefined);
    assert.match(d.suggestion!, /其余 8 个来源未知/);
    assert.match(d.suggestion!, /x-layers/);
    // verify_package 等不带场景的调用
    const n = enrich({ code: 'limit_exceeded', pointer: '/entities', message: '数组长度 72 超过上限 64' }, { project, stage: 'export' } as any);
    assert.equal(n.contributors, undefined);
    assert.doesNotMatch(n.suggestion!, /displays|展示体/);
  });
  test('播放指令超限：粒子指令按 from-scene 规则估算，实体指令给下限', () => {
    const t = run('export', { pointer: '/timeline', message: '指令总数 200001 超过上限 200000' });
    // spray: ring count 4 → 4 点 × 26 次；motes: burst 1 × 40 次
    assert.deepEqual([t.limit.estimate.particleOps, t.limit.estimate.entityOpsAtLeast], [4 * 26 + 40, 72 * 2]);
    assert.deepEqual((t.contributors as any[]).map((c) => [c.id, c.ops]), [['spray', 104], ['motes', 40]]);
    assert.equal(t.limit.tick, undefined);
  });
});

// ---------------- 真实后端 ----------------

const tc = toolchain();
const canValidate = tc.studio.available;
const canExport = tc.studio.available && tc.studioFx.available;

interface ProjectOpts { durationTicks?: number; tweak?: (s: Record<string, any>) => void; variants?: Record<string, unknown>; files?: Record<string, unknown>; baseExtra?: Record<string, unknown>; accept?: unknown[] }

function writeProject(dir: string, n: number, particles: boolean, o: ProjectOpts = {}): void {
  const w = (f: string, v: unknown) => {
    mkdirSync(path.dirname(path.join(dir, f)), { recursive: true });
    writeFileSync(path.join(dir, f), JSON.stringify(v, null, 1));
  };
  const s = scene(n, { particles });
  o.tweak?.(s);
  for (const [f, v] of Object.entries(o.files ?? {})) w(f, v);
  w('scene/base.json', { seed: 1, durationTicks: o.durationTicks ?? 40, environment: { sky: [0.3, 0.4, 0.6], ground: [0.2, 0.2, 0.2], groundY: 0 }, ...o.baseExtra });
  w('scene/parts.json', { displays: s.displays });
  const include = ['scene/parts.json'];
  if (particles) {
    w('scene/fx.json', { emitters: s.emitters });
    include.push('scene/fx.json');
  }
  w('cameras/front.json', { eye: [0, 4, 10], target: [0, 1.5, 0], fov: 50 });
  w('tickstage.project.json', {
    format: 'tickstage.project', version: 1, packageVersion: '1.0.0', minecraft: '1.21.11', id: `budget-${n}`, title: `budget ${n}`,
    fx: { budget: { kind: 'scene', base: 'scene/base.json', include } },
    preview: { fxVariants: o.variants ?? { main: {} }, shots: { front: 'cameras/front.json' },
    outputs: { draft: { size: '320x180', fps: 20, msaa: 1 } },
    defaults: { variant: 'main', shot: 'front', output: 'draft' } },
    namespace: `budget_${n}`, targets: { vanillaFx: { enabled: true,
      accept: [...(particles ? [{ feature: 'particle.lifetime', action: 'approximate', reason: '测试用装饰粒子，寿命近似可接受' }, { feature: 'particle.rate', action: 'approximate', reason: '测试用装饰粒子，发射速率近似可接受' }] : []), ...(o.accept ?? [])],
    } },
  });
}

function packageEntities(projectDir: string, pkgRel: string): number {
  const dir = path.join(projectDir, pkgRel, 'package/effects');
  const f = readdirSync(dir).find((x) => x.endsWith('.fxp.json'))!;
  return JSON.parse(readFileSync(path.join(dir, f), 'utf8')).entities.length;
}

describe('真实后端：capabilities 与 validate 预检', { skip: !canValidate && '缺 studio 二进制' }, () => {
  test('capabilities 分别给出预览与交付预算、来源和适用范围', () => {
    const ws = workspace();
    const r = tool(ws, 'capabilities');
    assert.equal(r.data.limits.maxDisplays, 256);
    assert.match(r.data.limitsScope, /不是导出上限/);
    assert.equal(r.data.targets.preview.budget.limits.displays.max, 256);
    const b = r.data.targets[EXPORT_TARGET].budget;
    const e = b.limits.find((x: any) => x.key === 'entities');
    assert.equal(e.max, 64);
    assert.ok(['backend', 'versioned-default'].includes(e.source.kind));
  });
  for (const [n, particles] of [[64, false], [65, true], [72, true], [256, false], [257, true]] as const) {
    test(`validate ${n} 个展示体（${particles ? '有' : '无'}粒子）：预览结论不变，预检按目标报告`, () => {
      const ws = workspace();
      writeProject(path.join(ws, 'p'), n, particles);
      const r = tool(ws, 'validate', { project: 'p', insights: false });
      const pfr = r.data.exportPreflight[0];
      assert.equal(pfr.target, EXPORT_TARGET);
      if (n <= 256) {
        assert.equal(r.data.ok, true, JSON.stringify(r.data.diagnostics).slice(0, 400));
        assert.equal(r.data.status, 'valid');
        assert.equal(r.exitCode, 0);
        assert.equal(pfr.previewValid, true);
      } else {
        assert.equal(r.data.ok, false, '257 超过预览上限：预检不能掩盖预览不合法');
        assert.equal(pfr.previewValid, false);
        const d = r.data.diagnostics.find((x: any) => x.code === 'limit_exceeded');
        assert.equal(d.limit.kind, 'displays');
        assert.notEqual(d.source?.file, 'scene/base.json', '展示体都在 parts.json，不能指到 base');
        assert.equal(d.contributors[0].file, 'scene/parts.json');
      }
      if (n <= 64) {
        assert.equal(pfr.verdict, 'no_known_blocker');
        assert.ok(!r.data.diagnostics.some((x: any) => x.code === 'export_budget_exceeded'));
      } else {
        assert.equal(pfr.verdict, 'blocked');
        const w = r.data.diagnostics.find((x: any) => x.code === 'export_budget_exceeded');
        assert.equal(w.severity, 'warning');
        assert.deepEqual(w.exceeded.find((x: any) => x.key === 'entities'), { key: 'entities', used: n, max: 64, over: n - 64, source: w.exceeded[0].source });
        assert.ok(r.data.next.some((x: string) => /直接 export 会失败/.test(x)));
      }
    });
  }
});

describe('真实后端：预检与 export 在 64/65 边界一致', { skip: !canExport && '缺 studio 或 studio-fx' }, () => {
  for (const [n, particles] of [[64, true], [65, false], [72, true]] as const) {
    test(`${n} 个展示体（${particles ? '有' : '无'}粒子）`, () => {
      const ws = workspace();
      writeProject(path.join(ws, 'p'), n, particles);
      const v = tool(ws, 'validate', { project: 'p', insights: false });
      const verdict = v.data.exportPreflight[0].verdict;
      const x = tool(ws, 'export', { project: 'p' });
      if (n <= 64) {
        assert.equal(verdict, 'no_known_blocker');
        assert.equal(x.data.ok, true, JSON.stringify(x.data.diagnostics).slice(0, 600));
      } else {
        assert.equal(verdict, 'blocked');
        assert.equal(x.data.ok, false);
        const d = x.data.diagnostics.find((y: any) => y.code === 'limit_exceeded');
        assert.ok(d, JSON.stringify(x.data.diagnostics).slice(0, 600));
        assert.deepEqual([d.limit.kind, d.limit.used, d.limit.max], ['export.entities', n, 64]);
        assert.doesNotMatch(d.suggestion, /粒子预算/);
        assert.ok((d.contributors as any[]).every((c) => c.file === 'scene/parts.json'));
        // 预检用量/上限与后端报告一致
        const e = v.data.exportPreflight[0].checks.find((c: any) => c.key === 'entities');
        assert.deepEqual([e.used, e.max], [d.limit.used, d.limit.max]);
      }
    });
  }
});

describe('真实后端：其他交付预算、多变体与 x-layers', { skip: !canExport && '缺 studio 或 studio-fx' }, () => {
  const blockedOnly = (v: any, key: string) => {
    assert.equal(v.data.ok, true, JSON.stringify(v.data.diagnostics).slice(0, 400));
    const p = v.data.exportPreflight[0];
    assert.equal(p.verdict, 'blocked');
    assert.deepEqual(p.checks.filter((c: any) => c.status === 'exceeded').map((c: any) => c.key), [key]);
  };
  test('durationTicks 12001：预览合法，预检 blocked，export 确实失败', () => {
    const ws = workspace();
    writeProject(path.join(ws, 'p'), 3, false, { durationTicks: 12001 });
    blockedOnly(tool(ws, 'validate', { project: 'p', insights: false }), 'durationTicks');
    const x = tool(ws, 'export', { project: 'p' });
    assert.equal(x.data.ok, false);
    assert.ok(x.data.diagnostics.some((d: any) => /12001|durationTicks|12000/.test(d.message)), JSON.stringify(x.data.diagnostics).slice(0, 400));
  });
  test('平移分量 70：预览合法，预检 blocked（localOffset），export 确实失败', () => {
    const ws = workspace();
    writeProject(path.join(ws, 'p'), 3, false, { tweak: (s) => (s.displays[0].keyframes[1].translation = [70, 1, 0]) });
    const v = tool(ws, 'validate', { project: 'p', insights: false });
    blockedOnly(v, 'localOffset');
    const c = v.data.exportPreflight[0].checks.find((x: any) => x.key === 'localOffset');
    assert.deepEqual([c.contributors[0].scene, c.contributors[0].source.file], ['/displays/0/keyframes/1/translation', 'scene/parts.json']);
    const x = tool(ws, 'export', { project: 'p' });
    assert.equal(x.data.ok, false);
    assert.ok(x.data.diagnostics.some((d: any) => d.code === 'out_of_range'), JSON.stringify(x.data.diagnostics).slice(0, 400));
  });
  test('双变体（64 / 72）：只有超限的变体得到预检 warning', () => {
    const ws = workspace();
    const more = Array.from({ length: 8 }, (_, i) => ({ ...display(i), id: `extra-${i}` }));
    writeProject(path.join(ws, 'p'), 64, false, { files: { 'variants/more.json': { displays: more } }, variants: { main: {}, big: { include: ['variants/more.json'] } } });
    const v = tool(ws, 'validate', { project: 'p', variants: '*', insights: false });
    assert.equal(v.data.ok, true);
    const by = Object.fromEntries(v.data.exportPreflight.map((p: any) => [p.variant, p]));
    assert.equal(by.main.verdict, 'no_known_blocker');
    assert.equal(by.big.verdict, 'blocked');
    assert.deepEqual(by.big.checks[0].contributors.map((g: any) => [g.file, g.count]), [['scene/parts.json', 64], ['variants/more.json', 8]]);
    const warns = v.data.diagnostics.filter((d: any) => d.code === 'export_budget_exceeded');
    assert.deepEqual(warns.map((d: any) => d.target), ['big']);
    assert.equal(tool(ws, 'export', { project: 'p', variant: 'main' }).data.ok, true);
    assert.equal(tool(ws, 'export', { project: 'p', variant: 'big' }).data.ok, false);
  });
  test('x-layers 已 accept omit：omit 转交后端，预检按展示体计数，包内实体数 = 展示体数', (t) => {
    const ws = workspace();
    const dir = path.join(ws, 'p');
    writeProject(dir, 3, false, {
      baseExtra: { 'x-layers': [{ kind: 'item-fx', id: 'ripple', pack: '../assets/pack', timeline: '../assets/ripple.timeline.json' }] },
      accept: [{ feature: 'layer.item_fx', action: 'omit', reason: '测试：交付只要展示体部分' }],
    });
    const fx = path.join(STUDIO, 'examples/item-fx');
    cpSync(path.join(fx, 'crystal_ripple_pack'), path.join(dir, 'assets/pack'), { recursive: true });
    cpSync(path.join(fx, 'crystal_ripple.timeline.json'), path.join(dir, 'assets/ripple.timeline.json'));
    const v = tool(ws, 'validate', { project: 'p', insights: false });
    if (v.exitCode !== 0) {
      t.skip(`后端不接受该分层：${JSON.stringify(v.data.diagnostics?.[0]).slice(0, 200)}`);
      return;
    }
    const p = v.data.exportPreflight[0];
    assert.equal(p.verdict, 'no_known_blocker');
    assert.equal(p.checks.find((c: any) => c.key === 'entities').status, 'within');
    let x = tool(ws, 'export', { project: 'p' });
    if (x.data.status === 'blocked') {
      // 分层烘焙带来的近似能力：照模板逐条写理由确认，再导出
      const tpl = structuredClone(x.data.acceptTemplate.args);
      for (const a of tpl.ops[0].value) if (String(a.reason).startsWith('<')) a.reason = '测试：核对分层是否占用实体总额';
      assert.equal(tool(ws, 'patch_json', tpl).exitCode, 0);
      x = tool(ws, 'export', { project: 'p' });
    }
    assert.equal(x.data.ok, true, `export ${x.data.status}：${JSON.stringify(x.data.diagnostics?.map((d: any) => d.code))}`);
    const n = packageEntities(dir, x.data.package);
    t.diagnostic(`包内实体 ${n}，展示体 3`);
    assert.equal(n, 3, 'omit 的分层不得进包');
    assert.deepEqual(x.data.contents.layers.map((l: any) => [l.id, l.decision, l.entities.length]), [['ripple', 'omitted', 0]]);
  });
});
