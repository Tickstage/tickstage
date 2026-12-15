/**
 * 版本 ↔ 交付包绑定（report 的 exported/packageVerified）与 export / verify_package / report 的可机读交付摘要。
 * 真实后端（studio + ffmpeg + studio-fx）端到端：item-fx 分层 + lantern-orbit 展示体，在 test-work 下自建项目，不依赖外部 QA 文件。
 */
import assert from 'node:assert/strict';
import { cpSync, mkdirSync, readFileSync, readdirSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import { describe, test } from 'node:test';
import { STUDIO, canExport, canRender, dirHash, tmpWorkspace, tool } from './helpers.ts';

const ITEM_FX = path.join(STUDIO, 'examples/item-fx');
const ACCEPT_BASE = [
  { feature: 'particle.alpha_fade', action: 'omit', reason: '测试：粒子透明度渐变需要 Mod' },
  { feature: 'particle.color_end', action: 'approximate', reason: '测试：颜色渐变近似' },
  { feature: 'particle.lifetime', action: 'approximate', reason: '测试：粒子寿命由原版决定' },
  { feature: 'particle.motion', action: 'approximate', reason: '测试：粒子物理由原版决定' },
  { feature: 'scene.blocks', action: 'omit', reason: '测试：石台只用于预览' },
];
const ACCEPT_ITEM_FX = [
  { feature: 'item_fx.brightness_pair', action: 'approximate', reason: '测试：echo 的 block≠sky' },
  { feature: 'item_fx.spawn_lag', action: 'approximate', reason: '测试：重生实体首 tick 滞后' },
  { feature: 'item_fx.texture_animation', action: 'approximate', reason: '测试：动画贴图按客户端时钟' },
];
const OMIT = { feature: 'layer.item_fx', action: 'omit', reason: '测试：交付只要展示体部分' };
const KEEP = [...ACCEPT_BASE, ...ACCEPT_ITEM_FX];
const OMIT_INTENT = [OMIT, ...ACCEPT_BASE, ...ACCEPT_ITEM_FX];
const RIPPLE_ENTITIES = ['lantern', 'ripple_ripple', 'ripple_echo', 'ripple_ripple_2'];

const skip = !(canRender && canExport) && '缺 studio / ffmpeg / studio-fx';

function must(r: { exitCode: number; data: any }): any {
  assert.equal(r.exitCode, 0, JSON.stringify(r.data).slice(0, 1500));
  return r.data;
}

/** ws/lp：lantern-orbit + 一条 item-fx 分层（ripple）。 */
function lantern(ws: string, accept: unknown[]): { dir: string; T: (name: string, args?: Record<string, unknown>) => any } {
  must(tool(ws, 'create_project', { dir: 'lp', example: 'lantern-orbit' }));
  const dir = path.join(ws, 'lp');
  mkdirSync(path.join(dir, 'assets'), { recursive: true });
  cpSync(path.join(ITEM_FX, 'crystal_ripple_pack'), path.join(dir, 'assets/pack'), { recursive: true });
  cpSync(path.join(ITEM_FX, 'crystal_ripple.timeline.json'), path.join(dir, 'assets/ripple.timeline.json'));
  const T = (name: string, args: Record<string, unknown> = {}) => tool(ws, name, { project: 'lp', ...args });
  must(T('patch_json', { file: 'scene/base.json', ops: [{ op: 'set', pointer: '/x-layers', value: [{ kind: 'item-fx', id: 'ripple', pack: '../assets/pack', timeline: '../assets/ripple.timeline.json' }] }] }));
  setAccept(T, accept);
  return { dir, T };
}

const setAccept = (T: (n: string, a?: Record<string, unknown>) => any, accept: unknown[]) => must(T('patch_json', { file: 'tickstage.project.json', ops: [{ op: 'set', pointer: '/targets/vanillaFx/accept', value: accept }] }));
const render = (T: (n: string, a?: Record<string, unknown>) => any, args: Record<string, unknown> = {}) => must(T('render', args)).items[0].versionId as string;
const report = (T: (n: string, a?: Record<string, unknown>) => any, version: string) => must(T('report', { version }));
const problemCodes = (rep: any, pkg: string) => rep.packageBinding.candidates.find((c: any) => c.package === pkg)?.problems.map((q: any) => q.code) ?? [];
const packages = (dir: string) => readdirSync(path.join(dir, 'out/packages')).sort();
const tmpEntries = (dir: string) => readdirSync(path.join(dir, '.studio-agent/tmp'));

function assertBound(rep: any, pkg: string) {
  assert.equal(rep.packageBinding.status, 'verified', JSON.stringify(rep.packageBinding).slice(0, 2000));
  assert.equal(rep.package, pkg);
  assert.deepEqual(rep.levels, { validated: true, preview: true, exported: true, packageVerified: true, inGameVerified: false });
}

function assertNotBound(rep: any, status = 'rejected') {
  assert.equal(rep.packageBinding.status, status, JSON.stringify(rep.packageBinding).slice(0, 2000));
  assert.equal(rep.package, undefined);
  assert.equal(rep.levels.exported, false);
  assert.equal(rep.levels.packageVerified, false);
  assert.equal(rep.levels.inGameVerified, false);
}

/** 旧版 studio-agent 的交付说明形状：formatVersion 1、没有逐层记录，notExported 写分层「已省略」，包里却有分层实体。 */
function forgeLegacyDelivery(dir: string, from: string, name: string): string {
  const dst = path.join(dir, 'out/packages', name);
  cpSync(path.join(dir, from), dst, { recursive: true });
  const d = JSON.parse(readFileSync(path.join(dst, 'delivery.json'), 'utf8'));
  for (const k of ['layers', 'entities', 'models', 'degrade', 'layerSupport', 'exported']) delete d[k];
  d.formatVersion = 1;
  d.accepted = [OMIT, ...d.accepted];
  d.notExported = [...d.notExported, { what: 'x-layers item-fx（ripple）', reason: '本工具走的 from-scene 导出路径不带出分层，已按 export.accept 显式省略' }];
  writeFileSync(path.join(dst, 'delivery.json'), JSON.stringify(d, null, 2));
  return `out/packages/${name}`;
}

describe('report 只把逐项对上的包绑定到版本', { skip }, () => {
  test('父报告复现：旧格式坏包、omit 包、keep 包并存 → 只绑定与当前意图一致的包；换意图/原因随之变化；report 不建包', () => {
    const ws = tmpWorkspace('bind-');
    const { dir, T } = lantern(ws, OMIT_INTENT);
    // omit 优先：分层不进包；额外的 item_fx.* 近似确认未被应用，给 accept_unused 警告
    const o = must(T('export'));
    assert.deepEqual(o.contents.layers.map((l: any) => [l.id, l.requested, l.decision, l.entities.length]), [['ripple', 'omit', 'omitted', 0]]);
    assert.deepEqual(o.contents.entities.displays, ['lantern']);
    assert.deepEqual(o.contents.degrade.unused.sort(), ACCEPT_ITEM_FX.map((a) => `${a.feature}:${a.action}`).sort());
    assert.ok(o.contents.degrade.applied.includes('layer.item_fx:omit'));
    const unused = o.diagnostics.find((d: any) => d.code === 'accept_unused');
    assert.match(unused.suggestion, /想让分层进包就删掉 omit；确实要省略就删掉这些确认/);
    // keep：去掉 omit，分层进包
    setAccept(T, KEEP);
    const k = must(T('export'));
    assert.deepEqual(k.contents.layers.map((l: any) => [l.id, l.requested, l.decision]), [['ripple', 'export', 'approximated']]);
    assert.deepEqual([...k.contents.entities.displays, ...k.contents.entities.layerInstances], RIPPLE_ENTITIES);
    assert.equal(k.contents.models.count, 7);
    // 旧 agent 的说法：写 ripple 已省略、包里有 4 个实体；目录名排在最前
    const bad = forgeLegacyDelivery(dir, k.package, 'default@0000000000');
    const vb = T('verify_package', { package: bad });
    assert.equal(vb.exitCode, 1);
    assert.ok(vb.data.diagnostics.some((d: any) => d.code === 'delivery_claim_mismatch' && /ripple/.test(d.message)), JSON.stringify(vb.data.diagnostics));
    // 原样复制到另一个目录名：自洽检查不过（目录名 ≠ 它自己 delivery.json 复算的键）
    const copy = 'out/packages/default@1111111111';
    cpSync(path.join(dir, k.package), path.join(dir, copy), { recursive: true });

    const v = render(T);
    const before = { pk: packages(dir), hashes: Object.fromEntries(packages(dir).map((n) => [n, dirHash(path.join(dir, 'out/packages', n))])) };
    const r1 = report(T, v);
    assertBound(r1, k.package);
    assert.deepEqual(problemCodes(r1, bad), ['delivery_format_legacy']);
    assert.ok(problemCodes(r1, o.package).includes('intent_mismatch'));
    assert.ok(problemCodes(r1, copy).includes('delivery_key_mismatch'));
    assert.equal(r1.packageBinding.basis.dependencies.state, 'same');
    assert.deepEqual(r1.packageBinding.contents.layers.map((l: any) => [l.id, l.decision, l.entities]), [['ripple', 'approximated', RIPPLE_ENTITIES.slice(1)]]);
    assert.ok(JSON.stringify(r1).length < 64 * 1024, '返回保持精简');

    // 意图换回 omit：绑定已有的 omit 包，不新建
    setAccept(T, OMIT_INTENT);
    const r2 = report(T, v);
    assertBound(r2, o.package);
    assert.ok(problemCodes(r2, k.package).includes('intent_mismatch'));
    // 条目相同、顺序不同：export 键区分顺序（会得到另一个包），report 不拿旧包冒充
    setAccept(T, [...ACCEPT_BASE, ...ACCEPT_ITEM_FX, OMIT]);
    const r2b = report(T, v);
    assertNotBound(r2b);
    assert.ok(r2b.packageBinding.candidates.find((c: any) => c.package === o.package).problems.some((q: any) => q.code === 'intent_mismatch' && /顺序不同/.test(q.message)));
    // 原因也算意图：没有对应包 → 不标绿，给出逐包原因
    setAccept(T, [{ ...OMIT, reason: '测试：换了理由' }, ...ACCEPT_BASE, ...ACCEPT_ITEM_FX]);
    const r3 = report(T, v);
    assertNotBound(r3);
    assert.ok(problemCodes(r3, o.package).includes('intent_mismatch'));
    // 换 namespace（配置）同样不绑定
    setAccept(T, KEEP);
    must(T('patch_json', { file: 'tickstage.project.json', ops: [{ op: 'set', pointer: '/namespace', value: 'other_ns' }] }));
    const r4 = report(T, v);
    assertNotBound(r4);
    assert.ok(problemCodes(r4, k.package).includes('target_mismatch'));

    assert.deepEqual(packages(dir), before.pk, 'report 不导出、不建包');
    for (const [n, h] of Object.entries(before.hashes)) assert.equal(dirHash(path.join(dir, 'out/packages', n)), h, `${n} 不被改动`);
    assert.deepEqual(tmpEntries(dir), [], '复算用的临时草稿已清理');
    // versions 只转述 delivery.json 的自述，不当作已复核
    const listed = must(T('versions')).packages.find((x: any) => x.package === bad);
    assert.equal(listed.checked, false);
    assert.equal(listed.levels, undefined);
  });

  test('纯改镜头共用同一个包；别的内容版本不绑定当前包，旧内容版本也不绑定新包', () => {
    const ws = tmpWorkspace('bind-');
    const { T } = lantern(ws, KEEP);
    const v1 = render(T);
    const k1 = must(T('export')).package;
    assertBound(report(T, v1), k1);
    const v2 = render(T, { shots: 'orbit' });
    assert.notEqual(v2, v1);
    assertBound(report(T, v2), k1);
    must(T('patch_json', { file: 'cameras/front.json', ops: [{ op: 'set', pointer: '/eye', value: [3, 5, 9] }] }));
    const v3 = render(T);
    assert.ok(![v1, v2].includes(v3));
    assertBound(report(T, v3), k1);
    // 改内容：新版本在导出前没有包；导出后各绑各的
    must(T('patch_json', { file: 'scene/pulse.json', ops: [{ op: 'set', pointer: '/emitters/0/count', value: 40 }] }));
    const v4 = render(T);
    const r4 = report(T, v4);
    assertNotBound(r4);
    assert.ok(problemCodes(r4, k1).includes('content_mismatch'));
    const k4 = must(T('export')).package;
    assert.notEqual(k4, k1);
    assertBound(report(T, v4), k4);
    const r1 = report(T, v1);
    assertBound(r1, k1);
    assert.ok(problemCodes(r1, k4).includes('content_mismatch'));
    // 别的变体不是候选
    const vd = render(T, { variants: 'dusk' });
    assertNotBound(report(T, vd), 'not_exported');
  });

  test('依赖变更后：旧版本只绑定渲染时依赖对应的包；新版本不绑定旧包；省略层依赖已改时不标绿', () => {
    const ws = tmpWorkspace('bind-');
    const { dir, T } = lantern(ws, KEEP);
    const v1 = render(T);
    const k1 = must(T('export')).package;
    const tl = path.join(dir, 'assets/ripple.timeline.json');
    const j = JSON.parse(readFileSync(tl, 'utf8'));
    j.entities[0].lifetime = (j.entities[0].lifetime ?? 6) + 1;
    writeFileSync(tl, JSON.stringify(j, null, 2));
    // 依赖已改、还没重新导出：旧版本仍对应 k1（导出层资源 = 渲染时依赖），并注明不是当前文件
    const a = report(T, v1);
    assertBound(a, k1);
    assert.equal(a.packageBinding.basis.dependencies.state, 'changed');
    assert.ok(a.packageBinding.basis.notes.some((n: string) => /依赖已改/.test(n)));
    const v2 = render(T);
    assert.notEqual(v2, v1);
    const b = report(T, v2);
    assertNotBound(b);
    assert.ok(problemCodes(b, k1).includes('dependency_mismatch'));
    const k2 = must(T('export')).package;
    assert.notEqual(k2, k1);
    assertBound(report(T, v2), k2);
    const c = report(T, v1);
    assertBound(c, k1);
    assert.ok(problemCodes(c, k2).includes('dependency_mismatch'));
    // omit 意图：新依赖下导出的 omit 包只对应 v2；v1 的依赖已改，省略层只有后端 inputSha256，无法复算 → 不标绿
    setAccept(T, OMIT_INTENT);
    const o2 = must(T('export')).package;
    assertBound(report(T, v2), o2);
    const d = report(T, v1);
    assertNotBound(d);
    assert.ok(problemCodes(d, o2).includes('dependencies_unverifiable'));
  });

  test('篡改包：report 不标绿；export 命中前复核 delivery.json 与包内容，发现不符就隔离重建', () => {
    const ws = tmpWorkspace('bind-');
    const { dir, T } = lantern(ws, KEEP);
    const v = render(T);
    const k = must(T('export')).package;
    const file = path.join(dir, k, 'delivery.json');
    const original = readFileSync(file, 'utf8');
    const d = JSON.parse(original);
    d.entities.layers.ripple = d.entities.layers.ripple.slice(0, 1);
    d.entities.total = 2;
    writeFileSync(file, JSON.stringify(d, null, 2));
    const r = report(T, v);
    assertNotBound(r);
    assert.ok(problemCodes(r, k).includes('delivery_claim_mismatch'), JSON.stringify(r.packageBinding.candidates));
    // export：同一个键，但 delivery.json 与包内容不符 → 不命中，旧目录移到 .damaged- 保留，重建
    const e = must(T('export'));
    assert.equal(e.cache, 'miss');
    assert.equal(e.package, k);
    assert.ok(e.diagnostics.some((x: any) => x.code === 'cache_damaged'));
    assert.ok(packages(dir).some((n) => n.includes('.damaged-')));
    assertBound(report(T, v), k);
    // 包内文件被改：哈希不符
    const zip = path.join(dir, k, 'package/resourcepack.zip');
    writeFileSync(zip, Buffer.concat([readFileSync(zip), Buffer.from('x')]));
    const z = report(T, v);
    assertNotBound(z);
    assert.ok(problemCodes(z, k).includes('hash_mismatch'));
  });

  test('verify_package 返回包内实际实体、模型、逐层结论与降级，并有文件指针', () => {
    const ws = tmpWorkspace('bind-');
    const { T } = lantern(ws, KEEP);
    const k = must(T('export'));
    assert.deepEqual(k.delivery.layerSupport.mode, 'reported');
    const v = must(T('verify_package', { package: k.package }));
    assert.equal(v.contents.source.startsWith('包内实际内容'), true);
    assert.deepEqual([...v.contents.entities.displays, ...v.contents.entities.layerInstances], RIPPLE_ENTITIES);
    assert.deepEqual(v.contents.layers.map((l: any) => [l.id, l.decision, l.approximations.sort()]), [['ripple', 'approximated', ACCEPT_ITEM_FX.map((a) => a.feature).sort()]]);
    assert.equal(v.contents.models.count, 7);
    assert.ok(v.contents.degrade.applied.includes('item_fx.spawn_lag:approximate'));
    assert.equal(v.contents.files.delivery, `${k.package}/delivery.json`);
    assert.equal(v.checks.inGameVerified, false);
    // 命中时同样给出摘要
    const hit = must(T('export'));
    assert.equal(hit.cache, 'hit');
    assert.deepEqual(hit.contents, k.contents);
  });
});
