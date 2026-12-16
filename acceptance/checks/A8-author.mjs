import { mkdirSync, mkdtempSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import { isDeepStrictEqual as equal } from 'node:util';
import { native } from '../../agent/src/backend.ts';
import { callTool, toolEnv } from '../../agent/src/tools.ts';
import { keyOf, sha256, stableStringify } from '../../agent/src/util.ts';
import { proveBasicAttack } from './A8-basic.mjs';
import { checkContent, sampleIndex, verifyCombat } from './A8-content.mjs';
import { CheckFailure, digest, directory, inside, json, png, read, repo, requireThat as check } from './A8-io.mjs';

const TRACE = 'tickstage.calls.jsonl';
const REVISIONS = '.studio-agent/encounter/revisions.jsonl';
const allowed = new Set([
  'capabilities', 'schema', 'project_schema', 'project_create', 'project_apply', 'project_validate',
  'read_file', 'validate', 'render', 'project_compile', 'project_balance', 'encounter_schema',
  'encounter_capabilities', 'encounter_read', 'encounter_validate', 'encounter_simulate', 'encounter_sweep',
  'encounter_replay', 'encounter_query', 'encounter_diff', 'encounter_direct',
]);
const lines = bytes => bytes.toString('utf8').trimEnd().split('\n').map(line => JSON.parse(line));
const hash = /^[a-f0-9]{64}$/;
const traceFields = new Set(['at', 'via', 'name', 'args', 'exitCode', 'status', 'runId', 'revision', 'id', 'delivery', 'sources']);
const discovery = new Set(['capabilities', 'schema', 'project_schema', 'encounter_schema', 'encounter_capabilities']);

function sourceName(file) {
  check(typeof file === 'string' && /\.(json|bbmodel)$/.test(file) && file.split('/').every(part =>
    /^[a-zA-Z0-9_][a-zA-Z0-9._-]*$/.test(part) && !/^(out|node_modules|dist)$/i.test(part)),
  '仅接受规范的工程内 JSON 与 bbmodel 源文件');
}

export function tracePlan(bytes, workspace) {
  const calls = lines(bytes);
  const created = calls.filter(c => c.name === 'project_create' && c.exitCode === 0);
  check(created.length === 1 && created[0].status === 'created', '需要唯一成功的 project_create');
  const project = path.relative(workspace, path.resolve(workspace, created[0].args.dir));
  check(/^[a-z0-9][a-z0-9_-]*$/.test(project), '工程必须是工作区的直接子目录');
  let previous = 0, sources, revision = 0;
  for (const [i, c] of calls.entries()) {
    const a = c.args, time = Date.parse(c.at);
    check(Object.keys(c).every(k => traceFields.has(k)) && allowed.has(c.name) && ['mcp', 'cli'].includes(c.via) && [0, 1, 2, 3].includes(c.exitCode)
      && time >= previous && new Date(time).toISOString() === c.at && a && typeof a === 'object' && !Array.isArray(a),
      `trace 第 ${i + 1} 行格式或工具不合规`);
    previous = time;
    const dir = c.name === 'project_create' ? a.dir : a.project;
    const optional = discovery.has(c.name) || (c.name === 'project_compile' && a.mode === 'capabilities');
    check((optional && dir === undefined) || dir === project || dir === path.join(workspace, project), '调用未绑定唯一工程');
    check(!a.outDir && !a.example && !a.script && !a.trustScripts, '禁止外部发布目录、示例和脚本');
    if (a.path) sourceName(a.path);
    if (a.delivery) check(/^out\/deliveries\/build-[a-zA-Z0-9]+$/.test(a.delivery), '交付路径越界');
    for (const edit of a.edits ?? []) {
      sourceName(edit.path);
      check(edit.path.endsWith('.json'), '模型必须通过 models 创作和修订');
    }
    if (c.exitCode !== 0) continue;
    check(optional || c === created[0] || revision > 0, '工程创建前已有工程操作');
    if (['project_create', 'project_apply'].includes(c.name)) {
      if (c.name === 'project_apply' && (a.dryRun ? c.status === 'checked' : c.status === 'unchanged')) continue;
      revision++;
      check(!a.dryRun && c.revision === revision && hash.test(c.sources)
        && (revision === 1 ? c === created[0] : c.name === 'project_apply' && c.status === 'written'),
        '创作修订必须从空目录创建开始且连续，不能用 dryRun 或未写入的结果代替');
      sources = c.sources;
      c.write = true;
    }
    if (['project_balance', 'project_validate'].includes(c.name)) {
      check(sources && sources === c.sources && c.status === (c.name === 'project_balance' ? 'analyzed' : 'valid'),
        '分析或校验没有对应当前源版本');
    }
    c.version = revision;
  }
  const after = calls.findLast(c => c.name === 'project_balance' && c.version === revision && c.args.against);
  const before = calls.findLast(c => c.name === 'project_balance' && c.version < revision
    && !c.args.against && c.id === after?.args.against);
  check(before && after && hash.test(before.id) && hash.test(after.id) && before.sources !== after.sources
    && calls.some(c => c.write && c.version > before.version && c.args.note?.trim()),
    '需要 project_balance 基线、有依据的 project_apply 和最终版 against 复测');
  check(calls.some(c => c.name === 'project_validate' && c.version === revision), '缺少最终版 project_validate');
  return { project, calls, before, after, sources, revision };
}

// 用基线重算生成的回放和相同的 CLI 参数重建镜头。只读取该次工具解析出的
// 缓存位置，不能从同一 run 下的其它镜头中挑一张 tick 相同的图。
function checkStill(source, project, take) {
  const dir = path.dirname(take.image);
  const expected = json(project, dir + '/result.json');
  const result = json(source, dir + '/result.json');
  const { visibility: v, artifacts } = result;
  check(result.ok === true && result.mode === 'still' && result.take === take.take && result.tick === take.tick
    && result.key === expected.key && equal(result.camera, expected.camera)
    && result.width === take.width && result.height === take.height && v?.blank === false
    && v.visible > 0 && v.visible <= v.subjects && v.lumaStd >= 0.025, '基线出图的镜头、缓存键或可见性无效');
  const bytes = read(source, take.image), image = artifacts.still;
  check(image.file === 'still.png' && image.bytes === bytes.length && image.sha256 === sha256(bytes)
    && png(bytes, take) === png(read(project, take.image), take), '基线帧与同镜头重绘不符');
  return { tick: take.tick, key: result.key, take: take.take, sha256: image.sha256 };
}

function verifyStill(root, plan, runs, project, env) {
  const views = plan.calls.filter(c => c.version === plan.before.version && c.name === 'encounter_direct'
    && !c.args.dryRun && c.status === 'directed' && c.args.mode === 'still' && runs.some(r => r.runId === c.args.run));
  for (const { args } of views) {
    const result = callTool('encounter_direct', { ...args, project: plan.project }, env);
    check(result.exitCode === 0 && result.data.status === 'directed', '无法独立重绘基线帧');
    for (const take of result.data.takes) {
      if (!take.visibility?.visible || take.visibility.blank) continue;
      return { run: args.run, ...checkStill(root, project, take) };
    }
  }
  throw new CheckFailure('需要改稿前对基线种子实际执行 encounter_direct still，保留结果和非空白 PNG');
}

function balance(root, plan, data, call) {
  const stored = json(root, 'out/balance/' + call.id + '.json');
  check(data.id === call.id && stored.id === call.id && keyOf(stored.report) === call.id
    && stored.report.sources === call.sources && stored.report.settings.variant === 'base'
    && stored.report.settings.policy === 'builtin' && stored.report.settings.target === 'studio-combat',
    '分析报告、源版本或本次独立重算不匹配，请使用同一构建和 Java');
  if (call === plan.after) {
    const diff = json(root, 'out/encounter/balance/' + plan.before.id + '-' + call.id + '.json');
    check(diff.id === call.id && equal(diff.comparison, data.comparison)
      && data.comparison.paired.some(p => p.digestChanged), '缺少真实变化或配对报告不一致');
  }
  return stored.report;
}

function replay(plan, source, temp, work) {
  const env = toolEnv(temp, [temp]);
  const models = new Map(), project = path.join(temp, plan.project);
  let baseline, final, still;
  for (const c of plan.calls) {
    if (!c.write && c !== plan.before && c !== plan.after) continue;
    // 只重放有白名单的声明式调用。覆盖根路径，不执行 trace 中的命令、脚本或编译产物。
    const args = { ...c.args, [c.name === 'project_create' ? 'dir' : 'project']: plan.project };
    if (c.name === 'project_balance') {
      check(json(project, 'tickstage.project.json').preview?.policies?.builtin?.kind === 'builtin'
        && (args.policy ?? 'builtin') === 'builtin', '配对分析必须使用 builtin 内置策略');
    }
    const { exitCode, data } = callTool(c.name, args, env);
    check(exitCode === 0 && data.ok && data.status === c.status && data.sources === c.sources
      && data.revision === c.revision, `无法按记录重放第 ${c.version} 版 ${c.name}，核对工具依赖、参数和 sources`);
    if (c.write) {
      for (const model of args.models ?? []) models.set('models/' + model.id + '.bbmodel', model);
    } else if (c === plan.before) {
      baseline = balance(source, plan, data, c);
      still = verifyStill(source, plan, baseline.rows, project, env);
    } else final = balance(source, plan, data, c);
  }
  const revisions = root => lines(read(root, REVISIONS)).map(({ at, ...entry }) => entry);
  check(equal(revisions(source), revisions(project)), '修订日志与重放不一致');
  const desc = native('project', ['describe', project]);
  check(desc.ok && sha256(stableStringify(desc.inputHashes)) === plan.sources, '最终工程输入清单与 trace 不符');
  const guide = callTool('project_schema', { topic: 'guide' }, env).data.apply;
  const content = checkContent(desc, models, sampleIndex(guide));
  const { encounter, actor, phase, team } = content;
  check(equal(baseline.settings, final.settings) && baseline.materialized !== final.materialized
    && final.settings.encounter === encounter && final.settings.seeds.length >= 2
    && final.rows.some(r => r.winner === team && r.reason === 'victory')
    && final.summary.phases[actor + '/' + phase]?.reached > 0, '需要同种子实质改稿、玩家胜局和转阶段');
  const runs = final.rows.map(({ runId }) => {
    const { events, durationTicks, summary } = json(project, 'out/encounter/runs/' + runId + '/replay.json');
    return { runId, events, durationTicks, summary };
  });
  const proof = verifyCombat(content, runs);
  proof.attack = proveBasicAttack({ project, temp, work, content, final, runs });
  return { content, targets: desc.manifest.targets, hashes: desc.inputHashes, still, balance: { ...proof, before: plan.before.id, after: plan.after.id,
    seeds: final.settings.seeds, meanTicks: [baseline.summary.durationTicks.mean, final.summary.durationTicks.mean],
    wins: [baseline.summary.wins, final.summary.wins] } };
}

export function prepare(work, workspace, approved) {
  directory(work);
  check(workspace, '必须提供 ACCEPT_A8_WORKSPACE 指向独立创作工作区');
  directory(workspace);
  check(!workspace.startsWith(work + '/') && !work.startsWith(workspace + '/') && workspace !== work,
    '作者工作区与验收目录不能重叠');
  const trace = read(workspace, TRACE), traceHash = sha256(trace);
  check(approved === traceHash, '主控须先复核独立会话来源，再指定 ACCEPT_A8_REVIEWED_TRACE_SHA256');
  const plan = tracePlan(trace, workspace);
  const source = directory(inside(workspace, plan.project));
  const temp = mkdtempSync(path.join(work, 'replay-'));
  let verified;
  try {
    verified = replay(plan, source, temp, work);
  } finally {
    rmSync(temp, { recursive: true, force: true });
  }
  const project = path.join(work, 'ws', plan.project);
  mkdirSync(path.dirname(project), { mode: 0o700 });
  mkdirSync(project);
  for (const [file, hash] of Object.entries(verified.hashes)) {
    sourceName(file);
    const bytes = read(source, file);
    check(sha256(bytes) === hash, '作者源文件与重放产物不一致');
    const dest = path.join(project, file);
    mkdirSync(path.dirname(dest), { recursive: true });
    writeFileSync(dest, bytes, { flag: 'wx', mode: 0o600 });
  }
  function unchanged() {
    check(digest(workspace, TRACE) === traceHash, '验收期间 trace 变化');
    for (const [file, hash] of Object.entries(verified.hashes)) {
      check(digest(source, file) === hash && digest(project, file) === hash, '验收期间原件或副本发生变化');
    }
    const checkTree = (root, prefix = '') => {
      for (const entry of readdirSync(root, { withFileTypes: true })) {
        const file = prefix + entry.name;
        if (entry.isDirectory()) checkTree(path.join(root, entry.name), file + '/');
        else check(entry.isFile() && Object.hasOwn(verified.hashes, file), '副本混入非工程文件');
      }
    };
    checkTree(project);
    const desc = native('project', ['describe', project]);
    check(desc.ok && equal(desc.inputHashes, verified.hashes), '副本不完整或输入清单变化');
  }
  unchanged();
  return { ...verified, project, unchanged, origin: {
    trace: '$ACCEPT_A8_WORKSPACE/' + TRACE, traceHash, calls: plan.calls.length, revisions: plan.revision,
    via: [...new Set(plan.calls.map(c => c.via))], sources: plan.sources,
    brief: digest(repo, 'acceptance/fixtures/A8-brief.md'), reviewedByHost: true,
  } };
}
