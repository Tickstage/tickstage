// 实机验证证据的正例与反例。每个用例从一个完整正例出发，只改一处，断言不再显示“实机验证通过”并给出对应原因。
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { after, describe, test } from 'node:test';
import http from 'node:http';
import { createGalleryServer } from '../lib/server.mjs';
import { publicEntry, scanLibrary } from '../lib/scan.mjs';

const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'gallery-verify-'));
after(() => fs.rmSync(tmp, { recursive: true, force: true }));
const sha = (b) => createHash('sha256').update(b).digest('hex');
const NOW = Date.parse('2026-12-15T00:00:00Z');
let n = 0;

function zipOf(dir, files) {
  const src = fs.mkdtempSync(path.join(tmp, 'src-'));
  for (const [name, data] of Object.entries(files)) fs.writeFileSync(path.join(src, name), data);
  const out = path.join(dir, 'dist', 'work-pack.zip');
  fs.mkdirSync(path.dirname(out), { recursive: true });
  fs.rmSync(out, { force: true });
  execFileSync('zip', ['-q', '-j', out, ...Object.keys(files).map((f) => path.join(src, f))]);
  return out;
}

// 完整正例：场景 + 安装包 + 清单 + 一份日志记录。mutate 在写盘前修改证据，after 在写盘后改动文件。
function makeWork({ pkg = true, mutate, after: post, manifestMutate } = {}) {
  const root = path.join(tmp, `lib${++n}`);
  const dir = path.join(root, 'work');
  fs.mkdirSync(path.join(dir, 'evidence'), { recursive: true });
  const scene = Buffer.from('{"version":1,"id":"work"}');
  fs.writeFileSync(path.join(dir, 'scene.json'), scene);
  fs.writeFileSync(path.join(dir, 'preview.mp4'), 'video');
  const log = Buffer.from('进入世界，触发效果，未见报错\n');
  fs.writeFileSync(path.join(dir, 'evidence', 'run.log'), log);
  const artifacts = { preview: 'preview.mp4', scene: 'scene.json' };
  let pkgEv = null;
  if (pkg) {
    const zip = zipOf(dir, { 'pack.mcmeta': '{"pack":{"pack_format":46}}', 'effect.json': '{"a":1}' });
    let manifest = { name: 'work', version: '1.0.0', sha256: sha(fs.readFileSync(zip)), dependencies: [{ name: 'minecraft', version: '1.21.4' }, 'klib@2.0.0'] };
    if (manifestMutate) manifest = manifestMutate(manifest);
    const mbuf = Buffer.from(JSON.stringify(manifest));
    fs.writeFileSync(`${zip}.manifest.json`, mbuf);
    artifacts.package = 'dist/work-pack.zip';
    pkgEv = { artifact: 'package', file: 'dist/work-pack.zip', sha256: sha(fs.readFileSync(zip)), version: '1.0.0', manifestSha256: sha(mbuf), dependencies: ['klib@2.0.0', 'minecraft@1.21.4'] };
  }
  let ev = {
    schema: 'mcmodels.verification/1', passed: true, method: '实机回放并人工目视确认', verifiedAt: '2026-12-14T10:20:00Z',
    executor: 'tester', client: 'Minecraft Java 1.21.4 测试客户端', target: { environment: 'Paper 服务器', version: '1.21.4' },
    scope: ['效果播放'], scene: { sha256: sha(scene) }, ...(pkgEv ? { packages: [pkgEv] } : {}),
    records: [{ kind: 'log', file: 'evidence/run.log', sha256: sha(log) }],
  };
  if (mutate) { const copy = structuredClone(ev); ev = mutate(copy) ?? copy; }
  fs.writeFileSync(path.join(dir, 'verification.json'), JSON.stringify(ev));
  fs.writeFileSync(path.join(dir, 'report.json'), JSON.stringify({ version: 1, id: 'work', title: 'work', fps: 30, width: 1, height: 1, durationTicks: 20, sceneSha256: sha(scene), artifacts, status: 'preview' }));
  post?.(dir);
  return root;
}

async function scan(opts) {
  const lib = await scanLibrary([makeWork(opts)], { now: NOW });
  return publicEntry(lib.entries[0]);
}
const failing = (e) => e.verification.checks.filter((c) => !c.ok);
async function rejects(opts, key, pattern) {
  const e = await scan(opts);
  assert.equal(e.verified, false, '不应显示实机验证通过');
  const bad = failing(e);
  const hit = bad.find((c) => c.key === key || c.key.startsWith(`${key}:`));
  assert.ok(hit, `应有 ${key} 未通过，实际：${JSON.stringify(bad.map((c) => c.key))}`);
  if (pattern) assert.match(hit.message, pattern);
  return e;
}

describe('正例', () => {
  test('字段齐全、场景/安装包/清单/依赖/记录都对应：实机验证通过', async () => {
    const e = await scan();
    assert.deepEqual(failing(e), []);
    assert.equal(e.verified, true);
    assert.equal(e.exported, true);
    assert.equal(e.hasPreview, true);
    assert.equal(e.verification.coverage, '场景 + 安装包 dist/work-pack.zip');
    assert.deepEqual(e.verification.target, { environment: 'Paper 服务器', version: '1.21.4' });
    assert.equal(e.files['record-1'].rel, 'evidence/run.log');
    assert.equal(e.files['package.manifest'].rel, 'dist/work-pack.zip.manifest.json');
  });
  test('没有安装包时也可通过，范围标为仅场景', async () => {
    const e = await scan({ pkg: false });
    assert.equal(e.verified, true);
    assert.equal(e.exported, false);
    assert.equal(e.verification.coverage, '仅场景（没有安装包）');
  });
});

describe('反例：结论与必填字段', () => {
  test('缺少 passed', () => rejects({ mutate: (ev) => { delete ev.passed; } }, 'passed', /缺失/));
  test('passed 为 false', () => rejects({ mutate: (ev) => { ev.passed = false; } }, 'passed'));
  test('passed 为字符串 "true"', () => rejects({ mutate: (ev) => { ev.passed = 'true'; } }, 'passed', /"true"/));
  test('ok:true 不能代替 passed', () => rejects({ mutate: (ev) => { delete ev.passed; ev.ok = true; } }, 'passed'));
  for (const [field, key] of [['method', 'method'], ['verifiedAt', 'verifiedAt'], ['executor', 'executor'], ['client', 'client'], ['scope', 'scope']]) {
    test(`缺少 ${field}`, () => rejects({ mutate: (ev) => { delete ev[field]; } }, key));
  }
  test('target 缺 version', () => rejects({ mutate: (ev) => { delete ev.target.version; } }, 'target', /version/));
  test('verifiedAt 不是时间', () => rejects({ mutate: (ev) => { ev.verifiedAt = '昨天'; } }, 'verifiedAt', /ISO 8601/));
  test('verifiedAt 不是 ISO 8601（"1" 会被 Date.parse 宽松解析）', () => rejects({ mutate: (ev) => { ev.verifiedAt = '1'; } }, 'verifiedAt', /ISO 8601/));
  test('verifiedAt 在未来', () => rejects({ mutate: (ev) => { ev.verifiedAt = '2027-01-01T00:00:00Z'; } }, 'verifiedAt', /晚于当前时间/));
  test('expiresAt 已过期', () => rejects({ mutate: (ev) => { ev.expiresAt = '2026-12-01T00:00:00Z'; } }, 'expiresAt', /过期/));
  test('渲染失败的版本不标记验证', async () => {
    const root = makeWork();
    const rp = path.join(root, 'work', 'report.json');
    fs.writeFileSync(rp, JSON.stringify({ ...JSON.parse(fs.readFileSync(rp)), status: 'failed' }));
    const e = publicEntry((await scanLibrary([root], { now: NOW })).entries[0]);
    assert.equal(e.verified, false);
    assert.ok(failing(e).some((c) => c.key === 'render'));
  });
});

describe('反例：场景', () => {
  test('仅有旧格式的场景哈希（其余全缺）', async () => {
    const e = await rejects({ mutate: (ev) => ({ sceneSha256: ev.scene.sha256, method: 'mct' }) }, 'scene', /旧格式/);
    for (const k of ['passed', 'verifiedAt', 'executor', 'client', 'target', 'scope', 'records']) assert.ok(failing(e).some((c) => c.key === k), k);
  });
  test('证据对应旧场景（过期）', () => rejects({ mutate: (ev) => { ev.scene.sha256 = sha('old'); } }, 'scene', /另一版场景/));
  test('验证后 scene.json 被改动', () => rejects({ after: (d) => fs.writeFileSync(path.join(d, 'scene.json'), 'changed') }, 'scene', /渲染后改动/));
  test('scene.json 不存在', () => rejects({ after: (d) => fs.rmSync(path.join(d, 'scene.json')) }, 'scene', /找不到 scene\.json/));
});

describe('反例：安装包', () => {
  test('有安装包但证据没记录', () => rejects({ mutate: (ev) => { delete ev.packages; } }, 'pkg', /证据没有记录它/));
  test('安装包被替换成另一个文件名', () => rejects({ mutate: (ev) => { ev.packages[0].file = 'dist/old.zip'; ev.packages[0].sha256 = sha('x'); } }, 'pkg', /已被替换/));
  test('同名换版本：包和清单一起被重新生成', async () => {
    const e = await rejects({
      after: (d) => {
        const zip = zipOf(d, { 'pack.mcmeta': '{"pack":{"pack_format":46}}', 'effect.json': '{"a":2}' });
        fs.writeFileSync(`${zip}.manifest.json`, JSON.stringify({ name: 'work', version: '1.1.0', sha256: sha(fs.readFileSync(zip)), dependencies: ['minecraft@1.21.4', 'klib@2.0.0'] }));
      },
    }, 'pkg', /同名但内容不同.*证据 1\.0\.0，当前 1\.1\.0/);
    const c = failing(e).find((x) => x.key === 'pkg:package');
    assert.notEqual(c.expected, c.actual);
  });
  test('证据版本与清单版本不同', () => rejects({ mutate: (ev) => { ev.packages[0].version = '0.9.0'; } }, 'ver'));
  test('清单被改动（manifestSha256 不符）', () => rejects({ mutate: (ev) => { ev.packages[0].manifestSha256 = sha('x'); } }, 'man'));
  test('依赖摘要不同：显示具体差异', () => rejects({ mutate: (ev) => { ev.packages[0].dependencies = ['minecraft@1.21.3']; } }, 'dep', /新增 klib@2\.0\.0.*minecraft@1\.21\.3 → minecraft@1\.21\.4/));
  test('证据缺少依赖摘要', () => rejects({ mutate: (ev) => { delete ev.packages[0].dependencies; } }, 'dep', /缺少依赖摘要/));
  test('证据记录的安装包已不存在', () => rejects({ pkg: false, mutate: (ev) => { ev.packages = [{ artifact: 'package', file: 'dist/gone.zip', sha256: sha('x') }]; } }, 'gone'));
  test('缺少安装包清单', () => rejects({ after: (d) => fs.rmSync(path.join(d, 'dist', 'work-pack.zip.manifest.json')) }, 'pkg', /缺少清单/));
  test('清单的 sha256 指向别的文件', () => rejects({ manifestMutate: (m) => ({ ...m, sha256: sha('x') }) }, 'pkg', /另一个文件/));
  test('清单缺 dependencies', () => rejects({ manifestMutate: (m) => { delete m.dependencies; return m; } }, 'pkg', /dependencies/));
  for (const [name, write] of [
    ['0 字节', (f) => fs.writeFileSync(f, '')],
    ['不是 ZIP', (f) => fs.writeFileSync(f, 'zip')],
    ['只有目录条目的 ZIP', (f) => {
      const src = fs.mkdtempSync(path.join(tmp, 'emptydir-'));
      fs.mkdirSync(path.join(src, 'assets'));
      fs.rmSync(f);
      execFileSync('zip', ['-q', '-r', f, 'assets'], { cwd: src });
    }],
  ]) {
    test(`空壳包：${name}`, async () => {
      const e = await rejects({ after: (d) => write(path.join(d, 'dist', 'work-pack.zip')) }, 'pkg', /空壳/);
      assert.equal(e.exported, false, '空壳包不算已导出');
      assert.ok(e.packageInfo.package.shell);
      assert.ok(e.notes.some((x) => x.includes('空壳')));
    });
  }
});

describe('反例：实机记录', () => {
  test('没有任何记录', () => rejects({ mutate: (ev) => { ev.records = []; } }, 'records', /没有附带任何实机记录/));
  test('只有视频', () => rejects({
    mutate: (ev) => { ev.records = [{ kind: 'video', file: 'evidence/cap.mp4', sha256: sha('v') }]; },
    after: (d) => fs.writeFileSync(path.join(d, 'evidence', 'cap.mp4'), 'v'),
  }, 'records', /视频不是验证记录/));
  test('拿预览视频当记录', () => rejects({ mutate: (ev) => { ev.records = [{ kind: 'screenshot', file: 'preview.mp4', sha256: sha('video') }]; } }, 'records', /作品自身的文件/));
  test('记录文件不存在', () => rejects({ after: (d) => fs.rmSync(path.join(d, 'evidence', 'run.log')) }, 'records', /不存在/));
  test('记录被改动', () => rejects({ after: (d) => fs.appendFileSync(path.join(d, 'evidence', 'run.log'), 'x') }, 'records', /sha256 不同/));
  test('记录路径越界', () => rejects({ mutate: (ev) => { ev.records = [{ kind: 'log', file: '../../etc/hosts', sha256: sha('x') }]; } }, 'records', /越界/));
});

test('verification.json 不是合法 JSON', async () => {
  const root = makeWork();
  fs.writeFileSync(path.join(root, 'work', 'verification.json'), '{ nope');
  const e = publicEntry((await scanLibrary([root], { now: NOW })).entries[0]);
  assert.equal(e.verified, false);
  assert.match(e.verification.reason, /无法解析/);
});

test('render.verified 为 true 不能替代证据', async () => {
  const root = makeWork();
  fs.rmSync(path.join(root, 'work', 'verification.json'));
  const rp = path.join(root, 'work', 'report.json');
  fs.writeFileSync(rp, JSON.stringify({ ...JSON.parse(fs.readFileSync(rp)), render: { verified: true } }));
  const e = publicEntry((await scanLibrary([root], { now: NOW })).entries[0]);
  assert.equal(e.verified, false);
  assert.equal(e.verification.present, false);
});

test('verification.json 内容为 null：算作有证据但不通过', async () => {
  const root = makeWork();
  fs.writeFileSync(path.join(root, 'work', 'verification.json'), 'null');
  const e = publicEntry((await scanLibrary([root], { now: NOW })).entries[0]);
  assert.equal(e.verification.present, true);
  assert.equal(e.verified, false);
});

test('非 ZIP 格式的安装包（按键名识别）不按 ZIP 结构判空壳', async () => {
  const root = makeWork({ pkg: false });
  const dir = path.join(root, 'work');
  fs.writeFileSync(path.join(dir, 'setup.exe'), 'MZ binary installer');
  const rp = path.join(dir, 'report.json');
  const r = JSON.parse(fs.readFileSync(rp));
  r.artifacts.installer = 'setup.exe';
  fs.writeFileSync(rp, JSON.stringify(r));
  const e = publicEntry((await scanLibrary([root], { now: NOW })).entries[0]);
  assert.equal(e.packageInfo.installer.shell, null);
  assert.equal(e.exported, true);
  assert.equal(e.verified, false, '证据没覆盖这个安装包');
});

test('未通过核对的记录文件不进白名单；声明的同名 artifact 不被覆盖', async () => {
  const root = makeWork({
    mutate: (ev) => { ev.records.push({ kind: 'log', file: 'private.txt', sha256: sha('wrong') }); },
    after: (d) => {
      fs.writeFileSync(path.join(d, 'private.txt'), 'secret');
      const rp = path.join(d, 'report.json');
      const r = JSON.parse(fs.readFileSync(rp));
      r.artifacts['record-1'] = 'preview.mp4';
      fs.writeFileSync(rp, JSON.stringify(r));
    },
  });
  const e = publicEntry((await scanLibrary([root], { now: NOW })).entries[0]);
  assert.equal(e.verified, true, '有一份可核对的日志即可');
  assert.equal(e.files['record-1'].rel, 'preview.mp4');
  assert.equal(e.verification.records[0].artifact, 'record-1-2');
  assert.ok(!Object.values(e.files).some((f) => f.rel === 'private.txt'));
});

test('实机记录和安装包清单能通过 /media 下载，并进入作品 ZIP', async () => {
  const { server } = createGalleryServer({ roots: [makeWork()] });
  await new Promise((r) => server.listen(0, '127.0.0.1', r));
  const port = server.address().port;
  const get = (p) => new Promise((resolve, reject) => {
    http.get({ host: '127.0.0.1', port, path: p, headers: { host: `127.0.0.1:${port}` } }, (res) => {
      const chunks = [];
      res.on('data', (c) => chunks.push(c));
      res.on('end', () => resolve({ status: res.statusCode, body: Buffer.concat(chunks) }));
    }).on('error', reject);
  });
  try {
    const key = encodeURIComponent('0:work');
    assert.equal((await get(`/media/${key}/record-1`)).status, 200);
    assert.equal((await get(`/media/${key}/package.manifest`)).status, 200);
    const zip = await get(`/bundle/${key}.zip`);
    const zp = path.join(tmp, 'bundle.zip');
    fs.writeFileSync(zp, zip.body);
    const names = execFileSync('unzip', ['-Z1', zp]).toString();
    assert.match(names, /work\/evidence\/run\.log/);
    assert.match(names, /work\/dist\/work-pack\.zip\.manifest\.json/);
  } finally {
    server.close();
  }
});
