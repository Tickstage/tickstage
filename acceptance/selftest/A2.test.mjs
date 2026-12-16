import assert from 'node:assert/strict';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import test from 'node:test';
import { breakSkill, checkDiagnostic, checkImage, checkReplay, selectInputs } from '../checks/A2.mjs';

test('A2 按工程的实际遭遇和默认导演镜头选输入，缺少镜头时不借用样例', () => {
  const director = { visuals: 'v.json', stage: 's.json', shots: { a: 'first.json', b: 'second.json' } };
  const manifest = { id: 'different', preview: { director, defaults: { shot: 'b' } } };
  const description = { ok: true, manifest, combat: { encounters: [{ id: 'duel' }] } };
  assert.deepEqual(selectInputs(description), { encounter: 'duel', visuals: 'v.json', stage: 's.json', shot: 'second.json' });
  delete manifest.preview.defaults;
  assert.equal(selectInputs(description).shot, 'first.json');
  director.shots = {};
  assert.throws(() => selectInputs(description), /镜头/);
});

test('A2 校对模拟与回放，拒绝摘要变化、串场、缺帧或伪造的结果', () => {
  const outcome = { winner: 'red', reason: 'victory', seed: 7, durationTicks: 2, digest: '0123456789abcdef' };
  const sim = { ok: true, id: 'duel', frames: 2, outcome };
  const frames = [0, 1].map(tick => ({ tick, actors: [{ id: 'boss' }] }));
  const replay = { format: 'studio.replay', version: 1, id: 'duel', seed: 7, durationTicks: 2, summary: outcome, frames };
  assert.equal(checkReplay(sim, replay, 'duel').digest, outcome.digest);
  assert.throws(() => checkReplay(sim, replay, 'duel', 'cef5ebfe7646514d'), /摘要变化/);
  assert.throws(() => checkReplay(sim, replay, 'other'), /遭遇 ID/);
  assert.throws(() => checkReplay(sim, { ...replay, frames: [frames[1]] }, 'duel'), /缺帧/);
  assert.throws(() => checkReplay(sim, { ...replay, summary: { ...outcome, winner: 'blue' } }, 'duel'), /回放摘要/);
});

test('A2 校对 PNG 头、镜头尺寸、解码长度与严格大于 2 的灰度标准差', () => {
  const header = Buffer.from('89504e470d0a1a0a0000000d494844520000000200000001', 'hex');
  const size = { width: 2, height: 1 };
  assert.equal(checkImage(header, [0, 6], size).grayStdDev, 3);
  assert.throws(() => checkImage(Buffer.alloc(24), [0, 6], size), /PNG 文件头/);
  assert.throws(() => checkImage(header, [0, 6], { width: 1, height: 2 }), /宽度/);
  assert.throws(() => checkImage(header, [0], size), /像素数量/);
  for (const gray of [[17, 17], [0, 4]]) assert.throws(() => checkImage(header, gray, size), /纯色/);
});

test('A2 反例只改已引用怪物的真实技能，处理数组源文件、阶段和已有同名技能', t => {
  const dir = mkdtempSync(path.join(tmpdir(), 'a2-'));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const file = 'mobs.json';
  const mobs = [{ id: 'unused', abilities: ['zap'] }, { id: 'ogre', phases: [{ abilities: ['zap'] }] }];
  const combat = { mobs, encounters: [{ actors: [{ mobRef: 'ogre' }] }], skills: [{ id: 'zap' }, { id: 'a2_missing_skill' }] };
  const sourceMap = { '/combat/mobs/1': { file, pointer: '/1' } };
  writeFileSync(path.join(dir, file), JSON.stringify(mobs));
  const change = breakSkill({ combat, sourceMap }, dir);
  assert.deepEqual(change, { file, pointer: '/1/phases/0/abilities/0', original: 'zap', missing: 'a2_missing_skill_' });
  mobs[1].phases[0].abilities[0] = change.missing;
  assert.deepEqual(JSON.parse(readFileSync(path.join(dir, file))), mobs);
});

test('A2 必须在同一条诊断里匹配错误码、文件和完整 JSON Pointer', () => {
  const target = { file: 'fight.json', pointer: '/actors/2/abilities/0' };
  const error = { code: 'unknown_skill_ref', ...target };
  assert.equal(checkDiagnostic({ ok: false, errors: [error] }, target), 'fight.json:/actors/2/abilities/0');
  const errors = [{ ...error, file: 'other.json' }, { ...error, pointer: '/actors/2/abilities/01' }, { ...error, code: 'unknown_mob_ref' }];
  assert.throws(() => checkDiagnostic({ ok: false, errors }, target), /unknown_skill_ref/);
  assert.throws(() => checkDiagnostic({ ok: true, errors: [error] }, target), /unknown_skill_ref/);
});
