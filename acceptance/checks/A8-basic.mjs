import { spawnSync } from 'node:child_process';
import { writeFileSync } from 'node:fs';
import path from 'node:path';
import { native } from '../../agent/src/backend.ts';
import { combatPaths } from '../../agent/src/combat-backend.ts';
import { sha256 } from '../../agent/src/util.ts';
import { digest, read, relative, requireThat as check } from './A8-io.mjs';

function ordinaryWin({ actor, player, team, primary }, { events, summary }) {
  if (summary.reason !== 'victory' || summary.winner !== team) return false;
  const ability = primary ?? 'external_attack';
  const actions = events.filter(e => e.actor === player && ['cast', 'release'].includes(e.type));
  return actions.every(e => e.ability === primary) && (!primary || actions.some(e => e.type === 'release'))
    && events.some(e => e.type === 'hit' && e.actor === player && e.target === actor && e.ability === ability
      && !e.immune && e.amount > (e.absorbed ?? 0))
    && events.some(e => e.type === 'death' && e.actor === actor && e.by === player);
}

// 优先采用原工程仅使用主攻击的真实胜局。一般模拟允许额外技能，不能把它们的伤害记在普攻名下。
export function proveBasicAttack({ project, temp, work, content, final, runs }) {
  const { actor, player, primary, encounter, live } = content;
  const original = primary && runs.find(r => ordinaryWin(content, r));
  let bytes;
  if (original) {
    bytes = read(project, 'out/encounter/runs/' + original.runId + '/replay.json');
  } else {
    const source = path.join(temp, 'original.encounter.json');
    const materialized = native('project', ['materialize', project, '--encounter', encounter, '--out', source]);
    check(materialized.ok && digest(temp, 'original.encounter.json') === final.materialized,
      '普攻测试的物化遭遇与最终平衡复测不同');
    const { java, coreJar } = combatPaths();
    const paper = process.env.STUDIO_COMBAT_PAPER_JAR;
    check(paper, '独立普攻测试需要本机构建的 StudioCombat Paper jar，请加载 env.sh');
    const r = spawnSync(java, ['-Xmx768m', '-cp', coreJar + path.delimiter + paper,
      path.join(import.meta.dirname, 'A8Basic.java'), source, path.join(temp, 'basic.json'), player, actor, primary ?? '',
      String(live?.vanillaDamageScale ?? 1), String(live?.maxVanillaHitDamage ?? 80), ...final.settings.seeds.map(String)],
    { cwd: temp, timeout: 120000, encoding: 'utf8' });
    check(!r.error && [0, 4].includes(r.status),
      '无法运行 JDK 21 普攻测试，请核对本机构建');
    check(r.status === 0, '原工程在复测种子中没有只靠普通攻击获胜的证据');
    bytes = read(temp, 'basic.json');
  }
  const replay = JSON.parse(bytes);
  check(replay.id === encounter && final.settings.seeds.includes(replay.seed) && ordinaryWin(content, replay),
    '缺少普通攻击造成有效伤害并击败 Boss 的胜局');
  const file = path.join(work, 'basic.replay.json');
  writeFileSync(file, bytes, { flag: 'wx', mode: 0o600 });
  return { ability: primary ?? 'external_attack', mode: original ? 'balance' : 'independent', seed: replay.seed,
    durationTicks: replay.durationTicks, digest: replay.summary.digest, materialized: final.materialized,
    replay: relative(file), sha256: sha256(bytes) };
}
