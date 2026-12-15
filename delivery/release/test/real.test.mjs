// 真实接线（只读）：delivery/dist/rune_crystal + paper-01 离线预览 + checksums.txt。缺任何一项就跳过。
import { after, test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { publish } from '../lib/publish.mjs';
import { attachEvidence } from '../lib/acceptance.mjs';
import { attachPrecheck, galleryView } from '../lib/verify.mjs';
import { readZip } from '../lib/zip.mjs';
import { cleanupRoots, snapshot, tempRoot, writeEvidence } from './fixtures.mjs';
import { privacyHits } from '../lib/util.mjs';

const STUDIO = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../../..');
const BUNDLE = path.join(STUDIO, 'delivery/dist/rune_crystal');
const PLUGIN = path.join(STUDIO, 'delivery/dist/plugin/studio-fx-player-0.1.0.jar');
const PAPER = path.join(STUDIO, 'out/acceptance/paper-01');
const WORK = path.join(PAPER, 'offline/rune_crystal-export-preview');
const OTHER_WORK = path.join(STUDIO, 'out/acceptance/flow-01/star-astrolabe.default.29');
const present = async (...ps) => (await Promise.all(ps.map((p) => fs.stat(p).then(() => true, () => false)))).every(Boolean);
after(cleanupRoots);
const skip = !(await present(BUNDLE, PLUGIN, WORK, path.join(PAPER, 'checksums.txt')));

test('真实交付包：发布、哈希回读、作品库识别、原始输入不被改动', { skip }, async () => {
  const before = { bundle: await snapshot(BUNDLE), paper: await snapshot(PAPER) };
  const root = await tempRoot('real');
  const r = await publish({ report: WORK, bundle: BUNDLE, plugin: PLUGIN, out: root });
  assert.equal(r.ok, true, JSON.stringify(r.errors));
  const rel = JSON.parse(await fs.readFile(path.join(r.release.dir, 'release.json'), 'utf8'));
  assert.ok(rel.checks.deepVerify.ran === false || rel.checks.deepVerify.ok === true);
  const comp = Object.fromEntries(rel.components.map((c) => [c.role, c.sha256]));
  assert.equal(comp.resourcepack, 'ea1804b9925a8d4ce8a96ce8ff2d2922bc9ae21414fc71aa7cdf91d8c445aef7');
  assert.equal(comp.plugin, '147a8207fb39e591fba8985de486ef7209b76e51bcfba9130ea17e3f297d0632');
  assert.equal(comp.playback, 'f8e75108628da38a48adf7a760a6502fb6482a9f8f57da767fa5064afe94cd61');
  assert.equal(r.release.sceneSha256, '5764e34ec7b839e128af457f1a261448b85356cab462e8fd4854752678f56d7b');
  const zip = await fs.readFile(path.join(r.release.dir, r.release.package));
  for (const e of readZip(zip)) {
    assert.ok(!/(\.log$|evidence|checksums\.txt|record)/.test(e.name), e.name);
    assert.deepEqual(privacyHits(Buffer.concat([Buffer.from(e.name), e.data])), [], e.name);
  }
  const g = await galleryView(r.release.dir);
  assert.equal(g.exported, true);
  assert.equal(g.verified, false);

  // paper-01 的 checksums.txt 只按哈希绑定；视觉偏差返工 → 整体不通过
  const ev = await writeEvidence(path.join(root, 'ev'), 'ev.json', {
    schema: 'mcmodels.release-evidence/1', executor: '测试', method: '接线测试', client: '1.21.11', target: { environment: 'Paper', version: '1.21.11' },
    verifiedAt: '2026-12-15T03:18:30+08:00', tested: { checksums: path.join(PAPER, 'checksums.txt'), sceneSha256: r.release.sceneSha256 },
    records: [{ id: 'shot', kind: 'screenshot', file: path.join(PAPER, 'real.jpg') }],
    dimensions: { visual: { status: 'failed', records: ['shot'], note: '接线测试' } },
  });
  const a = await attachEvidence(r.release.dir, ev, { integrity: await attachPrecheck(r.release.dir), now: new Date('2026-12-16T00:00:00Z') });
  assert.deepEqual(a.iss.errors, []);
  assert.equal(a.batch.binding.matched.length, 3);
  assert.equal(a.state.overall, 'failed');

  assert.deepEqual(await snapshot(BUNDLE), before.bundle, 'delivery/dist 未被改动');
  assert.deepEqual(await snapshot(PAPER), before.paper, 'paper-01 原记录未被改动');
});

test('真实跨场景：flow-01 的作品不能挂到 rune_crystal 交付包上', { skip: skip || !(await present(OTHER_WORK)) }, async () => {
  const r = await publish({ report: OTHER_WORK, bundle: BUNDLE, plugin: PLUGIN, out: await tempRoot('real-x'), skipDeepVerify: true });
  assert.equal(r.ok, false);
  assert.ok(r.errors.some((e) => e.code === 'scene_mismatch' || e.code === 'duration_mismatch'), JSON.stringify(r.errors));
  assert.ok(r.errors.some((e) => e.code === 'scene_mismatch'));
});
