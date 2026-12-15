import assert from 'node:assert/strict';
import { execFileSync, spawn } from 'node:child_process';
import { createHash } from 'node:crypto';
import fs from 'node:fs';
import http from 'node:http';
import os from 'node:os';
import path from 'node:path';
import { after, before, describe, test } from 'node:test';
import { fileURLToPath } from 'node:url';
import { createGalleryServer, displayPath, parseRange } from '../lib/server.mjs';
import { safeRelative, scanLibrary } from '../lib/scan.mjs';

const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'gallery-test-'));
const sha = (b) => createHash('sha256').update(b).digest('hex');
const VIDEO = Buffer.from(Array.from({ length: 1000 }, (_, i) => i % 256));

function version(rel, { report, files = {} }) {
  const dir = path.join(tmp, 'lib', rel);
  fs.mkdirSync(dir, { recursive: true });
  for (const [name, data] of Object.entries(files)) {
    fs.mkdirSync(path.dirname(path.join(dir, name)), { recursive: true });
    fs.writeFileSync(path.join(dir, name), data);
  }
  if (report !== undefined) fs.writeFileSync(path.join(dir, 'report.json'), typeof report === 'string' ? report : JSON.stringify(report));
  return dir;
}
const scene = Buffer.from('{"version":1}');
const base = (id, extra = {}) => ({
  version: 1, id, title: id, seed: 1, fps: 30, width: 1280, height: 720, durationTicks: 100,
  sceneSha256: sha(scene), artifacts: { preview: 'preview.mp4', cover: 'cover.png', filmstrip: 'filmstrip.png', scene: 'scene.json' },
  warnings: [], status: 'preview', stats: {}, ...extra,
});

let server;
let port;
before(async () => {
  version('a/ok', { report: base('ok', { work: '同一作品' }), files: { 'preview.mp4': VIDEO, 'cover.png': 'png', 'filmstrip.png': 'png', 'scene.json': scene, 'secret.txt': 'nope' } });
  version('a/b/c/deep', { report: base('deep', { artifacts: {} }), files: { 'preview.mp4': VIDEO, 'scene.json': scene } });
  version('verified', { report: base('verified', { artifacts: { ...base('x').artifacts, package: 'dist/p.zip' } }), files: { 'preview.mp4': VIDEO, 'cover.png': 'p', 'scene.json': scene, 'dist/p.zip': 'zip', 'verification.json': JSON.stringify({ sceneSha256: sha(scene), method: 'mct' }) } });
  version('stale', { report: base('stale'), files: { 'preview.mp4': VIDEO, 'scene.json': scene, 'verification.json': JSON.stringify({ sceneSha256: sha(Buffer.from('old')) }) } });
  version('drift', { report: base('drift'), files: { 'preview.mp4': VIDEO, 'scene.json': 'changed after verify', 'verification.json': JSON.stringify({ sceneSha256: sha(scene) }) } });
  version('failed', { report: base('failed', { status: 'failed', error: 'GPU 丢失', artifacts: {} }), files: {} });
  version('broken', { report: '{ nope' });
  version('evil', { report: base('evil', { artifacts: { preview: '../a/ok/preview.mp4', leak: '/etc/hosts', up: '../../../../etc/passwd', link: 'link.txt' } }), files: { 'scene.json': scene } });
  fs.symlinkSync('/etc/hosts', path.join(tmp, 'lib', 'evil', 'link.txt'));
  fs.symlinkSync(path.join(tmp, 'lib', 'a'), path.join(tmp, 'lib', 'linked-dir'));
  version('weird', { report: base('weird', { version: 2, status: 'done', fps: 'x', warnings: 'bad' }), files: { 'preview.mp4': VIDEO } });
  version('claims', { report: base('claims', { render: { engine: 'x', verified: true } }), files: { 'preview.mp4': VIDEO, 'scene.json': scene } });
  version('err-str', { report: base('err-str', { status: 'failed', error: '磁盘满' }) });
  version('err-msg', { report: base('err-msg', { status: 'failed', error: { message: '编码器崩溃' } }) });
  version('err-cli', { report: base('err-cli', { status: 'failed', error: { stage: 'core', exitCode: 1, errors: [{ code: 'out_of_range', message: '0 is outside [1, 1200]', path: 'emitters[0].lifetime' }] } }) });
  version('keys-ok', { report: base('keys-ok', { source: { effect: 'e', variant: 'v', params: { a: 1, nested: { x: 1 } } }, stats: { filmstrip: { ticks: [10, 30, 50] } } }), files: { 'preview.mp4': VIDEO } });
  version('keys-bad1', { report: base('keys-bad1', { stats: { filmstrip: { ticks: 'nope' } } }) });
  version('keys-bad2', { report: base('keys-bad2', { stats: { filmstrip: { ticks: [1, 'x'] } } }) });
  version('keys-bad3', { report: base('keys-bad3', { stats: { filmstrip: { ticks: Array.from({ length: 65 }, (_, i) => i) } } }) });
  version('node_modules/skip', { report: base('skip') });
  version('.hidden/skip', { report: base('skip2') });
  fs.mkdirSync(path.join(tmp, 'empty'), { recursive: true });

  ({ server } = createGalleryServer({ roots: [path.join(tmp, 'lib')] }));
  await new Promise((r) => server.listen(0, '127.0.0.1', r));
  port = server.address().port;
});
after(() => {
  server?.close();
  fs.rmSync(tmp, { recursive: true, force: true });
});

function get(p, headers = {}, method = 'GET') {
  return new Promise((resolve, reject) => {
    const req = http.request({ host: '127.0.0.1', port, path: p, method, headers: { host: `127.0.0.1:${port}`, ...headers } }, (res) => {
      const chunks = [];
      res.on('data', (c) => chunks.push(c));
      res.on('end', () => resolve({ status: res.statusCode, headers: res.headers, body: Buffer.concat(chunks) }));
    });
    req.on('error', reject);
    req.end();
  });
}
const json = async (p) => JSON.parse((await get(p)).body);
const byId = (lib, id) => lib.entries.find((e) => e.id === id);
const media = (key, name, q = '') => `/media/${encodeURIComponent(key)}/${name}${q}`;

describe('扫描', () => {
  test('发现一级和多级目录的 report.json，跳过隐藏目录、node_modules 和符号链接目录', async () => {
    const lib = await json('/api/library');
    const ids = lib.entries.map((e) => e.id).sort();
    assert.deepEqual(ids, ['broken', 'claims', 'deep', 'drift', 'err-cli', 'err-msg', 'err-str', 'evil', 'failed', 'keys-bad1', 'keys-bad2', 'keys-bad3', 'keys-ok', 'ok', 'stale', 'verified', 'weird']);
    assert.equal(byId(lib, 'deep').key, '0:a/b/c/deep');
  });

  test('artifacts 缺项时回退到约定文件名', async () => {
    const deep = byId(await json('/api/library'), 'deep');
    assert.equal(deep.files.preview.ok, true);
    assert.equal(deep.files.preview.declared, false);
    assert.ok(deep.notes.some((n) => n.includes('封面')));
  });

  test('坏 JSON、未知状态、错误字段类型给出中文说明且不影响其他作品', async () => {
    const lib = await json('/api/library');
    const broken = byId(lib, 'broken');
    assert.equal(broken.state, 'broken');
    assert.match(broken.brokenReason, /不是合法的 JSON/);
    const weird = byId(lib, 'weird');
    assert.equal(weird.state, 'preview');
    assert.ok(weird.notes.some((n) => n.includes('version')));
    assert.ok(weird.notes.some((n) => n.includes('"done"')));
    assert.ok(weird.notes.some((n) => n.includes('fps 不是数字')));
    assert.ok(weird.notes.some((n) => n.includes('warnings 不是数组')));
    assert.equal(byId(lib, 'failed').state, 'failed');
    assert.equal(byId(lib, 'failed').error, 'GPU 丢失');
  });

  test('目录不存在、是文件、为空时分别给出说明', async () => {
    fs.writeFileSync(path.join(tmp, 'afile'), 'x');
    const lib = await scanLibrary([path.join(tmp, 'nope'), path.join(tmp, 'afile'), path.join(tmp, 'empty')]);
    assert.deepEqual(lib.roots.map((r) => r.problem ?? 'ok'), ['目录不存在', '这是一个文件，不是目录', 'ok']);
    assert.equal(lib.entries.length, 0);
  });

  test('公开 JSON 不含绝对路径', async () => {
    const text = (await get('/api/library')).body.toString();
    const entriesPart = JSON.stringify(JSON.parse(text).entries);
    assert.ok(!entriesPart.includes(tmp));
  });
});

describe('实机验证判定（HTTP 视图；完整正例与反例见 verification.test.mjs）', () => {
  test('旧格式证据（只有场景哈希、无 passed）和空壳包都不算通过', async () => {
    const lib = await json('/api/library');
    const v = byId(lib, 'verified');
    assert.equal(v.verified, false);
    assert.equal(v.exported, false, '内容为 "zip" 的空壳包不算已导出');
    assert.deepEqual(v.packages, ['package']);
    const keys = v.verification.checks.filter((c) => !c.ok).map((c) => c.key);
    for (const k of ['passed', 'verifiedAt', 'executor', 'client', 'target', 'scope', 'scene', 'pkg:package', 'records']) assert.ok(keys.includes(k), k);
    assert.equal(byId(lib, 'ok').verified, false);
    assert.equal(byId(lib, 'ok').verification.present, false);
    assert.equal(byId(lib, 'ok').hasPreview, true);
    const stale = byId(lib, 'stale');
    assert.equal(stale.verified, false);
    assert.ok(stale.verification.reasons.some((r) => /旧格式/.test(r)));
    const drift = byId(lib, 'drift');
    assert.equal(drift.verified, false);
    assert.ok(drift.notes.some((n) => n.includes('不一致')));
  });
  test('render.verified 为 true 但没有证据：仍是离线预览并说明', async () => {
    const e = byId(await json('/api/library'), 'claims');
    assert.equal(e.verified, false);
    assert.equal(e.state, 'preview');
    assert.ok(e.notes.some((n) => n.includes('render.verified 为 true')));
  });
  test('有预览、已导出、已验证相互独立', async () => {
    const lib = await json('/api/library');
    assert.equal(byId(lib, 'ok').exported, false);
    assert.equal(byId(lib, 'failed').hasPreview, false);
  });
});

describe('report 扩展字段', () => {
  test('error 的三种形态', async () => {
    const lib = await json('/api/library');
    assert.equal(byId(lib, 'err-str').error, '磁盘满');
    assert.equal(byId(lib, 'err-msg').error, '编码器崩溃');
    const cli = byId(lib, 'err-cli');
    assert.equal(cli.error, 'core 阶段失败：emitters[0].lifetime：0 is outside [1, 1200]');
    assert.deepEqual(cli.errorDetails, [{ code: 'out_of_range', message: '0 is outside [1, 1200]', path: 'emitters[0].lifetime' }]);
  });
  test('关键帧 tick 只接受 1–64 个数字，source 只取标量参数', async () => {
    const lib = await json('/api/library');
    const ok = byId(lib, 'keys-ok');
    assert.deepEqual(ok.keyframeTicks, [10, 30, 50]);
    assert.equal(ok.variant, 'v');
    assert.deepEqual(ok.params, { a: 1 });
    for (const id of ['keys-bad1', 'keys-bad2', 'keys-bad3']) assert.equal(byId(lib, id).keyframeTicks, null, id);
  });
});

describe('文件白名单', () => {
  test('越界路径、绝对路径和指向目录外的符号链接被拒绝', async () => {
    const evil = byId(await json('/api/library'), 'evil');
    for (const name of ['preview', 'leak', 'up', 'link']) {
      assert.equal(evil.files[name].ok, false, name);
      assert.equal(evil.files[name].problem, 'unsafe', name);
      assert.equal((await get(media(evil.key, name))).status, 404, name);
    }
  });
  test('未登记的文件和穿越式 URL 取不到', async () => {
    const ok = byId(await json('/api/library'), 'ok');
    assert.equal((await get(media(ok.key, 'secret.txt'))).status, 404);
    assert.equal((await get(media(ok.key, 'secret'))).status, 404);
    assert.equal((await get(`/media/${encodeURIComponent(ok.key)}/..%2F..%2Fsecret.txt`)).status, 404);
    assert.equal((await get('/media/0%3A..%2F..%2F/preview')).status, 404);
    assert.equal((await get('/../../etc/hosts')).status, 404);
    assert.equal((await get('/public/app.js')).status, 404);
  });
  test('safeRelative', () => {
    assert.equal(safeRelative('a/b.mp4'), 'a/b.mp4');
    assert.equal(safeRelative('./a/../b.mp4'), 'b.mp4');
    for (const bad of ['../x', '/etc/hosts', 'a/../../x', 'C:/x', 'a\\..\\x', '', 'a\0b', 42]) assert.equal(safeRelative(bad), null, String(bad));
  });
});

describe('HTTP', () => {
  test('Range：首段、开区间、后缀、越界', async () => {
    const ok = byId(await json('/api/library'), 'ok');
    const full = await get(media(ok.key, 'preview'));
    assert.equal(full.status, 200);
    assert.equal(full.headers['accept-ranges'], 'bytes');
    assert.equal(full.headers['content-type'], 'video/mp4');
    assert.deepEqual(full.body, VIDEO);
    const r1 = await get(media(ok.key, 'preview'), { range: 'bytes=10-19' });
    assert.equal(r1.status, 206);
    assert.equal(r1.headers['content-range'], 'bytes 10-19/1000');
    assert.deepEqual(r1.body, VIDEO.subarray(10, 20));
    const r2 = await get(media(ok.key, 'preview'), { range: 'bytes=990-' });
    assert.deepEqual(r2.body, VIDEO.subarray(990));
    const r3 = await get(media(ok.key, 'preview'), { range: 'bytes=-5' });
    assert.equal(r3.headers['content-range'], 'bytes 995-999/1000');
    const r4 = await get(media(ok.key, 'preview'), { range: 'bytes=5000-' });
    assert.equal(r4.status, 416);
    assert.equal(r4.headers['content-range'], 'bytes */1000');
    const head = await get(media(ok.key, 'preview'), { range: 'bytes=0-0' }, 'HEAD');
    assert.equal(head.status, 206);
    assert.equal(head.headers['content-length'], '1');
    assert.equal(head.body.length, 0);
  });
  test('目录显示：当前目录下用相对路径，家目录下用 ~', () => {
    assert.equal(displayPath('/w/proj/out', '/w/proj', '/home/u'), 'out');
    assert.equal(displayPath('/w/proj', '/w/proj', '/home/u'), '.');
    assert.equal(displayPath('/home/u/renders', '/w/proj', '/home/u'), '~/renders');
    assert.equal(displayPath('/srv/r', '/w/proj', '/home/u'), '/srv/r');
  });
  test('parseRange 边界', () => {
    assert.equal(parseRange(undefined, 10), null);
    assert.equal(parseRange('bytes=0-1,4-5', 10), null);
    assert.equal(parseRange('items=0-1', 10), null);
    assert.deepEqual(parseRange('bytes=0-99', 10), { start: 0, end: 9 });
    assert.equal(parseRange('bytes=5-2', 10), 'invalid');
  });
  test('下载使用 attachment 和 UTF-8 文件名', async () => {
    const ok = byId(await json('/api/library'), 'ok');
    const r = await get(media(ok.key, 'preview', '?download=1'));
    assert.match(r.headers['content-disposition'], /^attachment; filename="ok-preview\.mp4"; filename\*=UTF-8''ok-preview\.mp4$/);
  });
  test('非本机 Host 头被拒绝（防 DNS 重绑定）', async () => {
    assert.equal((await get('/api/library', { host: 'evil.example:80' })).status, 403);
    assert.equal((await get('/api/library', { host: `localhost:${port}` })).status, 200);
    assert.equal((await get('/api/library', { host: `[::1]:${port}` })).status, 200);
  });
  test('只读：拒绝写方法', async () => {
    assert.equal((await get('/api/library', {}, 'POST')).status, 405);
    assert.equal((await get('/api/library', {}, 'DELETE')).status, 405);
  });
  test('页面带 CSP，不引用外部资源', async () => {
    const page = await get('/');
    assert.match(page.headers['content-security-policy'], /default-src 'self'/);
    const pub = fileURLToPath(new URL('../public/', import.meta.url));
    for (const f of fs.readdirSync(pub)) {
      const text = fs.readFileSync(path.join(pub, f), 'utf8');
      assert.ok(!/https?:\/\/(?!www\.w3\.org)/.test(text), `${f} 含外部 URL`);
    }
  });
  test('作品 ZIP 只含登记文件且可被 unzip 校验', async () => {
    const ok = byId(await json('/api/library'), 'ok');
    const r = await get(`/bundle/${encodeURIComponent(ok.key)}.zip`);
    assert.equal(r.status, 200);
    const zipPath = path.join(tmp, 'out.zip');
    fs.writeFileSync(zipPath, r.body);
    execFileSync('unzip', ['-tq', zipPath]);
    const names = execFileSync('unzip', ['-Z1', zipPath]).toString().trim().split('\n').sort();
    assert.deepEqual(names, ['ok/cover.png', 'ok/filmstrip.png', 'ok/preview.mp4', 'ok/report.json', 'ok/scene.json']);
    const out = path.join(tmp, 'unz');
    execFileSync('unzip', ['-q', zipPath, '-d', out]);
    assert.deepEqual(fs.readFileSync(path.join(out, 'ok/preview.mp4')), VIDEO);
    if (process.platform === 'darwin') {
      // ditto 与 Finder 的归档实用工具使用同一套解压实现
      const dout = path.join(tmp, 'ditto');
      execFileSync('ditto', ['-x', '-k', zipPath, dout]);
      assert.deepEqual(fs.readFileSync(path.join(dout, 'ok/preview.mp4')), VIDEO);
    }
  });
  test('刷新后能看到新渲染的作品', async () => {
    version('later/new-one', { report: base('new-one'), files: { 'preview.mp4': VIDEO } });
    const before = await json('/api/library');
    assert.ok(!byId(before, 'new-one'));
    const afterLib = await json('/api/library?refresh=1');
    assert.ok(byId(afterLib, 'new-one'));
  });
});

describe('CLI', () => {
  const cli = fileURLToPath(new URL('../serve.mjs', import.meta.url));
  test('拒绝非回环地址', () => {
    const r = spawnSyncSafe(['--host', '0.0.0.0', tmp]);
    assert.equal(r.code, 2);
    assert.match(r.stderr, /不是本机回环地址/);
  });
  test('相对路径按当前目录解析并启动', async () => {
    const child = spawn(process.execPath, [cli, 'lib', '--port', '0'], { cwd: tmp, env: { ...process.env, INIT_CWD: '' } });
    let out = '';
    child.stdout.on('data', (c) => { out += c; });
    await new Promise((resolve, reject) => {
      const t = setTimeout(() => reject(new Error(`未启动：${out}`)), 5000);
      child.stdout.on('data', () => { if (out.includes('作品库已启动')) { clearTimeout(t); resolve(); } });
    });
    child.kill();
    assert.match(out, new RegExp(`扫描 ${fs.realpathSync(tmp).replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}|扫描 ${tmp.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}`));
    assert.match(out, /http:\/\/127\.0\.0\.1:\d+\//);
  });

  function spawnSyncSafe(args) {
    try {
      const stdout = execFileSync(process.execPath, [cli, ...args], { encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'] });
      return { code: 0, stdout, stderr: '' };
    } catch (err) {
      return { code: err.status, stdout: err.stdout, stderr: err.stderr };
    }
  }
});
