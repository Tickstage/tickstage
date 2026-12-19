#!/usr/bin/env node
import { existsSync, mkdirSync, rmSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import { ENV_FIXED, ENV_KEEP, mavenArgs, createRunner, failureOf, inventory, judgeTestStep, relativize } from '../lib/steps.mjs';

const REPO = process.env.ACCEPT_REPO ?? path.resolve(import.meta.dirname, '../..');
const WORK = process.env.ACCEPT_WORK ?? path.join(REPO, 'out/acceptance/A1');
const RESULT = process.env.ACCEPT_RESULT ?? path.join(WORK, 'result.json');
const EXPECTED_DIGEST = 'cef5ebfe7646514d';
const STEP_TIMEOUT_MS = Number(process.env.A1_STEP_TIMEOUT_MS ?? 60 * 60 * 1000);
const LOCAL = path.join(WORK, 'local');
const LOGS = path.join(WORK, 'logs');
mkdirSync(LOGS, { recursive: true });

const run = createRunner({ repo: REPO, logs: LOGS, timeoutMs: STEP_TIMEOUT_MS });
for (const [sig, n] of [['SIGTERM', 15], ['SIGINT', 2], ['SIGHUP', 1]]) process.on(sig, () => { run.killAll('SIGKILL'); process.exit(128 + n); });

const steps = [];
function record(name, r, status, note, extra = {}) {
  steps.push({ name, status, seconds: r?.seconds, command: r?.command, log: r?.log, ...(r?.timedOut ? { timedOut: true } : {}), note, ...extra });
  process.stdout.write(`[A1] ${name}: ${status}${note ? ' — ' + note : ''}\n`);
}
const tail = (r, n) => (r?.text ?? '').split('\n').slice(-n);
function simple(name, r, okNote = '', extra = '') {
  const why = failureOf(r, STEP_TIMEOUT_MS) || extra;
  record(name, r, why ? 'fail' : 'pass', why || okNote, { details: why ? tail(r, 30) : [] });
  return !why;
}
async function testStep(name, cmd, kind, opts = {}) {
  if (opts.surefireDir) rmSync(opts.surefireDir, { recursive: true, force: true });
  const r = await run(name, cmd, opts);
  const j = judgeTestStep(r, kind, { ...opts, timeoutMs: STEP_TIMEOUT_MS });
  record(name, r, j.status, j.note, { counts: j.counts, details: j.details });
}

record('env', null, 'pass', `传入白名单 ${ENV_KEEP.filter((k) => process.env[k] != null).length} 个、固定 ${Object.keys(ENV_FIXED).length} 个，丢弃 ${run.droppedEnv.length} 个继承的变量`, {
  details: [`白名单：${ENV_KEEP.filter((k) => process.env[k] != null).join(' ')}`, `固定：${Object.entries(ENV_FIXED).map(([k, v]) => `${k}=${v}`).join(' ')}`, ...(run.droppedEnv.length ? [`丢弃：${run.droppedEnv.join(' ')}`] : [])],
});

const CARGO_TESTS = [
  ['cargo:workspace', 'Cargo.toml'],
  ['cargo:delivery/packer', 'delivery/packer/Cargo.toml'],
  ['cargo:combat/director', 'combat/director/Cargo.toml'],
  ['cargo:combat/actor-pack', 'combat/actor-pack/Cargo.toml'],
];
const CARGO_COMPILE = [['compile:desktop/viewd', 'desktop/viewd/Cargo.toml']];
const MAVEN = [
  ['mvn:combat/core', 'combat/core/pom.xml'],
  ['mvn:combat/ai', 'combat/ai/pom.xml'],
  ['mvn:combat/ai/bridge-core', 'combat/ai/bridge-core/pom.xml'],
  ['mvn:delivery/plugin', 'delivery/plugin/pom.xml'],
  ['mvn:combat/paper', 'combat/paper/pom.xml'],
];
const EXCLUDED = {};
{
  const t0 = Date.now();
  const inv = await inventory(run, { repo: REPO, registered: [...CARGO_TESTS, ...CARGO_COMPILE, ...MAVEN].map(([, f]) => f), excluded: EXCLUDED, timeoutMs: STEP_TIMEOUT_MS });
  const command = 'git ls-files -z --cached --others --exclude-standard && cargo metadata --no-deps --format-version 1 --offline --locked --manifest-path Cargo.toml';
  record('inventory', { seconds: Math.round((Date.now() - t0) / 100) / 10, command, log: path.relative(REPO, path.join(LOGS, 'inventory.log')), timedOut: inv.timedOut }, inv.status, inv.note, { details: inv.details });
}

let pre = await run('prereq', ['local/build.sh', '--check']);
if (pre.code !== 0 && !pre.timedOut && /node_modules/.test(pre.text)) {
  simple('npm-ci-agent', await run('npm-ci-agent', ['npm', 'ci', '--prefix', 'agent']));
  pre = await run('prereq', ['local/build.sh', '--check']);
}
simple('prereq', pre);

rmSync(LOCAL, { recursive: true, force: true });
const built = simple('local-build', await run('local-build', ['local/build.sh', '--out', LOCAL]));

const local = path.relative(REPO, LOCAL).startsWith('..') ? LOCAL : path.relative(REPO, LOCAL);
if (built) {
  await testStep('selftest', ['bash', '-c', 'source "$1/env.sh" && A8_NATIVE=1 node --test "acceptance/selftest/*.test.mjs"', 'selftest', local], 'node');
} else {
  record('selftest', null, 'fail', '本地构建失败，无法运行原生创作夹具');
}

const FIXTURE = path.join(REPO, 'delivery/dist/rune_crystal');
if (built) {
  rmSync(FIXTURE, { recursive: true, force: true });
  simple('fixture:rune_crystal', await run('fixture:rune_crystal', ['local/agent.sh', LOCAL, 'run', 'studio-fx', 'build', 'delivery/examples/rune_crystal/rune_crystal.fx.json', '--out', 'delivery/dist/rune_crystal']));
} else {
  record('fixture:rune_crystal', null, 'fail', '本地构建失败，无法生成样例');
}

const ACTOR_QA = path.join(REPO, 'out/actor-pack-qa');
function legacyActorPackSpec() {
  const dir = path.join(REPO, 'examples/actor-pack');
  const actor = (id, model) => ({ id, bbmodel: path.join(dir, `${id}.bbmodel`), match: { models: [model] } });
  const colossus = { ...actor('prism_colossus', 'studio:prism_colossus'), forward: '+z', scale: 1.0, actions: { move: 'walk', cast: { anim: 'cast', mode: 'progress' }, dead: 'death' } };
  const spec = {
    format: 'studio.actorpack', version: 1, namespace: 'studioactor', description: 'studio actor pack: prism colossus + party',
    limits: { maxPartsPerActor: 24, maxEntitiesPerSession: 240, updateEveryTicks: 2 },
    actors: [colossus, actor('hero_guardian', 'studio:block_hero_guardian'), actor('hero_healer', 'studio:block_hero_healer'),
      actor('hero_starcaller', 'studio:block_hero_starcaller'), actor('hero_binder', 'studio:block_hero_binder')],
  };
  const file = path.join(WORK, 'actor-pack-spec.json');
  writeFileSync(file, JSON.stringify(spec, null, 2) + '\n');
  return file;
}
if (built && existsSync(path.join(FIXTURE, 'resourcepack.zip'))) {
  rmSync(ACTOR_QA, { recursive: true, force: true });
  const ap = await run('fixture:actor-pack-qa', [path.join(LOCAL, 'bin/studio-actor-pack'), 'build', legacyActorPackSpec(), '--out', 'out/actor-pack-qa', '--merge', 'delivery/dist/rune_crystal/resourcepack.zip']);
  simple('fixture:actor-pack-qa', ap, '', existsSync(path.join(ACTOR_QA, 'server/plugins/StudioCombat/actor-pack/actors.json')) ? '' : '没有生成 actors.json');
} else {
  record('fixture:actor-pack-qa', null, 'fail', '本地构建或 rune_crystal 样例失败，无法生成角色包');
}

for (const [name, manifest] of CARGO_TESTS) {
  const extra = manifest === 'Cargo.toml' ? ['--workspace'] : [];
  await testStep(name, ['cargo', 'test', '--locked', '--manifest-path', manifest, ...extra], 'cargo');
}
for (const [name, manifest] of CARGO_COMPILE) simple(name, await run(name, ['cargo', 'test', '--locked', '--no-run', '--manifest-path', manifest]), '工程没有测试，只检查能编译');

const ACTOR_PACK_CASES = [
  ['studio.combat.paper.ActorPackTest', 'bakedRigsMatchStudioModelReference'],
  ['studio.combat.paper.ActorPackTest', 'fullEncounterUsesModelsWithinBudgetReclaimsAndKeepsOutcome'],
  ['studio.combat.paper.ActorPerfTest', 'fullEncounterReportsFirstSpawnAndKeepsOutcome'],
];
const plugJar = path.join(LOCAL, 'jars/studio-fx-player-0.1.0.jar');
const coreJar = path.join(LOCAL, 'jars/studio-combat-core-1.0.0.jar');
for (const [name, pom] of MAVEN) {
  const extra = pom === 'combat/paper/pom.xml' ? [`-Dstudiofx.jar=${plugJar}`, `-Dcombat.core.jar=${coreJar}`] : [];
  await testStep(name, ['mvn', '-o', ...mavenArgs(), '-f', pom, 'package', ...extra], 'maven', {
    surefireDir: path.join(REPO, path.dirname(pom), 'target/surefire-reports'),
    mustPass: pom === 'combat/paper/pom.xml' ? ACTOR_PACK_CASES : [],
  });
}

if (built) {
  await testStep('agent', ['bash', '-c', 'source "$1/env.sh" && npm test --prefix agent', 'agent', local], 'node');
} else {
  record('agent', null, 'fail', '本地构建失败，agent 测试缺少后端');
}

const sim = await run('prism-choir', ['combat/core/combat', 'simulate', 'examples/combat/prism-choir.encounter.json', '--seed', '7', '--summary-only']);
let digest = null, outcome = null;
try {
  const json = JSON.parse(sim.stdout);
  digest = json.outcome?.digest ?? null;
  outcome = json.outcome ? { winner: json.outcome.winner, durationTicks: json.outcome.durationTicks, digest } : null;
} catch {}
simple('prism-choir', sim, `摘要 ${digest}`, digest === EXPECTED_DIGEST ? '' : `摘要 ${digest ?? '未解析到'}，期望 ${EXPECTED_DIGEST}`);

const bad = steps.filter((s) => s.status !== 'pass');
const result = relativize({
  status: bad.length ? 'fail' : 'pass',
  reason: bad.length ? `未通过：${bad.map((s) => `${s.name}（${s.note || '失败'}）`).join('；')}` : `全部 ${steps.length} 步通过，prism-choir 摘要 ${digest}`,
  steps,
  evidence: { prismChoir: outcome, expectedDigest: EXPECTED_DIGEST, localBuild: LOCAL },
}, REPO);
writeFileSync(RESULT, JSON.stringify(result, null, 2) + '\n');
process.exit(bad.length ? 1 : 0);
