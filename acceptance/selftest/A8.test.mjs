// 只检查协议和故障分支。所有结果均为临时合成数据，不作为验收记录。
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { linkSync, mkdirSync, mkdtempSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import { test } from 'node:test';
import { tracePlan } from '../checks/A8-author.mjs';
import { children, checkResult } from '../checks/A8-run.mjs';
import { json, read, relative, repo } from '../checks/A8-io.mjs';

function temp(t) {
  const out = path.join(repo, 'out');
  mkdirSync(out, { recursive: true });
  const dir = mkdtempSync(path.join(out, 'a8-protocol-'));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  return dir;
}

test('trace 拒绝失败、假修订、其他项目、模板、未提交的改稿和伪造版本', () => {
  const project = 'unit', first = '1'.repeat(64), next = '2'.repeat(64), id = 'b'.repeat(64);
  const calls = [
    { name: 'project_create', status: 'created', args: { dir: project }, revision: 1 },
    { name: 'project_balance', status: 'analyzed', id },
    { name: 'project_apply', status: 'written', revision: 2, args: { project, note: 'test' } },
    { name: 'project_balance', status: 'analyzed', id: 'a'.repeat(64), args: { project, against: id } },
    { name: 'project_validate', status: 'valid' },
  ].map((c, i) => ({ at: new Date(i).toISOString(), via: i ? 'mcp' : 'cli', args: { project },
    exitCode: 0, sources: i < 2 ? first : next, ...c }));
  const parse = list => tracePlan(Buffer.from(list.map(c => JSON.stringify(c)).join('\n')), repo);
  assert.equal(parse(calls).revision, 2);
  for (const [i, change] of [
    [0, { via: 'shell' }], [0, { args: { dir: '../elsewhere' } }], [1, { name: 'encounter_examples' }],
    [1, { exitCode: 1 }], [2, { revision: 4 }], [2, { name: 'create_project' }], [2, { args: { project: 'other' } }],
    [2, { args: { project, dryRun: true } }], [2, { args: { project, edits: [{ path: '../x.json' }] } }],
    [2, { args: { project, edits: [{ path: 'models/fake.bbmodel' }] } }], [2, { exitCode: 1, write: true }],
    [3, { args: { project, against: first } }], [3, { sources: first }], [4, { exitCode: 1, version: 2 }],
  ]) assert.throws(() => parse(calls.with(i, { ...calls[i], ...change })), JSON.stringify(change));
});

test('外部路径、软链接、硬链接和越界结果路径都不得使用', t => {
  const root = temp(t), work = path.join(root, 'inside');
  mkdirSync(work);
  const file = path.join(root, 'outside.json');
  writeFileSync(file, 'private');
  symlinkSync(root, path.join(work, 'sub'));
  symlinkSync(file, path.join(work, 'link'));
  linkSync(file, path.join(work, 'hard'));
  for (const name of ['../outside.json', file, 'sub/outside.json', 'link', 'hard']) assert.throws(() => read(work, name));
  const run = result => spawnSync(path.join(repo, 'acceptance/checks/A8.sh'), [], {
    cwd: work, env: { PATH: process.env.PATH, ACCEPT_REPO: repo, ACCEPT_WORK: work, ACCEPT_RESULT: result },
  });
  assert.notEqual(run(file).status, 0);
  const result = path.join(work, 'result.json');
  assert.equal(run(result).status, 1);
  assert.equal(json(work, 'result.json').status, 'fail');
  assert.match(json(work, 'result.json').reason, /ACCEPT_A8_WORKSPACE/);
});

const content = { project: 'unit', encounter: 'arena', actor: 'enemy', mob: 'unit', skill: 'hit', required: ['hit'],
  model: 'body', modelHash: 'bodySha', fxModel: 'skill.bbmodel', fxHash: 'fxSha', stage: 'cast',
  ref: 'fx', play: [{ animation: 'open' }], drop: { id: 'prize' } };
const input = { project: path.join(repo, 'out/a8-protocol/ws/unit'), content, hashes: { file: 'sha' }, origin: { sources: 'sha' } };

function fake(id, work) {
  const put = (file, value) => {
    const dest = path.join(work, file);
    mkdirSync(path.dirname(dest), { recursive: true });
    writeFileSync(dest, typeof value === 'string' || Buffer.isBuffer(value) ? value : JSON.stringify(value));
    return relative(dest);
  };
  const frame = put('fake.png', Buffer.from('89504e470d0a1a0a0000000d49484452' + '00'.repeat(24), 'hex'));
  const boss = { role: 'boss', name: 'TS_unit', casts: { a: 'first', b: 'second' } };
  const report = target => ({ format: 'tickstage.compile-report', projectId: 'unit', target, status: 'ok',
    implemented: true, accepted: [], inputs: input.hashes, plan: { exportMobs: ['unit'] }, output: { mobs: { unit: boss } } });
  const evidence = {};
  if (id === 'A2') {
    put('logs/describe.log', 'command\nenv\n' + JSON.stringify({ inputHashes: input.hashes }));
    Object.assign(evidence, { project: relative(input.project), inputs: { encounter: 'arena' }, outcome: { digest: 'test' },
      frame, image: { grayStdDev: 9 }, negative: { missing: 'absent' },
      encounter: put('encounter.json', { id: 'arena', actors: [{ id: 'enemy' }] }),
      replay: put('replay.json', { id: 'arena', seed: 7, summary: { digest: 'test' },
        events: [{ actor: 'enemy', type: 'release', ability: 'hit' }] }) });
  } else if (id === 'A3' || id === 'A4') {
    put('input-check.json', { targets: { 'studio-combat': report('studio-combat') } });
    evidence.project = put('case.json', { ...content, encounter: 'accept_live', defaultBinding: false });
    for (const sid of id === 'A3' ? ['live', 'reloadtest'] : ['auto', 'player']) {
      evidence[sid + '/comparison'] = put(sid + '/comparison.json', { byteEqual: true, firstDifference: null,
        phase: { paper: [[1]] }, cast: { paper: [[1, 'boss', 'hit']] } });
      for (const kind of ['paper', 'offline']) evidence[sid + '/' + kind + '.replay'] = put(sid + '/' + kind, { test: true });
    }
    evidence.alignment = put('alignment.json', { visible: true });
    evidence.reload = put('reload.json', [4, 7]);
    evidence.offline = evidence['live/skill'] = frame;
  } else {
    Object.assign(evidence, { boss: boss.name, casts: Object.values(boss.casts), screenshots: [frame, put('second.png', read(work, 'fake.png'))],
      serverLog: put('server.log', 'synthetic'), compile: put('mm/compile-report.json', report('mythicmobs')) });
    if (id === 'A12') evidence.me = put('me/compile-report.json', report('modelengine'));
  }
  put('result.json', { status: 'pass', reason: 'synthetic', steps: [{ status: 'pass' }], evidence });
  return 0;
}

test('仅模拟接口，验证顺序、独立目录、同一工程、每步前后回读及失败停止', t => {
  const root = temp(t), seen = [], report = { steps: [], evidence: {} };
  let reads = 0;
  children(root, { ...input, unchanged: () => reads++ }, report, (id, work, project) => {
    assert.equal(project, input.project);
    assert.equal(work, path.join(root, id));
    seen.push(id);
    return fake(id, work);
  });
  assert.deepEqual(seen, ['A2', 'A3', 'A4', 'A6', 'A12']);
  assert.equal(reads, 10);
  assert.throws(() => children(temp(t), { ...input, unchanged: () => { if (++reads === 12) throw new Error('变更'); } },
    { steps: [], evidence: {} }, fake), /变更/);
  for (const id of seen) {
    const work = path.join(root, id), original = json(work, 'result.json');
    const reject = (mod, code = 0) => {
      writeFileSync(path.join(work, 'result.json'), JSON.stringify({ ...original, ...mod }));
      assert.throws(() => checkResult(id, code, work, input));
    };
    reject({}, 1);
    reject({ status: 'unimplemented' }, 3);
    reject({ status: 'fail' });
    reject({ steps: [{ status: 'fail' }] });
    reject({ evidence: {} });
    reject({ evidence: { ...original.evidence, project: 'elsewhere', boss: 'another' } });
    fake(id, work);
    assert.throws(() => checkResult(id, 0, work, { ...input, hashes: { file: 'wrong' } }));
    if (id !== 'A2') {
      const targets = Object.fromEntries(['studioCombat', 'mythicMobs', 'modelEngine'].map(k => [k, { accept: [{ feature: 'unconfirmed' }] }]));
      assert.throws(() => checkResult(id, 0, work, { ...input, targets }));
    }
    rmSync(path.join(work, 'result.json'));
    assert.throws(() => checkResult(id, 0, work, input));
  }
});
