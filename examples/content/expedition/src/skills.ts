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

export const hammer = {
  id: 'hammer', target: 'enemy', range: 6, cooldownTicks: 50, windupTicks: 18,
  effects: [{ type: 'damage', amount: 10 }], fx: { release: 'cinder' },
} satisfies Strike

export const riposte = {
  id: 'riposte', target: 'enemy', range: 5, cooldownTicks: 18, windupTicks: 4,
  effects: [{ type: 'damage', amount: 6 }], fx: { release: 'steel' },
} satisfies Strike
