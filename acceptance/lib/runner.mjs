// 验收运行器：逐项执行 acceptance/checks/<id>.*，收集每项写出的 result.json，汇总成报告。
//
// 检查脚本协议（每项一个独立可执行文件）：
//   环境变量 ACCEPT_ID、ACCEPT_REPO（仓库根）、ACCEPT_OUT（out/acceptance）、
//            ACCEPT_WORK（out/acceptance/<id>，运行前清空）、ACCEPT_RESULT（<work>/result.json）
//   写出 ACCEPT_RESULT：{ status: "pass"|"fail"|"unimplemented", reason, steps?, evidence? }
//   退出码：0 通过，3 未实现，其他为失败。退出码与 status 不一致时按失败处理。
import { spawn, spawnSync } from 'node:child_process';
import { existsSync, mkdirSync, readFileSync, readdirSync, rmSync, writeFileSync, createWriteStream } from 'node:fs';
import path from 'node:path';

const ACCEPT = path.resolve(import.meta.dirname, '..');
const REPO = path.dirname(ACCEPT);
const OUT = path.join(REPO, 'out', 'acceptance');
const registry = JSON.parse(readFileSync(path.join(ACCEPT, 'checks.json'), 'utf8')).checks;
const byId = new Map(registry.map((c) => [c.id, c]));

const args = process.argv.slice(2);
if (args.includes('-h') || args.includes('--help')) {
  console.log('用法：acceptance/run.sh [--list] [A1 A2 ...]（不带编号时跑全部）');
  process.exit(0);
}
if (args.includes('--list')) {
  for (const c of registry) console.log(`${c.id.padEnd(4)} ${c.owner.padEnd(4)} ${c.title}${c.coOwners.length ? `（协同 ${c.coOwners.join('、')}）` : ''}`);
  process.exit(0);
}
const unknown = args.filter((a) => !byId.has(a.toUpperCase()));
if (unknown.length) {
  console.error(`未知验收项：${unknown.join(' ')}。可用：${registry.map((c) => c.id).join(' ')}`);
  process.exit(2);
}
const selected = args.length ? [...new Set(args.map((a) => a.toUpperCase()))] : registry.map((c) => c.id);
selected.sort((a, b) => Number(a.slice(1)) - Number(b.slice(1)));

function git(...a) {
  const r = spawnSync('git', ['-C', REPO, ...a], { encoding: 'utf8' });
  return r.status === 0 ? r.stdout.trim() : null;
}

function findScript(id) {
  const dir = path.join(ACCEPT, 'checks');
  const hit = readdirSync(dir).find((f) => f.split('.')[0] === id);
  return hit ? path.join(dir, hit) : null;
}

function runCheck(id) {
  const meta = byId.get(id);
  const work = path.join(OUT, id);
  rmSync(work, { recursive: true, force: true });
  mkdirSync(work, { recursive: true });
  const resultPath = path.join(work, 'result.json');
  const logPath = path.join(work, 'check.log');
  const script = findScript(id);
  const started = Date.now();
  const base = { id, title: meta.title, owner: meta.owner, coOwners: meta.coOwners, spec: `acceptance/specs/${id}.md`, log: path.relative(REPO, logPath) };
  if (!script) return Promise.resolve({ ...base, status: 'fail', reason: `缺少检查脚本 acceptance/checks/${id}.*`, seconds: 0 });
  return new Promise((resolve) => {
    const log = createWriteStream(logPath);
    const child = spawn(script, [], {
      cwd: REPO,
      stdio: ['ignore', 'pipe', 'pipe'],
      env: { ...process.env, ACCEPT_ID: id, ACCEPT_REPO: REPO, ACCEPT_OUT: OUT, ACCEPT_WORK: work, ACCEPT_RESULT: resultPath },
    });
    for (const s of [child.stdout, child.stderr]) {
      s.on('data', (d) => {
        log.write(d);
        if (process.env.ACCEPT_VERBOSE) process.stderr.write(d);
      });
    }
    const finish = (code, err) => {
      log.end();
      const seconds = Math.round((Date.now() - started) / 100) / 10;
      let res = null;
      try {
        res = JSON.parse(readFileSync(resultPath, 'utf8'));
      } catch {}
      if (!res) return resolve({ ...base, status: 'fail', reason: err ? `无法启动检查脚本：${err.message}` : `检查脚本没有写出 result.json（退出码 ${code}）`, seconds });
      const want = res.status === 'pass' ? 0 : res.status === 'unimplemented' ? 3 : null;
      if (!['pass', 'fail', 'unimplemented'].includes(res.status)) res = { ...res, status: 'fail', reason: `未知状态 ${res.status}` };
      else if (want !== null && code !== want) res = { ...res, status: 'fail', reason: `退出码 ${code} 与结果 ${res.status} 不一致；原因：${res.reason ?? ''}` };
      else if (want === null && code === 0) res = { ...res, status: 'fail', reason: `结果为 fail 但退出码为 0；原因：${res.reason ?? ''}` };
      resolve({ ...base, ...res, id, owner: meta.owner, seconds });
    };
    child.on('error', (e) => finish(-1, e));
    child.on('close', (code) => finish(code));
  });
}

const STATUS_ZH = { pass: '通过', fail: '失败', unimplemented: '未实现' };

function renderMarkdown(report) {
  const L = [];
  L.push('# Tickstage 验收报告', '');
  L.push(`- 提交：\`${report.head ?? '未知'}\`${report.dirty ? '（工作区有未提交改动）' : ''}`);
  L.push(`- 分支：\`${report.branch ?? '未知'}\``);
  L.push(`- 开始：${report.startedAt}，结束：${report.finishedAt}`);
  L.push(`- 结果：${report.ok ? '全部通过' : '未全部通过'}（通过 ${report.summary.pass}，失败 ${report.summary.fail}，未实现 ${report.summary.unimplemented}）`, '');
  L.push('| 编号 | 内容 | 归属 | 结果 | 用时 | 原因 |', '|---|---|---|---|---|---|');
  for (const r of report.results) L.push(`| ${r.id} | ${r.title} | ${r.owner} | ${STATUS_ZH[r.status]} | ${r.seconds}s | ${String(r.reason ?? '').replace(/\|/g, '\\|').replace(/\n/g, ' ')} |`);
  for (const r of report.results) {
    if (!r.steps?.length) continue;
    L.push('', `## ${r.id} 分步结果`, '', '| 步骤 | 结果 | 用时 | 统计 | 说明 |', '|---|---|---|---|---|');
    for (const s of r.steps) {
      const fmt = (o) => Object.entries(o).map(([k, v]) => (v && typeof v === 'object' ? `${k}（${fmt(v)}）` : `${k} ${v}`)).join('，');
      const c = s.counts ? fmt(s.counts) : '';
      L.push(`| ${s.name} | ${STATUS_ZH[s.status] ?? s.status} | ${s.seconds ?? ''}s | ${c} | ${String(s.note ?? '').replace(/\|/g, '\\|').replace(/\n/g, ' ')} |`);
    }
    for (const s of r.steps) {
      if (!s.details?.length) continue;
      L.push('', `### ${s.name}`, '', `命令：\`${s.command}\`，日志：\`${s.log}\``, '', '```', ...s.details.slice(0, 40), '```');
    }
    if (r.evidence) L.push('', '证据：', '', '```json', JSON.stringify(r.evidence, null, 2), '```');
  }
  L.push('', '各项日志在 `out/acceptance/<编号>/`，规格在 `acceptance/specs/<编号>.md`。', '');
  return L.join('\n');
}

mkdirSync(OUT, { recursive: true });
const startedAt = new Date().toISOString();
const results = [];
for (const id of selected) {
  process.stderr.write(`[acceptance] ${id} ${byId.get(id).title} …\n`);
  const r = await runCheck(id);
  process.stderr.write(`[acceptance] ${id} ${STATUS_ZH[r.status]}（${r.seconds}s）${r.reason ? '：' + r.reason : ''}\n`);
  results.push(r);
}
const summary = { pass: 0, fail: 0, unimplemented: 0 };
for (const r of results) summary[r.status]++;
const report = {
  version: 1,
  head: git('rev-parse', 'HEAD'),
  branch: git('rev-parse', '--abbrev-ref', 'HEAD'),
  dirty: (git('status', '--porcelain') ?? '') !== '',
  startedAt,
  finishedAt: new Date().toISOString(),
  selection: selected,
  ok: summary.fail === 0 && summary.unimplemented === 0,
  summary,
  results,
};
writeFileSync(path.join(OUT, 'report.json'), JSON.stringify(report, null, 2) + '\n');
writeFileSync(path.join(OUT, 'report.md'), renderMarkdown(report));
process.stderr.write(`[acceptance] 报告：${path.relative(REPO, path.join(OUT, 'report.md'))}、report.json；通过 ${summary.pass}，失败 ${summary.fail}，未实现 ${summary.unimplemented}\n`);
process.exit(report.ok ? 0 : 1);
