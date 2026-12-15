import { after, test } from 'node:test';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import fs from 'node:fs/promises';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { publish } from '../lib/publish.mjs';
import { attachEvidence } from '../lib/acceptance.mjs';
import { attachPrecheck, listReleases, refresh, verifyRelease, galleryView } from '../lib/verify.mjs';
import { readZip } from '../lib/zip.mjs';
import { cleanupRoots, makeBundle, makePlugin, rewriteManifest, snapshot, tempRoot, writeEvidence, sha256, sha1, json } from './fixtures.mjs';

after(cleanupRoots);

const HERE = path.dirname(fileURLToPath(import.meta.url));
const CLI = path.join(HERE, '../release.mjs');
const codes = (r) => r.errors.map((e) => e.code);

async function setup(opts = {}) {
  const root = await tempRoot();
  const fx = await makeBundle(root, opts);
  const plugin = await makePlugin(path.join(root, 'plugin'));
  const out = path.join(root, 'releases');
  return { root, fx, plugin, out, args: { report: fx.work, bundle: fx.bundle, plugin, out, skipDeepVerify: true } };
}

async function attach(dir, evPath, opts = {}) {
  const integrity = await attachPrecheck(dir);
  const r = await attachEvidence(dir, evPath, { integrity, ...opts });
  return { ...r, codes: r.iss.errors.map((e) => e.code) };
}

function baseEvidence(rel, extra = {}) {
  return {
    schema: 'mcmodels.release-evidence/1',
    executor: '测试执行者', method: '自动化测试夹具', client: 'Minecraft Java 1.21.11 测试客户端',
    target: { environment: 'Paper 1.21.11', version: '1.21.11' },
    verifiedAt: '2026-01-01T00:00:00Z',
    tested: { packageSha256: rel.packageSha256 },
    records: [{ id: 'shot', kind: 'screenshot', file: 'shot.png' }, { id: 'log', kind: 'log', file: 'server.log' }],
    ...extra,
  };
}
const EV_FILES = { 'shot.png': Buffer.from('png-bytes'), 'server.log': Buffer.from('[INFO] loaded 1 effect\n') };

// ---------- publish ----------

test('正常发布：新版本目录、可安装 ZIP、作品库识别为已导出但未验证', async () => {
  const { args, fx, out } = await setup();
  const r = await publish(args);
  assert.equal(r.ok, true, JSON.stringify(r.errors));
  const dir = r.release.dir;
  assert.equal(dir, path.join(out, 'fx_a', '1.0.0'));
  const zip = await fs.readFile(path.join(dir, r.release.package));
  assert.equal(sha256(zip), r.release.packageSha256);
  const names = readZip(zip).map((e) => e.name);
  assert.deepEqual(names.sort(), [
    'fx_a-1.0.0/README.md', 'fx_a-1.0.0/SHA256SUMS', 'fx_a-1.0.0/bundle/manifest.json', 'fx_a-1.0.0/release-manifest.json',
    'fx_a-1.0.0/resourcepack/fx_a-1.0.0-resourcepack.zip', 'fx_a-1.0.0/server/plugins/StudioFxPlayer/config.yml',
    'fx_a-1.0.0/server/plugins/StudioFxPlayer/effects/fx_a.fxp.json', 'fx_a-1.0.0/server/plugins/studio-fx-player-0.1.0.jar',
  ]);
  const entries = new Map(readZip(zip).map((e) => [e.name, e.data]));
  assert.ok(entries.get('fx_a-1.0.0/resourcepack/fx_a-1.0.0-resourcepack.zip').equals(fx.rp), '资源包逐字节保持不变');
  assert.match(entries.get('fx_a-1.0.0/server/plugins/StudioFxPlayer/config.yml').toString(), new RegExp(`sha1: "${sha1(fx.rp)}"`));
  const sums = entries.get('fx_a-1.0.0/SHA256SUMS').toString().trim().split('\n');
  for (const line of sums) {
    const [h, p] = line.split(/\s+/);
    assert.equal(sha256(entries.get(`fx_a-1.0.0/${p}`)), h, p);
  }
  const g = await galleryView(dir);
  assert.equal(g.found, true);
  assert.equal(g.exported, true);
  assert.equal(g.verified, false);
  assert.equal(g.packages[0].manifestProblem, null);
  assert.deepEqual(g.packages[0].dependencies, ['StudioFxPlayer@0.1.0', 'java@21', 'minecraft-java@1.21.11', 'paper-api@1.21.11-R0.1-SNAPSHOT', 'resource-pack-format@75', 'studio-fx-playback@1']);
  assert.ok(!g.files.some((f) => f.startsWith('source/')), '原始报告副本不在作品库白名单');
  const v = await verifyRelease(dir);
  assert.equal(v.ok, true, JSON.stringify(v.errors));
  assert.equal(v.acceptance.overall, 'untested');
  const report = JSON.parse(await fs.readFile(path.join(dir, 'report.json'), 'utf8'));
  assert.equal(report.version, 1);
  assert.equal(report.status, 'preview');
  assert.equal((await fs.readdir(path.join(out, 'fx_a'))).filter((n) => n.startsWith('.')).length, 0, '不留暂存目录');
});

test('ZIP 是确定性的：两个独立根发布出的安装包哈希相同', async () => {
  const a = await setup();
  const r1 = await publish(a.args);
  const r2 = await publish({ ...a.args, out: path.join(a.root, 'releases-2') });
  assert.equal(r1.release.packageSha256, r2.release.packageSha256);
});

test('空包、非交付目录、缺清单', async () => {
  const { root, args } = await setup();
  const empty = path.join(root, 'empty');
  await fs.mkdir(empty);
  assert.deepEqual(codes(await publish({ ...args, bundle: empty })), ['bundle_empty']);
  const noManifest = path.join(root, 'nomani');
  await fs.mkdir(noManifest);
  await fs.writeFile(path.join(noManifest, 'resourcepack.zip'), 'x');
  assert.ok(codes(await publish({ ...args, bundle: noManifest })).includes('bundle_manifest_missing'));
  assert.ok(codes(await publish({ ...args, bundle: path.join(root, 'nope') })).includes('bundle_missing'));
});

test('错包：清单登记的文件被替换', async () => {
  const { args, fx } = await setup();
  await fs.appendFile(path.join(fx.bundle, 'effects/fx_a.fxp.json'), ' ');
  const r = await publish(args);
  assert.ok(codes(r).includes('bundle_hash_mismatch'), JSON.stringify(r.errors));
});

test('换包：播放文件绑定的是另一个资源包（清单哈希已更新也拦得住）', async () => {
  const { args, fx } = await setup();
  const p = path.join(fx.bundle, 'effects/fx_a.fxp.json');
  const doc = JSON.parse(await fs.readFile(p, 'utf8'));
  doc.resourcePack.sha256 = 'f'.repeat(64);
  const buf = json(doc);
  await fs.writeFile(p, buf);
  await rewriteManifest(fx.bundle, (m) => { m.effects[0].playback = { path: 'effects/fx_a.fxp.json', size: buf.length, sha1: sha1(buf), sha256: sha256(buf) }; });
  assert.ok(codes(await publish(args)).includes('playback_resourcepack_mismatch'));
});

test('换包：资源包被换成另一次构建的（同名，清单已同步）', async () => {
  const { root, args, fx } = await setup();
  const other = await makeBundle(root, { variant: 'other' });
  await fs.copyFile(path.join(other.bundle, 'resourcepack.zip'), path.join(fx.bundle, 'resourcepack.zip'));
  await rewriteManifest(fx.bundle, (m) => { m.resourcePack = other.manifest.resourcePack; });
  assert.ok(codes(await publish(args)).includes('playback_resourcepack_mismatch'));
});

test('跨场景：作品报告来自另一版场景，同名也不放行', async () => {
  const { root, args } = await setup();
  const other = await makeBundle(root, { variant: 'other' });
  const r = await publish({ ...args, report: other.work });
  assert.deepEqual(codes(r), ['scene_mismatch']);
  assert.match(r.errors[0].hint, /tickstage render/);
});

test('作品场景在渲染后被改动', async () => {
  const { args, fx } = await setup();
  await fs.appendFile(path.join(fx.work, 'scene.json'), ' ');
  assert.ok(codes(await publish(args)).includes('scene_modified'));
});

test('作品渲染失败、缺预览视频、报告声明的效果与哈希匹配结果不同', async () => {
  const { args, fx } = await setup();
  const rp = path.join(fx.work, 'report.json');
  const orig = JSON.parse(await fs.readFile(rp, 'utf8'));
  await fs.writeFile(rp, json({ ...orig, status: 'failed' }));
  assert.ok(codes(await publish(args)).includes('report_failed'));
  await fs.writeFile(rp, json({ ...orig, source: { effect: 'demo:fx_b@1.0.0' } }));
  assert.ok(codes(await publish(args)).includes('effect_ref_mismatch'));
  await fs.writeFile(rp, json(orig));
  await fs.rm(path.join(fx.work, 'preview.mp4'));
  assert.ok(codes(await publish(args)).includes('work_preview_missing'));
});

test('依赖：插件版本越界、名字不符、旁路 .sha256 不符、缺默认配置', async () => {
  const { root, args } = await setup();
  const p2 = await makePlugin(path.join(root, 'p2'), { version: '0.2.0' });
  assert.ok(codes(await publish({ ...args, plugin: p2 })).includes('plugin_version_mismatch'));
  const p3 = await makePlugin(path.join(root, 'p3'), { name: 'OtherPlayer' });
  assert.ok(codes(await publish({ ...args, plugin: p3 })).includes('plugin_name_mismatch'));
  const p4 = await makePlugin(path.join(root, 'p4'));
  await fs.writeFile(`${p4}.sha256`, `${'0'.repeat(64)}  studio-fx-player-0.1.0.jar\n`);
  assert.ok(codes(await publish({ ...args, plugin: p4 })).includes('plugin_sidecar_mismatch'));
  const p5 = await makePlugin(path.join(root, 'p5'), { config: null });
  assert.ok(codes(await publish({ ...args, plugin: p5 })).includes('plugin_config_missing'));
  const p6 = await makePlugin(path.join(root, 'p6'), { api: '1.20' });
  assert.ok(codes(await publish({ ...args, plugin: p6 })).includes('plugin_api_mismatch'));
});

test('隐私闸门：交付包里带本机路径就拒绝打包', async () => {
  const root = await tempRoot();
  const fx = await makeBundle(root, { description: 'built at /Users/someone/secret/project' });
  const plugin = await makePlugin(path.join(root, 'plugin'));
  const r = await publish({ report: fx.work, bundle: fx.bundle, plugin, out: path.join(root, 'rel'), skipDeepVerify: true });
  assert.ok(codes(r).includes('private_data'), JSON.stringify(r.errors));
  await assert.rejects(fs.stat(path.join(root, 'rel', 'fx_a')));
});

test('重复发布与多版本：同内容幂等，不同内容同版本冲突且不覆盖，新版本并存', async () => {
  const { root, args, out } = await setup();
  const r1 = await publish(args);
  assert.equal(r1.ok, true);
  const snap = await snapshot(r1.release.dir);
  const again = await publish(args);
  assert.equal(again.ok, true);
  assert.equal(again.unchanged, true);
  const p2 = await makePlugin(path.join(root, 'p011'), { version: '0.1.1' });
  const conflict = await publish({ ...args, plugin: p2 });
  assert.deepEqual(codes(conflict), ['version_exists']);
  assert.deepEqual(await snapshot(r1.release.dir), snap, '旧版本目录一个字节都没变');
  const r2 = await publish({ ...args, plugin: p2, version: '1.0.1' });
  assert.equal(r2.ok, true, JSON.stringify(r2.errors));
  assert.notEqual(r2.release.packageSha256, r1.release.packageSha256);
  assert.ok(r2.release.dependencies.includes('StudioFxPlayer@0.1.1'));
  const list = await listReleases(out);
  assert.deepEqual(list.releases.map((x) => x.version).sort(), ['1.0.0', '1.0.1']);
  const g = await galleryView(r2.release.dir);
  assert.ok(g.packages[0].dependencies.includes('StudioFxPlayer@0.1.1'));
});

test('非法版本号与发布名', async () => {
  const { args } = await setup();
  assert.ok(codes(await publish({ ...args, version: '../x' })).includes('release_version'));
  assert.ok(codes(await publish({ ...args, name: 'Bad Name' })).includes('release_name'));
});

// ---------- attach / acceptance ----------

test('部分结论：安装播放已测、视觉返工、性能音效未测 → 不会变绿', async () => {
  const { root, args } = await setup();
  const r = await publish(args);
  const ev = await writeEvidence(path.join(root, 'ev1'), 'ev.json', baseEvidence(r.release, {
    tested: { checksums: 'checksums.txt', sceneSha256: r.release.sceneSha256 },
    dimensions: {
      install: { status: 'passed', records: ['log'] },
      playback: { status: 'passed', records: ['log', 'shot'] },
      visual: { status: 'failed', records: ['shot'], note: '画面偏差，返工中' },
    },
  }), { ...EV_FILES, 'checksums.txt': await checksumsFor(r.release.dir) });
  const a = await attach(r.release.dir, ev);
  assert.deepEqual(a.codes, []);
  assert.equal(a.state.overall, 'failed');
  assert.equal(a.verification.passed, false);
  assert.equal(a.state.dimensions.performance.status, 'untested');
  assert.equal(a.state.dimensions.sound.status, 'untested');
  assert.deepEqual(a.verification.records.map((x) => x.kind), ['screenshot'], '日志默认私有，不进作品库下载');
  const g = await galleryView(r.release.dir);
  assert.equal(g.verified, false);
  assert.ok(g.verification.reasons.some((x) => /passed 必须是 true/.test(x)));
  assert.ok(g.verification.scope.some((x) => /视觉一致性.*未通过.*返工/.test(x)));
  const zipNames = readZip(await fs.readFile(path.join(r.release.dir, r.release.package))).map((e) => e.name);
  assert.ok(!zipNames.some((n) => /evidence|\.log$/.test(n)), '证据不进安装包');
  const v = await verifyRelease(r.release.dir);
  assert.equal(v.ok, true, JSON.stringify(v.errors));
  assert.equal(v.acceptance.overall, 'failed');
});

async function checksumsFor(dir) {
  const rel = JSON.parse(await fs.readFile(path.join(dir, 'release.json'), 'utf8'));
  return rel.components.filter((c) => ['resourcepack', 'plugin', 'playback'].includes(c.role))
    .map((c) => `${c.sha256}  /abs/build/${c.role === 'resourcepack' ? 'resourcepack.zip' : path.posix.basename(c.path)}`).join('\n') + '\n';
}

test('证据拒绝：未知维度、未知状态、无记录的 passed、引用不存在的记录、未知字段', async () => {
  const { root, args } = await setup();
  const r = await publish(args);
  const ev = await writeEvidence(path.join(root, 'ev2'), 'ev.json', baseEvidence(r.release, {
    passd: true,
    dimensions: { install: { status: 'passed' }, colour: { status: 'passed' }, playback: { status: 'ok' }, sound: { status: 'passed', records: ['nope'] } },
  }), EV_FILES);
  const a = await attach(r.release.dir, ev);
  for (const c of ['unknown_field', 'unknown_dimension', 'invalid_status', 'dimension_no_evidence', 'unknown_record']) assert.ok(a.codes.includes(c), c);
  await assert.rejects(fs.stat(path.join(r.release.dir, 'verification.json')));
});

test('证据拒绝：测的是替换前的组件、别的安装包、别的场景', async () => {
  const { root, args } = await setup();
  const r = await publish(args);
  const bad = (await checksumsFor(r.release.dir)).replace(/^[0-9a-f]{64}(?=\s+\/abs\/build\/resourcepack\.zip)/m, 'a'.repeat(64));
  const ev = await writeEvidence(path.join(root, 'ev3'), 'ev.json', baseEvidence(r.release, { tested: { checksums: 'c.txt' }, dimensions: { install: { status: 'passed', records: ['log'] } } }), { ...EV_FILES, 'c.txt': bad });
  assert.ok((await attach(r.release.dir, ev)).codes.includes('evidence_component_replaced'));
  const ev2 = await writeEvidence(path.join(root, 'ev4'), 'ev.json', baseEvidence(r.release, { tested: { packageSha256: 'b'.repeat(64) }, dimensions: { install: { status: 'passed', records: ['log'] } } }), EV_FILES);
  assert.ok((await attach(r.release.dir, ev2)).codes.includes('evidence_package_mismatch'));
  const ev3 = await writeEvidence(path.join(root, 'ev5'), 'ev.json', baseEvidence(r.release, { tested: { packageSha256: r.release.packageSha256, sceneSha256: 'c'.repeat(64) }, dimensions: { visual: { status: 'failed', note: 'x' } } }), EV_FILES);
  assert.ok((await attach(r.release.dir, ev3)).codes.includes('evidence_scene_mismatch'));
  const ev4 = await writeEvidence(path.join(root, 'ev6'), 'ev.json', baseEvidence(r.release, { tested: {}, dimensions: { install: { status: 'passed', records: ['log'] } } }), EV_FILES);
  assert.ok((await attach(r.release.dir, ev4)).codes.includes('evidence_unbound'));
});

test('证据拒绝：过期、未来时间、记录哈希不符、重复导入', async () => {
  const { root, args } = await setup();
  const r = await publish(args);
  const dims = { install: { status: 'passed', records: ['log'] } };
  const e1 = await writeEvidence(path.join(root, 'e1'), 'ev.json', baseEvidence(r.release, { expiresAt: '2026-02-01T00:00:00Z', dimensions: dims }), EV_FILES);
  assert.ok((await attach(r.release.dir, e1, { now: new Date('2026-03-01T00:00:00Z') })).codes.includes('evidence_expired'));
  const e2 = await writeEvidence(path.join(root, 'e2'), 'ev.json', baseEvidence(r.release, { verifiedAt: '2099-01-01T00:00:00Z', dimensions: dims }), EV_FILES);
  assert.ok((await attach(r.release.dir, e2)).codes.includes('evidence_time'));
  const e3 = await writeEvidence(path.join(root, 'e3'), 'ev.json', baseEvidence(r.release, { records: [{ id: 'log', kind: 'log', file: 'server.log', sha256: '0'.repeat(64) }], dimensions: dims }), EV_FILES);
  assert.ok((await attach(r.release.dir, e3)).codes.includes('record_hash_mismatch'));
  const e4 = await writeEvidence(path.join(root, 'e4'), 'ev.json', baseEvidence(r.release, { dimensions: dims }), EV_FILES);
  assert.deepEqual((await attach(r.release.dir, e4)).codes, []);
  assert.ok((await attach(r.release.dir, e4)).codes.includes('evidence_duplicate'));
});

test('导入后过期：维度显示为证据已过期，整体不会通过', async () => {
  const { root, args } = await setup();
  const r = await publish(args);
  const e = await writeEvidence(path.join(root, 'e'), 'ev.json', baseEvidence(r.release, { expiresAt: '2026-06-01T00:00:00Z', dimensions: { install: { status: 'passed', records: ['log'] } } }), EV_FILES);
  assert.deepEqual((await attach(r.release.dir, e, { now: new Date('2026-02-01T00:00:00Z') })).codes, []);
  const v = await verifyRelease(r.release.dir, { now: new Date('2026-07-01T00:00:00Z') });
  assert.equal(v.acceptance.dimensions.install.status, 'expired');
  assert.notEqual(v.acceptance.overall, 'passed');
});

test('改判需要 --supersede，历史批次保留', async () => {
  const { root, args } = await setup();
  const r = await publish(args);
  const e1 = await writeEvidence(path.join(root, 'a'), 'ev.json', baseEvidence(r.release, { dimensions: { visual: { status: 'failed', note: '偏色' } } }), EV_FILES);
  assert.deepEqual((await attach(r.release.dir, e1)).codes, []);
  const e2 = await writeEvidence(path.join(root, 'b'), 'ev.json', baseEvidence(r.release, { tested: { packageSha256: r.release.packageSha256, sceneSha256: r.release.sceneSha256 }, dimensions: { visual: { status: 'passed', records: ['shot'] } } }), EV_FILES);
  assert.ok((await attach(r.release.dir, e2)).codes.includes('dimension_already_recorded'));
  const ok = await attach(r.release.dir, e2, { supersede: true });
  assert.deepEqual(ok.codes, []);
  assert.equal(ok.state.dimensions.visual.status, 'passed');
  const acc = JSON.parse(await fs.readFile(path.join(r.release.dir, 'acceptance.json'), 'utf8'));
  assert.equal(acc.batches.length, 2);
  assert.deepEqual(acc.batches[1].superseded, ['visual']);
});

test('整体通过只在每个维度都明确 passed 且写了 overall: passed 时成立；矛盾的 overall 被拒绝', async () => {
  const { root, args } = await setup();
  const r = await publish(args);
  const all = Object.fromEntries(['install', 'playback', 'visual', 'performance', 'sound'].map((d) => [d, { status: 'passed', records: ['shot', 'log'] }]));
  const tested = { packageSha256: r.release.packageSha256, sceneSha256: r.release.sceneSha256 };
  const contra = await writeEvidence(path.join(root, 'c'), 'ev.json', baseEvidence(r.release, { tested, overall: 'passed', dimensions: { ...all, sound: { status: 'untested' } } }), EV_FILES);
  assert.ok((await attach(r.release.dir, contra)).codes.includes('overall_contradiction'));
  const na = await writeEvidence(path.join(root, 'n'), 'ev.json', baseEvidence(r.release, { tested, dimensions: { sound: { status: 'not_applicable' } } }), EV_FILES);
  assert.ok((await attach(r.release.dir, na)).codes.includes('not_applicable_invalid'), '含声音时音效不能标为不适用');
  const noOverall = await writeEvidence(path.join(root, 'p'), 'ev.json', baseEvidence(r.release, { tested, dimensions: all }), EV_FILES);
  const a1 = await attach(r.release.dir, noOverall);
  assert.deepEqual(a1.codes, []);
  assert.equal(a1.state.overall, 'pending_signoff');
  assert.equal(a1.verification.passed, false);
  const sign = await writeEvidence(path.join(root, 's'), 'ev.json', baseEvidence(r.release, { tested, overall: 'passed', note: '签字', dimensions: all, verifiedAt: '2026-01-02T00:00:00Z' }), EV_FILES);
  const a2 = await attach(r.release.dir, sign);
  assert.deepEqual(a2.codes, []);
  assert.equal(a2.state.overall, 'passed');
  const g = await galleryView(r.release.dir);
  assert.equal(g.verified, true, JSON.stringify(g.verification.reasons));
});

test('篡改检测：手改 verification.json、替换安装包、改证据文件', async () => {
  const { root, args } = await setup();
  const r = await publish(args);
  const e = await writeEvidence(path.join(root, 'e'), 'ev.json', baseEvidence(r.release, { dimensions: { install: { status: 'passed', records: ['shot'] } } }), EV_FILES);
  const a = await attach(r.release.dir, e);
  assert.deepEqual(a.codes, []);
  const vf = path.join(r.release.dir, 'verification.json');
  const vdoc = JSON.parse(await fs.readFile(vf, 'utf8'));
  await fs.writeFile(vf, json({ ...vdoc, passed: true }));
  const v1 = await verifyRelease(r.release.dir);
  assert.ok(codes(v1).includes('verification_tampered'));
  assert.ok(codes(v1).includes('gallery_false_green') || !v1.gallery.verified);
  await fs.writeFile(vf, json(vdoc));
  const shot = path.join(r.release.dir, a.batch.records.find((x) => x.id === 'shot').file);
  await fs.appendFile(shot, 'x');
  const v2 = await verifyRelease(r.release.dir);
  assert.ok(codes(v2).includes('evidence_modified'));
  assert.equal(v2.acceptance.dimensions.install.status, 'stale');
  const zipPath = path.join(r.release.dir, r.release.package);
  await fs.appendFile(zipPath, 'junk');
  const v3 = await verifyRelease(r.release.dir);
  assert.ok(codes(v3).includes('package_replaced'));
  const e2 = await writeEvidence(path.join(root, 'e2'), 'ev.json', baseEvidence(r.release, { dimensions: { playback: { status: 'passed', records: ['shot'] } } }), EV_FILES);
  assert.ok((await attach(r.release.dir, e2)).codes.includes('release_tampered'));
});

test('含本机路径的 JSON 记录被强制私有', async () => {
  const { root, args } = await setup();
  const r = await publish(args);
  const e = await writeEvidence(path.join(root, 'e'), 'ev.json', baseEvidence(r.release, {
    records: [{ id: 'rec', kind: 'data', file: 'record.json', private: false }, { id: 'shot', kind: 'screenshot', file: 'shot.png' }],
    dimensions: { playback: { status: 'passed', records: ['rec', 'shot'] } },
  }), { 'record.json': json({ outputPath: '/Users/someone/.mct/rec.mp4' }), 'shot.png': Buffer.from('png') });
  const a = await attach(r.release.dir, e);
  assert.deepEqual(a.codes, []);
  assert.ok(a.iss.warnings.some((w) => w.code === 'record_forced_private'));
  assert.deepEqual(a.verification.records.map((x) => x.kind), ['screenshot']);
});

test('refresh：过期后重写 verification.json', async () => {
  const { root, args } = await setup();
  const r = await publish(args);
  const e = await writeEvidence(path.join(root, 'e'), 'ev.json', baseEvidence(r.release, { expiresAt: '2026-06-01T00:00:00Z', dimensions: { install: { status: 'passed', records: ['shot'] } } }), EV_FILES);
  await attach(r.release.dir, e, { now: new Date('2026-02-01T00:00:00Z') });
  const f = await refresh(r.release.dir, { now: new Date('2026-07-01T00:00:00Z') });
  assert.equal(f.ok, true);
  const v = JSON.parse(await fs.readFile(path.join(r.release.dir, 'verification.json'), 'utf8'));
  assert.equal(v.acceptance.dimensions.install, 'expired');
  assert.equal(v.passed, false);
});

// ---------- CLI ----------

function cli(args, input) {
  const r = spawnSync(process.execPath, [CLI, ...args], { encoding: 'utf8', input });
  return { code: r.status, out: JSON.parse(r.stdout) };
}

test('CLI：JSON 输出、用法错误退出码 2、--input 传参、校验失败退出码 1', async () => {
  const { args } = await setup();
  const u = cli(['publish', '--bundle']);
  assert.equal(u.code, 2);
  assert.equal(u.out.errors[0].code, 'usage');
  const bad = cli(['frobnicate']);
  assert.equal(bad.code, 2);
  const ok = cli(['publish', '--input', '-'], JSON.stringify({ report: args.report, bundle: args.bundle, plugin: args.plugin, out: args.out, noDeepVerify: true }));
  assert.equal(ok.code, 0, JSON.stringify(ok.out));
  assert.equal(ok.out.ok, true);
  const dup = cli(['publish', '--input', '-'], JSON.stringify({ report: args.report, bundle: args.bundle, plugin: args.plugin, out: args.out, noDeepVerify: true, version: '1.0.0' }));
  assert.equal(dup.out.unchanged, true);
  const v = cli(['verify', '--release', ok.out.release.dir, '--require-accepted']);
  assert.equal(v.code, 1);
  assert.ok(v.out.errors.some((e) => e.code === 'not_accepted'));
  const l = cli(['list', '--out', args.out]);
  assert.equal(l.code, 0);
  assert.equal(l.out.releases.length, 1);
});

test('已导入证据损坏：维度变为失效，导入新批次即可恢复（不会锁死）', async () => {
  const { root, args } = await setup();
  const r = await publish(args);
  const e1 = await writeEvidence(path.join(root, 'e1'), 'ev.json', baseEvidence(r.release, { dimensions: { install: { status: 'passed', records: ['shot'] } } }), EV_FILES);
  const a1 = await attach(r.release.dir, e1);
  assert.deepEqual(a1.codes, []);
  await fs.appendFile(path.join(r.release.dir, a1.batch.records.find((x) => x.id === 'shot').file), 'x');
  const v1 = await verifyRelease(r.release.dir);
  assert.ok(codes(v1).includes('evidence_modified'));
  assert.equal(v1.acceptance.dimensions.install.status, 'stale');
  const e2 = await writeEvidence(path.join(root, 'e2'), 'ev.json', baseEvidence(r.release, { verifiedAt: '2026-01-03T00:00:00Z', dimensions: { install: { status: 'passed', records: ['shot'] } } }), EV_FILES);
  const a2 = await attach(r.release.dir, e2);
  assert.deepEqual(a2.codes, []);
  const v2 = await verifyRelease(r.release.dir);
  assert.equal(v2.ok, true, JSON.stringify(v2.errors));
  assert.equal(v2.acceptance.dimensions.install.status, 'passed');
  assert.ok(v2.warnings.some((w) => w.code === 'evidence_modified'), '被取代批次的损坏降为警告');
});

test('手改 acceptance.json 的批次结论：verify 报错，refresh 与 attach 都拒绝', async () => {
  const { root, args } = await setup();
  const r = await publish(args);
  const e1 = await writeEvidence(path.join(root, 'e1'), 'ev.json', baseEvidence(r.release, { dimensions: { visual: { status: 'failed', note: '偏差' } } }), EV_FILES);
  assert.deepEqual((await attach(r.release.dir, e1)).codes, []);
  const ap = path.join(r.release.dir, 'acceptance.json');
  const acc = JSON.parse(await fs.readFile(ap, 'utf8'));
  acc.batches[0].dimensions.visual = { status: 'passed', records: ['shot'], note: null, scope: [] };
  await fs.writeFile(ap, json(acc));
  assert.ok(codes(await verifyRelease(r.release.dir)).includes('acceptance_modified'));
  const f = await refresh(r.release.dir);
  assert.equal(f.ok, false);
  assert.ok(codes(f).includes('acceptance_modified'));
  const v = JSON.parse(await fs.readFile(path.join(r.release.dir, 'verification.json'), 'utf8'));
  assert.equal(v.passed, false);
  const e2 = await writeEvidence(path.join(root, 'e2'), 'ev.json', baseEvidence(r.release, { dimensions: { install: { status: 'passed', records: ['shot'] } } }), EV_FILES);
  assert.ok((await attach(r.release.dir, e2)).codes.includes('release_tampered'));
});

test('同版本、安装包相同但作品重新渲染（预览不同）：不当作重复发布', async () => {
  const { args, fx } = await setup();
  assert.equal((await publish(args)).ok, true);
  await fs.writeFile(path.join(fx.work, 'preview.mp4'), Buffer.from('re-rendered'));
  const r = await publish(args);
  assert.deepEqual(codes(r), ['version_exists']);
  assert.match(r.errors[0].message, /作品报告或离线预览不同/);
});
