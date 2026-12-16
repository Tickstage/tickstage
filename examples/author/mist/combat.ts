import type { ProjectOptions } from '#stage'
import { impact, guard, spacing, warning } from './timing.ts'
export const ambient: NonNullable<ProjectOptions['fx']> = {}
function mist(name: string, particle: string, sound: string, pitch: number, count: number, r: number, y = 1) {
  ambient[name] = {
    kind: 'vanilla',
    particles: [{ particle: 'minecraft:' + particle, count, spread: [r, 0.38, r], speed: 0.04 }],
    sounds: [{ sound: 'minecraft:' + sound, pitch, volume: 1.1 }],
    anchor: { at: 'actor', yOffset: y },
  }
}
mist('toll', 'end_rod', 'block.bell.use', 0.72, 36, 1.7)
mist('surf', 'cloud', 'entity.player.splash', 0.75, 45, 0.7, 0.5)
mist('haze', 'cloud', 'block.amethyst_block.chime', 0.9, 22, 1.2)
mist('fade', 'wax_off', 'block.glass.break', 1.35, 20, 1.3)
mist('clash', 'flame', 'block.bell.use', 1.4, 19, 1.7)
mist('ebb', 'soul_fire_flame', 'block.bell.resonate', 1.28, 42, 1.5)
const hit = (amount: number) => ({ type: 'damage', amount })
const cue = (fx: string) => ({ type: 'cue', on: 'caster', fx })
const wait = (ticks: number, ...effects: object[]) => ({ type: 'delay', ticks, effects })
const surge = () => ({
  type: 'area',
  at: 'caster',
  shape: 'circle',
  radius: 4.1,
  warnTicks: warning,
  affects: 'enemies',
  effects: [hit(8)],
})
const skills = [
  {
    id: 'return',
    name: '回钟',
    target: 'enemy',
    range: 3.6,
    cooldownTicks: 115,
    windupTicks: impact,
    recoveryTicks: 15,
    fx: { cast: 'noon', release: 'toll' },
    effects: [hit(10)],
  },
  {
    id: 'line',
    name: '潮线',
    target: 'enemy',
    range: 9,
    cooldownTicks: 98,
    windupTicks: 24,
    recoveryTicks: 20,
    anim: { cast: 'tidal' },
    fx: { cast: 'haze', release: 'breaker' },
    effects: [
      cue('surf'),
      {
        type: 'area',
        at: 'caster',
        shape: 'rect',
        length: 9,
        width: 2.1,
        warnTicks: 18,
        affects: 'enemies',
        effects: [hit(9)],
      },
    ],
  },
  {
    id: 'fog',
    name: '雾灯',
    target: 'self',
    anim: { cast: 'shelter' },
    cooldownTicks: 215,
    windupTicks: 15,
    recoveryTicks: 17,
    fx: { cast: 'haze', release: 'lamp' },
    effects: [{ type: 'shield', on: 'caster', amount: 22, durationTicks: guard }, wait(guard, cue('fade'))],
  },
  {
    id: 'lost',
    name: '失时',
    target: 'self',
    anim: { cast: 'stutter' },
    cooldownTicks: 80,
    windupTicks: 12,
    recoveryTicks: spacing + warning + 3,
    fx: { cast: 'ebb', release: 'undertow' },
    effects: [
      surge(),
      wait(warning, cue('clash')),
      wait(spacing, cue('undertow'), surge()),
      wait(spacing + warning, cue('clash')),
    ],
  },
  {
    id: 'swing',
    name: '普攻',
    target: 'enemy',
    range: 2.7,
    cooldownTicks: 13,
    effects: [{ type: 'damage', amount: 6, variance: 0.08 }],
  },
]
const mob = {
  id: 'warden',
  name: '雾港守钟人',
  model: 'keeper',
  role: 'boss',
  defaultTeam: 'tower',
  hp: 230,
  radius: 0.84,
  moveSpeed: 0,
  gcdTicks: 10,
  drops: 'gift',
  vanillaBase: { entityType: 'minecraft:iron_golem' },
  bossBar: { enabled: true, title: '雾港守钟人', color: 'YELLOW', style: 'SEGMENTED_12', range: 28 },
  abilities: ['return', 'line', 'fog', 'lost'],
  phases: [
    { id: 'low', name: '退潮', abilities: ['return', 'line', 'fog'] },
    {
      id: 'late',
      name: '错拍',
      hpBelow: 0.5,
      transitionTicks: 16,
      fx: 'ebb',
      abilities: ['return', 'line', 'fog', 'lost'],
    },
  ],
  brain: {
    rangeMin: 0,
    rangeMax: 18,
    dodge: false,
    rules: [
      { ability: 'lost', when: { phase: 'late' } },
      { ability: 'return' },
      { ability: 'line' },
      { ability: 'fog' },
    ],
  },
}
const drop = {
  id: 'gift',
  attribution: 'all_contributors',
  delivery: 'inventory',
  entries: [
    {
      mode: 'chance',
      chance: 1,
      item: {
        material: 'minecraft:bell',
        amount: 1,
        name: '雾港 · 无针钟',
        lore: ['铜叶收尽，海潮归港。', '十二道刻痕里，藏着第十三声钟。'],
      },
    },
  ],
}
const duel = {
  id: 'harbour',
  name: '潮退之后',
  seed: 7,
  maxTicks: 1800,
  arena: { shape: 'circle', center: [0, 64, 0], radius: 9 },
  live: { damageMode: 'core', allowVanillaWeaponDamage: true, hpSyncMode: 'scaled' },
  actors: [
    {
      id: 'sailor',
      kind: 'player_slot',
      name: '引航员',
      team: 'port',
      role: 'scout',
      hp: 78,
      pos: [0, 64, 3.2],
      yaw: 180,
      moveSpeed: 4.6,
      radius: 0.35,
      abilities: ['swing'],
      primaryAbility: 'swing',
      brain: {
        rangeMin: 1.9,
        rangeMax: 2.7,
        dodge: true,
        reactionTicks: 5,
        reactionJitterTicks: 6,
        rules: [{ ability: 'swing' }],
      },
    },
    { id: 'warden', kind: 'mob', mobRef: 'warden', pos: [0, 64, 0], yaw: 0 },
  ],
}
export const combat = { skills, mobs: [mob], drops: [drop], encounters: [duel] }
