// 便携重放包（studio-portable/1）与发布作品分项验收的回归测试：扫描判定、HTTP 下载、下载时再校验。
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import fs from 'node:fs';
import http from 'node:http';
import os from 'node:os';
import path from 'node:path';
import { after, before, describe, test } from 'node:test';
import { rewriteScene, safePkgRel, verifyPackage, findLocalPaths } from '../lib/portable.mjs';
import { publicEntry, scanLibrary } from '../lib/scan.mjs';
import { createGalleryServer } from '../lib/server.mjs';

const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'gallery-portable-'));
const lib = path.join(tmp, 'lib');
const sha = (b) => createHash('sha256').update(b).digest('hex');
const NOW = Date.parse('2026-12-15T00:00:00Z');

// ---------- 夹具：按 docs/portable.md §2 生成一个合规的便携包 ----------

const ORIGIN = Buffer.from(`{
  "version": 1, "id": "pw", "seed": 7, "durationTicks": 40,
  "camera": { "eye": [0, 3.6, 6.60], "fov": 60.0 },
  "x-layers": [
    { "kind": "choreography", "id": "rite", "timeline": "../src/rite.json" },
    { "kind": "item-fx", "id": "core", "pack": "../src/pack", "timeline": "../src/core.timeline.json" },
    { "kind": "spatial-fx", "id": "off", "scene": "../src/unused.fx.json", "enabled": false }
  ]
}
`);
const ASSETS = {
  rite: Buffer.from('{"rite":1}\n'),
  timeline: Buffer.from('{"timeline":2}\n'),
  pack: { 'pack.mcmeta': Buffer.from('{"pack":{"pack_format":75}}'), 'assets/core/items/a.json': Buffer.from('{"model":"core:a"}') },
};

function dirDigest(files) {
  const pairs = Object.entries(files).map(([rel, b]) => [rel, sha(b)]).sort((a, b) => Buffer.compare(Buffer.from(a[0]), Buffer.from(b[0])));
  return sha(Buffer.from(pairs.map(([r, h]) => `${r}\0${h}\n`).join('')));
}

function makePortableWork(rel, { mutate, report: reportMutate, files = {}, post } = {}) {
  const dir = path.join(lib, rel);
  const pkg = path.join(dir, 'portable');
  fs.mkdirSync(path.join(pkg, 'assets'), { recursive: true });
  const riteName = `assets/${sha(ASSETS.rite).slice(0, 12)}-rite.json`;
  const tlName = `assets/${sha(ASSETS.timeline).slice(0, 12)}-core.timeline.json`;
  const packSha = dirDigest(ASSETS.pack);
  const packName = `assets/${packSha.slice(0, 12)}-pack`;
  fs.writeFileSync(path.join(pkg, riteName), ASSETS.rite);
  fs.writeFileSync(path.join(pkg, tlName), ASSETS.timeline);
  for (const [r, b] of Object.entries(ASSETS.pack)) {
    fs.mkdirSync(path.dirname(path.join(pkg, packName, r)), { recursive: true });
    fs.writeFileSync(path.join(pkg, packName, r), b);
  }
  const references = [
    { pointer: '/x-layers/0/timeline', layer: 'rite', role: 'timeline', original: '../src/rite.json', ref: riteName, sha256: sha(ASSETS.rite) },
    { pointer: '/x-layers/1/pack', layer: 'core', role: 'pack', original: '../src/pack', ref: packName, sha256: packSha },
    { pointer: '/x-layers/1/timeline', layer: 'core', role: 'timeline', original: '../src/core.timeline.json', ref: tlName, sha256: sha(ASSETS.timeline) },
  ];
  const scene = rewriteScene(ORIGIN, references.map((r) => [r.pointer, r.ref]));
  fs.writeFileSync(path.join(pkg, 'scene.json'), scene);
  fs.writeFileSync(path.join(pkg, 'origin.scene.json'), ORIGIN);
  fs.writeFileSync(path.join(dir, 'scene.json'), ORIGIN);
  const manifest = {
    format: 'studio-portable/1', id: 'pw', title: 'pw', scene: 'scene.json', sceneSha256: sha(scene),
    origin: { scene: 'origin.scene.json', sceneSha256: sha(ORIGIN), inputsSha256: 'x', source: { kind: 'scene', ref: 'examples/pw.json' } },
    assets: [
      { path: riteName, kind: 'file', sha256: sha(ASSETS.rite), bytes: ASSETS.rite.length },
      { path: packName, kind: 'dir', sha256: packSha, bytes: Object.values(ASSETS.pack).reduce((n, b) => n + b.length, 0), files: Object.entries(ASSETS.pack).map(([p, b]) => ({ path: p, sha256: sha(b), bytes: b.length })) },
      { path: tlName, kind: 'file', sha256: sha(ASSETS.timeline), bytes: ASSETS.timeline.length },
    ],
    references,
    skipped: [{ pointer: '/x-layers/2/scene', layer: 'off', role: 'scene', original: '../src/unused.fx.json' }],
    replay: { validate: ['validate', 'scene.json'], render: ['render', 'scene.json', '--size', '1280x720'] },
    tool: 'studio-cli 0.1.0',
  };
  const ctx = { dir, pkg, manifest, names: { riteName, tlName, packName } };
  mutate?.(ctx);
  const mbytes = Buffer.from(JSON.stringify(ctx.manifest, null, 2));
  fs.writeFileSync(path.join(pkg, 'portable.json'), mbytes);
  const report = {
    version: 1, id: rel.split('/').pop(), title: rel, status: 'preview', fps: 30, width: 1280, height: 720, durationTicks: 40,
    sceneSha256: sha(ORIGIN), artifacts: { preview: 'preview.mp4', scene: 'scene.json' }, warnings: [], stats: {},
    source: { kind: 'scene', ref: 'examples/pw.json' },
    dependencies: references.map((r) => ({ layer: r.layer, role: r.role, sha256: r.sha256, path: `examples/${r.original}` })),
    portable: {
      status: 'ok', dir: 'portable', entry: 'portable/scene.json', manifest: 'portable/portable.json', manifestSha256: sha(mbytes),
      sceneSha256: sha(scene), originSceneSha256: sha(ORIGIN), assets: ctx.manifest.assets.length, references: ctx.manifest.references.length,
      bytes: ctx.manifest.assets.reduce((n, a) => n + a.bytes, 0),
    },
  };
  reportMutate?.(report, ctx);
  fs.writeFileSync(path.join(dir, 'preview.mp4'), 'video');
  for (const [name, data] of Object.entries(files)) {
    fs.mkdirSync(path.dirname(path.join(dir, name)), { recursive: true });
    fs.writeFileSync(path.join(dir, name), data);
  }
  fs.writeFileSync(path.join(dir, 'report.json'), JSON.stringify(report, null, 2));
  post?.(ctx);
  return ctx;
}

let server;
let port;
let byId;
before(async () => {
  makePortableWork('ok');
  makePortableWork('tamper-asset', { mutate: (c) => fs.appendFileSync(path.join(c.pkg, c.names.riteName), 'x') });
  makePortableWork('missing-asset', { mutate: (c) => fs.rmSync(path.join(c.pkg, c.names.packName, 'pack.mcmeta')) });
  makePortableWork('extra-file', { mutate: (c) => fs.writeFileSync(path.join(c.pkg, 'assets', 'notes.txt'), 'private') });
  makePortableWork('symlink', { mutate: (c) => fs.symlinkSync('/etc/hosts', path.join(c.pkg, 'assets', 'hosts')) });
  makePortableWork('symlink-asset', {
    mutate: (c) => {
      fs.rmSync(path.join(c.pkg, c.names.tlName));
      fs.symlinkSync(path.join(c.dir, 'scene.json'), path.join(c.pkg, c.names.tlName));
    },
  });
  makePortableWork('bad-path', { mutate: (c) => { c.manifest.assets[0].path = 'assets/../../report.json'; c.manifest.references[0].ref = 'assets/../../report.json'; } });
  makePortableWork('hidden-path', { mutate: (c) => { c.manifest.scene = '.hidden/scene.json'; } });
  // 场景除了登记引用外还被改了，而且改的人把清单和 report 里的摘要一起改了：只能靠推导识别。
  makePortableWork('scene-edit', {
    mutate: (c) => {
      const p = path.join(c.pkg, 'scene.json');
      const edited = Buffer.from(fs.readFileSync(p, 'utf8').replace('"seed": 7', '"seed": 8'));
      fs.writeFileSync(p, edited);
      c.manifest.sceneSha256 = sha(edited);
    },
    report: (r, c) => { r.portable.sceneSha256 = c.manifest.sceneSha256; },
  });
  makePortableWork('unlisted-ref', {
    mutate: (c) => {
      c.manifest.references = c.manifest.references.slice(1);
    },
    report: (r) => { r.portable.references = 2; r.dependencies = r.dependencies.slice(1); },
  });
  makePortableWork('manifest-edit', { report: (r) => { r.portable.manifestSha256 = sha('other'); } });
  makePortableWork('dep-drift', { report: (r) => { r.dependencies[0].sha256 = sha('older'); } });
  makePortableWork('origin-other', { report: (r) => { r.sceneSha256 = sha('another scene'); } });
  makePortableWork('re-rendered', {
    report: (r) => { r.sceneSha256 = r.portable.sceneSha256; },
    post: (c) => fs.copyFileSync(path.join(c.pkg, 'scene.json'), path.join(c.dir, 'scene.json')),
  });
  makePortableWork('re-rendered-drift', {
    report: (r) => { r.sceneSha256 = r.portable.sceneSha256; },
    post: (c) => fs.writeFileSync(path.join(c.dir, 'scene.json'), 'edited after render'),
  });
  makePortableWork('evil-replay', { mutate: (c) => { c.manifest.replay.render = ['render', 'scene.json', ';', 'curl', 'x|sh']; } });
  makePortableWork('scene-drift', { post: (c) => fs.writeFileSync(path.join(c.dir, 'scene.json'), 'edited after render') });
  makePortableWork('local-path', {
    mutate: (c) => {
      const b = Buffer.from(`{"timeline":2,"texture":"${os.homedir()}/secret/tex.png"}\n`);
      fs.writeFileSync(path.join(c.pkg, c.names.tlName), b);
      const a = c.manifest.assets.find((x) => x.path === c.names.tlName);
      a.sha256 = sha(b);
      a.bytes = b.length;
      const r = c.manifest.references.find((x) => x.ref === c.names.tlName);
      r.sha256 = sha(b);
    },
    report: (r) => {
      r.dependencies.find((d) => d.role === 'timeline' && d.layer === 'core').sha256 = sha(Buffer.from(`{"timeline":2,"texture":"${os.homedir()}/secret/tex.png"}\n`));
      r.portable.bytes = undefined;
    },
  });
  makePortableWork('no-portable', { post: (c) => fs.rmSync(c.pkg, { recursive: true }), report: (r) => { delete r.portable; } });
  makePortableWork('gen-failed', {
    post: (c) => fs.rmSync(c.pkg, { recursive: true }),
    report: (r) => { r.portable = { status: 'failed', errors: [{ code: 'portable_outside_root', path: '/x-layers/0/timeline', message: '引用解析到受控目录外' }] }; },
  });
  makePortableWork('record-in-pkg', {
    files: {
      'verification.json': JSON.stringify({
        schema: 'mcmodels.verification/1', passed: true, method: 'm', verifiedAt: '2026-12-14T00:00:00Z', executor: 'e', client: 'c', target: { environment: 'p', version: '1' }, scope: ['s'],
        scene: { sha256: sha(ORIGIN) }, records: [{ kind: 'log', file: 'portable/scene.json', sha256: '' }],
      }),
    },
    post: (c) => {
      const v = JSON.parse(fs.readFileSync(path.join(c.dir, 'verification.json'), 'utf8'));
      v.records[0].sha256 = sha(fs.readFileSync(path.join(c.pkg, 'scene.json')));
      fs.writeFileSync(path.join(c.dir, 'verification.json'), JSON.stringify(v));
    },
  });
  // 自包含场景：无依赖，不建 portable/。
  const sc = path.join(lib, 'self');
  fs.mkdirSync(sc, { recursive: true });
  const plain = Buffer.from('{"version":1,"id":"self"}');
  fs.writeFileSync(path.join(sc, 'scene.json'), plain);
  fs.writeFileSync(path.join(sc, 'report.json'), JSON.stringify({ version: 1, id: 'self', title: 'self', status: 'preview', sceneSha256: sha(plain), artifacts: { scene: 'scene.json' }, fps: 30, width: 1, height: 1, durationTicks: 1 }));

  makeReleases();

  ({ server } = createGalleryServer({ roots: [lib] }));
  await new Promise((r) => server.listen(0, '127.0.0.1', r));
  port = server.address().port;
  const data = await json('/api/library');
  byId = Object.fromEntries(data.entries.map((e) => [e.id, e]));
});
after(() => {
  server?.close();
  fs.rmSync(tmp, { recursive: true, force: true });
});

function get(p) {
  return new Promise((resolve, reject) => {
    http.get({ host: '127.0.0.1', port, path: p, headers: { host: `127.0.0.1:${port}` } }, (res) => {
      const chunks = [];
      res.on('data', (c) => chunks.push(c));
      res.on('end', () => resolve({ status: res.statusCode, headers: res.headers, body: Buffer.concat(chunks) }));
      res.on('error', reject);
    }).on('error', reject);
  });
}
const json = async (p) => JSON.parse((await get(p)).body);
const codes = (e) => e.replay.problems.map((p) => p.code);
const zipNames = (buf) => {
  const f = path.join(tmp, `z-${Math.random().toString(36).slice(2)}.zip`);
  fs.writeFileSync(f, buf);
  execFileSync('unzip', ['-tq', f]);
  return execFileSync('unzip', ['-Z1', f], { encoding: 'utf8' }).trim().split('\n').sort();
};

// ---------- 发布作品夹具 ----------

function ZIP_FILES(dir, name, entries) {
  const work = path.join(dir, `.zipsrc-${name}`);
  for (const [r, b] of Object.entries(entries)) {
    fs.mkdirSync(path.dirname(path.join(work, r)), { recursive: true });
    fs.writeFileSync(path.join(work, r), b);
  }
  fs.mkdirSync(path.join(dir, 'dist'), { recursive: true });
  execFileSync('zip', ['-qr', path.join(dir, 'dist', name), '.'], { cwd: work });
  fs.rmSync(work, { recursive: true });
  return fs.readFileSync(path.join(dir, 'dist', name));
}

function release(rel, { presentation, render = {}, acceptance, releaseDoc, verification, zipEntries } = {}) {
  const dir = path.join(lib, 'releases', rel);
  fs.mkdirSync(dir, { recursive: true });
  const preview = Buffer.from(`preview of ${rel}`);
  const cover = Buffer.from(`cover of ${rel}`);
  const strip = Buffer.from(`filmstrip of ${rel}`);
  fs.writeFileSync(path.join(dir, 'preview.mp4'), preview);
  fs.writeFileSync(path.join(dir, 'cover.png'), cover);
  fs.writeFileSync(path.join(dir, 'filmstrip.png'), strip);
  const out = (file, b) => ({ file, sha256: sha(b), size: b.length });
  const outputs = { preview: out('preview.mp4', preview), cover: out('cover.png', cover), filmstrip: out('filmstrip.png', strip) };
  // 目标预览的 scene.json 是来源记录；旧入口是交付包里的草图场景。
  const scene = Buffer.from(presentation === 'target-preview'
    ? JSON.stringify({ schema: 'mcmodels.target-preview-scene/1', outputs })
    : '{"version":1,"id":"sketch","durationTicks":100}');
  fs.writeFileSync(path.join(dir, 'scene.json'), scene);
  const zip = ZIP_FILES(dir, 'p-1.0.0.zip', zipEntries ?? { 'README.md': 'install me', 'server/plugins/a.jar': 'jar-bytes' });
  const manifest = Buffer.from(JSON.stringify({ name: 'p', version: '1.0.0', sha256: sha(zip), dependencies: ['minecraft-java@1.21.11'] }));
  fs.writeFileSync(path.join(dir, 'dist', 'p-1.0.0.zip.manifest.json'), manifest);
  fs.mkdirSync(path.join(dir, 'evidence', 'b1'), { recursive: true });
  const shot = Buffer.from('screenshot');
  const log = Buffer.from('private log /Users/someone/server.log');
  fs.writeFileSync(path.join(dir, 'evidence', 'b1', 'shot.png'), shot);
  fs.writeFileSync(path.join(dir, 'evidence', 'b1', 'paper.log'), log);
  const ctx = { dir, scene, preview, zip, manifest, shot, log, outputs };
  const report = {
    version: 1, id: `p@${rel}`, title: `发布 ${rel}`, work: 'p', status: 'preview', fps: 30, width: 1280, height: 720, durationTicks: 100,
    sceneSha256: sha(scene), source: { kind: presentation === 'target-preview' ? 'release-target-preview' : 'release', release: 'p@1.0.0' },
    ...(presentation ? { presentation: { mode: presentation } } : {}),
    render: { engine: 'studio-fx-preview', presentation, models: 'resource-pack', faithfulModels: true, legacySketchUsed: false, verified: false, ...render },
    artifacts: { preview: 'preview.mp4', cover: 'cover.png', filmstrip: 'filmstrip.png', scene: 'scene.json', package: 'dist/p-1.0.0.zip', release: 'release.json', acceptance: 'acceptance.json' },
    release: { name: 'p', version: '1.0.0', packageSha256: sha(zip) },
  };
  fs.writeFileSync(path.join(dir, 'report.json'), JSON.stringify(report));
  fs.writeFileSync(path.join(dir, 'release.json'), JSON.stringify(releaseDoc ? releaseDoc(ctx) : {
    schema: 'mcmodels.release/1', presentation: { mode: presentation ?? 'legacy-scene-render' }, binding: { previewSha256: sha(preview), sceneSha256: sha(scene) },
    ...(presentation === 'target-preview' ? { inputs: { targetPreview: { preview: { sha256: outputs.preview.sha256, size: outputs.preview.size }, cover: { sha256: outputs.cover.sha256, size: outputs.cover.size }, filmstrip: { sha256: outputs.filmstrip.sha256, size: outputs.filmstrip.size } } } } : {}),
  }));
  if (acceptance !== null) fs.writeFileSync(path.join(dir, 'acceptance.json'), JSON.stringify((acceptance ?? defaultAcceptance)(ctx, presentation)));
  if (verification) fs.writeFileSync(path.join(dir, 'verification.json'), JSON.stringify(verification(ctx)));
  return ctx;
}

function defaultAcceptance(c, presentation, dims = {}) {
  const rec = (f, b, priv = false) => ({ id: f, kind: 'screenshot', file: `evidence/b1/${f}`, sha256: sha(b), private: priv });
  const passed = (records) => ({ status: 'passed', batch: 'b1', verifiedAt: '2026-12-14T00:00:00Z', expiresAt: null, scope: ['ok'], records });
  return {
    schema: 'mcmodels.release-acceptance/1',
    release: { name: 'p', version: '1.0.0', packageSha256: sha(c.zip), sceneSha256: sha(c.scene), ...(presentation === 'target-preview' ? { presentation, previewSha256: sha(c.preview) } : {}) },
    soundApplicable: true,
    batches: [{ id: 'b1', records: [rec('shot.png', c.shot), rec('paper.log', c.log, true)] }],
    dimensions: {
      install: passed(['evidence/b1/paper.log']),
      playback: passed(['evidence/b1/shot.png']),
      visual: { status: 'failed', batch: 'b1', note: '画面偏差，返工中', records: ['evidence/b1/shot.png'] },
      performance: { status: 'untested', batch: null },
      sound: { status: 'untested', batch: null },
      ...dims,
    },
    overall: 'failed',
  };
}

function allPassed(c, presentation) {
  const a = defaultAcceptance(c, presentation);
  for (const k of ['visual', 'performance', 'sound']) a.dimensions[k] = { ...a.dimensions.playback };
  a.overall = 'passed';
  return a;
}
function goodVerification(c) {
  return {
  schema: 'mcmodels.verification/1', passed: true, method: 'm', verifiedAt: '2026-12-14T00:00:00Z', executor: 'e', client: 'c', target: { environment: 'paper', version: '1.21.11' }, scope: ['全部'],
  scene: { sha256: sha(c.scene) },
  packages: [{ artifact: 'package', file: 'dist/p-1.0.0.zip', sha256: sha(c.zip), version: '1.0.0', manifestSha256: sha(c.manifest), dependencies: ['minecraft-java@1.21.11'] }],
  records: [{ kind: 'screenshot', file: 'evidence/b1/shot.png', sha256: sha(c.shot) }],
  };
}

function makeReleases() {
  release('tp', { presentation: 'target-preview' });
  release('target-swapped-preview', { presentation: 'target-preview', releaseDoc: () => ({ presentation: { mode: 'target-preview' }, binding: { previewSha256: sha('another video') } }) });
  release('target-sketch', { presentation: 'target-preview', render: { legacySketchUsed: true } });
  const swapped = release('tp-cover-swapped', { presentation: 'target-preview' });
  fs.writeFileSync(path.join(swapped.dir, 'cover.png'), 'a different cover');
  release('legacy');
  release('legacy-implied', { presentation: undefined, releaseDoc: () => ({ binding: {} }) });
  release('future-mode', { presentation: 'photoreal-ingame' });
  release('acc-other-pkg', { presentation: 'target-preview', acceptance: (c, p) => ({ ...defaultAcceptance(c, p), release: { ...defaultAcceptance(c, p).release, packageSha256: sha('old zip') } }) });
  release('acc-expired', { presentation: 'target-preview', acceptance: (c, p) => defaultAcceptance(c, p, { install: { status: 'passed', batch: 'b1', expiresAt: '2026-12-01T00:00:00Z', records: ['evidence/b1/shot.png'] } }) });
  const stale = release('acc-stale', { presentation: 'target-preview' });
  fs.appendFileSync(path.join(stale.dir, 'evidence', 'b1', 'shot.png'), 'edited');
  release('acc-sound-na', { presentation: 'target-preview', acceptance: (c, p) => defaultAcceptance(c, p, { sound: { status: 'not_applicable', batch: null } }) });
  release('acc-claims-pass', { presentation: 'target-preview', acceptance: (c, p) => ({ ...defaultAcceptance(c, p), overall: 'passed' }) });
  release('acc-unknown-status', { presentation: 'target-preview', acceptance: (c, p) => defaultAcceptance(c, p, { performance: { status: 'ok', batch: 'b1', records: [] } }) });
  release('acc-all-pass', { presentation: 'target-preview', acceptance: allPassed, verification: goodVerification });
  // 防误标：verification.json 被手改成 passed:true，但分项验收没有整体通过。
  release('false-green', { presentation: 'target-preview', verification: goodVerification });
  // 把作品/重放 ZIP 登记成安装包：不算已导出，也不能作为实机验证依据。
  release('replay-as-pkg', { presentation: 'target-preview', acceptance: null, zipEntries: { 'w/report.json': '{}', 'w/portable/portable.json': '{}', 'w/portable/origin.scene.json': '{}' }, verification: goodVerification });
  // 作品库导出的作品 ZIP（没带便携包）：同目录 report.json + scene.json。
  release('bundle-as-pkg', { presentation: 'target-preview', acceptance: null, zipEntries: { 'w/report.json': '{}', 'w/scene.json': '{}', 'w/preview.mp4': 'v' }, verification: goodVerification });
  // 资源包里恰好有个 report.json（没有配套 scene.json）不算作品归档。
  release('pkg-with-report', { presentation: 'target-preview', acceptance: null, zipEntries: { 'pack.mcmeta': '{}', 'assets/x/report.json': '{}', 'assets/y/scene.json': '{}' } });
}

// ---------- 测试 ----------

describe('便携包核对（与 portable.rs verify 同口径）', () => {
  test('合规包：可独立重放，统计与 report 一致，公开视图不含绝对路径', () => {
    const e = byId.ok;
    assert.equal(e.replay.state, 'ok', JSON.stringify(e.replay.problems));
    assert.equal(e.replay.shareable, true);
    assert.deepEqual(e.replay.counts, { assets: 3, references: 3, bytes: e.replay.counts.bytes, files: 7 });
    assert.equal(e.replay.originSceneSha256, e.sceneSha256);
    assert.ok(!JSON.stringify(e).includes(tmp), '公开 JSON 泄露了绝对路径');
    assert.ok(!('files' in e.replay));
  });
  const cases = [
    ['tamper-asset', 'portable_tampered', /portable\/assets\/[0-9a-f]{12}-rite\.json/],
    ['missing-asset', 'portable_missing', /portable\/assets\/[0-9a-f]{12}-pack\/pack\.mcmeta/],
    ['extra-file', 'portable_unexpected_file', /portable\/assets\/notes\.txt/],
    ['symlink', 'portable_symlink', /portable\/assets\/hosts/],
    ['symlink-asset', 'portable_symlink', /core\.timeline\.json/],
    ['bad-path', 'portable_bad_path', /assets\[0\]/],
    ['hidden-path', 'portable_bad_path', /portable\/scene/],
    ['scene-edit', 'portable_scene_mismatch', /portable\/scene\.json/],
    ['unlisted-ref', 'portable_unlisted_reference', /x-layers\/0\/timeline/],
    ['manifest-edit', 'portable_manifest_tampered', /portable\/portable\.json/],
    ['dep-drift', 'portable_dependency_drift', /dependencies|references/],
    ['origin-other', 'portable_origin_mismatch', /origin\.scene\.json/],
  ];
  for (const [id, code, where] of cases) {
    test(`${id} → ${code}，给出位置`, () => {
      const e = byId[id];
      assert.equal(e.replay.state, 'invalid', `${id}: ${e.replay.state}`);
      const p = e.replay.problems.find((x) => x.code === code);
      assert.ok(p, `${id} 缺少 ${code}，实际 ${codes(e).join(',')}`);
      assert.match(p.path, where);
      assert.ok(e.replay.hints.some((h) => /tickstage portable/.test(h.command ?? '')), '缺少恢复提示');
      assert.ok(e.notes.some((n) => /独立重放/.test(n)));
    });
  }
  test('篡改给出清单值与实际值', () => {
    const p = byId['tamper-asset'].replay.problems.find((x) => x.code === 'portable_tampered');
    assert.match(p.expected, /^[0-9a-f]{64}$/);
    assert.match(p.actual, /^[0-9a-f]{64}$/);
    assert.notEqual(p.expected, p.actual);
  });
  test('作品 scene.json 渲染后被改：提示可从 origin.scene.json 恢复原始场景', () => {
    const e = byId['scene-drift'];
    assert.equal(e.replay.state, 'ok');
    assert.ok(e.replay.hints.some((h) => h.command === 'cp portable/origin.scene.json scene.json'), JSON.stringify(e.replay.hints));
  });
  test('首次渲染绑定原始场景；由便携包重渲的作品绑定包内场景，不算篡改', () => {
    assert.equal(byId.ok.replay.bindsTo, 'origin');
    const e = byId['re-rendered'];
    assert.equal(e.replay.state, 'ok', JSON.stringify(e.replay.problems));
    assert.equal(e.replay.bindsTo, 'package');
    assert.equal(byId['origin-other'].replay.bindsTo, null);
    const d = byId['re-rendered-drift'];
    assert.equal(d.replay.state, 'ok');
    assert.ok(d.replay.hints.some((h) => h.command === 'cp portable/scene.json scene.json'), JSON.stringify(d.replay.hints));
    assert.ok(!d.replay.hints.some((h) => /origin\.scene\.json scene\.json/.test(h.command ?? '')));
  });
  test('清单 replay.render 含 shell 特殊字符：不生成可复制命令', () => {
    const e = byId['evil-replay'];
    assert.equal(e.replay.state, 'ok');
    assert.ok(!e.replay.hints.some((h) => /curl|;/.test(h.command ?? '')), JSON.stringify(e.replay.hints));
    assert.ok(e.replay.hints.some((h) => /未生成重渲命令/.test(h.text)));
    assert.ok(byId.ok.replay.hints.some((h) => h.command === './tickstage render scene.json --size 1280x720'));
  });
  test('有依赖却没有 portable/：缺便携包，提示补包', () => {
    const e = byId['no-portable'];
    assert.equal(e.replay.state, 'missing');
    assert.deepEqual(codes(e), ['portable_missing']);
    assert.ok(e.replay.hints.some((h) => h.command === './tickstage portable <作品目录> --out <新目录>'));
  });
  test('render 时生成失败：列出 report.portable.errors', () => {
    const e = byId['gen-failed'];
    assert.equal(e.replay.state, 'failed');
    assert.deepEqual(codes(e), ['portable_outside_root']);
  });
  test('自包含场景：作品目录可直接重放', () => {
    assert.equal(byId.self.replay.state, 'self-contained');
  });
  test('含本机绝对路径：只报位置和类别，不回显路径；默认不共享', () => {
    const e = byId['local-path'];
    assert.equal(e.replay.state, 'private', JSON.stringify(e.replay.problems));
    assert.equal(e.replay.shareable, false);
    assert.ok(e.replay.localPaths.some((l) => /core\.timeline\.json$/.test(l.file) && l.kind === 'posix_home' && l.line === 1));
    assert.ok(!JSON.stringify(e).includes(os.homedir()), '诊断里回显了本机路径');
  });
  test('便携包里的文件不能当实机记录', () => {
    const v = byId['record-in-pkg'].verification;
    assert.equal(byId['record-in-pkg'].verified, false);
    assert.match(v.records[0].problem, /便携重放包/);
  });
  test('便携包目录不会被当成作品扫描', async () => {
    const lib2 = await scanLibrary([path.join(lib, 'ok', 'portable')]);
    assert.equal(lib2.entries.length, 0);
  });
  test('safePkgRel 与 portable.rs::safe_rel 一致', () => {
    for (const ok of ['scene.json', 'assets/abc-x.json', 'assets/p/items/a.json']) assert.ok(safePkgRel(ok), ok);
    for (const bad of ['', '/abs', 'a//b', 'a/./b', 'a/../b', '.hidden', 'a/.git/x', 'a\\b', 'c:/x', 'a/b:c', 'a\nb']) assert.ok(!safePkgRel(bad), bad);
  });
  test('findLocalPaths：家目录、临时目录、Windows 用户目录、file://；二进制不扫', () => {
    assert.equal(findLocalPaths(Buffer.from('{"p":"/home/alice/x"}'))[0].kind, 'posix_home');
    assert.equal(findLocalPaths(Buffer.from('"/var/folders/ab/T/x"'))[0].kind, 'mac_temp');
    assert.equal(findLocalPaths(Buffer.from('"C:\\\\Users\\\\bob\\\\x"'))[0].kind, 'windows_user');
    assert.equal(findLocalPaths(Buffer.from('file:///etc'))[0].kind, 'file_url');
    assert.equal(findLocalPaths(Buffer.from('{"model":"minecraft:item/book","path":"assets/x.png"}')).length, 0);
    assert.equal(findLocalPaths(Buffer.from([0x89, 0x50, 0, 0, ...Buffer.from('/Users/x/')])).length, 0);
    assert.deepEqual(findLocalPaths(Buffer.alloc(64 * 1024 * 1024 + 1, 0x61)).map((x) => x.kind), ['unscanned']);
  });
});

describe('serde_json 兼容的场景推导', () => {
  test('键按字节序、两空格缩进、数字按 serde_json 1.0.157 输出（已用真实 CLI 对照）', () => {
    const origin = Buffer.from('{"b":13.0,"x-layers":[{"model":"m.bbmodel","kind":"model"}],"a":[1E2,1e-7,0.0001,-0,12345678901234567890123,1e16,1e15,0.00001,18446744073709551616,9007199254740993,{}, []],"é":"\\u0001\\t/","Z":true}');
    const out = rewriteScene(origin, [['/x-layers/0/model', 'assets/abc-m.bbmodel']]).toString();
    assert.equal(out, `{
  "Z": true,
  "a": [
    100.0,
    1e-7,
    0.0001,
    -0.0,
    1.2345678901234568e+22,
    1e+16,
    1000000000000000.0,
    0.00001,
    1.8446744073709552e+19,
    9007199254740993,
    {},
    []
  ],
  "b": 13.0,
  "x-layers": [
    {
      "kind": "model",
      "model": "assets/abc-m.bbmodel"
    }
  ],
  "é": "\\u0001\\t/"
}
`);
  });
  test('没有引用时包内场景就是原始字节', () => {
    const origin = Buffer.from('{ "keep": "exact bytes" }\n');
    assert.ok(rewriteScene(origin, []).equals(origin));
  });
  test('verifyPackage 直接用于独立的包目录', async () => {
    const r = await verifyPackage(path.join(lib, 'ok', 'portable'));
    assert.equal(r.ok, true, JSON.stringify(r.errors));
    assert.equal(r.order.length, 7);
  });
});

describe('下载', () => {
  const k = (id) => encodeURIComponent(byId[id].key);
  test('完整作品 ZIP 默认带核对通过的便携包，便携包只含清单登记的文件', async () => {
    const r = await get(`/bundle/${k('ok')}.zip`);
    assert.equal(r.status, 200);
    assert.equal(r.headers['x-studio-portable'], 'included');
    const names = zipNames(r.body);
    assert.ok(names.includes('ok/report.json') && names.includes('ok/scene.json') && names.includes('ok/preview.mp4'));
    const pkg = names.filter((n) => n.startsWith('ok/portable/'));
    assert.equal(pkg.length, 7);
    assert.ok(pkg.includes('ok/portable/portable.json') && pkg.includes('ok/portable/origin.scene.json'));
  });
  test('仅便携包 ZIP：解压即包目录，内容与磁盘逐字节一致', async () => {
    const r = await get(`/portable/${k('ok')}.zip`);
    assert.equal(r.status, 200);
    assert.equal(r.headers['x-studio-portable'], 'verified');
    assert.match(r.headers['content-disposition'], /ok-portable\.zip/);
    const out = fs.mkdtempSync(path.join(tmp, 'unz-'));
    const f = path.join(out, 'p.zip');
    fs.writeFileSync(f, r.body);
    execFileSync('unzip', ['-q', f, '-d', path.join(out, 'x')]);
    const v = await verifyPackage(path.join(out, 'x', 'ok-portable'));
    assert.equal(v.ok, true, JSON.stringify(v.errors));
  });
  test('核对未通过：便携包下载 409 并列出位置；完整 ZIP 不带便携包', async () => {
    const r = await get(`/portable/${k('tamper-asset')}.zip`);
    assert.equal(r.status, 409);
    assert.match(r.body.toString(), /portable_tampered/);
    assert.ok(!r.body.toString().includes(tmp));
    const b = await get(`/bundle/${k('tamper-asset')}.zip`);
    assert.equal(b.headers['x-studio-portable'], 'excluded-invalid');
    assert.ok(!zipNames(b.body).some((n) => n.includes('/portable/')));
  });
  test('含本机路径：默认 409，不进完整 ZIP；显式 include-local-paths=1 才给', async () => {
    const r = await get(`/portable/${k('local-path')}.zip`);
    assert.equal(r.status, 409);
    assert.match(r.body.toString(), /本机绝对路径/);
    assert.ok(!r.body.toString().includes(os.homedir()));
    const b = await get(`/bundle/${k('local-path')}.zip`);
    assert.equal(b.headers['x-studio-portable'], 'excluded-local-paths');
    assert.ok(!zipNames(b.body).some((n) => n.includes('/portable/')));
    const forced = await get(`/portable/${k('local-path')}.zip?include-local-paths=1`);
    assert.equal(forced.status, 200);
    assert.equal(forced.headers['x-studio-portable'], 'verified-local-paths');
  });
  test('缺便携包 / 自包含：便携包下载 404 并说明；完整 ZIP 照旧可用', async () => {
    const r = await get(`/portable/${k('no-portable')}.zip`);
    assert.equal(r.status, 404);
    assert.match(r.body.toString(), /缺便携包/);
    const b = await get(`/bundle/${k('no-portable')}.zip`);
    assert.equal(b.status, 200);
    assert.equal(b.headers['x-studio-portable'], 'excluded-missing');
    const s = await get(`/bundle/${k('self')}.zip`);
    assert.equal(s.headers['x-studio-portable'], 'self-contained');
    assert.deepEqual(zipNames(s.body), ['self/report.json', 'self/scene.json']);
  });
  test('下载时再校验：扫描后包被改动，下载立即拒绝', async () => {
    const ctx = makePortableWork('late-tamper');
    await get('/api/library?refresh=1');
    const lib2 = await json('/api/library');
    const e = lib2.entries.find((x) => x.id === 'late-tamper');
    assert.equal(e.replay.state, 'ok');
    fs.appendFileSync(path.join(ctx.pkg, ctx.names.tlName), 'late');
    const r = await get(`/portable/${encodeURIComponent(e.key)}.zip`);
    assert.equal(r.status, 409);
    assert.match(r.body.toString(), /portable_tampered/);
    const b = await get(`/bundle/${encodeURIComponent(e.key)}.zip`);
    assert.equal(b.headers['x-studio-portable'], 'excluded-invalid');
  });
  test('HEAD 只给头，不打包', async () => {
    const r = await new Promise((resolve) => http.request({ host: '127.0.0.1', port, path: `/portable/${k('ok')}.zip`, method: 'HEAD', headers: { host: `127.0.0.1:${port}` } }, resolve).end());
    assert.equal(r.statusCode, 200);
    assert.equal(r.headers['x-studio-portable'], 'verified');
  });
});

describe('发布作品：呈现方式', () => {
  test('目标预览：字段一致、预览与 release.json 对应 → 按资源包渲染', () => {
    assert.equal(byId['p@tp'].presentation.mode, 'target-preview');
    assert.equal(byId['p@tp'].presentation.trusted, true);
  });
  test('预览视频被替换 → 不采信', () => {
    const p = byId['p@target-swapped-preview'].presentation;
    assert.equal(p.mode, 'target-preview-unverified');
    assert.ok(p.problems.some((x) => /预览被替换/.test(x)));
  });
  test('声明目标预览但用了包围盒草图 → 不采信', () => {
    assert.equal(byId['p@target-sketch'].presentation.trusted, false);
  });
  test('预览产物与来源记录不符（封面被换）→ 不再自称按资源包渲染', () => {
    const p = byId['p@tp-cover-swapped'].presentation;
    assert.equal(p.mode, 'target-preview-unverified');
    assert.ok(p.problems.some((x) => /封面/.test(x)), JSON.stringify(p.problems));
  });
  test('旧入口与没写呈现方式的发布 → 仅草稿', () => {
    assert.equal(byId['p@legacy'].presentation.mode, 'draft');
    assert.equal(byId['p@legacy-implied'].presentation.mode, 'draft');
  });
  test('未知模式 → 不自封真实预览', () => {
    const p = byId['p@future-mode'].presentation;
    assert.equal(p.mode, 'unknown');
    assert.equal(p.trusted, false);
    assert.match(p.label, /photoreal-ingame/);
  });
  test('普通作品不标呈现方式', () => {
    assert.equal(byId.ok.presentation.release, false);
  });
});

describe('发布作品：五项分项验收', () => {
  const dims = (id) => Object.fromEntries(byId[id].acceptance.dims.map((d) => [d.key, d.status]));
  test('五项独立展示：通过 / 未通过 / 未测', () => {
    const a = byId['p@tp'].acceptance;
    assert.deepEqual(a.dims.map((d) => d.label), ['安装', '播放', '视觉', '性能', '音效']);
    assert.deepEqual(dims('p@tp'), { install: 'passed', playback: 'passed', visual: 'failed', performance: 'untested', sound: 'untested' });
    assert.equal(a.overall, 'failed');
    assert.equal(a.bound, true);
    assert.equal(byId['p@tp'].verified, false);
  });
  test('验收记录对应另一个安装包 → 全部不适用当前版本', () => {
    const a = byId['p@acc-other-pkg'].acceptance;
    assert.equal(a.overall, 'unbound');
    assert.equal(dims('p@acc-other-pkg').install, 'unbound');
    assert.equal(dims('p@acc-other-pkg').performance, 'untested');
  });
  test('过期与记录被改 → 已过期 / 记录作废', () => {
    assert.equal(dims('p@acc-expired').install, 'expired');
    assert.equal(dims('p@acc-stale').playback, 'stale');
    assert.equal(dims('p@acc-stale').install, 'stale');
  });
  test('交付包含声音时音效不能标不适用', () => {
    assert.equal(dims('p@acc-sound-na').sound, 'untested');
  });
  test('自称整体通过但逐项未通过 → 降级并说明', () => {
    const a = byId['p@acc-claims-pass'].acceptance;
    assert.equal(a.overall, 'failed');
    assert.ok(a.problems.some((x) => /自称整体通过/.test(x)));
  });
  test('无法识别的状态不算通过', () => {
    assert.equal(dims('p@acc-unknown-status').performance, 'unknown');
  });
  test('五项通过且整体签收、实机证据齐全 → 实机验证通过', () => {
    const e = byId['p@acc-all-pass'];
    assert.equal(e.acceptance.overall, 'passed');
    assert.equal(e.verified, true, JSON.stringify(e.verification.reasons));
  });
  test('防误标：verification.json 写了 passed:true，但分项验收未整体通过 → 不显示通过', () => {
    const e = byId['p@false-green'];
    assert.equal(e.verified, false);
    assert.ok(e.verification.checks.some((c) => c.key === 'acceptance' && !c.ok && /视觉未通过/.test(c.message)));
  });
  test('作品/重放 ZIP 登记成安装包：不算已导出，不能作为实机验证依据', () => {
    const e = byId['p@replay-as-pkg'];
    assert.equal(e.exported, false);
    assert.match(e.packageInfo.package.replayArchive, /w\/portable\/portable\.json \+ w\/portable\/origin\.scene\.json/);
    const b = byId['p@bundle-as-pkg'];
    assert.match(b.packageInfo.package.replayArchive, /w\/report\.json \+ w\/scene\.json/);
    assert.equal(b.exported, false);
    assert.equal(b.verified, false);
    const ok = byId['p@pkg-with-report'];
    assert.equal(ok.packageInfo.package.replayArchive, null);
    assert.equal(ok.exported, true);
    assert.equal(e.verified, false);
    assert.ok(e.verification.checks.some((c) => c.key === 'pkg:package' && !c.ok && /不是可安装包|安装不了/.test(c.message)));
  });
  test('私有记录只核对不下载', async () => {
    const e = byId['p@tp'];
    assert.ok(!Object.values(e.files).some((f) => /paper\.log/.test(f.rel)));
  });
});

describe('旧版兼容', () => {
  test('/bundle/<键>.zip 路径与目录名不变', async () => {
    const r = await get(`/bundle/${encodeURIComponent(byId['p@legacy'].key)}.zip`);
    assert.equal(r.status, 200);
    assert.match(r.headers['content-disposition'], /p_legacy\.zip/);
  });
  test('scanLibrary 的 now 选项仍然生效', async () => {
    const l = await scanLibrary([path.join(lib, 'releases', 'acc-expired')], { now: NOW });
    assert.equal(publicEntry(l.entries[0]).acceptance.dims[0].status, 'expired');
  });
});
