// 目标预览发布：作品库直接核对 scene.json 登记的预览视频、封面、胶片条。
// 复现输入是 out/acceptance 下的三个合成夹具（只读，先拷到 web/ 下的点前缀临时目录再改）。
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { after, describe, test } from 'node:test';
import { publicEntry, scanLibrary } from '../lib/scan.mjs';
import { degradeAcceptance, degradeVerification, inspectTargetOutputs } from '../lib/target-integrity.mjs';

const WEB = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const OUT = path.resolve(WEB, '../out');
const FIXTURES = path.join(OUT, 'acceptance/.release-02.ogdJBo');
const HAS_FIXTURES = ['control', 'cover', 'filmstrip'].every((d) => fs.existsSync(path.join(FIXTURES, d, 'release.json')));
const NOW = Date.parse('2026-12-15T12:00:00Z');

const tmp = fs.mkdtempSync(path.join(WEB, '.target-integrity-'));
after(() => {
  if (path.dirname(tmp) === WEB && path.basename(tmp).startsWith('.target-integrity-')) fs.rmSync(tmp, { recursive: true, force: true });
});
let n = 0;

function copyFixture(name) {
  const dst = path.join(tmp, `${name}-${++n}`);
  fs.cpSync(path.join(FIXTURES, name), dst, { recursive: true });
  return dst;
}
async function scanOne(dir) {
  const lib = await scanLibrary([dir], { now: NOW });
  assert.equal(lib.entries.length, 1);
  return publicEntry(lib.entries[0]);
}
const dims = (p) => Object.fromEntries(p.acceptance.dims.map((d) => [d.key, d.status]));
const visual = (p) => p.acceptance.dims.find((d) => d.key === 'visual');
const editJson = (file, fn) => {
  const doc = JSON.parse(fs.readFileSync(file, 'utf8'));
  fn(doc);
  fs.writeFileSync(file, JSON.stringify(doc, null, 2));
};
const integrityNotes = (p) => p.notes.filter((x) => x.includes('目标预览产物') || x.includes('来源记录'));

function assertVisualOnly(p, pattern) {
  assert.deepEqual(dims(p), { install: 'passed', playback: 'passed', visual: 'stale', performance: 'passed', sound: 'passed' });
  assert.equal(p.acceptance.passed, false);
  assert.notEqual(p.acceptance.overall, 'passed');
  assert.equal(p.verified, false);
  assert.equal(p.verification.verified, false);
  assert.match(visual(p).why, pattern);
  assert.ok(p.verification.checks.some((c) => c.key === 'targetOutputs' && !c.ok && pattern.test(c.message)));
  assert.ok(integrityNotes(p).some((x) => pattern.test(x)));
}

describe('目标预览产物核对（合成夹具）', { skip: !HAS_FIXTURES && '缺少 out/acceptance/.release-02.ogdJBo 夹具' }, () => {
  test('control：产物与 scene.json 登记一致，仍为整体通过', async () => {
    const p = await scanOne(copyFixture('control'));
    assert.equal(p.acceptance.overall, 'passed');
    assert.equal(p.verified, true);
    assert.deepEqual(integrityNotes(p), []);
    assert.ok(!p.verification.checks.some((c) => c.key === 'targetOutputs'));
  });

  test('cover：封面被换，视觉作废，其余四项保留，整体不通过', async () => {
    assertVisualOnly(await scanOne(copyFixture('cover')), /封面 cover\.png 的内容与 scene\.json 登记的不同/);
  });

  test('filmstrip：胶片条被换，视觉作废，其余四项保留，整体不通过', async () => {
    assertVisualOnly(await scanOne(copyFixture('filmstrip')), /胶片条 filmstrip\.png 的内容与 scene\.json 登记的不同/);
  });

  test('封面缺失：直接降级', async () => {
    const dir = copyFixture('control');
    fs.unlinkSync(path.join(dir, 'cover.png'));
    assertVisualOnly(await scanOne(dir), /封面 cover\.png 不存在/);
  });

  test('预览视频大小与登记不符：直接降级并点名大小', async () => {
    const dir = copyFixture('control');
    fs.appendFileSync(path.join(dir, 'preview.mp4'), 'x');
    const p = await scanOne(dir);
    assert.equal(p.verified, false);
    assert.equal(visual(p).status, 'unbound', '预览视频变了，验收记录本就不再对应当前版本');
    assert.match(visual(p).why, /预览视频 preview\.mp4 的大小 98 字节与登记的 97 字节不同/);
    assert.ok(p.verification.checks.some((c) => c.key === 'targetOutputs' && !c.ok));
  });

  test('report.artifacts.cover 改指向另一张图：作品库展示的不是登记的封面', async () => {
    const dir = copyFixture('control');
    fs.copyFileSync(path.join(FIXTURES, 'cover', 'cover.png'), path.join(dir, 'other.png'));
    editJson(path.join(dir, 'report.json'), (r) => { r.artifacts.cover = 'other.png'; });
    assertVisualOnly(await scanOne(dir), /作品库展示的封面是 other\.png，不是 scene\.json 登记的 cover\.png/);
  });

  test('report 去掉全部发布与目标预览声明：仍按磁盘上的来源记录核对，旧证据不能变绿', async () => {
    const dir = copyFixture('cover');
    editJson(path.join(dir, 'report.json'), (r) => {
      delete r.release;
      delete r.presentation;
      delete r.source.kind;
      delete r.render.presentation;
      delete r.artifacts.acceptance;
      delete r.artifacts.release;
    });
    const p = await scanOne(dir);
    assert.equal(p.acceptance, null, '改过的 report 不再被识别为发布作品，验收记录不加载');
    assert.equal(p.verified, false);
    const failed = p.verification.checks.filter((c) => !c.ok).map((c) => c.key);
    assert.deepEqual(failed, ['targetOutputs'], '其他核对都通过，只有目标预览产物拦住了');
  });

  test('改写 scene.json 的 outputs 去迎合换过的封面：来源记录哈希不再对应发布绑定', async () => {
    const dir = copyFixture('cover');
    const swapped = 'eaa98abe6fe74a230be04c28d5120ca20a01ab9bd2bcec3100e81600c18c8475';
    editJson(path.join(dir, 'scene.json'), (s) => { s.outputs.cover.sha256 = swapped; });
    editJson(path.join(dir, 'release.json'), (r) => { r.inputs.targetPreview.cover.sha256 = swapped; });
    const p = await scanOne(dir);
    assert.equal(p.verified, false);
    assert.notEqual(p.acceptance.overall, 'passed');
    assert.ok(integrityNotes(p).some((x) => /scene\.json 的实际 sha256.*release\.json 的 binding\.sceneSha256/.test(x)));
  });

  test('scene.json 与 release.json 登记的产物哈希不一致：不予采信', async () => {
    const dir = copyFixture('control');
    editJson(path.join(dir, 'release.json'), (r) => { r.inputs.targetPreview.filmstrip.sha256 = '0'.repeat(64); });
    const p = await scanOne(dir);
    assert.equal(visual(p).status, 'stale');
    assert.equal(p.verified, false);
    assert.match(visual(p).why, /胶片条 filmstrip\.png：scene\.json 登记的 sha256.*与 release\.json 记录的.*不同/);
  });
});

// 不落盘的内存目录：键为相对路径，值为 { sha, size } 或 JSON 文档。夹具缺失时这组仍然生效。
describe('inspectTargetOutputs（内存目录）', () => {
  const H = (c) => c.repeat(64);
  const SCENE = H('5');
  function world(mut = (w) => w) {
    const w = {
      'scene.json': { sha: SCENE, doc: { schema: 'mcmodels.target-preview-scene/1', outputs: {
        preview: { file: 'preview.mp4', sha256: H('a'), size: 10 }, cover: { file: 'cover.png', sha256: H('b') }, filmstrip: { file: 'filmstrip.png', sha256: H('c') },
      } } },
      'release.json': { doc: { presentation: { mode: 'target-preview' }, binding: { sceneSha256: SCENE }, inputs: { targetPreview: { preview: { sha256: H('a'), size: 10 }, cover: { sha256: H('b') }, filmstrip: { sha256: H('c') } } } } },
      'preview.mp4': { sha: H('a'), size: 10 }, 'cover.png': { sha: H('b'), size: 3 }, 'filmstrip.png': { sha: H('c'), size: 4 },
    };
    mut(w);
    return w;
  }
  const io = (w) => ({
    resolve: async (name, rel) => (w[rel] ? { name, rel, ok: true, abs: `/w/${rel}`, size: w[rel].size ?? 1 } : { name, rel, ok: false, problem: 'missing' }),
    hash: async (f) => w[f.rel].sha,
    readJson: async (abs) => w[abs.slice(3)].doc,
  });
  const shown = (over = {}) => ({ preview: { ok: true, rel: 'preview.mp4', abs: '/w/preview.mp4' }, cover: { ok: true, rel: 'cover.png', abs: '/w/cover.png' }, filmstrip: { ok: true, rel: 'filmstrip.png', abs: '/w/filmstrip.png' }, scene: { ok: true, rel: 'scene.json', abs: '/w/scene.json' }, ...over });
  const run = (w, { report = { sceneSha256: SCENE, presentation: { mode: 'target-preview' } }, files = shown() } = {}) => inspectTargetOutputs({ report, files, sceneShaActual: SCENE }, io(w));

  test('一致：通过', async () => {
    const r = await run(world());
    assert.equal(r.applicable, true);
    assert.equal(r.ok, true, r.problems.join(''));
  });
  test('内容改动 / 缺失 / 大小不符 / 未登记：各自点名', async () => {
    const cases = [
      [(w) => { w['cover.png'].sha = H('d'); }, 'cover', 'modified'],
      [(w) => { delete w['filmstrip.png']; }, 'filmstrip', 'missing'],
      [(w) => { w['preview.mp4'].size = 11; }, 'preview', 'size_mismatch'],
      [(w) => { delete w['scene.json'].doc.outputs.cover.sha256; }, 'cover', 'undeclared'],
    ];
    for (const [mut, key, code] of cases) {
      const r = await run(world(mut));
      assert.equal(r.ok, false);
      assert.equal(r.items.find((i) => i.key === key).code, code);
    }
  });
  test('展示的文件被 report 重定向：display_mismatch', async () => {
    const r = await run(world((w) => { w['other.png'] = { sha: H('e'), size: 3 }; }), { files: shown({ cover: { ok: true, rel: 'other.png', abs: '/w/other.png' } }) });
    assert.equal(r.items.find((i) => i.key === 'cover').code, 'display_mismatch');
  });
  test('report 去掉全部声明：磁盘上的来源记录仍触发核对', async () => {
    const r = await run(world((w) => { w['cover.png'].sha = H('d'); }), { report: {} });
    assert.equal(r.applicable, true);
    assert.equal(r.ok, false);
  });
  test('非目标预览：不适用，不改任何结论', async () => {
    const r = await run({ 'scene.json': { sha: SCENE, doc: { version: 1 } }, 'release.json': { doc: { presentation: { mode: 'legacy-scene-render' } } } }, { report: {} });
    assert.deepEqual(r, { applicable: false });
    const v = { present: true, verified: true, checks: [], reasons: [], reason: null };
    degradeVerification(v, r);
    assert.equal(v.verified, true);
  });
  test('verification 证据完整也被拦住', async () => {
    const r = await run(world((w) => { w['cover.png'].sha = H('d'); }));
    const v = { present: true, verified: true, checks: [{ key: 'passed', ok: true }], reasons: [], reason: null };
    degradeVerification(v, r);
    assert.equal(v.verified, false);
    assert.match(v.reason, /封面 cover\.png 的内容与 scene\.json 登记的不同/);
  });
});

describe('不误伤旧版与未测版本', () => {
  test('普通作品（非目标预览）不做产物核对', async () => {
    const dir = path.join(tmp, `plain-${++n}`);
    fs.mkdirSync(dir);
    fs.writeFileSync(path.join(dir, 'scene.json'), '{"version":1,"id":"plain"}');
    fs.writeFileSync(path.join(dir, 'cover.png'), 'png');
    fs.writeFileSync(path.join(dir, 'report.json'), JSON.stringify({ version: 1, id: 'plain', status: 'preview', fps: 30, width: 1, height: 1, durationTicks: 1 }));
    const p = await scanOne(dir);
    assert.deepEqual(integrityNotes(p), []);
    assert.ok(!p.verification.checks.some((c) => c.key === 'targetOutputs'));
  });

  test('视觉未测时保持未测，只补充原因', () => {
    const acc = {
      recognized: true, bound: true, recordedOverall: null, overall: 'partial', passed: false, problems: [],
      dims: [['install', 'passed'], ['playback', 'passed'], ['visual', 'untested'], ['performance', 'untested'], ['sound', 'untested']].map(([key, status]) => ({ key, status, why: null })),
    };
    degradeAcceptance(acc, { applicable: true, ok: false, items: [{ ok: false, label: '封面' }], problems: ['封面 cover.png 不存在。'] });
    assert.equal(acc.dims[2].status, 'untested');
    assert.match(acc.dims[2].why, /封面 cover\.png 不存在/);
    assert.equal(acc.dims[0].status, 'passed');
    assert.equal(acc.overall, 'partial');
  });

  const realRoots = [path.join(OUT, 'release-target-demo/releases'), path.join(OUT, 'release-demo/releases')].filter((d) => fs.existsSync(d));
  test('真实发布版本：产物一致，不新增降级', { skip: !realRoots.length && '缺少 out/ 下的真实发布版本' }, async () => {
    for (const root of realRoots) {
      const lib = await scanLibrary([root], { now: NOW });
      for (const e of lib.entries) {
        const p = publicEntry(e);
        assert.deepEqual(integrityNotes(p), [], `${p.rel} 不应出现产物核对问题`);
        assert.ok(!p.verification.checks.some((c) => c.key === 'targetOutputs'), p.rel);
      }
    }
  });
});
