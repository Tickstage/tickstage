/** Exercise the public commands, using only a local build and the checked-in source example. */
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { mkdtempSync, cpSync, appendFileSync, existsSync, rmSync, readFileSync, writeFileSync, mkdirSync, chmodSync } from 'node:fs';
import { spawnSync } from 'node:child_process';
import path from 'node:path';
import { tmpdir } from 'node:os';

const repo = path.resolve(import.meta.dirname, '../..');
const text = file => readFileSync(file, 'utf8');
const json = file => JSON.parse(text(file));

function stage(ok, ...args) {
  const run = spawnSync(path.join(repo, 'stage'), args, { cwd: repo, encoding: 'utf8', timeout: 180000 });
  const report = JSON.parse(run.stdout || 'null');
  assert.equal(run.status, ok ? 0 : 1, (run.stderr + run.stdout).slice(-1600));
  assert.equal(report?.ok, ok);
  return report;
}

function workspace(t) {
  const scratch = mkdtempSync(path.join(tmpdir(), 'stage example '));
  t.after(() => rmSync(scratch, { recursive: true, force: true }));
  const root = path.join(scratch, 'author');
  return { scratch, root, entry: stage(true, 'init', root).entry };
}

test('portable static inspection, real preview and rollback on failed requests', t => {
  const { scratch, root, entry } = workspace(t);
  const first = stage(true, 'make', entry, '--repro', '--view', 'orbit');
  assert.ok(first.activated && first.rebuilt);
  assert.equal(first.preview.count, 10);
  const frozen = path.join(scratch, 'portable');
  cpSync(first.project, frozen, { recursive: true });
  const marker = path.join(scratch, 'unexpected');
  writeFileSync(path.join(frozen, 'main.ts'), "import {writeFileSync} from 'node:fs'; writeFileSync(" + JSON.stringify(marker) + ", 'bad')");
  chmodSync(frozen, 0o555);
  try {
    const result = stage(true, 'inspect', frozen, '--model', 'dial', '--clip', 'turn', '--ticks', '0,9');
    assert.ok(existsSync(result.preview.sheet));
    assert.equal(stage(false, "inspect", frozen, "--against", first.revision).code, "data_only");
    assert.ok(!existsSync(marker) && !existsSync(path.join(frozen, 'out')));
  } finally { chmodSync(frozen, 0o755); }
  const again = stage(true, 'inspect', first.project, '--view', 'orbit');
  assert.ok(again.preview.cached);
  assert.ok(!existsSync(path.join(first.project, 'out')));
  rmSync(first.preview.sheet);
  const fresh = stage(true, 'inspect', root, '--view', 'orbit');
  assert.ok(!fresh.preview.cached && existsSync(fresh.preview.sheet));
  const latest = () => text(path.join(root, 'out/revisions/latest')).trim();
  appendFileSync(entry, '\n// minor revision\n');
  for (const args of [['--fx', 'absent'], ['--check', '--native-mm', '--emit'], ['--check', '--targets', 'studio-combat', '--emit']]) {
    const result = stage(false, 'make', entry, ...args);
    assert.notEqual(result.revision, first.revision);
    assert.equal(latest(), first.revision);
  }
  mkdirSync(path.join(root, 'native', 'Skills'));
  const yaml = '# manually authored\nClock:\n  Skills:\n    - skill{s=Rise} @self\n';
  writeFileSync(path.join(root, 'native/Skills/Clock.yml'), yaml);
  const second = stage(true, 'make', entry, '--check', '--native-mm', '--targets', 'modelengine', '--emit', '--against', first.revision);
  assert.ok(second.native.verified && !second.native.inGameVerified && !second.native.semanticsVerified);
  assert.equal(text(path.join(second.native.directory, 'Skills/Clock.yml')), yaml);
  assert.ok(second.diff.inputs.some(f => f.file === 'native/Skills/Clock.yml'));
  assert.ok(second.delivery.verification.ok);
  assert.equal(latest(), second.revision);
});

test('Mist Harbor retimes one skill and reuses all other combat definitions', t => {
  const { root, entry } = workspace(t);
  cpSync(path.join(repo, 'examples/author/mist'), path.dirname(entry), { recursive: true });
  const timing = path.join(root, 'src/timing.ts');
  const final = text(timing);
  writeFileSync(timing, final.replace('impact = 24', 'impact = 30').replace('marks = 24', 'marks = 12'));
  const a = stage(true, 'make', entry, '--check', '--repro');
  writeFileSync(timing, final);
  const view = ['--encounter', 'harbour', '--event', 'warden:return:cast:1', '--ticks', '0,23,24,32',
    '--views', 'front,side,top', '--seed', '7'];
  const b = stage(true, 'make', entry, '--repro', ...view, '--against', a.revision, '--targets', 'studio-combat', '--emit');
  assert.ok(b.delivery.verification.ok);
  assert.equal(b.budget.bbmodels, 5);
  assert.equal(b.delivery.budget.targets[0].mostPartsPerActor, 14);
  assert.equal(b.delivery.budget.targets[0].mostDisplayEntitiesPerFx, 24);
  assert.equal(b.delivery.budget.multiplayer, 'unknown');
  assert.deepEqual(b.diff.inputs.map(f => f.file), ['src/timing.ts']);
  assert.deepEqual(b.diff.changes.map(f => f.file), ['combat/skills/return.json','models/keeper.bbmodel','models/noon.bbmodel']);
  assert.equal(b.preview.count, 12);
  assert.equal(b.diff.visual.compared, 12);
  const detail = json(b.report);
  assert.equal(detail.diff.preview.event.windup, 30);
  assert.equal(detail.preview.event.windup, 24);
  assert.ok(detail.diff.visual.samples.some(s => s.tick === detail.preview.eventTick + 24 && s.changedRatio > 0));
  assert.ok(detail.preview.frames.every(f => existsSync(f.path)));
  assert.ok(stage(true, 'inspect', root, ...view).preview.cached);
  const blocked = stage(false, 'inspect', root, '--targets', 'mythicmobs,modelengine', '--emit');
  assert.equal(blocked.delivery.code, 'capability_blocked');
  assert.equal(blocked.delivery.targets.modelengine.status, 'ok');
  assert.ok(blocked.delivery.acceptTemplate.some(s => s.includes(':mm.fx:omit:')));
  assert.equal(blocked.delivery.delivery, undefined);
});
