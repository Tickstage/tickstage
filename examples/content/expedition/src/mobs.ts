import { hammer, liveHammer } from './skills.ts'

export const smith = {
  id: 'smith', name: '烬炉守卫', role: 'boss', defaultTeam: 'foundry', hp: 120,
  vanillaBase: { entityType: 'minecraft:husk' },
  abilities: [hammer.id],
  brain: { rules: [{ ability: hammer.id }] },
}

export const liveSmith = {
  entity: 'HUSK', name: 'EMBER   /   THE FORGEMASTER', health: smith.hp,
  faction: 'boss_enemy', awareness: { players: true, enemies: ['player_ally'], selector: 'highest_threat' },
  damage: 2, sight: 20, leash: 32, speed: 0.1, bossBar: true,
  boss: { knockbackResistance: 1, wipeTicks: 60 },
  model: { provider: 'tickstage', id: 'kiln',
    animations: { idle: 'idle', walk: 'walk', castWindup: 'channel', cast: 'slam', hurt: 'flinch' } },
  weights: { cast: 10, approach: 0, wait: 0.1, melee: 0, retreat: 0 },
  phases: [{ id: 'ignition', timeline: 'encounter', victoryTimeline: 'victory', scale: 1.36, skills: [{ id: liveHammer.id, target: 'aim', range: hammer.range }] },
    { id: 'overheat', threshold: 0.6, timeline: 'overheat', victoryTimeline: 'victory', scale: 1.5,
      summon: { mob: 'forge_ember', count: 2, radius: 3 },
      skills: [{ id: liveHammer.id, target: 'aim', range: hammer.range }] }],
}

export const forgeEmber = {
  entity: 'WITHER_SKELETON', name: 'Forge Ember', health: 64, damage: 3, speed: 1.1, attackTicks: 32,
  faction: 'boss_enemy', awareness: { players: true, enemies: ['player_ally'], selector: 'highest_threat' },
}

export const forgeWarden = {
  entity: 'VINDICATOR', name: 'Tide Warden', health: 100, damage: 3, speed: 1.25, attackTicks: 32,
  faction: 'player_ally', awareness: { players: false, enemies: ['boss_enemy'], selector: 'boss_focus' },
}
