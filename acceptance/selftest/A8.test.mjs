// 只检查协议和故障分支。所有结果均为临时合成数据，不作为验收记录。
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { linkSync, mkdirSync, mkdtempSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import { test } from 'node:test';
import { sha256 } from '../../agent/src/util.ts';
import { encodePng } from '../../agent/src/png.ts';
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
const input = { project: path.join(repo, 'out/a8-protocol/ws/unit'), content, hashes: { 'body.bbmodel': 'bodySha' }, origin: { sources: 'sha' } };

function fake(id, work) {
  const put = (file, value) => {
    const dest = path.join(work, file);
    mkdirSync(path.dirname(dest), { recursive: true });
    writeFileSync(dest, typeof value === 'string' || Buffer.isBuffer(value) ? value : JSON.stringify(value));
    return relative(dest);
  };
  const picture = n => encodePng({ width: 16, height: 16, rgba: Uint8Array.from({ length: 1024 },
    (_, i) => i % 4 === 3 ? 255 : i + n) });
  const frame = put('fake.png', picture(0));
  const boss = { role: 'boss', name: 'TS_unit', casts: { a: 'first', b: 'second' } };
  const report = target => ({ format: 'tickstage.compile-report', projectId: 'unit', target, status: 'ok',
    implemented: true, accepted: [], inputs: input.hashes, plan: { exportMobs: ['unit'], modelHook: 'model_engine' },
    output: { mobs: { unit: boss }, models: { body: { source: 'body.bbmodel', animations: ['idle', 'open'] } } } });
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
    for (const sid of id === 'A3' ? ['live', 'reloadtest'] : ['bench', 'auto', 'player']) {
      const durationTicks = sid === 'bench' ? 1599 : 3;
      const digest = sid === 'bench' ? 'cef5ebfe7646514d' : '0123456789abcdef';
      const phase = [[1, 'boss', 'a', 'b']], cast = [[0, 'boss', 'hit']];
      const inputs = ['bench', 'auto'].includes(sid) ? [] : [{ kind: 'external_damage', actor: 'tester', target: 'boss', amount: 1 }];
      evidence[sid + '/paper.inputs'] = put(sid + '/paper.inputs.json', inputs);
      evidence[sid + '/comparison'] = put(sid + '/comparison.json', { byteEqual: true, firstDifference: null,
        inputSha256: sha256(JSON.stringify(inputs)),
        winner: ['party', 'party'], reason: ['victory', 'victory'], digest: [digest, digest], ticks: [durationTicks, durationTicks],
        phase: { paper: phase, offline: phase }, cast: { paper: cast, offline: cast } });
      const replay = { format: 'studio.replay', version: 1, seed: 7, tickRate: 20, id: sid === 'bench' ? 'prism-choir' : 'accept_live',
        summary: { winner: 'party', reason: 'victory', durationTicks, seed: 7, digest }, durationTicks,
        frames: Array.from({ length: durationTicks }, (_, tick) => ({ tick, actors: [{ id: 'boss', hp: 4, pos: [0, 0, 0] }] })),
        events: [{ type: 'cast', tick: 0, actor: 'boss', ability: 'hit' }, { type: 'phase', tick: 1, actor: 'boss', from: 'a', phase: 'b' }] };
      for (const kind of ['paper', 'offline']) {
        const name = sid + '/' + kind + '.replay';
        evidence[name] = put(name + '.json', replay);
      }
    }
    evidence.alignment = put('alignment.json', { visible: true });
    evidence.reload = put('reload.json', [4, 7]);
    evidence.offline = evidence['live/skill'] = frame;
  } else {
    Object.assign(evidence, { boss: boss.name, casts: Object.values(boss.casts) });
    if (id === 'A6') {
      evidence.compile = put('mm/compile-report.json', report('mythicmobs'));
      evidence.screenshots = [frame, put('second.png', picture(12))];
      evidence.mechanics = {};
      const lines = [];
      for (const cast of evidence.casts) {
        const path = [cast, cast + '_release'];
        lines.push(...path.map(k => 'Running Skill ' + k + ' Sync'), 'Executing SkillMechanic Damage (line: damage{a=1} @target)');
        evidence.mechanics[cast] = { path, mechanic: 'damage', windowLine: lines.length };
      }
      evidence.serverLog = put('server.log', lines.join('\n'));
    } else {
      Object.assign(evidence, { mythicmobs: put('mm/compile-report.json', report('mythicmobs')),
        modelengine: put('me/compile-report.json', report('modelengine')), model: 'body', source: 'body.bbmodel',
        'live-paper': put('live-paper.log', 'state{mid=body;s=open;loop=ONCE}'), displays: 1, loaded: { models: ['body'] },
        states: [['12:00:00', 'open', 2]], visual: { foreground: 200, idleDelta: 10, strongest: 'fight-02.png', castDelta: { 'fight-02.png': 20 } } });
      for (const [i, k] of ['before', 'idle-0', 'idle-1', 'idle-2', 'fight-02'].entries())
        evidence['A12/' + k] = put(k + '.png', picture(i * 8));
    }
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
    const e = original.evidence;
    if (id === 'A6') {
      reject({ evidence: { ...e, mechanics: {} } });
      reject({ evidence: { ...e, mechanics: { ...e.mechanics, first: { ...e.mechanics.first, mechanic: 'heal' } } } });
      writeFileSync(path.join(work, 'second.png'), read(work, 'fake.png'));
      reject({});
    }
    if (id === 'A12') {
      reject({ evidence: { ...e, states: [] } });
      reject({ evidence: { ...e, source: 'other.bbmodel' } });
      reject({ evidence: { ...e, 'A12/fight-02': e['A12/idle-1'] } });
    }
    if (id === 'A4') {
      writeFileSync(path.join(work, 'player/paper.inputs.json'), '[]');
      reject({});
      fake(id, work);
      for (const kind of ['paper', 'offline']) writeFileSync(path.join(work, 'player', kind + '.replay.json'), '{}');
      reject({});
      fake(id, work);
      const diff = json(work, 'auto/comparison.json');
      diff.cast.paper[0][0]++;
      writeFileSync(path.join(work, 'auto/comparison.json'), JSON.stringify(diff));
      reject({});
    }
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
