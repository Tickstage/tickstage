import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { appendFileSync, existsSync, mkdirSync, readFileSync, readdirSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import { test } from 'node:test';
import { Client } from '@modelcontextprotocol/sdk/client/index.js';
import { StdioClientTransport } from '@modelcontextprotocol/sdk/client/stdio.js';
import { toolchain } from '../src/backend.ts';
import { combatToolchain } from '../src/combat-backend.ts';
import { readJson } from '../src/util.ts';
import { AGENT, STUDIO, backendEnv, dirHash, tmpWorkspace, tool } from './helpers.ts';
import { creation } from './aurora.ts';

const native = toolchain();
const combat = combatToolchain();
const skip = native.project.available && native.compiler.available && combat.java.available && combat.core.available ? false : '需要本机统一工程、编译器、Java 与 core';
const project = 'dawn';
const hp = (value: number) => ({ path: 'combat/mobs/singer.json', ops: [{ op: 'set', pointer: '/hp', value }] });

test('CLI + stdio MCP 从空目录创作、观察、对比改稿、显式确认降级、编译并复核', { skip }, async (t) => {
  const ws = tmpWorkspace('author-');
  const repo = path.join(ws, project);
  const entry = (mode: string) => process.env.STUDIO_LOCAL_BUILD
    ? { command: path.join(STUDIO, 'local/agent.sh'), args: [process.env.STUDIO_LOCAL_BUILD, mode, '--root', ws, '--trace'] }
    : { command: process.execPath, args: [path.join(AGENT, 'src', mode + '.ts'), '--root', ws, '--trace'] };
  const client = new Client({ name: 'project-authoring', version: '1' });
  const transport = new StdioClientTransport({ ...entry('mcp'), env: backendEnv(), cwd: STUDIO, stderr: 'pipe' });
  t.after(async () => { await client.close(); });
  await client.connect(transport);
  const cli = (name: string, args: any, exit = 0) => {
    const { command, args: prefix } = entry('cli');
    const r = spawnSync(command, [...prefix, name, '--json', JSON.stringify(args)], { encoding: 'utf8', cwd: STUDIO, env: backendEnv(), maxBuffer: 8 << 20 });
    assert.equal(r.status, exit, r.stderr + r.stdout.slice(0, 1200));
    const data = JSON.parse(r.stdout);
    return data;
  };
  const call = async (name: string, args: any, fail = false) => {
    const r: any = await client.callTool({ name, arguments: args });
    assert.equal(r.isError, fail, JSON.stringify(r.structuredContent).slice(0, 1400));
    return { ...r.structuredContent, images: r.content.filter((c: any) => c.type === 'image') };
  };
  assert.deepEqual(readdirSync(ws), []);
  assert.equal(cli('project_create', { dir: project, id: project }).status, 'created');
  const rev = await call('project_apply', { project, ...creation, note: '双阶段天光歌者与独立的射线骨骼' });
  assert.equal(rev.revision, 2);
  assert.equal(rev.definitions.skills.length, 5);
  assert.deepEqual(rev.models, ['aurora']);
  const manifest = JSON.parse((await call('read_file', { project, path: 'tickstage.project.json' })).content);
  assert.equal(manifest.preview.encounter, undefined);
  assert.ok(!existsSync(path.join(repo, 'encounter.json')));
  for (const f of ['models/aurora.bbmodel', 'models/rays.bbmodel', 'director/visuals.json', 'director/stage.json', 'director/shots/auto.json']) assert.ok(existsSync(path.join(repo, f)), f);
  const fx = readJson<any>(path.join(repo, 'models/rays.bbmodel'));
  assert.match(fx.textures[0].source, /^data:image\/png;base64,/);
  assert.equal(fx.animations[0].animators[fx.outliner[0].uuid].keyframes.length, 3);
  assert.equal(cli('project_validate', { project }).sources, rev.sources);
  const sim = await call('encounter_simulate', { project, seed: 7 });
  assert.equal(sim.predictionScope.mode, 'authoritative_parity');
  assert.equal(sim.outcome.phases.boss, 'crest');
  const event = await call('encounter_query', { project, run: sim.runId, types: ['release'], actor: 'boss' });
  const release = event.items.find((e: any) => e.fx === 'radiance');
  assert.equal(release.ability, 'glow');
  const still = await call('encounter_direct', { project, run: sim.runId, mode: 'still', tick: release.tick + 6,
    cameras: [{ mode: 'orbit', actor: 'boss', distance: 6 }, { mode: 'fixed', eye: [4, 66, -4], target: [0, 65, 1] }] });
  assert.equal(still.simulation.recomputed, false);
  assert.equal(still.images.length, 2);
  assert.equal(still.reproduce.cwd, '<STUDIO_ROOT>');
  assert.equal(still.reproduce.commands.length, 2);
  assert.equal(new Set(still.reproduce.commands.map((argv: string[]) => argv.at(-1))).size, 2);
  assert.ok(still.reproduce.commands.every((argv: string[]) => argv.at(-1)?.startsWith('<output>/')));
  assert.notEqual(still.images[0].data, still.images[1].data);
  for (const [i, take] of still.takes.entries()) {
    assert.equal(take.visibility.blank, false);
    assert.equal(take.actors.models[0].model, 'models/aurora.bbmodel');
    assert.equal(still.images[i].data, readFileSync(path.join(repo, take.image)).toString('base64'));
  }
  const frames = await call('render', { project, fx: 'radiance', mode: 'frames', ticks: [0, 10] });
  assert.equal(frames.images.length, 2);
  assert.notEqual(frames.images[0].data, frames.images[1].data);
  assert.equal((await call('encounter_sweep', { project, seeds: [7, 8] })).predictionScope.target, 'studio-combat');
  const before = await call('project_balance', { project, team: 'party', seeds: [9, 7, 8] });
  assert.equal(before.sources, rev.sources);
  assert.equal(before.summary.phases['boss/crest'].reached, 3);
  assert.ok(before.summary.abilities.glow.casts > 2);
  assert.ok(before.summary.actors.boss.dps.mean > 0);
  assert.equal(before.runs[0].runId, sim.runId);
  const edited = cli('project_apply', { project, edits: [hp(190)], note: '延长第二阶段' });
  assert.deepEqual(edited.files, ['combat/mobs/singer.json']);
  const after = await call('project_balance', { project, against: before.id });
  assert.deepEqual(after.comparison.paired.map((v: any) => v.seed), [7, 8, 9]);
  assert.ok(after.comparison.meanTicksDelta > 0);
  assert.notEqual(after.sources, before.sources);
  await call('project_balance', { project, against: before.id, seeds: [2, 3] }, true);
  const delta = await call('encounter_diff', { project, a: { run: sim.runId }, b: { run: after.runs[0].runId } });
  assert.deepEqual(delta.changed.encounter, [{ pointer: '/actors/1/hp', a: 120, b: 190 }]);
  const mm = await call('project_balance', { project, seeds: [7, 8], target: 'mythicmobs' });
  assert.equal(mm.predictionScope.a4ParityGuaranteed, false);
  assert.equal(mm.predictionScope.mode, 'structural_and_pacing_estimate');
  assert.ok(mm.predictionScope.nonPredictive.includes('live_player_sprint_jump_and_latency'));
  const targets = ['studio-combat'];
  const blocked = await call('project_compile', { project, targets }, true);
  assert.equal(blocked.status, 'blocked');
  assert.ok(blocked.acceptTemplate.includes('studio-combat:model.spawn_lag:approximate:<reason>'));
  const accept = ['studio-combat:model.spawn_lag:approximate:Allow one frame of lag when the rays appear'];
  const result = cli('project_compile', { project, targets, mode: 'compile', accept });
  assert.ok(result.verification.ok);
  assert.ok(result.targets['studio-combat'].degraded.some((d: any) => d.decision === 'approximated' && d.feature === 'model.spawn_lag'));
  const dir = path.join(repo, result.delivery, project, 'studio-combat');
  const live = path.join(dir, 'plugins/StudioCombat/projects/dawn');
  assert.equal(readJson<any>(path.join(live, 'encounters/first_light.encounter.json')).actors[1].hp, 190);
  assert.equal(readJson<any>(path.join(live, 'encounters/first_light.meta.json')).mobDrops.boss.id, 'prize');
  assert.deepEqual(readJson<any>(path.join(live, 'fx-bindings.json')).bindings.radiance.on, ['release']);
  assert.equal(readdirSync(path.join(dir, 'plugins/StudioFxPlayer/effects')).length, 1);
  assert.ok(existsSync(path.join(dir, 'resourcepack.zip')));
  const verify = { project, mode: 'verify', delivery: result.delivery };
  assert.ok((await call('project_compile', verify)).ok);
  const pack = path.join(dir, 'resourcepack.zip');
  const bytes = readFileSync(pack);
  try {
    appendFileSync(pack, 'x');
    await call('project_compile', verify, true);
  } finally { writeFileSync(pack, bytes); }
  assert.ok((await call('project_compile', verify)).ok);
  const trace = readFileSync(path.join(ws, 'tickstage.calls.jsonl'), 'utf8').trim().split('\n').map((l) => JSON.parse(l));
  assert.equal(trace[0].name, 'project_create');
  assert.equal(trace[0].via, 'cli');
  assert.equal(trace[1].via, 'mcp');
  assert.ok(trace.some((c) => c.name === 'project_apply' && c.revision === 3));
  assert.ok(trace.some((c) => c.delivery === result.delivery));
  t.diagnostic(JSON.stringify({ ticksBefore: before.summary.durationTicks, ticksAfter: after.summary.durationTicks, delivery: result.delivery, ...(process.env.KEEP_TEST_WS ? { ws } : {}) }));
});

test('无效候选、跨文件引用与输出路径不会污染工程', { skip }, () => {
  const ws = tmpWorkspace('candidate-');
  const outside = tmpWorkspace('outside-');
  const root = path.join(ws, project);
  const apply = (changes: any) => tool(ws, 'project_apply', { project, ...changes });
  assert.equal(tool(ws, 'project_create', { dir: project, id: project, ...creation }).exitCode, 0);
  const digest = dirHash(root);
  assert.equal(apply({ dryRun: true, edits: [hp(170)] }).data.status, 'checked');
  for (const changes of [
    { edits: [hp(200), { path: 'combat/skills/glow.json', ops: [{ op: 'set', pointer: '/fx/release', value: 'absent' }] }] },
    { edits: [{ path: 'director/stage.json', ops: [{ op: 'set', pointer: '/baseY', value: 'hot' }] }] },
    { edits: [hp(-1)] }, { edits: [hp(200), { path: 'combat/encounters/first_light.json', ops: [{ op: 'set', pointer: '/actors/0/pos', value: [99, 64, 0] }] }] },
    { fx: { radiance: { ...creation.fx.radiance, play: [{ animation: 'missing' }] } } },
    { models: [{ ...creation.models[0], bones: [{ name: 'oops', parent: 'missing', origin: [0, 0, 0] }] }] },
    { edits: [{ path: 'models/rays.bbmodel', ops: [{ op: 'set', pointer: '/textures/0/path', value: '../other.png' }] }] },
    { edits: [{ path: 'tickstage.project.json', ops: [{ op: 'set', pointer: '/preview/encounter', value: 'old.json' }] }] },
    ...['../bad.json', 'out/a.json', '.studio-agent/a.json', path.join(outside, 'bad.json')].map((file) => ({ edits: [{ path: file, value: {} }] })),
  ]) {
    const r = apply(changes);
    assert.notEqual(r.exitCode, 0, JSON.stringify(changes));
    assert.equal(dirHash(root), digest);
  }
  assert.notEqual(tool(ws, 'project_create', { dir: '../elsewhere', id: project }).exitCode, 0);
  assert.notEqual(tool(ws, 'project_create', { dir: 'empty', id: project, combat: { skills: [{ id: 'wrong' }] } }).exitCode, 0);
  assert.ok(!existsSync(path.join(ws, 'empty')));
  symlinkSync(outside, path.join(root, 'models/link'));
  assert.notEqual(apply({ edits: [{ path: 'models/link/write.json', value: {} }] }).exitCode, 0);
  rmSync(path.join(root, 'models/link'));
  mkdirSync(path.join(root, 'out'));
  symlinkSync(outside, path.join(root, 'out/deliveries'));
  assert.equal(tool(ws, 'project_compile', { project, mode: 'compile', targets: ['studio-combat'] }).data.errors[0].code, 'unsafe_output');
  assert.deepEqual(readdirSync(outside), []);
});

test('自描述指南可执行，可选多场遭遇、多特效与按 id 改已有数组', { skip }, () => {
  const ws = tmpWorkspace('selectors-');
  const guide = tool(ws, 'project_schema', { topic: 'guide' }).data;
  assert.equal(tool(ws, 'project_create', guide.create).exitCode, 0);
  assert.equal(tool(ws, 'project_apply', guide.apply).exitCode, 0);
  const p = guide.apply.project;
  const other = { ...guide.apply.combat.encounters[0], id: 'later', live: { damageMode: 'vanilla_armor' } };
  assert.equal(tool(ws, 'project_apply', { project: p, combat: { encounters: [other] } }).exitCode, 0);
  const twoAnchors = { project: p, edits: [{ path: 'combat/skills/peal.json',
    ops: [{ op: 'set', pointer: '/fx/hit', value: { ref: 'clang', at: 'actor' } }] }] };
  assert.equal(tool(ws, 'project_apply', twoAnchors).exitCode, 0);
  const visuals = readJson<any>(path.join(ws, p, 'director/visuals.json'));
  assert.equal(visuals.fx.clang[0].anchor, 'targetFeet');
  assert.equal(visuals.fx['clang#1'][0].anchor, 'actorFeet');
  assert.equal(tool(ws, 'encounter_simulate', { project: p, encounter: 'later' }).data.predictionScope.a4ParityGuaranteed, false);
  assert.equal(tool(ws, 'encounter_simulate', { project: p, encounter: 'missing' }).data.errors[0].code, 'unknown_encounter');
  assert.equal(tool(ws, 'create_project', { dir: 'two', example: 'lantern-orbit' }).exitCode, 0);
  const scene = readJson<any>(path.join(ws, 'two/tickstage.project.json')).fx['lantern-orbit'];
  const added = tool(ws, 'project_apply', { project: 'two', fx: { second: scene } });
  assert.equal(added.exitCode, 0, JSON.stringify(added.data));
  const validate = (fx?: string) => tool(ws, 'validate', { project: 'two', fx, insights: false }).data;
  assert.equal(validate().errors[0].code, 'unknown_fx');
  assert.equal(validate('second').project.fx, 'second');
  assert.equal(validate('lantern-orbit').project.fx, 'lantern-orbit');
  assert.equal(tool(ws, 'encounter_create', { dir: 'array', example: 'prism-choir' }).exitCode, 0);
  const file = path.join(ws, 'array/combat/mobs/core.json');
  const old = readJson<any[]>(file);
  const revised = tool(ws, 'project_apply', { project: 'array', combat: { mobs: [{ ...old[0], hp: 7010 }] } });
  assert.equal(revised.exitCode, 0, JSON.stringify(revised.data).slice(0, 800));
  assert.deepEqual(readJson(file), [{ ...old[0], hp: 7010 }, ...old.slice(1)]);
  assert.ok(!existsSync(path.join(ws, 'array/encounter.json')));
});

test('base 预览覆盖不能掩盖交付遭遇的场外出生点', { skip }, () => {
  const ws = tmpWorkspace('preview-');
  const root = path.join(ws, project);
  const file = 'combat/encounters/first_light.json';
  const base = { path: 'tickstage.project.json', ops: [{ op: 'set', pointer: '/preview/encounterVariants/base/set', value: { 'actors[id=scout].pos[0]': 0 } }] };
  const invalid = { path: file, ops: [{ op: 'set', pointer: '/actors/0/pos/0', value: 22 }] };
  const reject = (name: string, data: any) => {
    const r = tool(ws, name, data);
    assert.notEqual(r.exitCode, 0, name);
    assert.ok(r.data.diagnostics?.some((d: any) => d.code === 'outside_arena'), JSON.stringify(r.data).slice(0, 900));
  };
  const create = { dir: project, id: project, ...creation };
  reject('project_create', { ...create, edits: [base, invalid] });
  assert.ok(!existsSync(root));
  assert.equal(tool(ws, 'project_create', create).exitCode, 0);
  assert.equal(tool(ws, 'project_apply', { project, edits: [base], strict: true }).exitCode, 0);
  const before = dirHash(root);
  reject('project_apply', { project, edits: [invalid], strict: true });
  reject('encounter_write', { project, ...invalid });
  assert.equal(dirHash(root), before);
  const pathToFight = path.join(root, file);
  const fight = readJson<any>(pathToFight);
  fight.actors[0].pos[0] = 22;
  writeFileSync(pathToFight, JSON.stringify(fight));
  reject('project_validate', { project, strict: true });
  reject('encounter_validate', { project, variants: '*' });
  for (const mode of ['check', 'compile']) reject('project_compile', { project, mode, targets: ['studio-combat'] });
  assert.ok(!existsSync(path.join(root, 'out/deliveries')));
});
