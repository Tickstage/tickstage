import { spawnSync } from 'node:child_process';
import { closeSync, mkdirSync, openSync, readdirSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import { isDeepStrictEqual as equal } from 'node:util';
import { sha256 } from '../../agent/src/util.ts';
import { checkMechanics, checkModelEngine, checkPlayback } from './A8-evidence.mjs';
import { CheckFailure, digest, directory, json, png, read, relative, repo, requireThat as check } from './A8-io.mjs';

const ids = ['A2', 'A3', 'A4', 'A6', 'A12'];
const resultName = 'result.json';

function compileEvidence(report, target, input) {
  const key = { 'studio-combat': 'studioCombat', mythicmobs: 'mythicMobs', modelengine: 'modelEngine' }[target];
  const configured = input.targets?.[key]?.accept ?? [];
  check(report?.format === 'tickstage.compile-report' && report.target === target
    && report.projectId === input.content.project && report.status === 'ok' && report.implemented === true
    && Array.isArray(report.accepted) && report.accepted.length === configured.length
    && report.accepted.every(a => configured.some(v => equal(a, v)))
    && equal(report.inputs, input.hashes), `${target} 编译报告未绑定完整工程输入`);
}

function verifyEvidence(id, work, evidence, input) {
  const { content: c, project, hashes } = input;
  const local = file => {
    check(typeof file === 'string' && path.resolve(repo, file).startsWith(work + '/'), '证据必须位于本项工作目录');
    return path.relative(work, path.resolve(repo, file));
  };
  const doc = key => json(work, local(evidence[key]));
  const image = file => png(read(work, local(file)));
  if (id === 'A2') {
    check(evidence.project === relative(project) && evidence.inputs?.encounter === c.encounter,
      'A2 输入工程或遭遇不符');
    const describe = read(work, 'logs/describe.log').toString('utf8').split('\n').slice(2).join('\n');
    check(equal(JSON.parse(describe).inputHashes, hashes), 'A2 describe 输入不一致');
    const encounter = doc('encounter'), replay = doc('replay');
    check(encounter.id === c.encounter && encounter.actors.some(a => a.id === c.actor)
      && replay.id === c.encounter && replay.seed === 7 && replay.summary.digest === evidence.outcome.digest
      && replay.events.some(e => e.actor === c.actor && e.type === 'release' && c.required.includes(e.ability))
      && evidence.image?.grayStdDev > 2 && evidence.negative?.missing, 'A2 物化、模拟、渲染或反例证据不完整');
    image(evidence.frame);
  } else if (id === 'A3' || id === 'A4') {
    compileEvidence(json(work, 'input-check.json').targets['studio-combat'], 'studio-combat', input);
    const live = doc('project');
    check(live.defaultBinding === false && live.encounter === 'accept_live'
      && ['project', 'mob', 'skill', 'model', 'modelHash', 'fxModel', 'fxHash', 'stage', 'ref', 'play', 'drop']
        .every(k => equal(live[k], c[k])), '受控副本的 Boss、动画技能或掉落与作者工程不符');
    for (const sid of id === 'A3' ? ['live', 'reloadtest'] : ['bench', 'auto', 'player']) {
      const file = key => {
        const name = local(evidence[sid + '/' + key]);
        check(name === sid + '/' + key + '.json', '复演证据不属于指定场次');
        return read(work, name);
      };
      const comparison = JSON.parse(file('comparison')), bytes = file('paper.inputs');
      const inputs = JSON.parse(bytes);
      check(sha256(bytes) === comparison.inputSha256 && Array.isArray(inputs)
        && (['auto', 'bench'].includes(sid) ? !inputs.length
          : inputs.some(i => i.actor === 'tester' && i.kind === 'external_damage' && i.target === 'boss' && i.amount > 0)),
        '回放输入哈希或自动局与真人局的输入类型不符');
      checkPlayback(file('paper.replay'), file('offline.replay'), comparison, sid, c.skill);
    }
    if (id === 'A3') {
      check(doc('alignment').visible && doc('reload').length === 2, '缺少 A3 视觉或重载证据');
      image(evidence.offline);
      image(evidence['live/skill']);
    }
  } else {
    // A6 的导入回归仍使用 MM 范例。用于实机的导出报告和施法者才必须绑定作者工程。
    const mm = doc(id === 'A6' ? 'compile' : 'mythicmobs');
    compileEvidence(mm, 'mythicmobs', input);
    const boss = mm.output.mobs[c.mob];
    check(mm.plan.exportMobs.includes(c.mob) && boss?.role === 'boss' && boss.name === evidence.boss
      && Array.isArray(evidence.casts) && new Set(evidence.casts).size >= 2
      && evidence.casts.every(s => Object.values(boss.casts).includes(s)), 'MM 现场施法与作者 Boss 不符');
    if (id === 'A6') {
      checkMechanics(evidence, read(work, local(evidence.serverLog)).toString('utf8'));
      check(Array.isArray(evidence.screenshots) && new Set(evidence.screenshots.map(image)).size >= 2, '实机截图不足或像素重复');
    } else {
      const me = doc('modelengine');
      compileEvidence(me, 'modelengine', input);
      checkModelEngine(evidence, me, mm, input, image, read(work, local(evidence['live-paper'])).toString('utf8'));
    }
  }
}

export function checkResult(id, code, work, input) {
  const res = json(work, resultName);
  check(res.status === 'pass' && code === 0 && !res.timedOut && (!res.id || res.id === id),
    `${id} 退出码 ${code}，状态 ${['pass', 'fail', 'unimplemented'].includes(res.status) ? res.status : '未知'}`);
  check(typeof res.reason === 'string' && res.reason.trim() && Array.isArray(res.steps) && res.steps.length
    && res.steps.every(s => s.status === 'pass' && !s.timedOut)
    && res.evidence && Object.keys(res.evidence).length, `${id} 缺步骤、证据或有未通过步骤`);
  verifyEvidence(id, work, res.evidence, input);
}

// 子检查沿用外层进程组和超时清理。只运行本 checkout 的正式检查入口，不调用汇总器。
function execute(id, work, project) {
  const scripts = readdirSync(import.meta.dirname).filter(f => f.split('.')[0] === id);
  check(scripts.length === 1, `${id} 检查入口缺失或不唯一`);
  const env = { ...process.env, ACCEPT_PROJECT: project, ACCEPT_ID: id, ACCEPT_WORK: work,
    ACCEPT_RESULT: path.join(work, resultName) };
  // 创作构建的 env.sh 会设置 COMBAT_SKIP_BUILD 等变量，不能让子验收沿用旧构建。
  for (const k of Object.keys(env)) {
    if (k.startsWith('ACCEPT_A8_') || k.startsWith('STUDIO_') && k !== 'STUDIO_LOCAL_M2'
      || ['COMBAT_SKIP_BUILD', 'TICKSTAGE_PROJECT_BIN', 'TICKSTAGE_COMPILE_BIN', 'TICKSTAGE_BIN', 'TICKSTAGE_SDK'].includes(k)) delete env[k];
  }
  const fd = openSync(path.join(work, 'check.log'), 'wx', 0o600);
  try {
    const r = spawnSync(path.join(import.meta.dirname, scripts[0]), [], { cwd: repo, env, stdio: ['ignore', fd, fd] });
    check(!r.error && !r.signal, `${id} 启动失败或被信号终止`);
    return r.status;
  } finally {
    closeSync(fd);
  }
}

export function children(root, input, report, launch = execute) {
  for (const id of ids) {
    const start = Date.now(), work = path.join(root, id);
    const row = { name: id, status: 'fail', log: relative(path.join(work, 'check.log')) };
    report.steps.push(row);
    try {
      mkdirSync(work, { mode: 0o700 });
      input.unchanged();
      if (launch === execute) console.log(`[A8] ${id}`);
      try {
        row.code = launch(id, work, input.project);
      } finally {
        input.unchanged();
      }
      report.evidence[id] = { result: relative(path.join(work, resultName)), code: row.code,
        sha256: digest(work, resultName), sources: input.origin.sources };
      checkResult(id, row.code, work, input);
      row.status = 'pass';
      row.note = report.evidence[id].result;
    } finally {
      row.seconds = (Date.now() - start) / 1000;
    }
  }
}

async function main() {
  const { ACCEPT_REPO, ACCEPT_WORK, ACCEPT_RESULT, ACCEPT_A8_WORKSPACE, ACCEPT_A8_REVIEWED_TRACE_SHA256 } = process.env;
  const work = directory(ACCEPT_WORK);
  check(ACCEPT_REPO === repo && work.startsWith(repo + '/out/') && ACCEPT_RESULT === path.join(work, resultName),
    '请通过本 checkout 的 acceptance/run.sh A8 运行');
  const step = { name: '来源、创作重放与平衡复测', status: 'fail' };
  const report = { status: 'fail', steps: [step], evidence: {} };
  try {
    check(ACCEPT_A8_WORKSPACE, '必须提供 ACCEPT_A8_WORKSPACE 指向独立创作工作区');
    const { prepare } = await import('./A8-author.mjs');
    const input = prepare(work, ACCEPT_A8_WORKSPACE, ACCEPT_A8_REVIEWED_TRACE_SHA256);
    const { project, origin, content, still, balance, hashes } = input;
    report.evidence = { project: relative(project), origin, still, balance, hashes,
      boss: content.mob, skills: content.required, effect: content.ref };
    step.status = 'pass';
    step.note = `${origin.revisions} 次修订，${balance.seeds.length} 对同种子重算`;
    children(work, input, report);
    report.status = 'pass';
    report.reason = '主控已确认来源，创作重放与五项独立检查通过';
  } catch (e) {
    // 解析失败不打印原始 JSON，系统错误不回显外部路径。
    const why = e instanceof CheckFailure ? e.message : e.code ? `文件或依赖错误 ${e.code}`
      : e instanceof SyntaxError || e instanceof TypeError ? '证据格式错误或字段缺失' : '无法读取工程或调用本机工具，请检查构建与输入';
    const failed = report.steps.at(-1);
    failed.note = why;
    report.reason = failed.name + ' 未通过，' + why;
    process.exitCode = 1;
  }
  console.log(report.reason);
  writeFileSync(ACCEPT_RESULT, JSON.stringify(report, null, 2) + '\n', { flag: 'wx', mode: 0o600 });
}

if (process.argv[1] === import.meta.filename) await main();
