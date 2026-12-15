// 目标预览发布：用替身工具覆盖绑定/回核/幂等/验收逻辑；真实 studio-fx-preview 二进制在样例存在时另测。
import { after, afterEach, test } from 'node:test';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import fs from 'node:fs/promises';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { publish } from '../lib/publish.mjs';
import { attachEvidence } from '../lib/acceptance.mjs';
import { attachPrecheck, galleryView, refresh, verifyRelease } from '../lib/verify.mjs';
import { decodePng } from '../lib/png.mjs';
import { DEFAULT_PREVIEW_TOOL } from '../lib/target.mjs';
import { cleanupRoots, makeBundle, makePlugin, resolveTestBase, snapshot, tempRoot, writeEvidence, sha256, json } from './fixtures.mjs';

after(cleanupRoots);
afterEach(() => { delete process.env.STUB_MODE; });

const HERE = path.dirname(fileURLToPath(import.meta.url));
const CLI = path.join(HERE, '../release.mjs');
const STUDIO = path.resolve(HERE, '../../..');
const codes = (r) => r.errors.map((e) => e.code);
const readJson = async (p) => JSON.parse(await fs.readFile(p, 'utf8'));

async function stubTool(root) {
  const p = path.join(root, 'stub-studio-fx-preview');
  await fs.writeFile(p, `#!/bin/sh\nexec "${process.execPath}" "${path.join(HERE, 'stub-preview.mjs')}" "$@"\n`, { mode: 0o755 });
  return p;
}

async function setup(opts = {}) {
  const root = await tempRoot('target');
  const fx = await makeBundle(root, opts);
  const plugin = await makePlugin(path.join(root, 'plugin'));
  const out = path.join(root, 'releases');
  const tool = await stubTool(root);
  return { root, fx, plugin, out, tool, args: { targetPreview: true, bundle: fx.bundle, plugin, out, studioFxPreview: tool, skipDeepVerify: true } };
}

async function attach(dir, evPath, opts = {}) {
  const integrity = await attachPrecheck(dir);
  const r = await attachEvidence(dir, evPath, { integrity, now: new Date('2026-12-16T00:00:00Z'), ...opts });
  return { ...r, codes: r.iss.errors.map((e) => e.code) };
}
const evidence = (pkg, tested, dims) => ({
  schema: 'mcmodels.release-evidence/1', executor: '测试执行者', method: '自动化测试夹具', client: 'Minecraft Java 1.21.11 测试客户端',
  target: { environment: 'Paper 1.21.11', version: '1.21.11' }, verifiedAt: '2026-01-01T00:00:00Z',
  tested: { packageSha256: pkg, ...tested },
  records: [{ id: 'shot', kind: 'screenshot', file: 'shot.png' }],
  dimensions: dims,
});
const SHOT = { 'shot.png': Buffer.from('real-screenshot') };

test('目标预览：从交付包渲染、单行胶片条、封面、如实的 scene.json、作品库可跳转', async () => {
  const { args, fx, out, root } = await setup();
  const r = await publish(args);
  assert.equal(r.ok, true, JSON.stringify(r.errors));
  assert.equal(r.release.presentation, 'target-preview');
  const dir = r.release.dir;
  const report = await readJson(path.join(dir, 'report.json'));
  const scene = await readJson(path.join(dir, 'scene.json'));
  assert.equal(report.presentation.mode, 'target-preview');
  assert.equal(report.render.legacySketchUsed, false);
  assert.equal(scene.schema, 'mcmodels.target-preview-scene/1');
  assert.equal(scene.legacySketch.sha256, sha256(fx.scene));
  assert.equal(scene.legacySketch.usedForPreview, false);
  assert.notEqual(report.sceneSha256, sha256(fx.scene), 'scene.json 不是旧草图');
  assert.equal(report.sceneSha256, sha256(await fs.readFile(path.join(dir, 'scene.json'))));
  assert.equal(scene.bundle.resourcePack.sha256, sha256(fx.rp));
  assert.equal(scene.bundle.playback.sha256, sha256(fx.playback));
  assert.equal(scene.outputs.preview.sha256, sha256(await fs.readFile(path.join(dir, 'preview.mp4'))));
  // 胶片条：单行，宽 = 帧数 × 缩略宽；封面取三角形最多的帧（替身第 3 帧）。
  const strip = decodePng(await fs.readFile(path.join(dir, 'filmstrip.png')));
  const ticks = report.stats.filmstrip.ticks;
  assert.equal(ticks.length, 6);
  assert.equal(strip.width, ticks.length * Math.floor(128 / Math.max(1, Math.floor(72 / 180))));
  assert.equal(strip.height, report.stats.filmstrip.thumbHeight);
  assert.equal(report.stats.cover.tick, ticks[2]);
  assert.ok(report.warnings.some((w) => w.code === 'preview_sound_silent'), '声音降级写进报告');
  assert.ok(report.warnings.some((w) => w.code === 'preview_video_tail'));
  const g = await galleryView(dir);
  assert.deepEqual(g.keyframeTicks, ticks, '作品库能按格跳转');
  assert.equal(g.hasPreview, true);
  assert.ok(g.files.includes('cover.png') && g.files.includes('filmstrip.png') && g.files.includes('scene.json'));
  assert.ok(!g.files.some((f) => f.startsWith('source/')));
  assert.equal(g.sceneSha256, g.sceneShaActual);
  assert.equal(g.verified, false);
  const v = await verifyRelease(dir);
  assert.equal(v.ok, true, JSON.stringify(v.errors));
  assert.equal(v.acceptance.overall, 'untested');
  const names = await fs.readdir(path.join(out, 'fx_a'));
  assert.deepEqual(names, ['1.0.0'], '渲染工作目录已清理，没有残留');
  // 安装包与旧入口逐字节相同：呈现方式不影响安装包。
  const legacy = await publish({ report: fx.work, bundle: fx.bundle, plugin: args.plugin, out: path.join(root, 'legacy'), skipDeepVerify: true });
  assert.equal(legacy.release.packageSha256, r.release.packageSha256);
  const lr = await readJson(path.join(legacy.release.dir, 'report.json'));
  assert.equal(lr.presentation.mode, 'legacy-scene-render');
  assert.ok(lr.warnings.some((w) => w.code === 'legacy_sketch_preview'));
});

test('幂等按输入判断：视频字节不同也不重渲染；参数变了必须换版本号', async () => {
  const { args, out } = await setup();
  process.env.STUB_MODE = 'random_video';
  const a = await publish(args);
  assert.equal(a.ok, true, JSON.stringify(a.errors));
  const before = await snapshot(a.release.dir);
  const b = await publish(args);
  assert.equal(b.ok, true);
  assert.equal(b.unchanged, true);
  assert.deepEqual(await snapshot(a.release.dir), before);
  const c = await publish({ ...args, previewFps: '20' });
  assert.deepEqual(codes(c), ['version_exists']);
  assert.match(c.errors[0].message, /目标预览的输入不同/);
  const d = await publish({ ...args, previewFps: '20', version: '1.0.1' });
  assert.equal(d.ok, true, JSON.stringify(d.errors));
  assert.equal((await readJson(path.join(d.release.dir, 'acceptance.json'))).overall, 'untested', '新预览从未测开始');
  assert.deepEqual(await snapshot(a.release.dir), before, '旧版本不变');
  assert.deepEqual((await fs.readdir(path.join(out, 'fx_a'))).sort(), ['1.0.0', '1.0.1']);
});

test('旧草图版本已存在时，目标预览不能顶替同一版本号', async () => {
  const { args, fx, out } = await setup();
  const legacy = await publish({ report: fx.work, bundle: fx.bundle, plugin: args.plugin, out, skipDeepVerify: true });
  assert.equal(legacy.ok, true);
  const t = await publish(args);
  assert.deepEqual(codes(t), ['version_exists']);
  assert.match(t.errors[0].message, /呈现方式不同/);
});

for (const [mode, code] of [
  ['wrong_playback', 'target_preview_playback_mismatch'],
  ['wrong_effect', 'target_preview_effect_mismatch'],
  ['unfaithful', 'target_preview_unfaithful'],
  ['mutate_snapshot', 'target_preview_snapshot_changed'],
  ['leak', 'private_data'],
]) {
  test(`工具输出不可信时拒绝发布：${mode} → ${code}`, async () => {
    const { args, out } = await setup();
    process.env.STUB_MODE = mode;
    const r = await publish(args);
    assert.equal(r.ok, false);
    assert.ok(codes(r).includes(code), JSON.stringify(r.errors));
    assert.deepEqual(await fs.readdir(path.join(out, 'fx_a')).catch(() => []), [], '没有写入任何版本目录或残留工作目录');
  });
}

test('预览工具在渲染期间被重新构建：记录的哈希不可信，拒绝发布', async () => {
  const { args, out } = await setup();
  process.env.STUB_MODE = 'mutate_tool';
  process.env.STUB_TOOL_PATH = args.studioFxPreview;
  const r = await publish(args);
  delete process.env.STUB_TOOL_PATH;
  assert.ok(codes(r).includes('target_preview_tool_changed'), JSON.stringify(r.errors));
  assert.deepEqual(await fs.readdir(path.join(out, 'fx_a')).catch(() => []), []);
});

const NOW = new Date('2026-12-16T00:00:00Z');
const OLD_VIEWER = path.join(HERE, 'stub-old-viewer.mjs');
const DIMS = ['install', 'playback', 'visual', 'performance', 'sound'];

// 合成一个五维全通过的已验收版本（只用于验证失效逻辑，不代表任何人签字）。
async function acceptedRelease() {
  const { args, root } = await setup();
  const r = await publish(args);
  assert.equal(r.ok, true, JSON.stringify(r.errors));
  const dir = r.release.dir;
  const acc = await readJson(path.join(dir, 'acceptance.json'));
  const all = Object.fromEntries(DIMS.map((d) => [d, { status: 'passed', records: ['shot'] }]));
  const doc = { ...evidence(r.release.packageSha256, { sceneSha256: acc.release.sceneSha256, previewSha256: acc.release.previewSha256 }, all), overall: 'passed' };
  const a = await attach(dir, await writeEvidence(path.join(root, 'ev'), 'all.json', doc, SHOT));
  assert.deepEqual(a.codes, []);
  assert.equal(a.state.overall, 'passed');
  return { dir, root, r };
}
const tamper = async (p) => fs.writeFile(p, Buffer.concat([await fs.readFile(p), Buffer.from('re-encoded')]));

// 改动后 refresh：只降级，写入 passed:false；安装、播放结论保留；之后再 verify 不再报绿标相关错误。
async function assertRefreshed(dir, code) {
  const f = await refresh(dir, { now: NOW });
  assert.equal(f.ok, false, '目录仍不完整');
  assert.deepEqual(codes(f), [code]);
  assert.ok(f.warnings.some((w) => w.code === 'visual_invalidated'));
  assert.equal((await readJson(path.join(dir, 'verification.json'))).passed, false);
  assert.equal((await galleryView(dir)).verified, false, 'refresh 后作品库不显示通过');
  const v2 = await verifyRelease(dir, { now: NOW });
  assert.ok(codes(v2).includes(code));
  assert.ok(!codes(v2).includes('visual_invalidated') && !codes(v2).includes('gallery_false_green'), JSON.stringify(v2.errors));
  assert.equal(v2.acceptance.dimensions.visual.status, 'stale');
  assert.equal(v2.acceptance.dimensions.install.status, 'passed', '安装包没变，安装结论保留');
  assert.equal(v2.acceptance.dimensions.playback.status, 'passed');
}

test('已验收版本的视频被替换：未改时通过并显示绿标，改后视觉作废、作品库在 refresh 前就撤销绿标，refresh 后仍正确', async () => {
  const { dir } = await acceptedRelease();
  const v0 = await verifyRelease(dir, { now: NOW });
  assert.equal(v0.ok, true, JSON.stringify(v0.errors));
  assert.equal(v0.acceptance.overall, 'passed');
  assert.equal(v0.gallery.found, true);
  assert.equal(v0.gallery.verified, true, '有证据、未改动的作品在作品库显示通过');
  await tamper(path.join(dir, 'preview.mp4'));
  const v = await verifyRelease(dir, { now: NOW });
  assert.ok(codes(v).includes('preview_modified'), JSON.stringify(v.errors));
  assert.ok(codes(v).includes('visual_invalidated'), JSON.stringify(v.errors));
  assert.equal(v.gallery.found, true);
  assert.equal(v.gallery.verified, false, '作品库核对 preview.mp4 哈希，refresh 前就不再显示通过');
  assert.ok(!codes(v).includes('gallery_false_green'));
  assert.equal(v.acceptance.dimensions.visual.status, 'stale');
  assert.notEqual(v.acceptance.overall, 'passed');
  assert.equal(v.acceptance.dimensions.install.status, 'passed');
  await assertRefreshed(dir, 'preview_modified');
});

for (const [file, code] of [['cover.png', 'cover_modified'], ['filmstrip.png', 'filmstrip_modified']]) {
  test(`已验收版本只改 ${file}：release 明确作废视觉、保留安装；verify 的绿标拦截与作品库显示一致`, async () => {
    const { dir } = await acceptedRelease();
    await tamper(path.join(dir, file));
    const v = await verifyRelease(dir, { now: NOW });
    assert.ok(codes(v).includes(code), JSON.stringify(v.errors));
    assert.ok(codes(v).includes('visual_invalidated'), JSON.stringify(v.errors));
    assert.equal(v.ok, false);
    assert.equal(v.acceptance.dimensions.visual.status, 'stale');
    assert.notEqual(v.acceptance.overall, 'passed');
    assert.equal(v.acceptance.dimensions.install.status, 'passed');
    assert.equal(v.acceptance.dimensions.playback.status, 'passed');
    // 不假设真实作品库此时显示什么；只要求 verify 对它的显示如实拦截。
    assert.equal(v.gallery.found, true);
    assert.equal(codes(v).includes('gallery_false_green'), v.gallery.verified === true, JSON.stringify(v.gallery.verification));
    // 受控旧版查看方不看封面/胶片条，仍显示通过：verify 必须拦住，与真实作品库的状态无关。
    const s = await verifyRelease(dir, { now: NOW, scanModule: OLD_VIEWER });
    assert.equal(s.gallery.verified, true);
    assert.ok(codes(s).includes('gallery_false_green') && codes(s).includes(code), JSON.stringify(s.errors));
    await assertRefreshed(dir, code);
  });
}

test('gallery_false_green：受控旧版查看方仍显示通过时 verify 必须拦住；未改动时不误报', async () => {
  const { dir, root, r } = await acceptedRelease();
  const s0 = await verifyRelease(dir, { now: NOW, scanModule: OLD_VIEWER });
  assert.equal(s0.ok, true, JSON.stringify(s0.errors));
  assert.equal(s0.gallery.verified, true, '对照：替身对真正通过的版本显示通过且不报错');
  await tamper(path.join(dir, 'preview.mp4'));
  const s1 = await verifyRelease(dir, { now: NOW, scanModule: OLD_VIEWER });
  assert.equal(s1.gallery.verified, true, '替身不看视频，仍显示通过');
  assert.ok(codes(s1).includes('gallery_false_green'), JSON.stringify(s1.errors));
  assert.ok(codes(s1).includes('preview_modified') && codes(s1).includes('visual_invalidated'));
  await refresh(dir, { now: NOW });
  const s2 = await verifyRelease(dir, { now: NOW, scanModule: OLD_VIEWER });
  assert.equal(s2.gallery.verified, false, 'refresh 写入 passed:false 后，连旧版查看方也撤销绿标');
  assert.ok(!codes(s2).includes('gallery_false_green'));
  // 手改 verification.json 为通过：旧版查看方会变绿，verify 同时报篡改和假绿标。
  const { args } = await setup();
  const p = await publish(args);
  const pa = await attach(p.release.dir, await writeEvidence(path.join(root, 'ev2'), 'install.json', evidence(p.release.packageSha256, {}, { install: { status: 'passed', records: ['shot'] } }), SHOT));
  assert.deepEqual(pa.codes, []);
  const vf = path.join(p.release.dir, 'verification.json');
  await fs.writeFile(vf, json({ ...(await readJson(vf)), passed: true }));
  const s3 = await verifyRelease(p.release.dir, { now: NOW, scanModule: OLD_VIEWER });
  assert.ok(codes(s3).includes('verification_tampered') && codes(s3).includes('gallery_false_green'), JSON.stringify(s3.errors));
});

test('测试根守卫：拒绝 studio/out 下的可见位置、相对路径和非点目录名', async () => {
  const OUT = path.join(STUDIO, 'out');
  // 在创建任何东西之前拒绝（只做路径判断与 realpath/stat），不会在 studio/out 下留下任何东西。
  for (const bad of [OUT, `${OUT}${path.sep}`, path.join(OUT, 'release-test-guard-never-created'), path.join(OUT, 'a', 'b')]) {
    await assert.rejects(resolveTestBase(bad), /默认作品库根/, bad);
  }
  await assert.rejects(resolveTestBase('relative/.root'), /绝对路径/);
  const root = await tempRoot('guard');
  await assert.rejects(resolveTestBase(root), /必须以 \. 开头/, '可见目录名的保留根会被扫描到');
  const ok = path.join(root, '.keep');
  await fs.mkdir(ok);
  assert.equal(await resolveTestBase(ok), await fs.realpath(ok));
  if ((await fs.stat(OUT).catch(() => null))?.isDirectory()) {
    const link = path.join(root, '.link-to-out');
    await fs.symlink(OUT, link);
    await assert.rejects(resolveTestBase(link), /默认作品库根/, '点名的符号链接指向 studio/out 也要拒绝');
    await fs.unlink(link); // 只移除本测试刚建的符号链接，不让保留根里留下指向作品库的入口
  }
  if (process.env.STUDIO_RELEASE_TEST_ROOT) assert.ok(path.basename(path.dirname(root)).startsWith('.'), '保留的临时根位于点目录下');
});

test('输入与参数校验：缺工具、错效果、非法参数、外部预览目录、旧参数混用', async () => {
  const { args, root, fx } = await setup();
  assert.ok(codes(await publish({ ...args, studioFxPreview: path.join(root, 'nope') })).includes('target_preview_tool_missing'));
  assert.ok(codes(await publish({ ...args, effect: 'fx_b' })).includes('target_effect_missing'));
  assert.ok(codes(await publish({ ...args, previewSize: '127x72' })).includes('target_preview_params'));
  assert.ok(codes(await publish({ ...args, previewTicks: '1,x' })).includes('target_preview_params'));
  assert.ok(codes(await publish({ ...args, report: fx.work })).includes('usage_conflict'));
  assert.ok(codes(await publish({ report: fx.work, bundle: fx.bundle, plugin: args.plugin, out: args.out, previewFps: '20', skipDeepVerify: true })).includes('usage_conflict'));
  // 外部渲染好的目标预览目录（带 .studio-fx-preview 标记）不能当作品发布。
  const ext = path.join(root, 'ext');
  spawnSync(args.studioFxPreview, [fx.bundle, '--out', ext, '--effect', 'fx_a']);
  const u = await publish({ report: path.join(ext, 'fx_a'), bundle: fx.bundle, plugin: args.plugin, out: args.out, skipDeepVerify: true });
  assert.deepEqual(codes(u), ['target_preview_untrusted']);
});

test('五维证据：旧草图、缺预览哈希、换过的预览都不能让视觉通过；安装/播放照常', async () => {
  const { args, fx, root } = await setup();
  const r = await publish(args);
  const dir = r.release.dir;
  const acc = await readJson(path.join(dir, 'acceptance.json'));
  const pkg = r.release.packageSha256;
  const ev = path.join(root, 'ev');
  const visual = { visual: { status: 'passed', records: ['shot'] } };
  const sketch = await attach(dir, await writeEvidence(ev, 'sketch.json', evidence(pkg, { sceneSha256: sha256(fx.scene) }, visual), SHOT));
  assert.ok(sketch.codes.includes('evidence_legacy_sketch'), JSON.stringify(sketch.codes));
  const noPrev = await attach(dir, await writeEvidence(ev, 'noprev.json', evidence(pkg, { sceneSha256: acc.release.sceneSha256 }, visual), SHOT));
  assert.deepEqual(noPrev.codes, ['evidence_preview_unbound']);
  const otherPrev = await attach(dir, await writeEvidence(ev, 'otherprev.json', evidence(pkg, { sceneSha256: acc.release.sceneSha256, previewSha256: sha256(Buffer.from('another render')) }, visual), SHOT));
  assert.deepEqual(otherPrev.codes, ['evidence_preview_mismatch']);
  const ok = await attach(dir, await writeEvidence(ev, 'install.json', evidence(pkg, {}, { install: { status: 'passed', records: ['shot'] }, visual: { status: 'failed', note: '粒子贴图不同' } }), SHOT));
  assert.deepEqual(ok.codes, []);
  assert.equal(ok.state.overall, 'failed');
  assert.equal(ok.verification.passed, false);
  assert.ok(ok.verification.scope.some((s) => s.startsWith('呈现方式：目标预览')));
  const g = await galleryView(dir);
  assert.equal(g.verified, false);
  // 正确绑定的视觉结论可以导入（只是测试工具，不代表任何人签字）。
  const bound = await attach(dir, await writeEvidence(ev, 'bound.json', evidence(pkg, { sceneSha256: acc.release.sceneSha256, previewSha256: acc.release.previewSha256 }, visual), SHOT), { supersede: true });
  assert.deepEqual(bound.codes, []);
  assert.equal(bound.batch.binding.previewSha256, acc.release.previewSha256);
  assert.equal(bound.state.overall, 'partial');
});

test('同名错包：同效果 id 的另一次构建不能复用版本号，也不能借用对方的证据', async () => {
  const root = await tempRoot('target-swap');
  const a = await makeBundle(root, { variant: 'a' });
  const b = await makeBundle(root, { variant: 'b' });
  const plugin = await makePlugin(path.join(root, 'plugin'));
  const tool = await stubTool(root);
  const out = path.join(root, 'releases');
  const base = { targetPreview: true, plugin, out, studioFxPreview: tool, skipDeepVerify: true };
  const ra = await publish({ ...base, bundle: a.bundle });
  assert.equal(ra.ok, true);
  const same = await publish({ ...base, bundle: b.bundle });
  assert.deepEqual(codes(same), ['version_exists']);
  const rb = await publish({ ...base, bundle: b.bundle, version: '1.0.1' });
  assert.equal(rb.ok, true, JSON.stringify(rb.errors));
  const accA = await readJson(path.join(ra.release.dir, 'acceptance.json'));
  const ev = path.join(root, 'ev');
  const comps = accA.subject.map(({ role, name, sha256: s }) => ({ role, name, sha256: s }));
  const swap = await attach(rb.release.dir, await writeEvidence(ev, 'a-on-b.json', { ...evidence(null, { components: comps, sceneSha256: accA.release.sceneSha256, previewSha256: accA.release.previewSha256 }, { install: { status: 'passed', records: ['shot'] }, visual: { status: 'passed', records: ['shot'] } }), tested: { components: comps, sceneSha256: accA.release.sceneSha256, previewSha256: accA.release.previewSha256 } }, SHOT));
  assert.ok(swap.codes.includes('evidence_component_replaced'), JSON.stringify(swap.codes));
  assert.ok(swap.codes.includes('evidence_scene_mismatch'));
  assert.ok(swap.codes.includes('evidence_preview_mismatch'));
});

test('改动预览后失效：视频、封面、胶片条、来源记录被改都会被发现，证据导入被拒', async () => {
  const { args, root } = await setup();
  const r = await publish(args);
  const dir = r.release.dir;
  for (const [file, code] of [['preview.mp4', 'preview_modified'], ['cover.png', 'cover_modified'], ['filmstrip.png', 'filmstrip_modified']]) {
    const p = path.join(dir, file);
    const orig = await fs.readFile(p);
    await fs.writeFile(p, Buffer.concat([orig, Buffer.from('x')]));
    const v = await verifyRelease(dir, { gallery: false });
    assert.ok(codes(v).includes(code), `${file}: ${JSON.stringify(v.errors)}`);
    const a = await attach(dir, await writeEvidence(path.join(root, 'ev'), `${file}.json`, evidence(r.release.packageSha256, {}, { install: { status: 'passed', records: ['shot'] } }), SHOT));
    assert.ok(a.codes.includes('release_tampered'));
    await fs.writeFile(p, orig);
  }
  const sp = path.join(dir, 'scene.json');
  const scene = await readJson(sp);
  scene.legacySketch.usedForPreview = true;
  await fs.writeFile(sp, json(scene));
  const v = await verifyRelease(dir, { gallery: false });
  assert.ok(codes(v).includes('scene_modified'), JSON.stringify(v.errors));
});

test('CLI：--target-preview 与 --report 二选一；--input 可传数字参数', async () => {
  const { args } = await setup();
  const both = spawnSync(process.execPath, [CLI, 'publish', '--target-preview', '--report', 'x', '--bundle', args.bundle, '--plugin', args.plugin, '--out', args.out], { encoding: 'utf8' });
  assert.equal(both.status, 2);
  const none = spawnSync(process.execPath, [CLI, 'publish', '--bundle', args.bundle, '--plugin', args.plugin, '--out', args.out], { encoding: 'utf8' });
  assert.equal(none.status, 2);
  const input = { targetPreview: true, bundle: args.bundle, plugin: args.plugin, out: args.out, studioFxPreview: args.studioFxPreview, previewFps: 24, noDeepVerify: true };
  const ok = spawnSync(process.execPath, [CLI, 'publish', '--input', '-'], { input: JSON.stringify(input), encoding: 'utf8' });
  assert.equal(ok.status, 0, ok.stdout);
  const out = JSON.parse(ok.stdout);
  assert.equal(out.release.presentation, 'target-preview');
  assert.equal((await readJson(path.join(out.release.dir, 'scene.json'))).params.requested.fps, 24);
});

// ---------- 真实二进制（只读样例；缺任何一项跳过） ----------

const LANTERN = path.join(STUDIO, 'out/acceptance/target-01/lantern-bundle');
const LANTERN_PREVIEW = path.join(STUDIO, 'out/acceptance/target-01/lantern/frost_lantern');
const RUNE = path.join(STUDIO, 'delivery/dist/rune_crystal');
const PLUGIN = path.join(STUDIO, 'delivery/dist/plugin/studio-fx-player-0.1.0.jar');
const present = async (...ps) => (await Promise.all(ps.map((p) => fs.stat(p).then(() => true, () => false)))).every(Boolean);
const realSkip = !(await present(DEFAULT_PREVIEW_TOOL, LANTERN, RUNE, PLUGIN));

test('真实 studio-fx-preview：lantern 与 rune_crystal 生成目标预览，样例只读不变', { skip: realSkip, timeout: 600000 }, async () => {
  const before = { lantern: await snapshot(LANTERN), rune: await snapshot(RUNE), plugin: sha256(await fs.readFile(PLUGIN)) };
  const out = path.join(await tempRoot('target-real'), 'releases');
  for (const bundle of [LANTERN, RUNE]) {
    const r = await publish({ targetPreview: true, bundle, plugin: PLUGIN, out });
    assert.equal(r.ok, true, JSON.stringify(r.errors));
    const dir = r.release.dir;
    const scene = await readJson(path.join(dir, 'scene.json'));
    const report = await readJson(path.join(dir, 'report.json'));
    assert.equal(report.render.faithfulModels, true);
    assert.ok(report.stats.models.triangles > 0, '渲染的是真实三角形，不是包围盒');
    assert.equal(scene.legacySketch.usedForPreview, false);
    assert.notEqual(report.sceneSha256, scene.legacySketch.sha256);
    const strip = decodePng(await fs.readFile(path.join(dir, 'filmstrip.png')));
    assert.equal(strip.width, report.stats.filmstrip.ticks.length * (1280 / 4));
    const g = await galleryView(dir);
    assert.deepEqual(g.keyframeTicks, report.stats.filmstrip.ticks);
    assert.equal(g.verified, false);
    assert.equal((await verifyRelease(dir)).ok, true);
  }
  // 用户原来的命令：外部目标预览目录走旧入口 → 明确拒绝并指向 --target-preview。
  if (await present(LANTERN_PREVIEW)) {
    const u = await publish({ report: LANTERN_PREVIEW, bundle: LANTERN, plugin: PLUGIN, out, skipDeepVerify: true });
    assert.deepEqual(codes(u), ['target_preview_untrusted']);
  }
  assert.deepEqual({ lantern: await snapshot(LANTERN), rune: await snapshot(RUNE), plugin: sha256(await fs.readFile(PLUGIN)) }, before);
});
