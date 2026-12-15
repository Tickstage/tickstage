// 有声作品（./studio render --audio）接入作品库：便携包的音效配置与音源核对、来源标记交叉核对、
// 本机原版声音不进分享包、预览被换只作废视觉。真实样例只读，先拷到 web/ 下点前缀的临时目录再改。
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import fs from 'node:fs';
import http from 'node:http';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { after, before, describe, test } from 'node:test';
import { hasSoundTrack } from '../lib/audio.mjs';
import { audioInputsSha256, verifyPackage } from '../lib/portable.mjs';
import { publicEntry, scanLibrary } from '../lib/scan.mjs';
import { createGalleryServer } from '../lib/server.mjs';

const WEB = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const OUT = path.resolve(WEB, '../out');
const CAL = path.join(OUT, 'acceptance/calibration-02.YXB4s4');
const STAR = path.join(CAL, 'original/layers-star-rite');
const ENSEMBLE = path.join(CAL, 'original/layers-ensemble');
const RING = path.join(CAL, '.qa/vanilla/minimal-ring');
const REL02 = path.join(OUT, 'acceptance/.release-02.ogdJBo/control');
const HAS = [STAR, ENSEMBLE, RING].every((d) => fs.existsSync(path.join(d, 'portable/portable.json')));
const NOW = Date.parse('2026-12-15T12:00:00Z');
const sha = (b) => createHash('sha256').update(b).digest('hex');

const tmp = fs.mkdtempSync(path.join(WEB, '.audio-test-'));
after(() => {
  if (path.dirname(tmp) === WEB && path.basename(tmp).startsWith('.audio-test-')) fs.rmSync(tmp, { recursive: true, force: true });
});
const lib = path.join(tmp, 'lib');

const editJson = (file, fn) => {
  const doc = JSON.parse(fs.readFileSync(file, 'utf8'));
  fn(doc);
  fs.writeFileSync(file, `${JSON.stringify(doc, null, 2)}\n`);
};
function copyWork(src, name, mutate) {
  const dst = path.join(lib, name);
  fs.cpSync(src, dst, { recursive: true });
  mutate?.(dst);
  return dst;
}
// 改清单后同步 report.portable.manifestSha256，只留下想测的那一类错误。
function rebindManifest(dir) {
  const m = fs.readFileSync(path.join(dir, 'portable/portable.json'));
  editJson(path.join(dir, 'report.json'), (r) => { r.portable.manifestSha256 = sha(m); });
}

// 本机原版作品：只取 minimal-ring 的报告、配置、场景、便携包（不含任何原版声音），
// 成品视频与 WAV 用原创的 star-rite 文件顶替，并把 report.audio.outputs 指向它们。
function makeLocalOnly(name, mutate) {
  const dst = path.join(lib, name);
  fs.mkdirSync(dst, { recursive: true });
  for (const f of ['report.json', 'scene.json', 'audio.json', 'audio.cues.json', 'preview.report.json', 'cover.png', 'filmstrip.png']) fs.copyFileSync(path.join(RING, f), path.join(dst, f));
  fs.cpSync(path.join(RING, 'portable'), path.join(dst, 'portable'), { recursive: true });
  fs.copyFileSync(path.join(STAR, 'preview.mp4'), path.join(dst, 'preview.mp4'));
  fs.copyFileSync(path.join(STAR, 'preview.wav'), path.join(dst, 'preview.wav'));
  editJson(path.join(dst, 'report.json'), (r) => {
    r.audio.outputs.preview.sha256 = sha(fs.readFileSync(path.join(dst, 'preview.mp4')));
    r.audio.outputs.wav.sha256 = sha(fs.readFileSync(path.join(dst, 'preview.wav')));
  });
  mutate?.(dst);
  return dst;
}

let server;
let port;
let byId = {};
const codes = (id) => byId[id].replay.problems.map((p) => p.code);
const audioCodes = (id) => byId[id].audio.problems.map((p) => p.code);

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
function unzipTo(body, name) {
  const out = fs.mkdtempSync(path.join(tmp, `unz-${name}-`));
  const f = path.join(out, 'z.zip');
  fs.writeFileSync(f, body);
  execFileSync('unzip', ['-q', f, '-d', path.join(out, 'x')]);
  return path.join(out, 'x');
}
const zipNames = (body, name) => {
  const out = fs.mkdtempSync(path.join(tmp, `ls-${name}-`));
  const f = path.join(out, 'z.zip');
  fs.writeFileSync(f, body);
  execFileSync('unzip', ['-tq', f]);
  return execFileSync('unzip', ['-Z1', f], { encoding: 'utf8' }).trim().split('\n').sort();
};
const k = (id) => encodeURIComponent(byId[id].key);

describe('有声作品（真实样例副本）', { skip: !HAS && '缺少 out/acceptance/calibration-02.YXB4s4 样例' }, () => {
  before(async () => {
    fs.mkdirSync(lib, { recursive: true });
    copyWork(STAR, 'star');
    copyWork(ENSEMBLE, 'ensemble');
    // 便携包里的坏件与未声明项
    copyWork(STAR, 'cfg-tamper', (d) => fs.appendFileSync(path.join(d, 'portable/audio.json'), ' '));
    copyWork(STAR, 'origin-cfg-tamper', (d) => fs.appendFileSync(path.join(d, 'portable/origin.audio.json'), ' '));
    copyWork(STAR, 'pack-tamper', (d) => fs.appendFileSync(path.join(d, 'portable/assets/0539c3ce306d-demo_pack/assets/studiodemo/sounds.json'), ' '));
    copyWork(STAR, 'pack-extra', (d) => fs.writeFileSync(path.join(d, 'portable/assets/0539c3ce306d-demo_pack/assets/studiodemo/extra.ogg'), 'x'));
    copyWork(STAR, 'cfg-missing', (d) => fs.unlinkSync(path.join(d, 'portable/origin.audio.json')));
    copyWork(STAR, 'cfg-rewritten', (d) => {
      // 改包内配置并同步清单摘要：配置不再等于“原始配置 + 登记改写”。
      const p = path.join(d, 'portable/audio.json');
      const b = Buffer.from(fs.readFileSync(p, 'utf8').replace('"seed": 0', '"seed": 4'));
      assert.notEqual(sha(b), sha(fs.readFileSync(p)), '样例配置里应有 seed');
      fs.writeFileSync(p, b);
      editJson(path.join(d, 'portable/portable.json'), (m) => { m.audio.sha256 = sha(b); });
      rebindManifest(d);
    });
    copyWork(STAR, 'refs-dropped', (d) => {
      editJson(path.join(d, 'portable/portable.json'), (m) => { m.audio.references = []; });
      rebindManifest(d);
    });
    copyWork(STAR, 'inputs-forged', (d) => {
      editJson(path.join(d, 'portable/portable.json'), (m) => { m.audio.inputsSha256 = '0'.repeat(64); });
      rebindManifest(d);
    });
    copyWork(STAR, 'report-inputs-drift', (d) => editJson(path.join(d, 'report.json'), (r) => { r.audio.inputsSha256 = '1'.repeat(64); }));
    copyWork(STAR, 'report-pack-drift', (d) => editJson(path.join(d, 'report.json'), (r) => { r.audio.packs[0].sha256 = '2'.repeat(64); }));
    copyWork(STAR, 'no-pkg', (d) => {
      fs.rmSync(path.join(d, 'portable'), { recursive: true });
      editJson(path.join(d, 'report.json'), (r) => { delete r.portable; r.dependencies = []; });
      // 场景里仍有 x-layers 引用时本来就算缺包；这里只验证“仅有音效”也算外部依赖
      editJson(path.join(d, 'scene.json'), (s) => { delete s['x-layers']; });
      editJson(path.join(d, 'report.json'), (r) => { r.sceneSha256 = sha(fs.readFileSync(path.join(d, 'scene.json'))); });
    });
    // 成品与记录
    copyWork(STAR, 'wav-swapped', (d) => fs.copyFileSync(path.join(ENSEMBLE, 'preview.wav'), path.join(d, 'preview.wav')));
    copyWork(STAR, 'mp4-swapped', (d) => fs.copyFileSync(path.join(ENSEMBLE, 'preview.mp4'), path.join(d, 'preview.mp4')));
    copyWork(STAR, 'work-cfg-edited', (d) => fs.appendFileSync(path.join(d, 'audio.json'), ' '));
    copyWork(STAR, 'extra-wav', (d) => {
      fs.copyFileSync(path.join(ENSEMBLE, 'preview.wav'), path.join(d, 'take2.wav'));
      editJson(path.join(d, 'report.json'), (r) => { r.artifacts.take2 = 'take2.wav'; });
    });
    // 来源标记
    copyWork(STAR, 'claims-local', (d) => editJson(path.join(d, 'report.json'), (r) => { r.audio.distribution = 'local-only'; }));
    copyWork(STAR, 'mix-says-vanilla', (d) => editJson(path.join(d, 'preview.report.json'), (r) => { r.resources.push({ layer: 'vanilla-index:29', origin: 'vanilla' }); }));
    copyWork(STAR, 'unknown-dist', (d) => editJson(path.join(d, 'report.json'), (r) => { r.audio.distribution = 'cc-by'; }));
    copyWork(STAR, 'audio-stripped', (d) => editJson(path.join(d, 'report.json'), (r) => { delete r.audio; }));
    // 本机原版
    makeLocalOnly('ring');
    makeLocalOnly('ring-claims-original', (d) => editJson(path.join(d, 'report.json'), (r) => { r.audio.distribution = 'original'; r.audio.vanilla = false; }));

    const scanned = await scanLibrary([lib], { now: NOW });
    byId = Object.fromEntries(scanned.entries.map((e) => [path.basename(e.rel), publicEntry(e)]));
    ({ server } = createGalleryServer({ roots: [lib] }));
    await new Promise((r) => server.listen(0, '127.0.0.1', r));
    port = server.address().port;
  });
  after(() => server?.close());

  test('原创有声作品：便携包识别 audio.json / origin.audio.json / 音源目录，可独立重放', () => {
    for (const id of ['star', 'ensemble']) {
      const e = byId[id];
      assert.equal(e.replay.state, 'ok', JSON.stringify(e.replay.problems));
      assert.equal(e.audio.state, 'original', JSON.stringify(e.audio.problems));
      assert.equal(e.audio.shareable, true);
      assert.deepEqual(e.audio.blocked, []);
      assert.ok(e.audio.markers.length >= 7 && e.audio.markers.every((m) => m.says === 'original'), JSON.stringify(e.audio.markers));
      assert.equal(e.replay.audio.vanilla, false);
      assert.ok(e.audio.outputs.every((o) => o.ok));
    }
  });

  test('原创作品 ZIP：含有声 preview.mp4、WAV 与完整便携包（音效配置 + 音源）', async () => {
    const r = await get(`/bundle/${k('star')}.zip`);
    assert.equal(r.status, 200);
    assert.equal(r.headers['x-studio-portable'], 'included');
    assert.equal(r.headers['x-studio-audio'], 'included-verified');
    const names = zipNames(r.body, 'star');
    for (const n of ['preview.mp4', 'preview.wav', 'audio.json', 'audio.cues.json', 'preview.report.json', 'portable/audio.json', 'portable/origin.audio.json', 'portable/assets/0539c3ce306d-demo_pack/assets/studiodemo/sounds.json']) {
      assert.ok(names.includes(`layers-star-rite/${n}`), n);
    }
    assert.ok(!names.some((n) => /AUDIO-NOT-INCLUDED/.test(n)));
    const x = unzipTo(r.body, 'star');
    const v = await verifyPackage(path.join(x, 'layers-star-rite/portable'));
    assert.equal(v.ok, true, JSON.stringify(v.errors));
    assert.equal(sha(fs.readFileSync(path.join(x, 'layers-star-rite/preview.wav'))), JSON.parse(fs.readFileSync(path.join(STAR, 'report.json'))).audio.outputs.wav.sha256);
  });

  test('原创便携包 ZIP：200 verified，解压后移位核对通过', async () => {
    const r = await get(`/portable/${k('ensemble')}.zip`);
    assert.equal(r.status, 200);
    assert.equal(r.headers['x-studio-portable'], 'verified');
    const x = unzipTo(r.body, 'ens');
    const v = await verifyPackage(path.join(x, 'layers-ensemble-portable'));
    assert.equal(v.ok, true, JSON.stringify(v.errors));
    assert.equal(v.audio.references, 1);
  });

  test('便携包里的音效坏件：配置、原始配置、音源被改、多文件、缺件', () => {
    assert.ok(codes('cfg-tamper').includes('portable_audio_tampered'));
    assert.ok(codes('origin-cfg-tamper').includes('portable_audio_tampered'));
    assert.ok(codes('pack-tamper').includes('portable_tampered'));
    assert.ok(codes('pack-extra').includes('portable_unexpected_file'));
    assert.ok(codes('cfg-missing').includes('portable_missing'));
    for (const id of ['cfg-tamper', 'origin-cfg-tamper', 'pack-tamper', 'pack-extra', 'cfg-missing']) assert.equal(byId[id].replay.state, 'invalid', id);
  });

  test('清单自洽但内容不对：配置不是推导结果、漏登记音源包、inputsSha256 伪造', () => {
    assert.ok(codes('cfg-rewritten').includes('portable_audio_mismatch'), JSON.stringify(codes('cfg-rewritten')));
    assert.ok(codes('refs-dropped').includes('portable_unlisted_reference'));
    assert.ok(codes('refs-dropped').includes('portable_dependency_drift'), '与 report.audio.packs 对不上');
    assert.ok(byId['inputs-forged'].replay.problems.some((p) => p.code === 'portable_audio_mismatch' && /inputsSha256/.test(p.path)));
  });

  test('报告与清单不一致：音效输入摘要漂移、音源包摘要漂移', () => {
    assert.ok(codes('report-inputs-drift').includes('portable_dependency_drift'));
    assert.ok(audioCodes('report-inputs-drift').includes('audio_inputs_mismatch'));
    assert.equal(byId['report-inputs-drift'].audio.state, 'unverified');
    assert.ok(codes('report-pack-drift').includes('portable_dependency_drift'));
  });

  test('只有音效、没有便携包：按缺包处理（与 CLI 的 work_has_deps 一致）', () => {
    assert.equal(byId['no-pkg'].replay.state, 'missing');
    assert.match(byId['no-pkg'].replay.problems[0].message, /音效/);
  });

  test('坏包：/portable 409 并列出位置，作品 ZIP 不带便携包', async () => {
    const r = await get(`/portable/${k('cfg-tamper')}.zip`);
    assert.equal(r.status, 409);
    assert.match(r.body.toString(), /portable_audio_tampered.*portable\/audio\.json/);
    const b = await get(`/bundle/${k('cfg-tamper')}.zip`);
    assert.equal(b.headers['x-studio-portable'], 'excluded-invalid');
    assert.ok(!zipNames(b.body, 'ct').some((n) => n.includes('/portable/')));
  });

  test('WAV 或有声视频被换：与混音记录不符，不进分享包，不提供下载，本机仍可播放', async () => {
    for (const id of ['wav-swapped', 'mp4-swapped']) {
      const e = byId[id];
      assert.equal(e.audio.state, 'original-bad', id);
      assert.ok(audioCodes(id).includes('audio_output_tampered'));
      assert.deepEqual(e.audio.blocked.map((b) => b.rel).sort(), ['preview.mp4', 'preview.wav']);
      assert.equal(e.replay.state, 'ok', '便携包本身完好，原创音源仍可完整重放');
    }
    const b = await get(`/bundle/${k('wav-swapped')}.zip`);
    assert.equal(b.headers['x-studio-audio'], 'excluded-original-bad');
    const names = zipNames(b.body, 'ws');
    assert.ok(!names.some((n) => /\.(wav|mp4)$/.test(n)), names.join(' '));
    assert.ok(names.includes('layers-star-rite/AUDIO-NOT-INCLUDED.txt'));
    assert.equal((await get(`/media/${k('wav-swapped')}/audio?download=1`)).status, 403);
    const inline = await get(`/media/${k('wav-swapped')}/audio`);
    assert.equal(inline.status, 200);
    assert.equal(inline.headers['content-type'], 'audio/wav');
  });

  test('作品目录的 audio.json 被改、多出未登记的 WAV：拦下声音文件并点名', () => {
    assert.ok(audioCodes('work-cfg-edited').includes('audio_config_tampered'));
    assert.equal(byId['work-cfg-edited'].audio.state, 'original-bad');
    assert.ok(audioCodes('extra-wav').includes('audio_undeclared_file'));
    assert.ok(byId['extra-wav'].audio.blocked.some((b) => b.rel === 'take2.wav'));
    assert.equal(byId['extra-wav'].files.take2.shareBlocked != null, true);
  });

  test('来源标记互相矛盾：任何一处指向本机原版就按本机原版处理', () => {
    for (const id of ['claims-local', 'mix-says-vanilla']) {
      const e = byId[id];
      assert.equal(e.audio.distribution, 'local-only', id);
      assert.ok(audioCodes(id).includes('audio_distribution_conflict'), id);
      assert.equal(e.replay.state, 'needs-local', id);
      assert.equal(e.audio.blocked.length, 2);
    }
    assert.equal(byId['unknown-dist'].audio.state, 'unverified');
    assert.equal(byId['unknown-dist'].replay.state, 'needs-local');
  });

  test('删掉 report.audio 冒充旧作品：音轨与登记的音频产物仍会被发现，按来源不明拦下', () => {
    const e = byId['audio-stripped'];
    assert.equal(e.audio.present, true);
    assert.equal(e.audio.state, 'unverified');
    assert.ok(audioCodes('audio-stripped').includes('audio_undeclared'));
    assert.ok(e.audio.blocked.some((b) => b.rel === 'preview.mp4') && e.audio.blocked.some((b) => b.rel === 'preview.wav'));
    assert.ok(codes('audio-stripped').includes('portable_audio_mismatch'), '清单有音效、报告没有');
  });

  test('本机原版：标为本机试听，便携包降为“需本机资源”，不冒充可完整重放', () => {
    const e = byId.ring;
    assert.equal(e.audio.distribution, 'local-only', JSON.stringify(e.audio.problems));
    assert.deepEqual(e.audio.problems, []);
    assert.ok(e.audio.markers.every((m) => m.says === 'local'), JSON.stringify(e.audio.markers));
    assert.match(e.audio.notice, /本机试听/);
    assert.equal(e.replay.state, 'needs-local');
    assert.equal(e.replay.shareable, false);
    assert.match(e.replay.label, /声音不能完整重放/);
    assert.ok(e.replay.hints[0].text.includes('--audio-vanilla'));
    assert.ok(e.notes.some((n) => /本机原版声音/.test(n)));
  });

  test('本机原版作品 ZIP：不含成品视频与 WAV，附说明，带降级标记的便携包', async () => {
    const r = await get(`/bundle/${k('ring')}.zip`);
    assert.equal(r.status, 200);
    assert.equal(r.headers['x-studio-audio'], 'excluded-local-only');
    assert.equal(r.headers['x-studio-portable'], 'included-needs-local-audio');
    const names = zipNames(r.body, 'ring');
    assert.ok(!names.some((n) => /\.(wav|mp4|ogg)$/i.test(n)), names.join(' '));
    assert.ok(names.includes('minimal-ring/AUDIO-NOT-INCLUDED.txt'));
    assert.ok(names.includes('minimal-ring/portable/audio.json'));
    const x = unzipTo(r.body, 'ring');
    const notice = fs.readFileSync(path.join(x, 'minimal-ring/AUDIO-NOT-INCLUDED.txt'), 'utf8');
    assert.match(notice, /原版声音/);
    assert.match(notice, /--audio-vanilla/);
    const mp4 = sha(fs.readFileSync(path.join(lib, 'ring', 'preview.mp4')));
    const wav = sha(fs.readFileSync(path.join(lib, 'ring', 'preview.wav')));
    for (const n of names.filter((x2) => !x2.endsWith('/'))) {
      const h = sha(fs.readFileSync(path.join(x, n)));
      assert.ok(h !== mp4 && h !== wav, n);
    }
  });

  test('本机原版：便携包默认 409，确认“声音需本机资源”后才给，没有放行成品视频 / WAV 的参数', async () => {
    const r = await get(`/portable/${k('ring')}.zip`);
    assert.equal(r.status, 409);
    assert.match(r.body.toString(), /不能完整重放/);
    const ok = await get(`/portable/${k('ring')}.zip?audio-needs-local=1`);
    assert.equal(ok.status, 200);
    assert.equal(ok.headers['x-studio-portable'], 'verified-needs-local-audio');
    const v = await verifyPackage(path.join(unzipTo(ok.body, 'ringp'), 'minimal-ring-portable'));
    assert.equal(v.ok, true, JSON.stringify(v.errors));
    assert.equal(v.audio.vanilla, true);
    for (const name of ['preview', 'audio']) {
      for (const q of ['download=1', 'download=1&include-local-paths=1&audio-needs-local=1']) {
        assert.equal((await get(`/media/${k('ring')}/${name}?${q}`)).status, 403, `${name} ${q}`);
      }
      const inline = await get(`/media/${k('ring')}/${name}`);
      assert.equal(inline.status, 200, '本机试听照常');
      assert.equal(inline.headers['x-studio-audio'], 'local-playback-local-only');
    }
    const all = await get(`/bundle/${k('ring')}.zip?include-local-paths=1&audio-needs-local=1`);
    assert.ok(!zipNames(all.body, 'ringall').some((n) => /\.(wav|mp4)$/.test(n)));
  });

  test('本机原版改写报告冒充原创：清单与混音报告仍指向原版，按矛盾处理', () => {
    const e = byId['ring-claims-original'];
    assert.equal(e.audio.distribution, 'local-only');
    assert.ok(audioCodes('ring-claims-original').includes('audio_distribution_conflict'));
    assert.ok(audioCodes('ring-claims-original').includes('audio_inputs_mismatch') || e.audio.markers.some((m) => m.source.startsWith('report.audio.inputsSha256') && m.says === 'local'));
    assert.equal(e.replay.state, 'needs-local');
  });

  test('下载时重新核对：扫描后把原创作品改标为本机原版，ZIP 立即不带声音', async () => {
    const dir = path.join(lib, 'star');
    const before0 = fs.readFileSync(path.join(dir, 'report.json'));
    try {
      editJson(path.join(dir, 'report.json'), (r) => { r.audio.distribution = 'local-only'; });
      const r = await get(`/bundle/${k('star')}.zip`);
      assert.equal(r.headers['x-studio-audio'], 'excluded-local-only');
      assert.ok(!zipNames(r.body, 'fresh').some((n) => /\.(wav|mp4)$/.test(n)));
      assert.equal((await get(`/media/${k('star')}/audio?download=1`)).status, 403);
    } finally {
      fs.writeFileSync(path.join(dir, 'report.json'), before0);
    }
  });
});

describe('声音：不误挡', () => {
  test('音轨探测：有声 MP4 为 true，静音 MP4 为 false，非 MP4 为 null', { skip: !HAS && '缺少样例' }, async () => {
    assert.equal(await hasSoundTrack(path.join(STAR, 'preview.mp4')), true);
    const silent = path.join(OUT, 'acceptance/native-01/demo.mp4');
    if (fs.existsSync(silent)) assert.equal(await hasSoundTrack(silent), false);
    const junk = path.join(tmp, 'junk.mp4');
    fs.writeFileSync(junk, 'not a video');
    assert.equal(await hasSoundTrack(junk), null);
  });

  test('没有任何声音信号的旧作品：不受影响，下载头为 none', async () => {
    const dir = path.join(tmp, 'plain', 'old');
    fs.mkdirSync(dir, { recursive: true });
    fs.writeFileSync(path.join(dir, 'scene.json'), '{"version":1,"id":"old"}\n');
    fs.writeFileSync(path.join(dir, 'preview.mp4'), 'fake video bytes');
    fs.writeFileSync(path.join(dir, 'report.json'), JSON.stringify({ version: 1, id: 'old', status: 'preview', fps: 30, width: 4, height: 4, durationTicks: 20, sceneSha256: sha('{"version":1,"id":"old"}\n'), artifacts: { preview: 'preview.mp4', scene: 'scene.json' } }));
    const l = await scanLibrary([path.join(tmp, 'plain')], { now: NOW });
    const e = publicEntry(l.entries[0]);
    assert.equal(e.audio.present, false);
    assert.equal(e.replay.state, 'self-contained');
    const { server: s2 } = createGalleryServer({ roots: [path.join(tmp, 'plain')] });
    await new Promise((r) => s2.listen(0, '127.0.0.1', r));
    const p0 = port;
    port = s2.address().port;
    try {
      const r = await get(`/bundle/${encodeURIComponent(e.key)}.zip`);
      assert.equal(r.status, 200);
      assert.equal(r.headers['x-studio-audio'], 'none');
      assert.ok(zipNames(r.body, 'old').includes('old/preview.mp4'));
      assert.equal((await get(`/media/${encodeURIComponent(e.key)}/preview?download=1`)).status, 200);
    } finally {
      port = p0;
      s2.close();
    }
  });

  test('inputsSha256 复算口径与 audio.rs::from_bytes 一致', () => {
    const want = '2879f3689d15eb7f29c851ee0c80033657e00eb8cd98f66a16cc5a046f1df4a6';
    assert.equal(audioInputsSha256('0e972c2ffbb926a6bddcc1d2de124b02a2a266161c299c4d1fd1f9f5be8c78d1', false, [['/packs/0', '0539c3ce306d7dbf05a036f6d3d031890734ce72eabbc415f21e610462875ae8']]), want);
  });
});

describe('目标预览被换：只作废视觉，与 studio-release 一致', { skip: !fs.existsSync(path.join(REL02, 'release.json')) && '缺少 .release-02 夹具' }, () => {
  test('预览视频被替换：安装 / 播放 / 性能 / 音效保留，视觉不适用当前预览，整体不通过', async () => {
    const dir = path.join(tmp, 'rel', 'control');
    fs.cpSync(REL02, dir, { recursive: true });
    fs.appendFileSync(path.join(dir, 'preview.mp4'), 'x');
    const l = await scanLibrary([dir], { now: NOW });
    const p = publicEntry(l.entries[0]);
    const dims = Object.fromEntries(p.acceptance.dims.map((d) => [d.key, d.status]));
    assert.deepEqual(dims, { install: 'passed', playback: 'passed', visual: 'unbound', performance: 'passed', sound: 'passed' });
    assert.equal(p.acceptance.bound, true, '安装包与场景仍对应当前版本');
    assert.notEqual(p.acceptance.overall, 'unbound');
    assert.notEqual(p.acceptance.overall, 'passed');
    assert.equal(p.verified, false);
    const visual = p.acceptance.dims.find((d) => d.key === 'visual');
    assert.equal(visual.shown, 'passed');
    assert.match(visual.why, /视觉结论作废/);
    assert.ok(p.acceptance.problems.some((x) => /其余分项保留/.test(x)));
  });

  test('验收记录对应另一个安装包：仍整体不对应（只放宽预览，不放宽包）', async () => {
    const dir = path.join(tmp, 'rel', 'other-pkg');
    fs.cpSync(REL02, dir, { recursive: true });
    editJson(path.join(dir, 'acceptance.json'), (a) => { a.release.packageSha256 = '3'.repeat(64); });
    const l = await scanLibrary([dir], { now: NOW });
    const p = publicEntry(l.entries[0]);
    assert.equal(p.acceptance.overall, 'unbound');
    assert.equal(p.acceptance.dims.find((d) => d.key === 'install').status, 'unbound');
  });
});
