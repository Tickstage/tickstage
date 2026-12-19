import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, readFileSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { after, describe, test } from 'node:test';
import { mavenArgs, buildEnv, createRunner, displayCommand, inventory, judgeInventory, judgeTestStep, parseCargo, parseSurefireConsole, parseSurefireXml, relativize } from '../lib/steps.mjs';

const TMP = mkdtempSync(path.join(tmpdir(), 'accept-selftest-'));
after(() => rmSync(TMP, { recursive: true, force: true }));
let seq = 0;
const dir = (name) => { const d = path.join(TMP, `${seq++}-${name}`); mkdirSync(d, { recursive: true }); return d; };
const ok = (text, extra = {}) => ({ code: 0, signal: null, timedOut: false, text, stdout: text, ...extra });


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
  test('聚合构建逐模块检查统计，拒绝缺失汇总和空报告目录', () => {
    const text = consoleText({ run: 1 }) + consoleText({ run: 2 });
    assert.equal(parseSurefireConsole(text, 2).totals.run, 3);
    assert.ok(parseSurefireConsole(text, 3).problems.length);
    const a = dir('module-a'), b = dir('module-b');
    writeFileSync(path.join(a, 'TEST-a.xml'), suite(tc('one'), { tests: 1 }));
    const opts = { surefireDirs: [a, b], suites: 2 };
    assert.equal(judgeTestStep(ok(text), 'maven', opts).status, 'fail');
    writeFileSync(path.join(b, 'TEST-b.xml'), suite(tc('two') + tc('three'), { tests: 2 }));
    assert.equal(judgeTestStep(ok(text), 'maven', opts).status, 'pass');
  });

  test('同一 Results 段里有第二条汇总时判失败，不只看第一条', () => {
    const d = dir('surefire');
    writeFileSync(path.join(d, 'TEST-a.xml'), suite(tc(M) + tc('o'), { tests: 2 }));
    const text = consoleText({ run: 2 }).replace('[INFO] BUILD SUCCESS', '[ERROR] Tests run: 2, Failures: 1, Errors: 0, Skipped: 0\n[INFO] BUILD SUCCESS');
    const j = judgeTestStep(ok(text), 'maven', { surefireDir: d, mustPass: [[CLS, M]] });
    assert.equal(j.status, 'fail');
    assert.match(j.note, /2 条最终测试汇总/);
    assert.match(parseSurefireConsole(text).problems.join(), /应为 1 条/);
  });
  test('状态标签嵌套在其他元素里判失败', () => {
    for (const inner of ['<wrapper><failure message="x"/></wrapper>', '<state><skipped/></state>']) {
      const j = maven({ 'TEST-a.xml': suite(tc(M, CLS, inner) + tc('o'), { tests: 2 }) }, { run: 2 });
      assert.equal(j.status, 'fail');
      assert.ok(j.details.some((l) => /不在 testcase 的直接子层级/.test(l)), j.details.join('\n'));
    }
    assert.throws(() => parseSurefireXml(suite(tc(M), { tests: 1 }).replace('<properties>', '<properties><error/>')), /直接子层级/);
  });
  test('裸 & 与非法字符引用判失败', () => {
    for (const bad of ['a & b', '&#0;', '&#xFFFE;', '&nbsp;', '&constructor;', '&toString;']) {
      const j = maven({ 'TEST-a.xml': suite(tc(M) + `  <testcase name="${bad}" classname="${CLS}"/>\n`, { tests: 2 }) }, { run: 2 });
      assert.equal(j.status, 'fail', bad);
      assert.match(j.note, /无法通过校验/);
    }
  });
  test('属性里的实体会解码后再比较', () => {
    const r = parseSurefireXml(suite(`  <testcase name="a&amp;b" classname='${CLS}'/>\n`, { tests: 1 }));
    assert.deepEqual(r.cases.map((c) => c.name), ['a&b']);
  });
});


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

const RED_GREEN_NODE = "import test from 'node:test';\ntest('good', () => {});\ntest('bad', () => { throw new Error('x'); });\n";
function npmFixture() {
  const d = dir('npm');
  mkdirSync(path.join(d, 'test'));
  writeFileSync(path.join(d, 'test/a.test.mjs'), RED_GREEN_NODE);
  writeFileSync(path.join(d, 'package.json'), JSON.stringify({ name: 'fixture', version: '0.0.0', private: true, scripts: { test: 'node --test test/a.test.mjs' } }));
  return d;
}
const POM = `<?xml version="1.0" encoding="UTF-8"?>
<project xmlns="http://maven.apache.org/POM/4.0.0"><modelVersion>4.0.0</modelVersion>
  <groupId>fixture</groupId><artifactId>fixture</artifactId><version>0.0.0</version>
  <properties><maven.compiler.release>21</maven.compiler.release><project.build.sourceEncoding>UTF-8</project.build.sourceEncoding></properties>
  <dependencies><dependency><groupId>org.junit.jupiter</groupId><artifactId>junit-jupiter</artifactId><version>5.11.4</version><scope>test</scope></dependency></dependencies>
  <build><plugins>
    <plugin><groupId>org.apache.maven.plugins</groupId><artifactId>maven-compiler-plugin</artifactId><version>3.13.0</version></plugin>
    <plugin><groupId>org.apache.maven.plugins</groupId><artifactId>maven-surefire-plugin</artifactId><version>3.2.5</version></plugin>
    <plugin><groupId>org.apache.maven.plugins</groupId><artifactId>maven-jar-plugin</artifactId><version>3.4.1</version></plugin>
  </plugins></build>
</project>
`;
function mavenFixture(red = true) {
  const d = dir('mvn');
  mkdirSync(path.join(d, 'src/test/java/f'), { recursive: true });
  writeFileSync(path.join(d, 'pom.xml'), POM);
  writeFileSync(path.join(d, 'src/test/java/f/GoodTest.java'), 'package f;\nclass GoodTest { @org.junit.jupiter.api.Test void good() {} }\n');
  if (red) writeFileSync(path.join(d, 'src/test/java/f/BadTest.java'), 'package f;\nclass BadTest { @org.junit.jupiter.api.Test void bad() { throw new AssertionError("x"); } }\n');
  return d;
}
async function runMaven(d, env) {
  const run = createRunner({ repo: d, logs: d, timeoutMs: 180_000, env, echo: () => {} });
  const r = await run('mvn', ['mvn', '-o', ...mavenArgs(env), '-f', path.join(d, 'pom.xml'), 'package']);
  return judgeTestStep(r, 'maven', { surefireDir: path.join(d, 'target/surefire-reports'), timeoutMs: 180_000 });
}

describe('子进程环境', () => {
  test('只传白名单与固定项，丢弃的变量只记名字', () => {
    const { env, dropped } = buildEnv({
      PATH: '/bin', HOME: '/h', JAVA_HOME: '/j', STUDIO_LOCAL_M2: '/m2',
      NODE_OPTIONS: '--test_name_pattern=good', npm_config_node_options: 'x', NPM_CONFIG_NODE_OPTIONS: 'x',
      JAVA_TOOL_OPTIONS: '-D"test=Good"', MAVEN_OPTS: '-Dtest=Good', MAVEN_ARGS: '-Dtest=Good', CARGO_TARGET_X_RUNNER: '/r',
      CARGO_TERM_QUIET: 'true', RUST_TEST_NOCAPTURE: '1', STUDIO_SKIP_GPU_TESTS: '1', LC_CTYPE: 'C', LANG: 'C',
    });
    assert.deepEqual(env, { PATH: '/bin', HOME: '/h', JAVA_HOME: '/j', STUDIO_LOCAL_M2: '/m2', LANG: 'C.UTF-8', LC_ALL: 'C.UTF-8', MAVEN_SKIP_RC: 'true', CARGO_TERM_COLOR: 'never' });
    assert.ok(dropped.includes('NODE_OPTIONS') && dropped.includes('STUDIO_SKIP_GPU_TESTS') && dropped.includes('LC_CTYPE'));
    assert.ok(dropped.every((k) => !k.includes('=')));
  });
  for (const [k, v] of [
    ['NODE_OPTIONS', '--test_name_pattern=good'],
    ['NODE_OPTIONS', '--test_skip_pattern bad'],
    ['npm_config_node_options', '--test-name-pattern=good'],
    ['NPM_CONFIG_NODE_OPTIONS', '--test-skip-pattern=bad'],
  ]) {
    test(`npm 一绿一红：${k}=${v} 不能把红的过滤掉`, async () => {
      const d = npmFixture();
      const run = createRunner({ repo: d, logs: d, timeoutMs: 120_000, env: { ...process.env, [k]: v }, echo: () => {} });
      const j = judgeTestStep(await run('npm', ['npm', 'test', '--prefix', d]), 'node');
      assert.equal(j.status, 'fail');
      assert.equal(j.counts.tests, 2);
      assert.equal(j.counts.fail, 1);
    });
  }
  test('mvn 一绿一红：JAVA_TOOL_OPTIONS 的引号写法不能把红的过滤掉', async () => {
    const j = await runMaven(mavenFixture(), { ...process.env, JAVA_TOOL_OPTIONS: '-D"test=GoodTest"' });
    assert.equal(j.status, 'fail');
    assert.equal(j.counts.xml.cases, 2);
    assert.equal(j.counts.xml.failures, 1);
  });
  test('mvn 一绿一红：~/.mavenrc 里的 MAVEN_OPTS 不生效', async () => {
    const home = dir('home');
    symlinkSync(path.join(process.env.HOME, '.m2'), path.join(home, '.m2'));
    writeFileSync(path.join(home, '.mavenrc'), 'MAVEN_OPTS="-Dtest=GoodTest"\n');
    const j = await runMaven(mavenFixture(), { ...process.env, HOME: home });
    assert.equal(j.status, 'fail');
    assert.equal(j.counts.xml.cases, 2);
  });
  test('mvn 全绿：MAVEN_OPTS 打开日志时间戳也照常判通过', async () => {
    const j = await runMaven(mavenFixture(false), { ...process.env, MAVEN_OPTS: '-Dorg.slf4j.simpleLogger.showDateTime=true' });
    assert.equal(j.status, 'pass', j.note);
  });
  test('cargo 全绿：CARGO_TERM_QUIET 与 RUST_TEST_NOCAPTURE 不改变输出格式', async () => {
    const d = dir('cargo');
    mkdirSync(path.join(d, 'src'));
    writeFileSync(path.join(d, 'Cargo.toml'), '[package]\nname = "fixture"\nversion = "0.0.0"\nedition = "2021"\n\n[workspace]\n');
    writeFileSync(path.join(d, 'src/lib.rs'), '#[test] fn a() { println!("noise from a"); }\n#[test] fn b() { println!("test x ... ok"); }\n#[test] fn c() {}\n');
    execFileSync('cargo', ['generate-lockfile', '--offline', '--manifest-path', path.join(d, 'Cargo.toml')], { stdio: 'ignore' });
    const run = createRunner({ repo: d, logs: d, timeoutMs: 180_000, env: { ...process.env, CARGO_TERM_QUIET: 'true', RUST_TEST_NOCAPTURE: '1' }, echo: () => {} });
    const j = judgeTestStep(await run('cargo', ['cargo', 'test', '--offline', '--manifest-path', path.join(d, 'Cargo.toml')]), 'cargo');
    assert.equal(j.status, 'pass', j.note);
    assert.equal(j.counts.passed, 3);
  });
});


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


test('仓库根写成相对路径，仓库外的绝对路径写成 <external>', () => {
  const repo = '/x/repo';
  assert.deepEqual(relativize({ a: '/x/repo/out/a.log', b: ['/x/repo', '/x/repo-other/y', 'runner=/opt/tools/skip.sh'], c: 'https://h/a/b java.base/java.lang.X /scb status' }, repo),
    { a: 'out/a.log', b: ['.', '<external>', 'runner=<external>'], c: 'https://h/a/b java.base/java.lang.X /scb status' });
});
test('npm ci 失败时隐藏带空格的仓外日志目录', async () => {
  const repo = npmFixture();
  const env = { ...process.env, HOME: dir('Private Folder') };
  const run = createRunner({ repo, logs: repo, env, timeoutMs: 60_000, echo: () => {} });
  const r = await run('ci', ['npm', 'ci', '--offline', '--ignore-scripts']);
  assert.notEqual(r.code, 0);
  assert.match(r.text, /Private Folder\/\.npm\/_logs\//);
  const report = relativize({ details: r.text.split('\n') }, repo);
  assert.match(report.details.join('\n'), /<external>/);
  assert.doesNotMatch(report.details.join('\n'), /Private|Folder|_logs/);
});
test('展示的命令在仓库根可直接复跑：仓库内绝对路径写成 "$PWD"/…', () => {
  const repo = '/x/my repo';
  assert.equal(displayCommand(['mvn', '-Dk=/x/my repo/out/a.jar', '-Dz=/opt/ext/y.jar', '/x/my repo', 'a b'], repo), `mvn -Dk="$PWD"/out/a.jar '-Dz=<external>' "$PWD" 'a b'`);
  assert.equal(relativize(`mvn -Dk="$PWD"/out/a.jar`, repo), `mvn -Dk="$PWD"/out/a.jar`);
});
test('工程清单：非 UTF-8 路径判失败，超时状态保留', () => {
  const d = dir('repo');
  writeFileSync(path.join(d, 'Cargo.toml'), '');
  const bytes = Buffer.concat([Buffer.from('Cargo.toml\0bad'), Buffer.from([0xff, 0xfe]), Buffer.from('/Cargo.toml\0')]);
  const meta = ok(JSON.stringify({ workspace_root: d, workspace_members: [], packages: [] }));
  const j = judgeInventory({ ls: { ...ok(bytes.toString('utf8')), stdoutBytes: bytes }, meta, repo: d, registered: ['Cargo.toml'] });
  assert.equal(j.status, 'fail');
  assert.match(j.note, /不是合法 UTF-8/);
  const t = judgeInventory({ ls: ok('Cargo.toml\0'), meta: { ...meta, code: null, timedOut: true }, repo: d, registered: ['Cargo.toml'], timeoutMs: 1000 });
  assert.equal(t.timedOut, true);
  assert.match(t.note, /超时/);
});
