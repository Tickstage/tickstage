/** 配对分析保留每个种子的真实回放，便于定位阶段、技能与画面。大范围轻量抽样另用 encounter_sweep。 */
import path from 'node:path';
import { native } from './backend.ts';
import { CombatProject, materialize } from './combat-project.ts';
import { scan } from './combat-replay.ts';
import { runSimulation } from './combat-tools.ts';
import { Project } from './project.ts';
import { checkCompilerInputs } from './project-compile.ts';
import type { ToolDef, ToolEnv, ToolOutput } from './tools.ts';
import { EXIT, ToolError, keyOf, readJson, rel, stableStringify, tryReadJson, writeJson } from './util.ts';

const round = (n: number) => Math.round(n * 1000) / 1000;
function distribution(numbers: number[]) {
  const a = [...numbers].sort((l, r) => l - r);
  if (!a.length) return null;
  return { min: a[0], p50: a[Math.ceil(a.length / 2) - 1], p90: a[Math.ceil(a.length * 0.9) - 1], max: a.at(-1), mean: round(a.reduce((l, r) => l + r, 0) / a.length) };
}

function summarize(rows: any[], encounter: any, team: string) {
  const actors: Record<string, any> = Object.create(null);
  const phases: Record<string, any> = Object.create(null);
  const abilities: Record<string, any> = Object.create(null);
  const unobserved: string[] = [];
  for (const a of encounter.actors) {
    const rates = (field: string) => distribution(rows.map((r) => round((r.stats[a.id]?.[field] ?? 0) * 20 / Math.max(1, r.durationTicks))));
    actors[a.id] = { dps: rates('damageDone'), hps: rates('healingDone'), deaths: rows.filter((r) => r.stats[a.id]?.alive === false).length };
    for (const phase of (a.phases ?? []).slice(1)) {
      const key = a.id + '/' + phase.id;
      const ticks = rows.flatMap((r) => r.phases[key] ?? []);
      phases[key] = { reached: ticks.length, firstTick: distribution(ticks) };
      if (!ticks.length) unobserved.push('phase/' + key);
    }
  }
  for (const skill of encounter.abilities) {
    const runs = rows.map((row) => row.abilities[skill.id]);
    const sum = (field: string) => round(runs.reduce((n, r) => n + (r?.[field] ?? 0), 0));
    abilities[skill.id] = { casts: sum('casts'), releases: sum('releases'), hits: sum('hits'), damage: sum('damage'), firstCastTick: distribution(runs.flatMap((r) => r?.firstCast ?? [])) };
    if (!abilities[skill.id].casts) unobserved.push('skill/' + skill.id);
  }
  const wins = rows.filter((r) => r.winner === team);
  return {
    team, wins: wins.length, winRate: round(wins.length / rows.length), timeoutSeeds: rows.filter((r) => r.reason === 'timeout').map((r) => r.seed),
    durationTicks: distribution(rows.map((r) => r.durationTicks)), victoryTicks: distribution(wins.map((r) => r.durationTicks)),
    actors, phases, abilities, unobserved,
  };
}

function compare(base: any, current: any) {
  const previous = base.summary, next = current.summary;
  const delta = (a: number, b: number) => round(b - a);
  const paired = current.rows.map((row: any, i: number) => {
    const old = base.rows[i];
    return { seed: row.seed, from: old.runId, to: row.runId, durationTicksDelta: row.durationTicks - old.durationTicks,
      winnerBefore: old.winner, winnerAfter: row.winner, digestChanged: old.digest !== row.digest };
  });
  return {
    against: base.id, previousSources: base.sources, winRateDelta: delta(previous.winRate, next.winRate),
    meanTicksDelta: delta(previous.durationTicks.mean, next.durationTicks.mean), p90TicksDelta: delta(previous.durationTicks.p90, next.durationTicks.p90),
    timeoutDelta: next.timeoutSeeds.length - previous.timeoutSeeds.length, paired,
    actors: Object.fromEntries(Object.keys(next.actors).filter((key) => previous.actors[key]).map((key) => [key, {
      meanDpsDelta: delta(previous.actors[key].dps.mean, next.actors[key].dps.mean),
      meanHpsDelta: delta(previous.actors[key].hps.mean, next.actors[key].hps.mean),
      deathsDelta: next.actors[key].deaths - previous.actors[key].deaths,
    }])),
    phaseReachDelta: Object.fromEntries([...new Set([...Object.keys(previous.phases), ...Object.keys(next.phases)])].map((key) => [key, (next.phases[key]?.reached ?? 0) - (previous.phases[key]?.reached ?? 0)])),
  };
}

function balance(args: any, env: ToolEnv): ToolOutput {
  const root = path.resolve(env.cwd, args.project);
  const project = Project.openRaw(root, env.ws);
  const file = (id: string) => project.outDir('balance', id + '.json');
  const base = args.against && tryReadJson<any>(file(args.against));
  if (args.against && (!base?.report || keyOf(base.report) !== args.against)) throw new ToolError('unknown_baseline', '未找到完整的基线分析 ' + args.against);
  const prior = base?.report?.settings;
  const p = CombatProject.open(root, env.ws, args.encounter ?? prior?.encounter);
  const variant = p.pick('variant', args.variant ?? prior?.variant);
  const policy = p.pick('policy', args.policy ?? prior?.policy);
  const seeds: number[] = [...(args.seeds ?? prior?.seeds ?? [1, 2, 3, 4, 5])].sort((a, b) => a - b);
  const mat = materialize(p, variant);
  if (mat.diagnostics.length) throw new ToolError('invalid_project', '工程无法物化', EXIT.INVALID, { diagnostics: mat.diagnostics });
  const team = args.team ?? prior?.team ?? mat.encounter.actors[0].team;
  if (!mat.encounter.actors.some((a: any) => a.team === team)) throw new ToolError('unknown_team', team);
  const target = args.target ?? prior?.target ?? 'studio-combat';
  const settings = { encounter: p.manifest.encounterId, seeds, team, policy, target };
  if (prior && stableStringify({ ...prior, variant: undefined }) !== stableStringify(settings)) {
    throw new ToolError('incompatible_baseline', '配对对比需要相同的遭遇、队伍、策略、目标和种子；省略这些参数可沿用基线');
  }
  checkCompilerInputs(project);
  const checked = native('compiler', ['check', p.root, '--targets', target]);
  const report = checked.targets?.[target];
  if (!report) return { exitCode: EXIT.INVALID, data: checked };
  const predictionScope = { ...report.predictionScope, targetImplemented: report.implemented, compileStatus: report.status,
    requires: target === 'studio-combat' ? 'same_recorded_inputs_and_core' : undefined, inGameVerified: false };
  const rows = [];
  for (const seed of seeds) {
    const rr = runSimulation(p, variant, policy, seed);
    if (!rr.record) return { exitCode: rr.status === 'invalid' ? EXIT.INVALID : EXIT.RUNTIME, data: { ok: false, status: rr.status, seed, diagnostics: rr.diagnostics } };
    const { runId, outcome, materialized } = rr.record;
    if (mat.sha256 !== materialized.sha256) throw new ToolError('stale_source', '分析期间遭遇已变更');
    const idx = readJson<any>(path.join(rr.dir!, 'index.json'));
    const phases: Record<string, number> = Object.create(null);
    const abilities: Record<string, any> = Object.create(null);
    for (const e of scan(rr.dir!, idx.arrays.events, 0, idx.durationTicks)) {
      if (e.type === 'phase') phases[e.actor + '/' + e.phase] ??= e.tick;
      if (!e.ability) continue;
      const stat = abilities[e.ability] ??= { casts: 0, releases: 0, hits: 0, damage: 0 };
      if (e.type === 'cast') { stat.casts++; stat.firstCast ??= e.tick; }
      if (e.type === 'release') stat.releases++;
      if (e.type === 'hit') { stat.hits++; stat.damage += e.amount ?? 0; }
    }
    rows.push({ seed, runId, winner: outcome.winner, reason: outcome.reason, durationTicks: outcome.durationTicks, digest: outcome.digest, stats: outcome.stats, phases, abilities });
  }
  const summary = summarize(rows, mat.encounter, team);
  const current = { settings: { ...settings, variant }, sources: p.sourcesSha().sha256, materialized: mat.sha256, predictionScope, rows, summary };
  const id = keyOf(current);
  const comparison = base ? compare({ ...base.report, id: args.against }, current) : undefined;
  writeJson(file(id), { id, report: current });
  const diff = comparison ? p.outDir('balance', comparison.against + '-' + id + '.json') : undefined;
  if (diff) writeJson(diff, { id, predictionScope, comparison });
  return { exitCode: EXIT.OK, data: {
    ok: true, status: 'analyzed', id, file: rel(p.root, file(id)), predictionScope, sources: current.sources, settings: current.settings, summary, comparison, comparisonFile: diff && rel(p.root, diff),
    runs: rows.map(({ stats, abilities, ...rest }) => rest),
    note: 'DPS/HPS 为每局总伤害或治疗除以整局秒数，统计初始角色。未观察到施法或转阶段仅指这批样本。胜率为模拟队伍的样本胜率。',
    next: ['encounter_direct 用 runs[].runId 观察回放', 'project_apply 改稿后通过 project_balance 的 against 传入本次 id'],
  } };
}

export const BALANCE_TOOL: ToolDef = {
  name: 'project_balance', title: '多种子平衡分析与配对对比', writes: 'outputs',
  description: '逐种子运行真实模拟，保留回放，汇总胜率、时长、DPS/HPS、阶段与技能。against 复用旧报告的种子并计算改稿差值，variant 可换。大量样本用 encounter_sweep。',
  inputSchema: { type: 'object', additionalProperties: false, required: ['project'], properties: {
    project: { type: 'string', minLength: 1 }, encounter: { type: 'string' }, variant: { type: 'string' }, policy: { type: 'string' },
    team: { type: 'string', description: '统计胜率的队伍，默认第一个角色的队伍' },
    seeds: { type: 'array', minItems: 2, maxItems: 32, uniqueItems: true, items: { type: 'integer', minimum: 0, maximum: Number.MAX_SAFE_INTEGER } },
    target: { enum: ['studio-combat', 'mythicmobs'] }, against: { type: 'string', pattern: '^[a-f0-9]{64}$' },
  } },
  handler: balance,
};
