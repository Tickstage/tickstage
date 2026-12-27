import type { fx } from './effects.ts'

type Strike = {
  id: string
  target: 'enemy'
  range: number
  cooldownTicks: number
  windupTicks: number
  effects: { type: 'damage'; amount: number }[]
  fx: { release: keyof typeof fx }
}

const hammerPower = 10
const ripostePower = 6

export const hammer = {
  id: 'hammer', target: 'enemy', range: 9, cooldownTicks: 50, windupTicks: 38,
  effects: [{ type: 'damage', amount: hammerPower }], fx: { release: 'cinder' },
} satisfies Strike

export const riposte = {
  id: 'riposte', target: 'enemy', range: 9, cooldownTicks: 18, windupTicks: 4,
  effects: [{ type: 'damage', amount: ripostePower }], fx: { release: 'steel' },
} satisfies Strike

export const liveHammer = {
  id: 'expedition:hammer', name: 'Crucible', target: 'aim',
  cast: { animation: 'crucible', timeline: 'signature', interruptible: true }, cooldown: '62t',
  release: [
    { area: { at: 'caster', target: 'mob_players', shape: 'sector', radius: hammer.range, angle: 118, height: 8,
      effects: [{ damage: { type: 'magic', amount: hammerPower } }] } },
  ],
}

export const liveRiposte = {
  id: 'expedition:riposte', name: 'Riposte', target: 'aim',
  cast: { duration: '4t', interruptible: true }, cooldown: '18t',
  release: [
    { area: { at: 'caster', shape: 'sector', radius: riposte.range, angle: 92, height: 8,
      effects: [{ damage: { type: 'physical', amount: ripostePower } }] } },
  ],
}

export const cleave = {
  id: 'expedition:cleave', name: 'Cleave', target: 'aim', cooldown: '12t',
  context: { material: 'DIAMOND_SWORD', boss: 'expedition_smith', slot: 0 },
  charge: { min: '2t', max: '36t', maxScale: 3, stationary: true, tiers: [
    { at: '2t', scale: 1, radius: 0.74, timeline: 'spark' },
    { at: '13t', scale: 2, radius: 0.87, timeline: 'spark' },
    { at: '28t', scale: 3, radius: 1, timeline: 'rupture' },
  ] },
  release: [{ area: { at: 'caster', shape: 'sector', radius: 11, angle: 128, height: 8,
    effects: [{ damage: { type: 'magic', amount: 14 } }] } }],
}

export const tide = {
  id: 'expedition:tide', name: 'Tide', target: 'aim', cooldown: '15t',
  context: { material: 'BOW', boss: 'expedition_smith', slot: 0 },
  cast: { timeline: 'spark' },
  release: [{ area: { at: 'caster', shape: 'sector', radius: 13, angle: 85, height: 8,
    effects: [{ damage: { type: 'magic', amount: 12 } }] } }],
}

export const guardian = {
  id: 'expedition:guardian', name: 'Warden', target: 'self', cooldown: '200t',
  context: { boss: 'expedition_smith', slot: 1, summon: 'forge_warden' },
  release: [{ heal: 2 }],
}

export const breaker = {
  id: 'expedition:breaker', name: 'Break', target: 'aim', cooldown: '24t',
  context: { boss: 'expedition_smith', phase: 'overheat', slot: 2 },
  cast: { timeline: 'rupture' },
  release: [{ area: { at: 'caster', shape: 'sector', radius: 13, angle: 110, height: 8,
    effects: [{ damage: { type: 'magic', amount: 32 } }] } }],
}
