import { hammer } from './skills.ts'

export const smith = {
  id: 'smith', name: '烬炉守卫', role: 'boss', defaultTeam: 'foundry', hp: 120,
  vanillaBase: { entityType: 'minecraft:iron_golem' },
  abilities: [hammer.id],
  brain: { rules: [{ ability: hammer.id }] },
}
