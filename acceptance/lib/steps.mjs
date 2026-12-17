// 检查脚本共用的步骤执行与判定。判定函数只看传入的数据，便于用夹具单独验证（acceptance/selftest/）。
import { spawn } from 'node:child_process';
import { createWriteStream, existsSync, readFileSync, readdirSync, realpathSync } from 'node:fs';
import path from 'node:path';
import { StringDecoder } from 'node:string_decoder';

const sum = (xs) => xs.reduce((a, b) => a + b, 0);
const uniq = (xs) => [...new Set(xs)];

// ------------------------------------------------------------------ 环境

// 构建与测试子进程只拿到白名单里的变量，再加上固定项。继承来的其他变量一律丢弃，
// 包括会改变用例选择（NODE_OPTIONS、npm_config_*、MAVEN_ARGS、JAVA_TOOL_OPTIONS、cargo runner 等）
// 或输出格式（CARGO_TERM_QUIET、RUST_TEST_NOCAPTURE、Maven 时间戳）的项。理由见 acceptance/specs/A1.md「环境」。
export const ENV_KEEP = [
  'PATH', // 找 cargo、mvn、node、ffmpeg 等工具
  'HOME', // ~/.cargo、~/.rustup、~/.m2、~/.npm 的默认位置
  'USER', 'LOGNAME', // 部分工具读取当前用户名
  'TMPDIR', // macOS 的每用户临时目录，测试在这里建临时文件
  'JAVA_HOME', // Maven 与 Java 测试使用的 JDK
  'CARGO_HOME', 'RUSTUP_HOME', // Rust 工具链装在非默认位置时需要
  'STUDIO_LOCAL_M2', // local/build.sh 的约定：指定 Maven 本地仓库
];
export const ENV_FIXED = {
  LANG: 'C.UTF-8',
  LC_ALL: 'C.UTF-8',
  MAVEN_SKIP_RC: 'true', // 不读 ~/.mavenrc 与 /etc/mavenrc
  CARGO_TERM_COLOR: 'never',
};
// Maven 命令统一追加，锁定日志格式。
export function mavenArgs(env = process.env) {
  const args = ['-B', '-Dorg.slf4j.simpleLogger.showDateTime=false'];
  if (env.STUDIO_LOCAL_M2) args.push('-Dmaven.repo.local=' + path.resolve(env.STUDIO_LOCAL_M2));
  return args;
}

// 返回子进程环境与被丢弃的变量名（只记名字，不记值）。
export function buildEnv(source) {
  const env = {};
  for (const k of ENV_KEEP) if (source[k] != null) env[k] = source[k];
  Object.assign(env, ENV_FIXED);
  const dropped = Object.keys(source).filter((k) => !ENV_KEEP.includes(k) && !(k in ENV_FIXED)).sort();
  return { env, dropped };
}

// ------------------------------------------------------------------ 展示

const escapeRe = (s) => s.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
// 仓库外的绝对路径（至少两级，前面不是路径、URL 或 "$PWD" 的一部分）一律写成 <external>。
// 中间目录名可含空格。不能跨行，也不能把空格后另起的绝对路径当作同一个目录。
const EXTERNAL = /(?<![\w.~:/$@-])(?<!\$PWD")(?:\/(?!\s)[^\r\n/'"`<>|;,，。；：、（）()[\]{}]+(?<!\s))+\/[^\s'"`<>|;,，。；：、（）()[\]{}]*/g;

function repoRoots(repo) {
  return uniq([repo, safeRealpath(repo)]).sort((a, b) => b.length - a.length);
}

// 结果与报告里的路径：仓库根换成相对路径，仓库外的绝对路径换成 <external>。
export function relativize(value, repo) {
  const res = repoRoots(repo).map((r) => new RegExp(`${escapeRe(r)}(/|(?![\\w.-]))`, 'g'));
  const fix = (s) => res.reduce((acc, re) => acc.replace(re, (_, slash) => (slash ? '' : '.')), s).replace(EXTERNAL, '<external>');
  const walk = (v) => (typeof v === 'string' ? fix(v) : Array.isArray(v) ? v.map(walk) : v && typeof v === 'object' ? Object.fromEntries(Object.entries(v).map(([k, x]) => [k, walk(x)])) : v);
  return walk(value);
}

export function shellQuote(arg) {
  return arg === '' ? "''" : /^[\w@%+=:,./-]+$/.test(arg) ? arg : `'${arg.replace(/'/g, `'\\''`)}'`;
}

// 展示用命令：在仓库根执行即可复现。仓库内的绝对路径写成 "$PWD"/…，仓库外的写成 <external>。
export function displayCommand(cmd, repo) {
  const split = new RegExp(`(?:${repoRoots(repo).map(escapeRe).join('|')})(?=/|$)`);
  return cmd.map((arg) => arg.split(split).map((part, i) => {
    // 仓库根之后紧跟的是仓库内的相对部分，保留；其余部分里的绝对路径都在仓库外。
    const keep = i ? (part.match(/^\/[^\s'"]*/)?.[0] ?? '') : '';
    const rest = part.slice(keep.length).replace(EXTERNAL, '<external>');
    return (i ? '"$PWD"' : '') + (keep + rest ? shellQuote(keep + rest) : '');
  }).join('')).join(' ');
}

function safeRealpath(p) {
  try { return realpathSync(p); } catch { return p; }
}

// ------------------------------------------------------------------ 执行

// 每步在独立进程组里运行。超时单独记录（timedOut），不管主进程退出码是多少都判失败。
export function createRunner({ repo, logs, timeoutMs, env = process.env, tag = 'A1', graceMs = 5000, echo = (s) => process.stdout.write(s) }) {
  const { env: clean, dropped } = buildEnv(env);
  const active = new Set();
  function run(name, cmd, { cwd = repo, env: extra = {} } = {}) {
    const log = path.join(logs, `${name.replace(/[^\w.-]+/g, '_')}.log`);
    const command = displayCommand(cmd, repo);
    const started = Date.now();
    echo(`[${tag}] ${name}: ${command}\n`);
    return new Promise((resolve) => {
      const out = createWriteStream(log);
      out.write(`$ ${command}\n`);
      out.write(`[${tag}] 子进程环境：白名单 ${ENV_KEEP.filter((k) => k in clean).join(' ')}；固定 ${Object.entries(ENV_FIXED).map(([k, v]) => `${k}=${v}`).join(' ')}；丢弃 ${dropped.length} 个变量\n`);
      let text = '', stdout = '', timedOut = false, settled = false, exit = { code: null, signal: null }, error = null;
      const child = spawn(cmd[0], cmd.slice(1), { cwd, env: { ...clean, ...extra }, stdio: ['ignore', 'pipe', 'pipe'], detached: true });
      if (child.pid) active.add(child.pid);
      const decoders = [new StringDecoder('utf8'), new StringDecoder('utf8')];
      const raw = [];
      [child.stdout, child.stderr].forEach((s, i) => s.on('data', (d) => {
        out.write(d);
        if (i === 0) raw.push(d);
        const t = decoders[i].write(d);
        text += t;
        if (i === 0) stdout += t;
      }));
      const finish = () => {
        if (settled) return;
        settled = true;
        clearTimeout(timer);
        active.delete(child.pid);
        for (const [i, d] of decoders.entries()) { const t = d.end(); text += t; if (i === 0) stdout += t; }
        const seconds = Math.round((Date.now() - started) / 100) / 10;
        const r = { name, code: exit.code, signal: exit.signal, timedOut, error, text, stdout, stdoutBytes: Buffer.concat(raw), log: path.relative(repo, log), seconds, command };
        const why = failureOf(r, timeoutMs);
        out.end(why ? `\n[${tag}] ${why}\n` : '');
        resolve(r);
      };
      const kill = (sig) => { try { process.kill(-child.pid, sig); } catch {} };
      const timer = setTimeout(() => {
        timedOut = true;
        kill('SIGKILL');
        // 逃出进程组的子进程可能仍占着管道，宽限期后不再等待。
        setTimeout(() => { child.stdout.destroy(); child.stderr.destroy(); finish(); }, graceMs).unref();
      }, timeoutMs);
      child.on('error', (e) => { error = e.message; finish(); });
      child.on('exit', (code, signal) => { exit = { code, signal }; });
      child.on('close', (code, signal) => { exit = { code: exit.code ?? code, signal: exit.signal ?? signal }; finish(); });
    });
  }
  run.droppedEnv = dropped;
  run.killAll = (sig = 'SIGKILL') => { for (const pid of active) { try { process.kill(-pid, sig); } catch {} } };
  return run;
}

// 步骤失败的原因；成功时为空串。
export function failureOf(r, timeoutMs) {
  if (!r) return '没有运行';
  if (r.timedOut) return `超时（${Math.round(timeoutMs / 1000)} 秒），已终止进程组`;
  if (r.error) return `无法启动：${r.error}`;
  if (r.code !== 0) return r.signal ? `被信号 ${r.signal} 终止` : `退出码 ${r.code}`;
  return '';
}

// ------------------------------------------------------------------ cargo

// 按块核对 libtest 输出：每个 `running N tests` 对应一条 `test result`，N 等于各项之和，逐条结果行数与汇总一致。
export function parseCargo(stdout, text = stdout) {
  const problems = [];
  const blocks = [];
  let open = null;
  for (const line of stdout.split(/\r?\n/)) {
    let m;
    if ((m = line.match(/^running (\d+) tests?$/))) {
      if (open) problems.push(`第 ${blocks.length} 个测试块没有汇总行`);
      open = { declared: +m[1], lines: { ok: 0, failed: 0, ignored: 0, measured: 0 }, result: null };
      blocks.push(open);
    } else if ((m = line.match(/^test result: (ok|FAILED)\. (\d+) passed; (\d+) failed; (\d+) ignored; (\d+) measured; (\d+) filtered out; finished in /))) {
      if (!open) { problems.push('出现没有对应 running 行的汇总'); continue; }
      open.result = { verdict: m[1], passed: +m[2], failed: +m[3], ignored: +m[4], measured: +m[5], filtered: +m[6] };
      open = null;
    } else if (open && (m = line.match(/^test .+ \.\.\. (ok|FAILED|ignored|bench:)/))) {
      open.lines[{ ok: 'ok', FAILED: 'failed', ignored: 'ignored', 'bench:': 'measured' }[m[1]]]++;
    }
  }
  if (open) problems.push(`第 ${blocks.length} 个测试块没有汇总行`);
  const done = blocks.filter((b) => b.result);
  const total = (k) => sum(done.map((b) => b.result[k]));
  done.forEach((b, i) => {
    const r = b.result;
    const where = `第 ${i + 1} 个测试块`;
    if (r.passed + r.failed + r.ignored + r.measured !== b.declared) problems.push(`${where}声明 ${b.declared} 个，汇总 ${r.passed + r.failed + r.ignored + r.measured} 个`);
    for (const [k, v] of Object.entries(b.lines)) if (v !== r[k === 'ok' ? 'passed' : k]) problems.push(`${where}的 ${k} 行数 ${v} 与汇总 ${r[k === 'ok' ? 'passed' : k]} 不一致`);
    if ((r.verdict === 'ok') !== (r.failed === 0)) problems.push(`${where}的结论 ${r.verdict} 与失败数 ${r.failed} 矛盾`);
  });
  const counts = { passed: total('passed'), failed: total('failed'), ignored: total('ignored'), measured: total('measured'), filteredOut: total('filtered'), suites: done.length };
  if (counts.filteredOut) problems.push(`有 ${counts.filteredOut} 个用例被过滤（filtered out）`);
  if (counts.failed || /^test .+ \.\.\. FAILED$/m.test(stdout) || /^test result: FAILED/m.test(stdout)) problems.push('有失败的测试');
  const failed = uniq([...stdout.matchAll(/^test (.+) \.\.\. FAILED$/gm)].map((m) => `FAILED ${m[1]}`));
  const errors = uniq([...text.matchAll(/^error(?:\[\w+\])?: .*$/gm)].map((m) => m[0])).slice(0, 10);
  const ignored = uniq([...stdout.matchAll(/^test (.+) \.\.\. ignored(?:, (.*))?$/gm)].map((m) => `IGNORED ${m[1]}${m[2] ? `（${m[2]}）` : ''}`));
  return { counts, problems: uniq(problems), details: [...failed, ...errors, ...ignored] };
}

// ------------------------------------------------------------------ surefire

// 控制台的最终汇总：不带 "Time elapsed" 的 `Tests run` 行在整个输出里收集，单模块工程必须恰好一条，
// 且恰好一个 `Results:`、汇总在它之后。多出来的汇总行（不论出现在哪一段）都判失败。
export function parseSurefireConsole(text) {
  const lines = text.split(/\r?\n/);
  const results = [];
  const summaries = [];
  lines.forEach((l, i) => {
    if (/^\[(INFO|WARNING|ERROR)\] Results:\s*$/.test(l)) results.push(i);
    const m = l.match(/^\[(INFO|WARNING|ERROR)\] Tests run: (\d+), Failures: (\d+), Errors: (\d+), Skipped: (\d+)(?:, Flakes: (\d+))?\s*$/);
    if (m) summaries.push({ line: i, run: +m[2], failures: +m[3], errors: +m[4], skipped: +m[5], flakes: +(m[6] ?? 0) });
  });
  const problems = [];
  if (results.length !== 1) problems.push(results.length ? `控制台有 ${results.length} 个 Results 段，应为 1 个` : '控制台没有测试汇总（Results）');
  if (summaries.length !== 1) problems.push(`控制台有 ${summaries.length} 条最终测试汇总，应为 1 条`);
  else if (results.length === 1 && summaries[0].line < results[0]) problems.push('最终测试汇总出现在 Results 之前');
  const ok = !problems.length;
  const failed = uniq(lines.filter((l) => /<<< (FAILURE|ERROR)!/.test(l)).map((l) => l.replace(/^\[\w+\]\s*/, '')));
  const errors = uniq(lines.filter((l) => /^\[ERROR\] (Failed to execute|.*BUILD FAILURE|COMPILATION ERROR|\/.*\.java)/.test(l)));
  const t = ok ? summaries[0] : null;
  return { totals: t && { run: t.run, failures: t.failures, errors: t.errors, skipped: t.skipped, flakes: t.flakes }, problems, details: [...failed, ...errors].slice(0, 30) };
}

const ENTITIES = { lt: '<', gt: '>', amp: '&', quot: '"', apos: "'" };
const xmlChar = (c) => c === 0x9 || c === 0xa || c === 0xd || (c >= 0x20 && c <= 0xd7ff) || (c >= 0xe000 && c <= 0xfffd) || (c >= 0x10000 && c <= 0x10ffff);
// 只接受 XML 预定义的 5 个实体和合法的数字字符引用；裸 & 与 &#0; 之类都报错。
function decodeEntities(s) {
  return s.replace(/&([^;&<\s]*)(;?)/g, (all, e, semi) => {
    if (!semi || !e) throw new Error(`实体引用不完整：${JSON.stringify(all)}`);
    const num = /^#(?:x([0-9a-fA-F]+)|([0-9]+))$/.exec(e);
    if (num) {
      const c = num[1] ? parseInt(num[1], 16) : Number(num[2]);
      if (!xmlChar(c)) throw new Error(`非法字符引用 &${e};`);
      return String.fromCodePoint(c);
    }
    if (!Object.hasOwn(ENTITIES, e)) throw new Error(`未知实体 &${e};`);
    return ENTITIES[e];
  });
}

// 单遍顺序扫描：依次吃掉声明、注释、CDATA、标签和文本，建出元素树。吃不下的片段直接报错。
export function parseXml(src) {
  let i = src.charCodeAt(0) === 0xfeff ? 1 : 0;
  const root = { name: '#document', attrs: {}, children: [], text: '' };
  const stack = [root];
  const top = () => stack[stack.length - 1];
  const expect = (end, what) => {
    const j = src.indexOf(end, i);
    if (j < 0) throw new Error(`${what}没有结束（位置 ${i}）`);
    const body = src.slice(i, j);
    i = j + end.length;
    return body;
  };
  while (i < src.length) {
    if (src.startsWith('<?', i)) {
      if (stack.length > 1 || root.children.length) throw new Error('根元素之后出现处理指令');
      i += 2; expect('?>', '处理指令');
    } else if (src.startsWith('<!--', i)) {
      i += 4; expect('-->', '注释');
    } else if (src.startsWith('<![CDATA[', i)) {
      if (stack.length === 1) throw new Error('根元素之外出现 CDATA');
      i += 9; top().text += expect(']]>', 'CDATA');
    } else if (src.startsWith('<!', i)) {
      throw new Error('不支持 DOCTYPE 等声明');
    } else if (src.startsWith('</', i)) {
      const m = /^<\/([A-Za-z_][\w.:-]*)\s*>/.exec(src.slice(i, i + 256));
      if (!m) throw new Error(`无法解析的结束标签（位置 ${i}）`);
      if (stack.length === 1 || top().name !== m[1]) throw new Error(`结束标签 </${m[1]}> 与 <${top().name}> 不匹配`);
      stack.pop();
      i += m[0].length;
    } else if (src[i] === '<') {
      const head = /^<([A-Za-z_][\w.:-]*)/.exec(src.slice(i, i + 256));
      if (!head) throw new Error(`无法解析的标签（位置 ${i}）`);
      i += head[0].length;
      const el = { name: head[1], attrs: {}, children: [], text: '' };
      const attr = /\s+([A-Za-z_][\w.:-]*)\s*=\s*(?:"([^"<]*)"|'([^'<]*)')/y;
      const close = /\s*(\/?)>/y;
      for (;;) {
        attr.lastIndex = close.lastIndex = i;
        let m;
        if ((m = attr.exec(src))) {
          if (m[1] in el.attrs) throw new Error(`<${el.name}> 的属性 ${m[1]} 重复`);
          el.attrs[m[1]] = decodeEntities(m[2] ?? m[3]);
          i = attr.lastIndex;
        } else if ((m = close.exec(src))) {
          i = close.lastIndex;
          if (stack.length === 1 && root.children.length) throw new Error('有多个根元素');
          top().children.push(el);
          if (!m[1]) stack.push(el);
          break;
        } else throw new Error(`<${el.name}> 的属性无法解析（位置 ${i}）`);
      }
    } else {
      const j = src.indexOf('<', i);
      const t = src.slice(i, j < 0 ? src.length : j);
      if (stack.length === 1 && t.trim()) throw new Error('根元素之外有文本');
      if (stack.length > 1) top().text += decodeEntities(t);
      i = j < 0 ? src.length : j;
    }
  }
  if (stack.length > 1) throw new Error(`<${top().name}> 没有结束标签`);
  if (root.children.length !== 1) throw new Error('没有根元素');
  return root.children[0];
}

const COUNT_ATTRS = ['tests', 'failures', 'errors', 'skipped'];
const STATUS_TAGS = new Set(['failure', 'error', 'skipped', 'rerunFailure', 'rerunError', 'flakyFailure', 'flakyError']);

// 解析一份 TEST-*.xml：根元素必须是 testsuite，只认它的直接子元素 testcase，声明的计数必须与用例状态逐项相等。
export function parseSurefireXml(src) {
  const suite = parseXml(src);
  if (suite.name !== 'testsuite') throw new Error(`根元素是 <${suite.name}>，应为 <testsuite>`);
  const declared = {};
  for (const k of COUNT_ATTRS) {
    if (!/^\d+$/.test(suite.attrs[k] ?? '')) throw new Error(`testsuite 的 ${k} 缺失或不是整数`);
    declared[k] = +suite.attrs[k];
  }
  const nested = (el) => el.children.some((c) => c.name === 'testcase' || c.name === 'testsuite' || nested(c));
  // 状态标签只能是 testcase 的直接子元素；出现在其他任何位置都说明报告被改过或不是 surefire 写的。
  const misplaced = (el, parent) => (STATUS_TAGS.has(el.name) && parent?.name !== 'testcase' ? el.name : el.children.map((c) => misplaced(c, el)).find(Boolean));
  const stray = misplaced(suite, null);
  if (stray) throw new Error(`状态标签 <${stray}> 不在 testcase 的直接子层级`);
  const cases = [];
  for (const c of suite.children) {
    if (c.name === 'testsuite') throw new Error('不支持嵌套的 testsuite');
    if (c.name !== 'testcase') { if (nested(c)) throw new Error(`<${c.name}> 里出现 testcase`); continue; }
    const { name, classname } = c.attrs;
    if (!name || !classname) throw new Error(`testcase 缺少 ${!classname ? 'classname' : 'name'}`);
    if (nested(c)) throw new Error(`testcase ${classname}#${name} 里嵌套了 testcase`);
    const kids = new Set(c.children.map((k) => k.name));
    const state = kids.has('failure') || kids.has('rerunFailure') ? 'failure'
      : kids.has('error') || kids.has('rerunError') ? 'error'
      : kids.has('flakyFailure') || kids.has('flakyError') ? 'flaky'
      : kids.has('skipped') ? 'skipped' : 'pass';
    const skip = c.children.find((k) => k.name === 'skipped');
    const why = skip ? (skip.attrs.message || skip.text.trim().split('\n')[0] || '').replace(/^org\.opentest4j\.TestAbortedException: /, '') : '';
    cases.push({ classname, name, state, why });
  }
  const actual = { tests: cases.length, failures: cases.filter((x) => x.state === 'failure').length, errors: cases.filter((x) => x.state === 'error').length, skipped: cases.filter((x) => x.state === 'skipped').length };
  const diff = COUNT_ATTRS.filter((k) => declared[k] !== actual[k]);
  if (diff.length) throw new Error(`testsuite 声明与用例不符：${diff.map((k) => `${k} 声明 ${declared[k]}、实际 ${actual[k]}`).join('，')}`);
  return { name: suite.attrs.name ?? '', cases };
}

export function readSurefireReports(dir) {
  if (!existsSync(dir)) return { files: 0, cases: [], problems: [] };
  const files = readdirSync(dir).filter((n) => /^TEST-.*\.xml$/.test(n)).sort();
  const cases = [];
  const problems = [];
  for (const f of files) {
    try {
      cases.push(...parseSurefireXml(readFileSync(path.join(dir, f), 'utf8')).cases.map((c) => ({ ...c, file: f })));
    } catch (e) {
      problems.push(`${f}：${e.message}`);
    }
  }
  return { files: files.length, cases, problems };
}

// ------------------------------------------------------------------ node --test

export const NODE_SUMMARY = ['tests', 'suites', 'pass', 'fail', 'cancelled', 'skipped', 'todo'];

// node --test 的末尾汇总：每个字段必须恰好出现一次，缺失或重复都记为问题。
export function parseNodeTest(text) {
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

// ------------------------------------------------------------------ 判定

// 测试步骤的判定。kind 为 cargo、maven、node；每步都必须有实际通过的用例。
export function judgeTestStep(r, kind, { timeoutMs, surefireDir, mustPass = [] } = {}) {
  const problems = [];
  const why = failureOf(r, timeoutMs);
  if (why) problems.push(why);
  let counts = {}, details = [], passed = 0;
  if (kind === 'cargo') {
    const p = parseCargo(r.stdout, r.text);
    ({ counts, details } = p);
    problems.push(...p.problems);
    passed = counts.passed;
  } else if (kind === 'maven') {
    const con = parseSurefireConsole(r.text);
    const xml = readSurefireReports(surefireDir);
    const by = (st) => xml.cases.filter((x) => x.state === st);
    const x = { files: xml.files, cases: xml.cases.length, passed: by('pass').length, failures: by('failure').length, errors: by('error').length, skipped: by('skipped').length, flaky: by('flaky').length };
    counts = { ...(con.totals ?? {}), xml: x };
    passed = x.passed;
    details = [...con.details, ...xml.problems.map((p) => `XML ${p}`), ...[...by('failure'), ...by('error'), ...by('flaky')].map((c) => `${c.state.toUpperCase()} ${c.classname}#${c.name}`), ...by('skipped').map((c) => `SKIPPED ${c.classname}#${c.name}${c.why ? `（${c.why}）` : ''}`)];
    problems.push(...con.problems);
    if (!xml.files) problems.push('本次运行没有生成 surefire XML');
    if (xml.problems.length) problems.push(`有 ${xml.problems.length} 份 surefire XML 无法通过校验`);
    if (x.failures || x.errors || x.flaky || con.totals?.failures || con.totals?.errors || con.totals?.flakes) problems.push('有失败、出错或不稳定的测试');
    if (con.totals && xml.files) {
      const pairs = [['run', 'cases'], ['failures', 'failures'], ['errors', 'errors'], ['skipped', 'skipped'], ['flakes', 'flaky']];
      const off = pairs.filter(([a, b]) => con.totals[a] !== x[b]);
      if (off.length) problems.push(`XML 与控制台汇总不一致：${off.map(([a, b]) => `${a} 控制台 ${con.totals[a]}、XML ${x[b]}`).join('，')}`);
    }
    // 类名与方法名分别比较；每个必跑用例恰好出现一次并且通过。
    for (const [classname, name] of mustPass) {
      const hits = xml.cases.filter((c) => c.classname === classname && c.name === name);
      const id = `${classname}#${name}`;
      if (!hits.length) problems.push(`必跑用例 ${id} 不存在`);
      else if (hits.length > 1) problems.push(`必跑用例 ${id} 出现 ${hits.length} 次`);
      else if (hits[0].state !== 'pass') problems.push(`必跑用例 ${id} 状态为 ${hits[0].state}${hits[0].why ? `（${hits[0].why}）` : ''}`);
    }
  } else if (kind === 'node') {
    const p = parseNodeTest(r.text);
    ({ counts, details } = p);
    passed = counts.pass ?? 0;
    // tests === pass > 0；fail、cancelled、skipped、todo 必须为 0；suites 只是分组数，不作要求。
    problems.push(...p.summaryProblems);
    if (!p.summaryProblems.length) {
      if (!(counts.tests === counts.pass && counts.pass > 0)) problems.push(`tests ${counts.tests} 与 pass ${counts.pass} 不一致或为 0`);
      for (const k of ['fail', 'cancelled', 'skipped', 'todo']) if (counts[k] !== 0) problems.push(`${k} ${counts[k]}（应为 0）`);
    }
  } else throw new Error(`未知步骤类型 ${kind}`);
  if (!passed) problems.push('没有任何实际通过的用例，不能算通过');
  const list = uniq(problems);
  return {
    status: list.length ? 'fail' : 'pass',
    note: list.length ? list.join('；') : details.length ? `通过 ${passed} 个；跳过或忽略的用例见明细` : `通过 ${passed} 个`,
    counts,
    details,
  };
}

// ------------------------------------------------------------------ 工程清单

// 仓库里每个独立的 Cargo 工程（不属于根 workspace）和每个 pom.xml 都必须登记或注明排除理由。
// 路径用 NUL 分隔读取，不受 core.quotePath 和特殊字符影响；根 workspace 成员按 workspace_members 核对。
export async function inventory(run, { repo, registered, excluded = {}, timeoutMs }) {
  const ls = await run('inventory', ['git', 'ls-files', '-z', '--cached', '--others', '--exclude-standard']);
  const meta = await run('inventory-cargo-metadata', ['cargo', 'metadata', '--no-deps', '--format-version', '1', '--offline', '--locked', '--manifest-path', 'Cargo.toml']);
  return judgeInventory({ ls, meta, repo, registered, excluded, timeoutMs });
}

export function judgeInventory({ ls, meta, repo, registered, excluded = {}, timeoutMs }) {
  const problems = [];
  const lsWhy = failureOf(ls, timeoutMs);
  const metaWhy = failureOf(meta, timeoutMs);
  if (lsWhy) problems.push(`git ls-files ${lsWhy}`);
  if (metaWhy) problems.push(`cargo metadata ${metaWhy}`);
  let listed = [];
  if (!lsWhy) {
    // 路径按字节读取：不是合法 UTF-8 的文件名无法与登记表比较，明确判失败，不静默丢弃。
    try {
      listed = new TextDecoder('utf-8', { fatal: true }).decode(ls.stdoutBytes ?? Buffer.from(ls.stdout)).split('\0').filter(Boolean);
    } catch {
      listed = ls.stdout.split('\0').filter(Boolean);
      const bad = listed.filter((f) => f.includes('\uFFFD'));
      problems.push(`git 文件列表里有 ${bad.length || '若干'} 个路径不是合法 UTF-8：${bad.slice(0, 5).map((f) => JSON.stringify(f)).join('，')}`);
    }
  }
  const files = uniq(listed.filter((f) => ['Cargo.toml', 'pom.xml'].includes(path.posix.basename(f)) && existsSync(path.join(repo, f)))).sort();
  const members = new Set();
  let membersKnown = false;
  if (!metaWhy) {
    try {
      const doc = JSON.parse(meta.stdout);
      const root = safeRealpath(repo);
      if (safeRealpath(doc.workspace_root) !== root) problems.push(`cargo metadata 的 workspace_root 不是仓库根`);
      const byId = new Map(doc.packages.map((p) => [p.id, p]));
      for (const id of doc.workspace_members) {
        const p = byId.get(id);
        if (!p) { problems.push(`workspace 成员 ${id} 在 packages 里找不到`); continue; }
        const rel = path.relative(root, safeRealpath(p.manifest_path)).split(path.sep).join('/');
        if (rel.startsWith('../') || path.isAbsolute(rel)) problems.push(`workspace 成员 ${p.name} 的清单在仓库之外`);
        else if (!files.includes(rel)) problems.push(`workspace 成员 ${p.name} 的清单 ${rel} 不在 git 文件列表里`);
        members.add(rel);
      }
      membersKnown = true;
    } catch (e) {
      problems.push(`无法解析 cargo metadata 的输出：${e.message}`);
    }
  }
  const reg = new Set(registered);
  const independent = files.filter((f) => f.endsWith('pom.xml') || f === 'Cargo.toml' || !members.has(f));
  if (!files.length) problems.push('没有找到任何 Cargo.toml 或 pom.xml');
  // 拿不到成员列表时无法区分 Cargo 工程，只核对 pom.xml，避免把每个成员都报成未登记。
  for (const f of independent) if (!reg.has(f) && !(f in excluded) && (membersKnown || f.endsWith('pom.xml'))) problems.push(`未登记的工程 ${JSON.stringify(f)}`);
  for (const f of [...reg, ...Object.keys(excluded)]) if (!files.includes(f)) problems.push(`清单里的 ${f} 在仓库里不存在`);
  const details = [
    ...independent.map((f) => `${reg.has(f) ? '登记' : f in excluded ? `排除（${excluded[f]}）` : '未登记'} ${JSON.stringify(f)}`),
    ...files.filter((f) => !independent.includes(f)).map((f) => `根 workspace 成员 ${f}`),
  ];
  const list = uniq(problems);
  return {
    status: list.length ? 'fail' : 'pass',
    note: list.length ? list.join('；') : `独立工程 ${independent.length} 个全部登记，根 workspace 成员 ${files.length - independent.length} 个`,
    details,
    timedOut: Boolean(ls?.timedOut || meta?.timedOut),
  };
}
