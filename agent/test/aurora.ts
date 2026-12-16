// 仅为工具契约测试提供输入。没有复制现有工程或 Blockbench 文件。
const skill = (id: string, amount: number, cooldownTicks: number) => ({
  id, target: 'enemy', range: 8, windupTicks: 5, cooldownTicks, effects: [{ type: 'damage', amount, variance: 0.18 }],
});
const rules = (ids: string[]) => ({ rangeMax: 3, rules: ids.map((ability) => ({ ability })) });
export const creation = {
  models: [
    { id: 'aurora', actions: { idle: 'idle', cast: 'sing' }, bones: [
      { name: 'body', origin: [0, 12, 0], cubes: [
        { from: [-8, 4, -6], to: [8, 23, 6], color: '#285080' },
        { from: [-6, 17, 6], to: [6, 20, 7], color: '#69ffff' },
      ] },
      { name: 'crown', parent: 'body', origin: [0, 24, 0], cubes: [
        { from: [-11, 23, -2], to: [11, 27, 2], color: '#ecba4c' },
        { from: [-2, 27, -2], to: [2, 32, 2], color: '#ffe384' },
      ] },
    ], animations: [
      { name: 'idle', loop: true, durationTicks: 32, frames: [0, 16, 32].map((tick) => ({ bone: 'body', tick, channel: 'position', value: [0, tick === 16 ? 2 : 0, 0] })) },
      { name: 'sing', durationTicks: 8, frames: [0, 4, 8].map((tick) => ({ bone: 'crown', tick, channel: 'rotation', value: [0, tick * 20, 0] })) },
    ] },
    { id: 'rays', effectOnly: true, bones: [{ name: 'ring', origin: [0, 14, 0], cubes: [
      { from: [-23, 12, -2], to: [23, 16, 2], color: '#ef76fc' },
      { from: [-2, 12, -23], to: [2, 16, 23], color: '#aab8ff' },
    ] }], animations: [{ name: 'spin', durationTicks: 20, frames: [0, 10, 20].map((tick) => ({ bone: 'ring', tick, channel: 'rotation', value: [0, tick * 12, tick * 2] })) }] },
  ],
  fx: { radiance: { kind: 'model', bbmodel: 'models/rays.bbmodel', durationTicks: 20, play: [{ animation: 'spin', mode: 'once' }], anchor: { at: 'actor' } } },
  combat: {
    skills: [{ ...skill('glow', 5, 68), fx: { release: 'radiance' }, anim: { cast: 'sing' } },
      skill('haze', 2, 82), skill('chime', 3, 62), skill('veil', 6, 80), skill('pulse', 9, 18)],
    mobs: [{ id: 'singer', name: 'Aurora Singer', role: 'boss', model: 'aurora', defaultTeam: 'sky', hp: 120, radius: 0.65,
      vanillaBase: { entityType: 'minecraft:iron_golem' }, drops: 'prize',
      brain: rules(['glow', 'haze', 'chime', 'veil']), abilities: ['glow', 'haze', 'chime'],
      phases: [{ id: 'rise' }, { id: 'crest', hpBelow: 0.5, transitionTicks: 8, abilities: ['glow', 'haze', 'chime', 'veil'] }] }],
    drops: [{ id: 'prize', attribution: 'all_contributors', delivery: 'inventory',
      entries: [{ mode: 'chance', chance: 1, item: { material: 'minecraft:glowstone_dust', amount: 2 } }] }],
    encounters: [{ id: 'first_light', seed: 7, maxTicks: 800, arena: { shape: 'circle', center: [0, 64, 0], radius: 12 },
      live: { damageMode: 'core', allowVanillaWeaponDamage: true, maxVanillaHitDamage: 20, hpSyncMode: 'scaled' },
      actors: [
        { kind: 'player_slot', id: 'scout', role: 'scout', team: 'party', pos: [0, 64, -3], hp: 80, primaryAbility: 'pulse', abilities: ['pulse'], brain: rules(['pulse']) },
        { kind: 'mob', id: 'boss', mobRef: 'singer', pos: [0, 64, 2], yaw: 180 },
      ] }],
  },
};
