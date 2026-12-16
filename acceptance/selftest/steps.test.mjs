// acceptance/lib/steps.mjs 判定逻辑的夹具自测，由 A1 的 selftest 步骤运行，也可单独 `node --test acceptance/selftest/`。
// 每组夹具对应一种曾经能骗过检查的写法，要求判失败。
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { after, describe, test } from 'node:test';
import { createRunner, displayCommand, inventory, judgeInventory, judgeTestStep, parseCargo, parseSurefireXml, relativize, sanitizeEnv } from '../lib/steps.mjs';

const TMP = mkdtempSync(path.join(tmpdir(), 'accept-selftest-'));
after(() => rmSync(TMP, { recursive: true, force: true }));
let seq = 0;
const dir = (name) => { const d = path.join(TMP, `${seq++}-${name}`); mkdirSync(d, { recursive: true }); return d; };
const ok = (text, extra = {}) => ({ code: 0, signal: null, timedOut: false, text, stdout: text, ...extra });

// ------------------------------------------------------------------ surefire（B1）

const CLS = 'studio.combat.paper.ActorPackTest';
const M = 'bakedRigsMatchStudioModelReference';
const suite = (body, { tests, failures = 0, errors = 0, skipped = 0, close = true } = {}) =>
  `<?xml version="1.0" encoding="UTF-8"?>\n<testsuite name="${CLS}" tests="${tests}" errors="${errors}" skipped="${skipped}" failures="${failures}">\n  <properties><property name="a" value="b"/></properties>\n${body}${close ? '</testsuite>\n' : ''}`;
const tc = (name, cls = CLS, inner = '') => (inner ? `  <testcase name="${name}" classname="${cls}" time="0.01">${inner}</testcase>\n` : `  <testcase name="${name}" classname="${cls}" time="0.01"/>\n`);
const consoleText = ({ run, failures = 0, errors = 0, skipped = 0 }) =>
  `[INFO] -------------------------------------------------------\n[INFO]  T E S T S\n[INFO] Tests run: ${run}, Failures: ${failures}, Errors: ${errors}, Skipped: ${skipped}, Time elapsed: 0.1 s -- in ${CLS}\n[INFO] \n[INFO] Results:\n[INFO] \n[INFO] Tests run: ${run}, Failures: ${failures}, Errors: ${errors}, Skipped: ${skipped}\n[INFO] \n[INFO] BUILD SUCCESS\n`;
function maven(files, totals, mustPass = [[CLS, M]]) {
  const d = dir('surefire');
  Object.entries(files).forEach(([n, x]) => writeFileSync(path.join(d, n), x));
  return judgeTestStep(ok(consoleText(totals)), 'maven', { surefireDir: d, mustPass });
}

describe('surefire XML', () => {
  test('正常报告判通过', () => {
    const j = maven({ 'TEST-a.xml': suite(tc(M) + tc('other', CLS, '<skipped message="assume"/>'), { tests: 2, skipped: 1 }) }, { run: 2, skipped: 1 });
    assert.equal(j.status, 'pass', j.note);
  });
  test('注释里的用例不算数', () => {
    const j = maven({ 'TEST-a.xml': suite(`<!-- ${tc(M).trim()} -->\n` + tc('other'), { tests: 1 }) }, { run: 1 });
    assert.equal(j.status, 'fail');
    assert.match(j.note, /必跑用例 .* 不存在/);
  });
  test('suite 级 system-out 的 CDATA 里伪造的用例不算数', () => {
    const j = maven({ 'TEST-a.xml': suite(tc('other') + `  <system-out><![CDATA[${tc(M)}]]></system-out>\n`, { tests: 1 }) }, { run: 2 });
    assert.equal(j.status, 'fail');
    assert.match(j.note, /必跑用例 .* 不存在/);
  });
  test('CDATA 里的用例不算数，CDATA 里的注释符号也不会吞掉后面的真实用例', () => {
    const fake = tc('other', CLS, `<system-out><![CDATA[${tc(M)} <!-- ]]></system-out>`);
    const j = maven({ 'TEST-a.xml': suite(fake + tc('late', CLS, '<failure message="x"/>'), { tests: 2, failures: 1 }) }, { run: 2 });
    assert.equal(j.status, 'fail');
    assert.match(j.note, /不存在/);
    assert.match(j.note, /有失败/);
  });
  test('单引号属性照常解析：跳过的必跑用例不会被当成缺名用例放过', () => {
    const quoted = `  <testcase name='${M}' classname='${CLS}'><skipped message='mutation'/></testcase>\n`;
    const j = maven({ 'TEST-a.xml': suite(quoted + tc('other'), { tests: 2, skipped: 1 }) }, { run: 2, skipped: 1 });
    assert.equal(j.status, 'fail');
    assert.match(j.note, /状态为 skipped（mutation）/);
  });
  test('缺 name 或 classname 的用例判失败', () => {
    for (const bad of [`  <testcase classname="${CLS}"/>\n`, `  <testcase name="${M}"/>\n`, `  <testcase name="" classname="${CLS}"/>\n`]) {
      const j = maven({ 'TEST-a.xml': suite(tc(M) + bad, { tests: 2 }) }, { run: 2 });
      assert.equal(j.status, 'fail');
      assert.match(j.note, /无法通过校验/);
      assert.ok(j.details.some((l) => /testcase 缺少/.test(l)), j.details.join('\n'));
    }
  });
  test('没有 </testsuite> 的截断文件判失败', () => {
    const j = maven({ 'TEST-a.xml': suite(tc(M), { tests: 1, close: false }) }, { run: 1 });
    assert.equal(j.status, 'fail');
    assert.ok(j.details.some((l) => /没有结束标签/.test(l)));
  });
  test('根元素不是 testsuite 判失败', () => {
    const j = maven({ 'TEST-a.xml': `<testsuites>${suite(tc(M), { tests: 1 }).replace(/^<\?xml[^>]*>\n/, '')}</testsuites>` }, { run: 1 });
    assert.equal(j.status, 'fail');
    assert.ok(j.details.some((l) => /根元素是 <testsuites>/.test(l)));
  });
  test('testsuite 声明的计数与用例不符判失败', () => {
    const j = maven({ 'TEST-a.xml': suite(tc(M), { tests: 2, failures: 1 }) }, { run: 1 });
    assert.equal(j.status, 'fail');
    assert.ok(j.details.some((l) => /声明与用例不符/.test(l)));
  });
  test('XML 汇总与控制台逐项核对', () => {
    const j = maven({ 'TEST-a.xml': suite(tc(M) + tc('s', CLS, '<skipped/>'), { tests: 2, skipped: 1 }) }, { run: 2, skipped: 0 });
    assert.equal(j.status, 'fail');
    assert.match(j.note, /skipped 控制台 0、XML 1/);
  });
  test('类名与方法名分开匹配，拼接后相同不算数', () => {
    const j = maven({ 'TEST-a.xml': suite(tc(`ActorPackTest.${M}`, 'studio.combat.paper'), { tests: 1 }) }, { run: 1 });
    assert.equal(j.status, 'fail');
    assert.match(j.note, /不存在/);
  });
  test('必跑用例重复出现判失败', () => {
    const j = maven({ 'TEST-a.xml': suite(tc(M), { tests: 1 }), 'TEST-b.xml': suite(tc(M), { tests: 1 }) }, { run: 2 });
    assert.equal(j.status, 'fail');
    assert.match(j.note, /出现 2 次/);
  });
  test('嵌套 testcase、DOCTYPE、根外文本都拒绝', () => {
    assert.throws(() => parseSurefireXml(suite(tc('x', CLS, tc(M)), { tests: 1 })), /嵌套/);
    assert.throws(() => parseSurefireXml(`<!DOCTYPE x>${suite(tc(M), { tests: 1 })}`), /DOCTYPE/);
    assert.throws(() => parseSurefireXml(`${suite(tc(M), { tests: 1 })}junk`), /根元素之外/);
  });
  test('属性里的实体会解码后再比较', () => {
    const r = parseSurefireXml(suite(`  <testcase name="a&amp;b" classname='${CLS}'/>\n`, { tests: 1 }));
    assert.deepEqual(r.cases.map((c) => c.name), ['a&b']);
  });
});

// ------------------------------------------------------------------ cargo 与环境（B3）

const block = (lines, { passed, failed = 0, ignored = 0, filtered = 0, declared = passed + failed + ignored }) =>
  `\nrunning ${declared} tests\n${lines.join('\n')}\n\ntest result: ${failed ? 'FAILED' : 'ok'}. ${passed} passed; ${failed} failed; ${ignored} ignored; 0 measured; ${filtered} filtered out; finished in 0.00s\n`;

describe('cargo 汇总', () => {
  test('正常输出判通过', () => {
    const j = judgeTestStep(ok(block(['test a ... ok', 'test b ... ignored, slow'], { passed: 1, ignored: 1 })), 'cargo');
    assert.equal(j.status, 'pass', j.note);
  });
  test('filtered out 不为 0 判失败', () => {
    const j = judgeTestStep(ok(block(['test a ... ok'], { passed: 1, filtered: 1 })), 'cargo');
    assert.equal(j.status, 'fail');
    assert.match(j.note, /1 个用例被过滤/);
  });
  test('声明数、逐条行数与汇总不一致判失败', () => {
    assert.match(parseCargo(block(['test a ... ok'], { passed: 1, declared: 2 })).problems.join(), /声明 2 个/);
    assert.match(parseCargo(block(['test a ... ok', 'test b ... ok'], { passed: 1, declared: 1 })).problems.join(), /ok 行数 2/);
    assert.match(parseCargo('running 1 test\ntest a ... ok\n').problems.join(), /没有汇总行/);
  });
  test('出现 FAILED 判失败', () => {
    const j = judgeTestStep(ok(block(['test a ... ok', 'test b ... FAILED'], { passed: 1, failed: 1 }), { code: 101 }), 'cargo');
    assert.equal(j.status, 'fail');
    assert.match(j.note, /有失败的测试/);
  });
});

describe('环境清理', () => {
  test('清除会改变用例选择的项，保留其余', () => {
    const { env, removed } = sanitizeEnv({
      NODE_OPTIONS: '--max-old-space-size=4096 --test-name-pattern good --test-skip-pattern=bad --test-only --test-shard=1/2',
      NODE_TEST_CONTEXT: 'child',
      MAVEN_ARGS: '-Dtest=Foo',
      MAVEN_OPTS: '-Xmx2g -Dtest=Foo -Dsurefire.skipAfterFailureCount=1 -DskipTests',
      JAVA_TOOL_OPTIONS: '-Dgroups=fast -Dfile.encoding=UTF-8',
      _JAVA_OPTIONS: '-Dtest=Foo',
      CARGO_TARGET_AARCH64_APPLE_DARWIN_RUNNER: '/tmp/skip.sh',
      RUSTFLAGS: '-Dwarnings',
      PATH: '/bin',
    });
    assert.equal(env.NODE_OPTIONS, '--max-old-space-size=4096');
    assert.equal(env.MAVEN_OPTS, '-Xmx2g');
    assert.equal(env.JAVA_TOOL_OPTIONS, '-Dfile.encoding=UTF-8');
    for (const k of ['NODE_TEST_CONTEXT', 'MAVEN_ARGS', '_JAVA_OPTIONS', 'CARGO_TARGET_AARCH64_APPLE_DARWIN_RUNNER']) assert.ok(!(k in env), k);
    assert.equal(env.RUSTFLAGS, '-Dwarnings');
    assert.equal(env.PATH, '/bin');
    assert.equal(removed.length, 7);
  });
  test('NODE_OPTIONS 里的名称过滤不再生效', async () => {
    const d = dir('node');
    writeFileSync(path.join(d, 'a.test.mjs'), "import test from 'node:test';\ntest('good', () => {});\ntest('bad', () => { throw new Error('x'); });\n");
    const run = createRunner({ repo: d, logs: d, timeoutMs: 60_000, env: { ...process.env, NODE_OPTIONS: '--test-name-pattern=good' }, echo: () => {} });
    const j = judgeTestStep(await run('node', ['node', '--test', 'a.test.mjs']), 'node');
    assert.equal(j.status, 'fail');
    assert.equal(j.counts.tests, 2);
    assert.equal(j.counts.fail, 1);
  });
});

// ------------------------------------------------------------------ 超时（B4）

describe('超时', () => {
  const okSummary = block(['test a ... ok'], { passed: 1 });
  test('主进程退出 0、后台进程占着管道时按超时判失败', async () => {
    const d = dir('timeout');
    const run = createRunner({ repo: d, logs: d, timeoutMs: 1500, graceMs: 500, env: process.env, echo: () => {} });
    const r = await run('t', ['bash', '-c', `printf '%s' "$0"; sleep 30 & exit 0`, okSummary]);
    assert.equal(r.code, 0);
    assert.equal(r.timedOut, true);
    const j = judgeTestStep(r, 'cargo', { timeoutMs: 1500 });
    assert.equal(j.status, 'fail');
    assert.match(j.note, /超时（2 秒）/);
    assert.match(readFileSync(path.join(d, 't.log'), 'utf8'), /超时/);
  });
  test('逃出进程组的子进程不会让步骤一直挂着', async () => {
    const d = dir('escape');
    const run = createRunner({ repo: d, logs: d, timeoutMs: 1000, graceMs: 500, env: process.env, echo: () => {} });
    const t0 = Date.now();
    const r = await run('t', ['perl', '-MPOSIX', '-e', 'print "x\\n"; if (!fork) { POSIX::setsid(); sleep 20; exit } exit 0']);
    assert.equal(r.timedOut, true);
    assert.ok(Date.now() - t0 < 10_000);
  });
});

// ------------------------------------------------------------------ 工程清单（B2）

describe('工程清单', () => {
  const metaFor = (repo, members) => ok(JSON.stringify({
    workspace_root: repo,
    workspace_members: members.map((m) => `path+file://${repo}/${m}#0.1.0`),
    packages: members.map((m) => ({ id: `path+file://${repo}/${m}#0.1.0`, name: m.replace(/\W/g, '_'), manifest_path: path.join(repo, m, 'Cargo.toml') })),
  }));
  function repoWith(files) {
    const d = dir('repo');
    for (const f of files) { mkdirSync(path.dirname(path.join(d, f)), { recursive: true }); writeFileSync(path.join(d, f), ''); }
    return d;
  }
  test('特殊字符路径按 NUL 读取，不会漏掉', () => {
    const odd = ['工具/探针/Cargo.toml', ' lead/Cargo.toml', 'tab\tdir/pom.xml', 'q"uote/Cargo.toml'];
    const d = repoWith(['Cargo.toml', 'crates/a/Cargo.toml', ...odd]);
    const j = judgeInventory({ ls: ok(['Cargo.toml', 'crates/a/Cargo.toml', ...odd].join('\0') + '\0'), meta: metaFor(d, ['crates/a']), repo: d, registered: ['Cargo.toml'] });
    assert.equal(j.status, 'fail');
    for (const f of odd) assert.ok(j.note.includes(JSON.stringify(f)), `${f}：${j.note}`);
    assert.ok(!j.note.includes('crates/a'));
  });
  test('cargo metadata 退出码非 0 时判失败，即使输出看起来正常', () => {
    const d = repoWith(['Cargo.toml', 'crates/a/Cargo.toml']);
    const meta = { ...metaFor(d, ['crates/a']), code: 1 };
    const j = judgeInventory({ ls: ok('Cargo.toml\0crates/a/Cargo.toml\0'), meta, repo: d, registered: ['Cargo.toml'] });
    assert.equal(j.status, 'fail');
    assert.match(j.note, /cargo metadata 退出码 1/);
    assert.doesNotMatch(j.note, /未登记/);
  });
  test('只有 workspace_members 里的包算根 workspace 成员', () => {
    const d = repoWith(['Cargo.toml', 'crates/a/Cargo.toml', 'tools/b/Cargo.toml']);
    const meta = metaFor(d, ['crates/a']);
    const doc = JSON.parse(meta.stdout);
    doc.packages.push({ id: 'x', name: 'b', manifest_path: path.join(d, 'tools/b/Cargo.toml') });
    const j = judgeInventory({ ls: ok('Cargo.toml\0crates/a/Cargo.toml\0tools/b/Cargo.toml\0'), meta: ok(JSON.stringify(doc)), repo: d, registered: ['Cargo.toml'] });
    assert.match(j.note, /未登记的工程 "tools\/b\/Cargo.toml"/);
  });
  test('真实 git 仓库：core.quotePath=true 时中文与前导空格路径照样被发现', async () => {
    const d = repoWith(['crates/a/src/lib.rs', '工具/探针/Cargo.toml', ' lead/pom.xml']);
    writeFileSync(path.join(d, 'Cargo.toml'), '[workspace]\nmembers = ["crates/a"]\nresolver = "2"\n');
    writeFileSync(path.join(d, 'crates/a/Cargo.toml'), '[package]\nname = "a"\nversion = "0.1.0"\nedition = "2021"\n');
    execFileSync('cargo', ['generate-lockfile', '--offline', '--manifest-path', path.join(d, 'Cargo.toml')], { stdio: 'ignore' });
    execFileSync('git', ['init', '-q', d]);
    execFileSync('git', ['-C', d, 'config', 'core.quotePath', 'true']);
    execFileSync('git', ['-C', d, 'add', '-A']);
    const run = createRunner({ repo: d, logs: d, timeoutMs: 60_000, env: process.env, echo: () => {} });
    const j = await inventory(run, { repo: d, registered: ['Cargo.toml'], timeoutMs: 60_000 });
    assert.equal(j.status, 'fail');
    assert.match(j.note, /未登记的工程 "工具\/探针\/Cargo.toml"/);
    assert.match(j.note, /未登记的工程 " lead\/pom.xml"/);
    assert.ok(j.details.includes('根 workspace 成员 crates/a/Cargo.toml'), j.details.join('\n'));
  });
});

// ------------------------------------------------------------------ 展示（相对路径与引用）

test('结果里的仓库根改成相对路径，命令参数按 shell 规则引用', () => {
  const repo = '/x/repo';
  assert.deepEqual(relativize({ a: '/x/repo/out/a.log', b: ['/x/repo', '/x/repo-other/y'] }, repo), { a: 'out/a.log', b: ['.', '/x/repo-other/y'] });
  assert.equal(displayCommand(['bash', '-c', 'source "/x/repo/env.sh" && npm test', '-Dk=/x/repo/a b'], repo), `bash -c 'source "env.sh" && npm test' '-Dk=a b'`);
});
