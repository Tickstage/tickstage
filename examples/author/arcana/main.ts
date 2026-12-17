import { project } from '#stage'
import { blackhole } from './blackhole.ts'
import { lightning } from './lightning.ts'
import { swords } from './swords.ts'

const works = [swords, lightning, blackhole]
export default project({
  id: 'arcana', title: '息 · 三式',
  models: works.map(w => w.asset),
  fx: Object.assign({}, ...works.map(w => w.fx)),
  files: Object.assign({}, ...works.map(w => w.files)),
  preview: { shots: Object.assign({}, ...works.map(w => w.shots)) },
})
