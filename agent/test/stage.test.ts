import { test } from 'node:test';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import path from 'node:path';
import { tmpdir } from 'node:os';
import { existsSync, mkdtempSync, readFileSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { init } from '../src/stage-init.ts';
import { author, openSource, runCopy } from '../src/stage-data.ts';
import { prepareRevision, revision, tree } from '../src/revisions.ts';

function publish(...args: Parameters<typeof prepareRevision>) {
  const candidate = prepareRevision(...args);
  candidate.activate();
  return candidate;
}

function fixture(t: { after: (fn: () => void) => void }) {
  const root = mkdtempSync(path.join(tmpdir(), 'stage test '));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  return init(root);
}
function build(entry: string, dest: string) {
  writeFileSync(path.join(dest, 'output.json'), readFileSync(entry));
}

test('stage init refuses to replace existing work and never launches the entry', t => {
  const { root, entry } = fixture(t);
  const original = readFileSync(entry, 'utf8');
  assert.throws(() => init(root), { code: 'not_empty' });
  assert.equal(readFileSync(entry, 'utf8'), original);
  assert.ok(!existsSync(path.join(root, 'out')));
});

test('stable snapshots preserve revisions and detect manual edits', t => {
  const { root, entry } = fixture(t);
  const one = publish(entry, true, build).result;
  assert.equal(publish(entry, false, build).result.id, one.id);
  writeFileSync(entry, 'v2');
  const two = publish(entry, true, build).result;
  assert.notEqual(two.id, one.id);
  assert.equal(revision(root, one.id).id, one.id);
  const changed = path.join(two.dir, 'output.json');
  writeFileSync(changed, 'hand edited');
  assert.throws(() => publish(entry, false, build), { code: 'dirty_output' });
  assert.equal(readFileSync(changed, 'utf8'), 'hand edited');
  assert.throws(() => revision(root, '../escape'), { code: 'revision_not_found' });
});

test('incomplete, unstable or stale builds cannot advance the published revision', t => {
  const { entry, root } = fixture(t);
  const first = publish(entry, true, build).result;
  assert.throws(() => publish(entry, false, () => { throw Error('bad model'); }), /bad model/);
  let count = 0;
  assert.throws(() => publish(entry, true, (_, dir) => {
    writeFileSync(path.join(dir, 'file'), String(++count));
  }), { code: 'non_deterministic' });
  assert.equal(count, 2);
  assert.throws(() => publish(entry, false, (file, dir) => {
    build(file, dir);
    writeFileSync(file, 'edited during build');
  }), { code: 'stale_source' });
  assert.equal(revision(root).id, first.id);
});

test('native copies are independent and never mixed with the v1 project', t => {
  const { entry, root } = fixture(t);
  const file = path.join(root, 'native', 'custom.yml');
  writeFileSync(file, 'first');
  const one = publish(entry, true, build).result;
  writeFileSync(file, 'second');
  const two = publish(entry, true, build).result;
  assert.deepEqual(one.outputs, two.outputs);
  assert.notEqual(one.id, two.id);
  const original = path.resolve(one.dir, '../support/native/custom.yml');
  assert.equal(readFileSync(original, 'utf8'), 'first');
  writeFileSync(original, 'manual');
  assert.throws(() => revision(root, one.id), { code: 'dirty_output' });
});

test('a linked asset or output tree is refused', t => {
  const { root, entry } = fixture(t);
  const link = path.join(root, 'assets', 'model.bbmodel');
  symlinkSync(entry, link);
  assert.throws(() => tree(root, 'source'), { code: 'unsafe_entry' });
  rmSync(link);
  symlinkSync(path.join(root, 'src'), path.join(root, 'out'));
  assert.throws(() => publish(entry, false, build), { code: 'unsafe_entry' });
});

test('worker rejects non-data values and propagates useful locations', t => {
  const { entry } = fixture(t);
  for (const bad of ['NaN', '() => {}', 'new Map()', 'Infinity']) {
    writeFileSync(entry, "export default {id:'a',bad:" + bad + "}");
    assert.throws(() => author(entry), { code: 'author_error' });
  }
  writeFileSync(entry, "throw new Error('unbuildable')");
  assert.throws(() => author(entry), (e: any) => /main.ts/.test(e.details.location));
  writeFileSync(entry, "export default {id:'ok', model:'z'.repeat(2 ** 20)}");
  assert.equal(author(entry).model.length, 2 ** 20);
});

test('inspect of a workspace with no generated data never imports the author entry', t => {
  const { root, entry } = fixture(t);
  const marker = path.join(root, 'seen');
  writeFileSync(entry, "import {writeFileSync} from 'node:fs'; writeFileSync(" + JSON.stringify(marker) + ", 'yes')");
  const r = spawnSync(process.execPath, [path.resolve(import.meta.dirname, '../src/stage.ts'), 'inspect', root],
    { encoding: 'utf8' });
  assert.notEqual(r.status, 0);
  assert.equal(JSON.parse(r.stdout).code, 'missing_revision');
  assert.ok(!existsSync(marker));
});

test('inspecting the path printed by make leaves frozen data unchanged', t => {
  const { root, entry } = fixture(t);
  const { result } = publish(entry, false, (_, dir) => {
    writeFileSync(path.join(dir, 'tickstage.project.json'), '{}');
  });
  const source = openSource(result.dir);
  assert.equal(source.root, result.root);
  const copy = runCopy(source);
  assert.equal(existsSync(path.join(result.dir, 'out')), false);
  assert.equal(readFileSync(path.join(copy.dir, 'tickstage.project.json'), 'utf8'), '{}');
  assert.equal(revision(root).id, result.id);
});

test('a failed delivery leaves latest unchanged and an older build cannot replace a newer revision', t => {
  const { root, entry } = fixture(t);
  const first = publish(entry, false, build).result;
  writeFileSync(entry, 'v2');
  const candidate = prepareRevision(entry, false, build);
  assert.equal(revision(root).id, first.id);
  assert.equal(revision(root, candidate.result.id).id, candidate.result.id);
  writeFileSync(entry, 'v3');
  const third = publish(entry, false, build).result;
  assert.throws(() => candidate.activate(), { code: 'stale_source' });
  assert.equal(revision(root).id, third.id);
});
