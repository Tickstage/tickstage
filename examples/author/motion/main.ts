import { type Camera, arcPath, bezier2, defineEffect, follow, hex, model, progress, project, scale, scene, timeline, trail } from '#stage'

// 飞鳐。整刻标记共用施法起点，模型用 16 单位/格，粒子用格。
const clock = timeline({ cast: 0, crest: 16, shield: 32, end: 44 })
const { cast, shield, end } = clock.marks
const route = arcPath(u => bezier2([-20, 14, -12], [-5, 52, 10], [20, 15, 9], u))
const flight = (t: number) => route.at(progress(t, cast, shield))
const flap = follow(t => 37 * Math.sin(t * Math.PI / 8), end, { period: 7 })
const sway = trail(follow(t => 16 * Math.sin(t * Math.PI / 10), end), 5, 1.5)

const ray = model('ray', m => {
  const body = m.bone('body', { origin: [0, 0, 0] })
  body.box('keel', { center: [0, 0, 0], size: [5, 3, 11], paint: '#157e9b' })
  body.box('spine', { center: [0, 1.5, 1], size: [1, 1, 9], paint: '#ffca64' })
  const clip = m.clip('glide', end)
  const span = clock.range('cast', 'end')
  clip.sample('body', 'position', span, 1, t => flight(t).position)
  clip.sample('body', 'rotation', span, 1, t => flight(t).rotation)
  for (const side of [-1, 1]) {
    const id = side < 0 ? 'left' : 'right'
    body.box(id, { center: [side * 2, 1.5, 4], size: [1.5, 1.5, 2], paint: '#fff4a5' })
    const wing = m.bone(id, { parent: 'body', origin: [side * 2, 0, 0] })
    for (let i = 0; i < 4; i++) wing.box('fin' + i, {
      center: [side * (3.5 + 3 * i), 0, -i], size: [3, 1.4, 10 - 2 * i],
      paint: ['#20b8cb', '#60e2de', '#baf9ec', '#ffca64'][i],
    })
    clip.sample(id, 'rotation', span, 1, t => [0, 0, side * flap(t)])
  }
  for (let i = 0; i < 5; i++) {
    const z = -5 - 3 * i
    m.bone('tail' + i, { parent: i ? 'tail' + (i - 1) : 'body', origin: [0, 0, z] })
      .box('link', { center: [0, 0, z - 1.5], size: [2 - i / 4, 1, 3], paint: i === 4 ? '#ffca64' : '#48d1d6' })
    clip.sample('tail' + i, 'rotation', span, 1, t => [0, sway(t)[i], 0])
  }
}, { effectOnly: true })

const camera: Camera = { eye: [4.4, 4.5, 3.8], target: [0, 1.05, 0], fov: 40 }
const wake = scene(defineEffect({
  id: 'wake', title: '流光', params: {}, durationTicks: end,
  build(s) {
    s.camera(camera)
    s.environment({ sky: hex('#10243b'), ground: hex('#0e1e2b'), groundHalfExtent: 0 })
    s.animate('trail', { start: cast, end: shield, keys: shield + 1, position: u => scale(route.at(u).position, 1 / 16),
      radius: 0.07, speed: 0.015, count: 5, size: 0.08, sizeEnd: 0.01, lifetime: 13, color: hex('#67e8fc') })
    for (const { tick } of clock.events(clock.marks.crest, end)) {
      s.burst({ start: tick, position: scale(flight(tick).position, 1 / 16), color: hex('#ffcf62'),
        count: 48, radius: 0.42, speed: 0.07, lifetime: 12, size: 0.1, sizeEnd: 0.01 })
    }
  },
})).bake() as object

export default project({
  id: 'motion', models: [ray], preview: { shots: { glide: { camera } } },
  fx: { flight: { kind: 'scene', base: 'fx/flight.json' } },
  files: { 'fx/flight.json': { ...wake, 'x-layers': [
    { kind: 'model', id: 'ray', model: '../models/ray.bbmodel', play: [{ animation: 'glide', mode: 'once' }] },
  ] } },
  combat: { skills: [{ id: 'guard', target: 'self', cooldownTicks: 80, windupTicks: shield - cast,
    recoveryTicks: end - shield, fx: { cast: 'flight' }, effects: [{ type: 'shield', on: 'caster', amount: 8, durationTicks: 60 }] }] },
})
