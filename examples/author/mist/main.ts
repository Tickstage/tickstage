import { project } from '#stage'
import { keeper } from './keeper.ts'
import { effects, models } from './effects.ts'
import { ambient, combat } from './combat.ts'
import { shots, stage, visuals } from './harbour.ts'

export default project({
  id: 'mist',
  title: '雾港守钟人 · 末班潮',
  models: [keeper, ...models],
  fx: { ...effects, ...ambient },
  combat,
  stage,
  shots,
  visuals,
  targets: { studioCombat: { enabled: true, accept: [], limits: { maxPartsPerActor: 24 } } },
})
