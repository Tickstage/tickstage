import { execFileSync } from 'node:child_process';
import { buildModel } from '../../agent/src/author-model.ts';
import { sha256, stableStringify } from '../../agent/src/util.ts';
import { creation } from '../../agent/test/aurora.ts';
import { CheckFailure, json, repo, requireThat as check } from './A8-io.mjs';

// 对平移、等比缩放、改名、换 UUID、换色和元素重排不敏感。这里只识别近似拷贝，
// 独立审阅还要对照创作过程、模型造型和动作，不能用“不命中”自动认定原创。
export function geometry(model) {
  const cubes = model.elements.filter(c => c.from && c.to);
  check(cubes.length, '模型没有几何体');
  const min = [0, 1, 2].map(i => Math.min(...cubes.map(c => c.from[i])));
  const size = Math.max(...cubes.flatMap(c => c.to.map((n, i) => n - min[i])));
  check(size > 0, '几何尺寸无效');
  return cubes.map(c => [c.from, c.to].flatMap(p => p.map((n, i) =>
    Math.round((n - min[i]) * 10000 / size))).join(',')).sort();
}

function overlap(a, b) {
  let i = 0, j = 0, n = 0;
  while (i < a.length && j < b.length) {
    if (a[i] === b[j]) { i++; j++; n++; }
    else if (a[i] < b[j]) i++;
    else j++;
  }
  return n / Math.max(a.length, b.length);
}

const skillKey = ({ id, name, ...rest }) => stableStringify(rest);

export function sampleIndex(guide) {
  const files = execFileSync('git', ['ls-files', '-z', '--', '*.bbmodel', 'examples/projects/*/combat/skills/*.json'],
    { cwd: repo, encoding: 'utf8' }).split('\0').filter(Boolean);
  const models = [], skills = new Set();
  for (const file of files) {
    const value = json(repo, file);
    if (file.endsWith('.bbmodel')) models.push(geometry(value));
    else for (const skill of [value].flat()) skills.add(skillKey(skill));
  }
  check(models.length && skills.size, '没有取得仓库样例索引');
  for (const example of [creation, guide]) {
    for (const model of example.models) models.push(geometry(buildModel(model)));
    for (const skill of example.combat.skills) skills.add(skillKey(skill));
  }
  return { models, skills };
}

function animated(input, name, end = Infinity) {
  const clip = input.animations?.find(a => a.name === name);
  if (!clip) return false;
  const visible = new Set();
  for (const b of input.bones.toReversed()) {
    if (b.cubes?.length) visible.add(b.name);
    if (visible.has(b.name) && b.parent) visible.add(b.parent);
  }
  const first = new Map();
  for (const f of clip.frames) {
    if (!visible.has(f.bone) || f.tick > end) continue;
    const key = f.bone + '/' + f.channel;
    const old = first.get(key);
    if (old && old.tick !== f.tick && old.value.some((v, i) => v !== f.value[i])) return true;
    first.set(key, f);
  }
  return false;
}

export function checkModels(inputs, hashes, samples) {
  const shapes = [];
  for (const [file, input] of inputs) {
    const model = buildModel(input);
    check(hashes[file] === sha256(JSON.stringify(model, null, 2) + '\n'), '模型与 trace 中的完整定义不符或未被工程引用');
    const shape = geometry(model);
    check(!samples.models.some(s => overlap(shape, s) >= 0.9), '模型几何与样例重复或高度相似');
    check(!shapes.some(s => overlap(shape, s) >= 0.9), '角色与特效需要各自独立的几何');
    shapes.push(shape);
  }
  check(shapes.length >= 2 && Object.keys(hashes).filter(f => /\.bbmodel$/i.test(f)).every(f => inputs.has(f)),
    '每个 bbmodel 都必须有独立的 models 创作记录');
}

function effects(node) {
  return (node.effects ?? []).flatMap(e => [e, ...effects(e)]);
}

const damages = e => e.type === 'damage' && e.amount > 0 && e.on !== 'caster';
const ref = x => x?.ref ?? x;
function pulses(node, offset = 0) {
  const times = [];
  for (const e of node.effects ?? []) {
    if (e.type === 'area' && effects(e).some(damages)) times.push(offset + (e.warnTicks ?? 0));
    if (e.type === 'delay') times.push(...pulses(e, offset + e.ticks));
    if (e.type === 'repeat' && e.count === 2) times.push(...pulses(e, offset), ...pulses(e, offset + e.everyTicks));
  }
  return times;
}

// 与 A3/A4 选择次序一致。若更靠前的技能会抢占实机检查，case.json 的回读也必须拒绝。
function binding(skills, fx, inputs) {
  for (const skill of skills) {
    const hits = effects(skill).filter(e => e.type === 'damage');
    if (skill.target !== 'enemy' || hits.length !== 1 || !skill.effects.includes(hits[0]) || !damages(hits[0])) continue;
    for (const stage of ['release', 'cast', 'hit']) {
      const link = (stage === 'hit' && hits[0].fx) || skill.fx?.[stage];
      const effect = fx[ref(link)];
      const at = typeof link === 'object' ? link?.at : undefined;
      if (effect?.kind !== 'model' || (at ?? effect.anchor?.at ?? 'actor') !== 'actor') continue;
      const model = inputs.get(effect.bbmodel), clip = effect.play?.[0];
      check(model?.effectOnly && clip && (clip.weight ?? 1) > 0 && (clip.speed ?? 1) > 0
        && animated(model, clip.animation, (Math.min(effect.durationTicks, clip.stopTick ?? Infinity)
          - (clip.startTick ?? 0)) * (clip.speed ?? 1)), '回钟特效没有绑定独立模型的可见骨骼运动');
      return { skill: skill.id, stage, ref: ref(link), fxModel: effect.bbmodel, play: effect.play };
    }
  }
  throw new CheckFailure('缺少施法者锚定的单次直接伤害动画技能');
}

export function checkContent({ manifest: m, combat, inputHashes }, models, samples) {
  checkModels(models, inputHashes, samples);
  const bosses = combat.mobs.filter(b => b.role === 'boss');
  const [boss] = bosses, [enc] = combat.encounters;
  check(bosses.length === 1 && combat.encounters.length === 1, '请交付单一遭遇和唯一 Boss');
  const actor = enc.actors.find(a => a.kind === 'mob' && a.mobRef === boss.id);
  const player = enc.actors.find(a => a.kind === 'player_slot');
  check(actor && !Object.keys(actor.overrides ?? {}).length && player && enc.actors.length === 2
    && enc.live?.allowVanillaWeaponDamage === true && !enc.inputs?.length && !m.preview.inputs?.length
    && !Object.keys(m.preview.encounterVariants?.base?.set ?? {}).length && !m.preview.encounterVariants?.base?.inputs?.length,
    '需要原始 Boss 与可近战的单人槽位，不能覆盖定义或注入指令');
  check(!m.targets?.ember?.compiler && !Object.values(m.fx).some(f => f.kind === 'script'), '禁止脚本或工程指定的外部编译器');
  const rig = m.models[boss.model], body = models.get(rig?.bbmodel);
  const actions = ['idle', 'cast', 'dead'].map(k => rig?.actions?.[k]?.anim ?? rig?.actions?.[k]);
  check(body && !body.effectOnly && new Set(actions).size === 3 && actions.every(a => animated(body, a)),
    'Boss 需绑定有实际骨骼运动的 idle、cast、dead 三个动作');
  const drop = combat.drops.find(d => d.id === boss.drops);
  check(drop && (drop.delivery ?? 'inventory') === 'inventory' && drop.entries.some(e =>
    (e.mode === 'chance' && e.chance === 1 || e.mode === 'weighted' && e.weight > 0 && drop.rolls?.min >= 1)
    && e.item.material !== 'minecraft:air' && (e.item.amount.min ?? e.item.amount) >= 1), '缺少必得背包奖励');
  check(boss.phases?.length === 2 && boss.phases[1].hpBelow === 0.5, '需要在半血转入第二阶段');
  const [early, late] = boss.phases.map(p => p.abilities ?? boss.abilities);
  const usable = new Set([...early, ...late]);
  const ids = [...new Set([...(boss.abilities ?? []), ...usable])].filter(k => usable.has(k));
  const skills = ids.map(id => combat.skills.find(s => s.id === id));
  check(early.length && late.length && skills.length >= 4 && skills.every(Boolean), '两阶段可用的不同技能不足四个');
  check(!combat.skills.some(s => samples.skills.has(skillKey(s))), '战斗技能与样例定义重复');
  const bound = binding(skills, m.fx, models);
  const lines = skills.filter(s => effects(s).some(e => e.shape === 'rect' && e.length > e.width
    && (e.warnTicks > 0 || s.windupTicks > 0) && effects(e).some(damages)));
  const shields = skills.filter(s => effects(s).some(e => e.type === 'shield' && e.amount > 0
    && e.durationTicks > 0 && (s.target === 'self' || e.on === 'caster')));
  const doubles = skills.filter(s => late.includes(s.id) && !early.includes(s.id) && new Set(pulses(s)).size === 2);
  const required = lines.flatMap(a => shields.flatMap(b => doubles.map(c => [a.id, bound.skill, b.id, c.id])))
    .find(group => new Set(group).size === 4);
  check(required, '缺少独立的预警直线、回钟、自盾或二阶段双重范围冲击');
  const refs = skills.flatMap(s => [...Object.values(s.fx ?? {}), ...effects(s).map(e => e.fx)]).map(ref);
  check(refs.some(k => m.fx[k]?.particles?.length), '需要技能实际引用粒子特效');
  return { project: m.id, encounter: enc.id, actor: actor.id, team: player.team, phase: boss.phases[1].id,
    mob: boss.id, model: boss.model, modelHash: inputHashes[rig.bbmodel], fxHash: inputHashes[bound.fxModel],
    drop, required, ...bound };
}
