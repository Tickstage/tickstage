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
