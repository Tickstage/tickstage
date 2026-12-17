import { model, project, tile } from '#stage'

const beacon = model('beacon', m => {
  const b = m.bone('tower', { origin: [0, 0, 0] })
  b.box('plinth', { center: [0, 4, 0], size: [20, 8, 20], paint: '#144877' })
  b.box('heart', { center: [0, 15, 0], size: [12, 14, 12], paint: tile('glass', [10, 10], (x, y) => (x + y) % 5 ? '#22ecfa' : '#62ffff') })
  b.box('crown', { center: [0, 23, 0], size: [17, 3, 17], paint: '#144877' })
})
const flare = model('flare', m => {
  const b = m.bone('sun', { origin: [0, 0, 0] })
  b.box('core', { center: [0, 0, 0], size: [11, 11, 11], paint: tile('coal', [10, 10], (x, y) => (x + y) % 4 ? '#ff4e18' : '#ff7c22') })
  for (let i = 0; i < 4; i++) {
    const x = i % 2 === 0, s = i < 2 ? 1 : -1
    b.box('ray_' + i, { center: x ? [13*s, 0, 0] : [0, 13*s, 0],
      size: x ? [11, 4, 4] : [4, 11, 4], paint: '#ffb515' })
  }
  m.clip('rise', 80).sample('sun', 'position', [0, 80], 4, (_, u) => [0, 32*u, 0])
    .sample('sun', 'rotation', [0, 80], 4, (_, u) => [0, 0, 180*u])
}, {effectOnly: true})
export default project({id: 'sunrise', models: [beacon, flare],
  fx: { sun: {kind: 'model', bbmodel: 'models/flare.bbmodel', durationTicks: 80,
    anchor: {at: 'actor', yOffset: 3}, play: [{animation:'rise', mode:'once'}] } },
  combat: {
    mobs: [{id:'keeper', model:'beacon', name:'Beacon', role:'boss', defaultTeam:'tower',
      hp:100, radius:0.6, moveSpeed:0, abilities:['dawn'],
      vanillaBase:{entityType:'minecraft:husk', silent:true},
      brain:{rangeMin:0, rangeMax:15, dodge:false, rules:[{ability:'dawn', target:'self'}]}}],
    skills: [{id:'dawn', name:'Daybreak', target:'self', cooldownTicks:400, windupTicks:40,
      fx:{cast:'sun', release:'sun'}, effects:[{type:'heal', on:'caster', amount:1}]}],
  },
  targets:{mythicMobs:{'x-model-fx':true, accept:[
    {feature:'mm.cast_pipeline', action:'approximate', reason:'Use the MM busy aura and delayed release'},
    {feature:'mm.model_fx', action:'approximate', reason:'Stationary effect at the caster position when each stage fires'},
  ]}},
})
