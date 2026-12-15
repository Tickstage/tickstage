import { test } from 'node:test';
import assert from 'node:assert/strict';
import { spawn, spawnSync } from 'node:child_process';
import { mkdtempSync, readFileSync, writeFileSync, existsSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { buildEffect, loadEffect } from '../src/index.ts';

const CLI = fileURLToPath(new URL('../src/cli.ts', import.meta.url));
const SDK = pathToFileURL(fileURLToPath(new URL('../src/index.ts', import.meta.url))).href;
const tmp = mkdtempSync(path.join(tmpdir(), 'mcfx-test-'));
process.on('exit', () => rmSync(tmp, { recursive: true, force: true }));

const run = (...args: string[]) => {
  const r = spawnSync(process.execPath, [CLI, ...args], { encoding: 'utf8', cwd: tmp });
  return { code: r.status, out: r.stdout, err: r.stderr };
};

const effectSource = (color: string, extra = '') => `
import { defineEffect, hex } from '${SDK}';
export default defineEffect({
  id: 'hot',
  title: 'hot',
  params: {},
  durationTicks: 40,
  build(s) {
    s.camera({ eye: [0, 2, 8], target: [0, 1, 0], fov: 50 });
    s.environment({ sky: [0, 0, 0], ground: [0.1, 0.1, 0.1] });
    s.burst({ start: 0, duration: 4, color: hex('${color}'), count: 8 });
    ${extra}
  },
});
`;

test('build 到 stdout 的场景与进程内构建字节一致', async () => {
  const r = run('build', 'frost-bloom', '--seed', '9', '--variant', 'dawn');
  assert.equal(r.code, 0, r.err);
  const { effect, file } = await loadEffect('frost-bloom');
  const inproc = buildEffect(effect!, { seed: 9, variant: 'dawn' }, file);
  assert.equal(r.out, inproc.json);
  assert.equal(JSON.parse(r.out).id, 'frost-bloom.dawn.9');
});

test('--param 覆盖、--out 与 --meta', () => {
  const out = path.join(tmp, 'p.json');
  const meta = path.join(tmp, 'p.meta.json');
  const r = run('build', 'copper-bell', '-p', 'strikes=5', '-p', 'patina=0.9', '--out', out, '--meta', meta);
  assert.equal(r.code, 0, r.err);
  const res = JSON.parse(r.out);
  assert.equal(res.ok, true);
  const m = JSON.parse(readFileSync(meta, 'utf8'));
  assert.equal(m.params.strikes, 5);
  assert.equal(m.sha256, res.sha256);
  assert.equal(m.file, 'examples/effects/copper-bell.ts');
});

test('参数错误：退出码 2，stderr 为 JSON', () => {
  const r = run('build', 'nebula-rite', '-p', 'pillars=99');
  assert.equal(r.code, 2);
  assert.equal(r.out, '');
  const d = JSON.parse(r.err);
  assert.equal(d.ok, false);
  assert.equal(d.errors[0].code, 'param_invalid');
  assert.equal(d.errors[0].path, 'params.pillars');
});

test('脚本运行错误：退出码 3，source 指向脚本行', () => {
  const f = path.join(tmp, 'broken.ts');
  writeFileSync(f, effectSource('#ff0000', 'const v: any = undefined; v.boom();'));
  const r = run('build', f);
  assert.equal(r.code, 3);
  const d = JSON.parse(r.err);
  assert.equal(d.errors[0].code, 'script_error');
  assert.match(d.errors[0].source, /broken\.ts:12:\d+$/);
});

test('不支持的 TS 语法给出 SCRIPT_LOAD 与提示', () => {
  const f = path.join(tmp, 'enum.ts');
  writeFileSync(f, `enum A { x }\nexport default A;\n`);
  const r = run('build', f);
  assert.equal(r.code, 3);
  const d = JSON.parse(r.err);
  assert.equal(d.errors[0].code, 'script_load');
  assert.match(d.errors[0].hint, /enum/);
});

test('热改：修改脚本后重跑即得新场景，无需重编译任何东西', () => {
  const f = path.join(tmp, 'hot.ts');
  writeFileSync(f, effectSource('#ff0000'));
  const a = JSON.parse(run('build', f).out);
  writeFileSync(f, effectSource('#0000ff'));
  const b = JSON.parse(run('build', f).out);
  assert.deepEqual(a.emitters[0].color, [1, 0, 0]);
  assert.deepEqual(b.emitters[0].color, [0, 0, 1]);
});

test('watch：文件变更自动重建输出', async () => {
  const f = path.join(tmp, 'watched.ts');
  const out = path.join(tmp, 'watched.json');
  writeFileSync(f, effectSource('#ff0000'));
  const child = spawn(process.execPath, [CLI, 'watch', f, '--out', out], { cwd: tmp, stdio: 'ignore' });
  const waitFor = async (pred: () => boolean, ms = 8000) => {
    const t0 = performance.now();
    while (performance.now() - t0 < ms) {
      if (pred()) return true;
      await new Promise((r) => setTimeout(r, 50));
    }
    return false;
  };
  const color = () => (existsSync(out) ? JSON.parse(readFileSync(out, 'utf8')).emitters[0].color[2] : -1);
  try {
    assert.ok(await waitFor(() => color() === 0), '首次构建');
    await new Promise((r) => setTimeout(r, 300));
    writeFileSync(f, effectSource('#0000ff'));
    assert.ok(await waitFor(() => color() === 1), '变更后重建');
  } finally {
    child.kill();
  }
});

test('batch：种子区间 × 全部变体，写出场景与 manifest，且可重现', () => {
  const dir = path.join(tmp, 'batch');
  const r = run('batch', 'frost-bloom', 'nebula-rite', '--seeds', '1..2', '--variants', 'all', '--out', dir);
  assert.equal(r.code, 0, r.err);
  const m = JSON.parse(readFileSync(path.join(dir, 'manifest.json'), 'utf8'));
  assert.equal(m.total, 16);
  assert.equal(m.failed, 0);
  assert.ok(m.scenes.every((s: { out: string }) => existsSync(path.join(dir, s.out))));
  const first = readFileSync(path.join(dir, m.scenes[0].out), 'utf8');
  run('batch', 'frost-bloom', 'nebula-rite', '--seeds', '1..2', '--variants', 'all', '--out', dir);
  assert.equal(readFileSync(path.join(dir, m.scenes[0].out), 'utf8'), first);
  assert.deepEqual(JSON.parse(readFileSync(path.join(dir, 'manifest.json'), 'utf8')), m);
});

test('batch --plan：参数化任务与重复 id 检测', () => {
  const plan = path.join(tmp, 'plan.json');
  writeFileSync(
    plan,
    JSON.stringify({
      jobs: [
        { effect: 'copper-bell', seed: 1, params: { patina: 0.1 }, id: 'bell.warm' },
        { effect: 'copper-bell', seed: 1, params: { patina: 0.9 }, id: 'bell.cool' },
        { effect: 'copper-bell', seed: 1, params: { patina: 0.5 }, id: 'bell.cool' },
      ],
    }),
  );
  const dir = path.join(tmp, 'plan-out');
  const r = run('batch', '--plan', plan, '--out', dir);
  assert.equal(r.code, 1);
  const m = JSON.parse(readFileSync(path.join(dir, 'manifest.json'), 'utf8'));
  assert.equal(m.failed, 1);
  assert.equal(m.scenes[2].errors[0].code, 'duplicate_scene_id');
  assert.ok(existsSync(path.join(dir, 'bell.warm.json')));
});

test('validate 外部 JSON 与 list/describe/inspect', () => {
  const bad = path.join(tmp, 'bad.json');
  writeFileSync(bad, JSON.stringify({ version: 1 }));
  const v = run('validate', bad);
  assert.equal(v.code, 1);
  assert.ok(JSON.parse(v.out).errors.some((e: { code: string }) => e.code === 'missing_field'));

  const list = JSON.parse(run('list').out);
  assert.ok(list.length >= 3);
  const d = JSON.parse(run('describe', 'nebula-rite').out);
  assert.equal(d.params.pillars.type, 'int');
  const ins = run('inspect', 'copper-bell', '--json');
  assert.equal(ins.code, 0);
  assert.equal(JSON.parse(ins.out).phases.length, 3);
  assert.match(run('inspect', 'copper-bell').out, /终鸣/);
  assert.equal(run('frobnicate').code, 2);
});

test('意外错误（文件缺失、坏 JSON、不可写输出）也输出 JSON 诊断', () => {
  const missing = run('inspect', path.join(tmp, 'nope.json'));
  assert.equal(missing.code, 2);
  assert.equal(JSON.parse(missing.err).errors[0].code, 'io_error');
  const broken = path.join(tmp, 'broken.json');
  writeFileSync(broken, '{"version": 1,');
  const bad = run('inspect', broken);
  assert.equal(bad.code, 2);
  assert.equal(JSON.parse(bad.err).errors[0].code, 'invalid_json');
  const blocker = path.join(tmp, 'blocker');
  writeFileSync(blocker, 'x');
  const unwritable = run('build', 'copper-bell', '--out', path.join(blocker, 'x.json'));
  assert.equal(unwritable.code, 2);
  assert.equal(JSON.parse(unwritable.err).errors[0].code, 'io_error');
  assert.equal(run('inspect', 'copper-bell', '--width', 'abc').code, 0);
});
