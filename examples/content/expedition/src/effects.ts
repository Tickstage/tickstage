import type { ProjectOptions } from '#stage'

export const fx = {
  cinder: {
    kind: 'vanilla',
    particles: [{ particle: 'minecraft:flame', count: 18, speed: 0.04, spread: [0.4, 0.3, 0.4] }],
  },
  steel: {
    kind: 'vanilla',
    particles: [{ particle: 'minecraft:crit', count: 8, speed: 0.1, spread: [0.2, 0.4, 0.2] }],
  },
} satisfies NonNullable<ProjectOptions['fx']>
