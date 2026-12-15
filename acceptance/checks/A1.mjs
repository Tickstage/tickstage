#!/usr/bin/env node
// A1 回归：仓库现有的 cargo、mvn、agent 测试全绿，prism-choir 摘要为 cef5ebfe7646514d。规格见 acceptance/specs/A1.md。
// 每一步都跑完再汇总，某步失败不影响后续步骤（agent 测试依赖本地构建，构建失败时记为失败）。
import { spawn } from 'node:child_process';
import { existsSync, mkdirSync, readFileSync, readdirSync, rmSync, writeFileSync, createWriteStream } from 'node:fs';
import path from 'node:path';

const REPO = process.env.ACCEPT_REPO ?? path.resolve(import.meta.dirname, '../..');
const WORK = process.env.ACCEPT_WORK ?? path.join(REPO, 'out/acceptance/A1');
const RESULT = process.env.ACCEPT_RESULT ?? path.join(WORK, 'result.json');
const EXPECTED_DIGEST = 'cef5ebfe7646514d';
const STEP_TIMEOUT_MS = Number(process.env.A1_STEP_TIMEOUT_MS ?? 60 * 60 * 1000);
const LOCAL = path.join(WORK, 'local');
const LOGS = path.join(WORK, 'logs');
mkdirSync(LOGS, { recursive: true });

function run(name, cmd, { cwd = REPO, env = {} } = {}) {
  const log = path.join(LOGS, `${name.replace(/[^\w.-]+/g, '_')}.log`);
  const started = Date.now();
  process.stdout.write(`[A1] ${name}: ${cmd.join(' ')}\n`);
  return new Promise((resolve) => {
    const out = createWriteStream(log);
    let text = '';
    const child = spawn(cmd[0], cmd.slice(1), { cwd, env: { ...process.env, ...env }, stdio: ['ignore', 'pipe', 'pipe'], detached: true });
    const timer = setTimeout(() => {
      text += `\n[A1] 超时 ${STEP_TIMEOUT_MS / 1000}s，终止进程组\n`;
      try { process.kill(-child.pid, 'SIGKILL'); } catch {}
    }, STEP_TIMEOUT_MS);
    for (const s of [child.stdout, child.stderr]) s.on('data', (d) => { out.write(d); text += d; });
    const done = (code) => {
      clearTimeout(timer);
      out.end();
      resolve({ code, text, log: path.relative(REPO, log), seconds: Math.round((Date.now() - started) / 100) / 10, command: cmd.join(' ') });
    };
    child.on('error', (e) => { text += String(e); done(-1); });
    child.on('close', done);
  });
}

const sum = (xs) => xs.reduce((a, b) => a + b, 0);
const uniq = (xs) => [...new Set(xs)];

function parseCargo(text) {
  const rs = [...text.matchAll(/^test result: (?:ok|FAILED)\. (\d+) passed; (\d+) failed; (\d+) ignored/gm)];
  const failed = uniq([...text.matchAll(/^test (\S+) \.\.\. FAILED/gm)].map((m) => m[1]));
  const errors = [...text.matchAll(/^error(?:\[\w+\])?: .*$/gm)].map((m) => m[0]);
  const ignored = uniq([...text.matchAll(/^test (.+) \.\.\. ignored(?:, (.*))?$/gm)].map((m) => `IGNORED ${m[1]}${m[2] ? `（${m[2]}）` : ''}`));
  return {
    counts: { passed: sum(rs.map((m) => +m[1])), failed: sum(rs.map((m) => +m[2])), ignored: sum(rs.map((m) => +m[3])), suites: rs.length },
    details: [...failed.map((t) => `FAILED ${t}`), ...uniq(errors).slice(0, 10), ...ignored],
  };
}

function parseSurefire(text) {
  const lines = text.split('\n');
  // 汇总行不带 "Time elapsed"；多模块时会有多条，逐条相加。
  const totals = lines.map((l) => l.match(/Tests run: (\d+), Failures: (\d+), Errors: (\d+), Skipped: (\d+)$/)).filter(Boolean);
  const failed = uniq(lines.filter((l) => /<<< (FAILURE|ERROR)!/.test(l)).map((l) => l.replace(/^\[\w+\]\s*/, '')));
  const errors = uniq(lines.filter((l) => /^\[ERROR\] (Failed to execute|.*BUILD FAILURE|COMPILATION ERROR|\/.*\.java)/.test(l)));
  return {
    counts: { run: sum(totals.map((m) => +m[1])), failures: sum(totals.map((m) => +m[2])), errors: sum(totals.map((m) => +m[3])), skipped: sum(totals.map((m) => +m[4])) },
    details: [...failed, ...errors].slice(0, 30),
  };
}

// 读取本次运行生成的 surefire XML（运行前已清空目录），逐个用例给出状态；属性顺序不影响解析。
function surefireCases(dir) {
  if (!existsSync(dir)) return { files: 0, cases: [] };
  const files = readdirSync(dir).filter((n) => /^TEST-.*\.xml$/.test(n));
  const cases = [];
  const attrs = (s) => Object.fromEntries([...s.matchAll(/([\w.:-]+)="([^"]*)"/g)].map((m) => [m[1], m[2]]));
  for (const f of files) {
    const xml = readFileSync(path.join(dir, f), 'utf8');
    for (const m of xml.matchAll(/<testcase\b([^>]*?)(?:\/>|>([\s\S]*?)<\/testcase>)/g)) {
      const a = attrs(m[1]);
      const body = m[2] ?? '';
      const skip = body.match(/<skipped\b([^>]*?)(?:\/>|>(?:<!\[CDATA\[)?([^\n<]*))/);
      const state = /<(failure|rerunFailure|flakyFailure)\b/.test(body) ? 'failure' : /<(error|rerunError|flakyError)\b/.test(body) ? 'error' : skip ? 'skipped' : 'pass';
      const why = skip ? (attrs(skip[1]).message || skip[2] || '').replace(/^org\.opentest4j\.TestAbortedException: /, '') : '';
      cases.push({ id: `${a.classname ?? ''}.${a.name}`, state, why });
    }
  }
  return { files: files.length, cases };
}

const NODE_SUMMARY = ['tests', 'suites', 'pass', 'fail', 'cancelled', 'skipped', 'todo'];

// node --test 的末尾汇总：每个字段必须恰好出现一次，缺失或重复都记为问题。
function parseNodeTest(text) {
  const counts = {};
  const summaryProblems = [];
  for (const k of NODE_SUMMARY) {
    const hits = [...text.matchAll(new RegExp(`^[#ℹ] ${k} (\\d+)$`, 'gm'))];
    counts[k] = hits.length === 1 ? +hits[0][1] : null;
    if (hits.length !== 1) summaryProblems.push(`汇总字段 ${k} ${hits.length ? `出现 ${hits.length} 次` : '缺失'}`);
  }
  const lines = text.split('\n');
  const skipped = lines.filter((l) => /# SKIP\b/.test(l) || /^\s*﹣ /.test(l)).map((l) => l.trim());
  const failed = lines.filter((l) => /^\s*not ok \d+ /.test(l) || /^\s*✖ /.test(l)).map((l) => l.trim());
  return { counts, summaryProblems, details: uniq([...failed.map((l) => `FAIL ${l}`), ...skipped.map((l) => `SKIP ${l}`)]).slice(0, 40) };
}

const steps = [];
function record(name, r, status, note, extra = {}) {
  steps.push({ name, status, seconds: r?.seconds, command: r?.command, log: r?.log, note, ...extra });
  process.stdout.write(`[A1] ${name}: ${status}${note ? ' — ' + note : ''}\n`);
}

// 每一步都必须有实际通过的用例；surefire 步骤以本次生成的 XML 为准，并与控制台汇总互相核对。
async function testStep(name, cmd, parser, opts = {}) {
  if (opts.surefireDir) rmSync(opts.surefireDir, { recursive: true, force: true });
  const r = await run(name, cmd, opts);
  const p = parser(r.text);
  const c = p.counts;
  const details = [...p.details];
  const problems = [];
  if (r.code !== 0) problems.push(`退出码 ${r.code}`);
  if (c.failed || c.failures || c.errors || c.fail || c.cancelled) problems.push('有失败的测试');
  if (opts.surefireDir) {
    const { files, cases } = surefireCases(opts.surefireDir);
    const by = (st) => cases.filter((x) => x.state === st);
    c.xml = { files, cases: cases.length, passed: by('pass').length, skipped: by('skipped').length, failed: by('failure').length + by('error').length };
    c.passed = c.xml.passed;
    details.push(...by('skipped').map((x) => `SKIPPED ${x.id}${x.why ? `（${x.why}）` : ''}`));
    if (!files) problems.push('本次运行没有生成 surefire XML');
    else if (cases.length !== c.run) problems.push(`XML 用例数 ${cases.length} 与控制台汇总 ${c.run} 不一致`);
    if (c.xml.failed) problems.push(`XML 里有 ${c.xml.failed} 个失败用例`);
    // 按完整限定类名加方法名匹配，每个必跑用例必须恰好出现一次并且通过。
    for (const id of opts.mustPass ?? []) {
      const hits = cases.filter((x) => x.id === id);
      if (!hits.length) problems.push(`必跑用例 ${id} 不存在`);
      else if (hits.length > 1) problems.push(`必跑用例 ${id} 出现 ${hits.length} 次`);
      else if (hits[0].state !== 'pass') problems.push(`必跑用例 ${id} 状态为 ${hits[0].state}${hits[0].why ? `（${hits[0].why}）` : ''}`);
    }
  }
  const passed = c.passed ?? c.pass ?? 0;
  if (!passed) problems.push('没有任何实际通过的用例，不能算通过');
  // agent：汇总必须完整且唯一，tests === pass > 0，其余计数都为 0。
  if (opts.strictNodeSummary) {
    problems.push(...p.summaryProblems);
    if (!p.summaryProblems.length) {
      if (!(c.tests === c.pass && c.pass > 0)) problems.push(`tests ${c.tests} 与 pass ${c.pass} 不一致或为 0`);
      for (const k of ['fail', 'cancelled', 'skipped', 'todo']) if (c[k] !== 0) problems.push(`${k} ${c[k]}（后端齐全时应为 0）`);
    }
  }
  const status = problems.length ? 'fail' : 'pass';
  const note = problems.length ? problems.join('；') : details.length ? `通过 ${passed} 个；跳过或忽略的用例见明细` : `通过 ${passed} 个`;
  record(name, r, status, note, { counts: c, details });
}

async function compileStep(name, cmd) {
  const r = await run(name, cmd);
  record(name, r, r.code === 0 ? 'pass' : 'fail', r.code === 0 ? '工程没有测试，只检查能编译' : `退出码 ${r.code}`, { details: r.code === 0 ? [] : r.text.split('\n').slice(-20) });
}

// 0. 工程清单一致性：仓库里每个独立的 Cargo 工程（不属于根 workspace）和每个 pom.xml，
//    都必须登记在下面的清单里，或者写进排除表并说明理由。漏登记就判失败。
const CARGO_TESTS = [
  ['cargo:workspace', 'Cargo.toml'],
  ['cargo:delivery/packer', 'delivery/packer/Cargo.toml'],
  ['cargo:combat/director', 'combat/director/Cargo.toml'],
  ['cargo:combat/actor-pack', 'combat/actor-pack/Cargo.toml'],
];
const CARGO_COMPILE = [['compile:desktop/viewd', 'desktop/viewd/Cargo.toml']]; // 目前没有测试，只检查能编译
const MAVEN = [
  ['mvn:combat/core', 'combat/core/pom.xml'],
  ['mvn:combat/ai', 'combat/ai/pom.xml'],
  ['mvn:combat/ai/bridge-core', 'combat/ai/bridge-core/pom.xml'],
  ['mvn:delivery/plugin', 'delivery/plugin/pom.xml'],
  ['mvn:combat/paper', 'combat/paper/pom.xml'],
];
// 不纳入 A1 的工程：路径 → 理由。
const EXCLUDED = {};

async function inventory() {
  const r = await run('inventory', ['git', 'ls-files', '--cached', '--others', '--exclude-standard', '--', '*Cargo.toml', '*pom.xml']);
  const meta = await run('inventory-cargo-metadata', ['cargo', 'metadata', '--no-deps', '--format-version', '1', '--offline', '--locked', '--manifest-path', 'Cargo.toml']);
  const problems = [];
  let members = new Set();
  try {
    members = new Set(JSON.parse(meta.text.slice(meta.text.indexOf('{'))).packages.map((p) => path.relative(REPO, p.manifest_path)));
  } catch { problems.push(`无法读取根 workspace 成员（cargo metadata 退出码 ${meta.code}）`); }
  const files = uniq(r.text.split('\n').map((l) => l.trim()).filter((l) => /(^|\/)(Cargo\.toml|pom\.xml)$/.test(l)).filter((l) => existsSync(path.join(REPO, l)))).sort();
  const registered = new Set([...CARGO_TESTS, ...CARGO_COMPILE, ...MAVEN].map(([, f]) => f));
  const independent = files.filter((f) => f.endsWith('pom.xml') || f === 'Cargo.toml' || !members.has(f));
  const missing = independent.filter((f) => !registered.has(f) && !(f in EXCLUDED));
  const stale = [...registered, ...Object.keys(EXCLUDED)].filter((f) => !files.includes(f));
  if (r.code !== 0) problems.push(`git ls-files 退出码 ${r.code}`);
  if (!files.length) problems.push('没有找到任何 Cargo.toml 或 pom.xml');
  for (const f of missing) problems.push(`未登记的工程 ${f}`);
  for (const f of stale) problems.push(`清单里的 ${f} 在仓库里不存在`);
  const details = [...independent.map((f) => `${registered.has(f) ? '登记' : f in EXCLUDED ? `排除（${EXCLUDED[f]}）` : '未登记'} ${f}`), ...files.filter((f) => !independent.includes(f)).map((f) => `根 workspace 成员 ${f}`)];
  record('inventory', r, problems.length ? 'fail' : 'pass', problems.length ? problems.join('；') : `独立工程 ${independent.length} 个全部登记，根 workspace 成员 ${files.length - independent.length} 个`, { details });
}
await inventory();

// 1. 前置条件；agent/node_modules 与锁定版本不一致时按 README 执行 npm ci 再查一次。
let pre = await run('prereq', ['local/build.sh', '--check']);
if (pre.code !== 0 && /node_modules/.test(pre.text)) {
  const ci = await run('npm-ci-agent', ['npm', 'ci', '--prefix', 'agent']);
  record('npm-ci-agent', ci, ci.code === 0 ? 'pass' : 'fail', ci.code === 0 ? '' : `退出码 ${ci.code}`);
  pre = await run('prereq', ['local/build.sh', '--check']);
}
record('prereq', pre, pre.code === 0 ? 'pass' : 'fail', pre.code === 0 ? '' : '前置条件不满足，见日志', { details: pre.code === 0 ? [] : pre.text.split('\n').slice(-30) });

// 2. 本地离线构建（只写 out/acceptance/A1/local），供 agent 测试与 prism-choir 使用。
rmSync(LOCAL, { recursive: true, force: true });
const build = await run('local-build', ['local/build.sh', '--out', LOCAL]);
const built = build.code === 0;
record('local-build', build, built ? 'pass' : 'fail', built ? '' : `退出码 ${build.code}`, { details: built ? [] : build.text.split('\n').slice(-30) });

// 3. 水晶交付样例：delivery/plugin 与 actor-pack 的测试读取 delivery/dist/rune_crystal（README「项目状态与贡献」一节），
//    每次从源码重新生成，避免用到过期产物。delivery/dist 已被 gitignore。
const FIXTURE = path.join(REPO, 'delivery/dist/rune_crystal');
if (built) {
  rmSync(FIXTURE, { recursive: true, force: true });
  const fx = await run('fixture:rune_crystal', ['local/agent.sh', LOCAL, 'run', 'studio-fx', 'build', 'delivery/examples/rune_crystal/rune_crystal.fx.json', '--out', 'delivery/dist/rune_crystal']);
  record('fixture:rune_crystal', fx, fx.code === 0 ? 'pass' : 'fail', fx.code === 0 ? '' : `退出码 ${fx.code}`, { details: fx.code === 0 ? [] : fx.text.split('\n').slice(-20) });
} else {
  record('fixture:rune_crystal', null, 'fail', '本地构建失败，无法生成样例');
}

// 角色包 QA 产物：combat/paper 的 ActorPackTest、ActorPerfTest 读取 out/actor-pack-qa，并按五角色旧样例断言
// （5 个条目，召唤物回退方块外观）。输入与 combat/actor-pack/tests/roundtrip.rs 的
// legacy_five_actor_samples_build_bundle_with_merge 相同：examples/actor-pack/ 顶层的五个 bbmodel。
// 清单只写在本步骤的工作目录里，不在仓库里另存一份。依赖上一步的 rune_crystal 资源包，每次重新生成。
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
  const ok = ap.code === 0 && existsSync(path.join(ACTOR_QA, 'server/plugins/StudioCombat/actor-pack/actors.json'));
  record('fixture:actor-pack-qa', ap, ok ? 'pass' : 'fail', ok ? '' : `退出码 ${ap.code}，或没有生成 actors.json`, { details: ok ? [] : ap.text.split('\n').slice(-20) });
} else {
  record('fixture:actor-pack-qa', null, 'fail', '本地构建或 rune_crystal 样例失败，无法生成角色包');
}

// 4. Rust：根 workspace 与各独立 Cargo 工程；没有测试的工程单独作为编译检查。
for (const [name, manifest] of CARGO_TESTS) {
  const extra = manifest === 'Cargo.toml' ? ['--workspace'] : [];
  await testStep(name, ['cargo', 'test', '--locked', '--manifest-path', manifest, ...extra], parseCargo);
}
for (const [name, manifest] of CARGO_COMPILE) await compileStep(name, ['cargo', 'test', '--locked', '--no-run', '--manifest-path', manifest]);

// 5. Java：5 个 Maven 工程。paper 编译依赖 core 与 StudioFxPlayer 的 jar，取本地构建（跳过测试）的产物，
//    这样某个上游工程的测试失败不会连带 paper 的测试无法运行。
// 这三个用例在没有 out/actor-pack-qa 时会被 assume 跳过，必须确认它们存在且通过。
const ACTOR_PACK_CASES = [
  'studio.combat.paper.ActorPackTest.bakedRigsMatchStudioModelReference',
  'studio.combat.paper.ActorPackTest.fullEncounterUsesModelsWithinBudgetReclaimsAndKeepsOutcome',
  'studio.combat.paper.ActorPerfTest.fullEncounterReportsFirstSpawnAndKeepsOutcome',
];
const plugJar = path.join(LOCAL, 'jars/studio-fx-player-0.1.0.jar');
const coreJar = path.join(LOCAL, 'jars/studio-combat-core-1.0.0.jar');
for (const [name, pom] of MAVEN) {
  const extra = pom === 'combat/paper/pom.xml' ? [`-Dstudiofx.jar=${plugJar}`, `-Dcombat.core.jar=${coreJar}`] : [];
  await testStep(name, ['mvn', '-o', '-B', '-f', pom, 'package', ...extra], parseSurefire, {
    surefireDir: path.join(REPO, path.dirname(pom), 'target/surefire-reports'),
    mustPass: pom === 'combat/paper/pom.xml' ? ACTOR_PACK_CASES : [],
  });
}

// 6. agent：用本地构建的 env.sh，后端齐全时任何跳过都算失败。
if (built) {
  await testStep('agent', ['bash', '-c', `source "${LOCAL}/env.sh" && npm test --prefix agent`], parseNodeTest, { strictNodeSummary: true });
} else {
  record('agent', null, 'fail', '本地构建失败，agent 测试缺少后端');
}

// 7. prism-choir 摘要（README「战斗回放」一节的命令）。
const sim = await run('prism-choir', ['combat/core/combat', 'simulate', 'examples/combat/prism-choir.encounter.json', '--seed', '7', '--summary-only']);
let digest = null, outcome = null;
try {
  const json = JSON.parse(sim.text.slice(sim.text.indexOf('{')));
  digest = json.outcome?.digest ?? null;
  outcome = json.outcome ? { winner: json.outcome.winner, durationTicks: json.outcome.durationTicks, digest } : null;
} catch {}
const simOk = sim.code === 0 && digest === EXPECTED_DIGEST;
record('prism-choir', sim, simOk ? 'pass' : 'fail', simOk ? `摘要 ${digest}` : `摘要 ${digest ?? '未解析到'}，期望 ${EXPECTED_DIGEST}（退出码 ${sim.code}）`);

const bad = steps.filter((s) => s.status !== 'pass');
const result = {
  status: bad.length ? 'fail' : 'pass',
  reason: bad.length ? `未通过：${bad.map((s) => `${s.name}（${s.note || '失败'}）`).join('；')}` : `全部 ${steps.length} 步通过，prism-choir 摘要 ${digest}`,
  steps,
  evidence: { prismChoir: outcome, expectedDigest: EXPECTED_DIGEST, localBuild: path.relative(REPO, LOCAL) },
};
writeFileSync(RESULT, JSON.stringify(result, null, 2) + '\n');
process.exit(bad.length ? 1 : 0);
