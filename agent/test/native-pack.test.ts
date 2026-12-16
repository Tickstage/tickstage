import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import fs, { mkdirSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import { test, type TestContext } from 'node:test';
import { nativePack } from '../src/native-pack.ts';

function fixture(t: TestContext) {
  const base = path.resolve(import.meta.dirname, '../../out');
  fs.mkdirSync(base, { recursive: true });
  const dir = fs.mkdtempSync(path.join(base, 'native-pack-'));
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }));
  const root = path.join(dir, 'native');
  const out = path.join(dir, 'run', 'native');
  fs.mkdirSync(root);
  function put(name: string, bytes: string | Buffer = '# 仅注释\n') {
    const file = path.join(root, name);
    fs.mkdirSync(path.dirname(file), { recursive: true });
    writeFileSync(file, bytes);
    return file;
  }
  return { dir, root, out, put };
}

function hash(bytes: string | Buffer) {
  return createHash('sha256').update(bytes).digest('hex');
}

test('预检不创建目录，独立交付原样保留 BOM、注释、换行、嵌套引用与未知机制', t => {
  const { root, out, put } = fixture(t);
  const originals = {
    'DropTables/rain.yml': 'Rain:\n  Drops:\n  - Pearl 1 1\n',
    'Items/pearl.yaml': 'Pearl:\n  Id: DIAMOND',
    'Mobs/rain.yml': 'Rain:\n  Skills:\n  - skill{s=Mist} @self\n',
    'Skills/章节/one/mist.yaml': '\uFEFF# 雨后 🌧️\r\nMist:\r\n  Skills:\r\n  - 未知机制{x=1} @self  # 留白  \r\n',
  };
  const entries = Object.entries(originals);
  for (const [key, text] of entries.toReversed()) put(key, text);
  const files = Object.fromEntries(entries.map(([key, text]) => [key, hash(text)]));
  const plan = nativePack(root, out, false);
  assert.deepEqual(plan, {
    files, digest: hash(JSON.stringify(files)), verified: false, verificationScope: 'file-bytes-only',
    semanticsVerified: false, inGameVerified: false,
  });
  assert.equal(fs.existsSync(path.dirname(out)), false);
  const done = nativePack(root, out, true);
  assert.deepEqual(done, { ...plan, directory: out, verified: true });
  for (const [key, text] of entries) {
    assert.deepEqual(fs.readFileSync(path.join(out, key)), Buffer.from(text));
    assert.deepEqual(fs.readFileSync(path.join(root, key)), Buffer.from(text));
  }
  writeFileSync(path.join(out, entries[0][0]), 'edited');
  assert.equal(fs.readFileSync(path.join(root, entries[0][0]), 'utf8'), entries[0][1]);
  assert.throws(() => nativePack(root, out, true), { code: 'native_exists' });
  assert.equal(fs.readFileSync(path.join(out, entries[0][0]), 'utf8'), 'edited');
});

test('单类别即可，清单与目录位置无关，改字节或改路径会改变摘要，完全不解析 YAML', t => {
  const a = fixture(t);
  const b = fixture(t);
  const text = 'not: [valid YAML\n!!js/function "throw 1"';
  a.put('Skills/a.yml', text);
  const file = b.put('Skills/a.yml', text);
  const original = nativePack(a.root, a.out, true);
  assert.equal(nativePack(b.root, b.out, false).digest, original.digest);
  writeFileSync(file, text + '\n');
  assert.notEqual(nativePack(b.root, b.out, false).digest, original.digest);
  writeFileSync(file, text);
  fs.renameSync(file, path.join(b.root, 'Skills/b.yml'));
  assert.notEqual(nativePack(b.root, b.out, false).digest, original.digest);
});

test('拒绝空根目录、空子目录和不受支持的条目，预检失败不落盘', t => {
  const { root, out, put } = fixture(t);
  assert.throws(() => nativePack(root, out, true), { code: 'native_empty' });
  put('Mobs/good.yml');
  fs.mkdirSync(path.join(root, 'Mobs/empty'));
  assert.throws(() => nativePack(root, out, true), { code: 'native_empty' });
  fs.rmdirSync(path.join(root, 'Mobs/empty'));
  for (const [name, code] of [
    ['root.yaml', 'native_category'], ['skills/test.yml', 'native_category'],
    ['Scripts/test.yml', 'native_category'], ['Mobs/bad.yml.js', 'native_file'],
    ['Mobs/.hidden.yml', 'native_path'], ['Mobs/a:b.yml', 'native_path'],
    ['Mobs/CON.yml', 'native_path'], ['Mobs/bad\nname.yaml', 'native_path'],
    ...(path.sep === '/' ? [['Mobs/..\\escape.yml', 'native_path']] : []),
  ]) {
    const { root, out, put } = fixture(t);
    put(name);
    for (const emit of [false, true]) assert.throws(() => nativePack(root, out, emit), { code }, name);
    assert.equal(fs.existsSync(path.dirname(out)), false);
  }
  for (const bytes of [Buffer.alloc(0), Buffer.from([0xff]), Buffer.from('x\0y')]) {
    put('Mobs/bad.yaml', bytes);
    assert.throws(() => nativePack(root, out, true), { code: 'native_encoding' });
  }
  assert.equal(fs.existsSync(path.dirname(out)), false);
});

test('拒绝非法路径、双向重叠和已存在的空目录或文件', t => {
  const { root, dir, out, put } = fixture(t);
  const file = put('Items/a.yml');
  // @ts-expect-error Raw CLI values must not implicitly authorize an emission.
  assert.throws(() => nativePack(root, out, 'false'), { code: 'native_emit' });
  for (const [src, dst, code] of [
    ['native', out, 'native_path'], [root, 'run', 'native_path'],
    [root, dir + '/run/../other', 'native_path'], [file, out, 'native_directory'],
    [path.join(dir, 'missing'), out, 'native_directory'], [root, root, 'native_overlap'],
    [root, dir, 'native_overlap'], [root, path.join(root, 'copy'), 'native_overlap'],
    [root, path.join(dir, 'NATIVE', 'copy'), 'native_overlap'],
  ]) assert.throws(() => nativePack(src, dst, true), { code });
  fs.mkdirSync(out, { recursive: true });
  for (const emit of [false, true]) assert.throws(() => nativePack(root, out, emit), { code: 'native_exists' });
  assert.deepEqual(fs.readdirSync(out), []);
  fs.rmdirSync(out);
  writeFileSync(out, 'old');
  assert.throws(() => nativePack(root, out, true), { code: 'native_directory' });
  assert.equal(fs.readFileSync(out, 'utf8'), 'old');
});

test('预检后若其他进程先创建了目标目录，拒绝写入并保留其内容', t => {
  const { root, out, put } = fixture(t);
  put('Items/a.yml');
  const marker = path.join(out, 'other');
  t.mock.method(fs, 'mkdirSync', (dir: string, options?: { recursive: boolean }) => {
    if (dir === out) {
      mkdirSync(out);
      writeFileSync(marker, 'other');
    }
    return mkdirSync(dir, options);
  });
  assert.throws(() => nativePack(root, out, true), { code: 'EEXIST' });
  assert.deepEqual(fs.readdirSync(out), ['other']);
  assert.equal(fs.readFileSync(marker, 'utf8'), 'other');
});

test('拒绝软链、悬空链接、硬链及输入和输出的链接祖先', t => {
  const { dir, root, out, put } = fixture(t);
  const src = put('Mobs/a.yml');
  const link = path.join(root, 'Mobs/b.yml');
  for (const target of [src, dir, out]) {
    fs.symlinkSync(target, link);
    assert.throws(() => nativePack(root, out, true), { code: 'native_link' });
    fs.unlinkSync(link);
  }
  fs.linkSync(src, link);
  assert.throws(() => nativePack(root, out, false), { code: 'native_link' });
  fs.unlinkSync(link);
  const alias = path.join(dir, 'alias');
  fs.symlinkSync(dir, alias);
  assert.throws(() => nativePack(path.join(alias, 'native'), out, true), { code: 'native_link' });
  assert.throws(() => nativePack(root, path.join(alias, 'new'), true), { code: 'native_link' });
  fs.symlinkSync(root, path.dirname(out));
  assert.throws(() => nativePack(root, out, true), { code: 'native_link' });
  assert.deepEqual(fs.readdirSync(root), ['Mobs']);
});

test('即使本机不能同时创建两个大小写变体，也检查文件和目录名碰撞', t => {
  const { root, out, put } = fixture(t);
  put('Mobs/A.yml');
  put('Mobs/B/test.yml');
  const read = fs.readdirSync;
  for (const name of ['a.yml', 'b']) {
    const mock = t.mock.method(fs, 'readdirSync', (dir: string, options: { encoding: 'buffer' }) => {
      const names = read(dir, options);
      if (dir === path.join(root, 'Mobs')) names.push(Buffer.from(name));
      return names;
    });
    assert.throws(() => nativePack(root, out, true), { code: 'native_collision' });
    mock.mock.restore();
  }
  assert.equal(fs.existsSync(out), false);
});

test('回读能查出改写、缺失和多余文件，失败只清理本次交付', t => {
  const { root, out, put } = fixture(t);
  const original = put('Skills/a.yml');
  put('Skills/b.yml');
  const previous = path.join(path.dirname(out), 'previous');
  fs.mkdirSync(previous, { recursive: true });
  writeFileSync(path.join(previous, 'old.yml'), 'old');
  for (const fault of ['changed', 'missing', 'extra']) {
    const mock = t.mock.method(fs, 'writeFileSync', (file: string, bytes: Buffer, options: { flag: string }) => {
      if (path.basename(file) !== 'a.yml') return writeFileSync(file, bytes, options);
      if (fault === 'missing') return;
      writeFileSync(file, fault === 'changed' ? 'changed' : bytes, options);
      if (fault === 'extra') writeFileSync(path.join(out, 'Skills/extra.yml'), 'extra');
    });
    assert.throws(() => nativePack(root, out, true), { code: 'native_mismatch' });
    mock.mock.restore();
    assert.equal(fs.existsSync(out), false);
    assert.equal(fs.readFileSync(original, 'utf8'), '# 仅注释\n');
    assert.equal(fs.readFileSync(path.join(previous, 'old.yml'), 'utf8'), 'old');
  }
});
