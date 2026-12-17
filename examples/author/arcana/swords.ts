import { add, ease, follow, lerp, model, progress, tile, timeline, type Vec3 } from '#stage'
import { blocks, effect, glide, origin, ring, shot, star, unit, type Bone } from './stagecraft.ts'

const { draw, lock, fire, hit, end } = timeline({ draw: 19, lock: 63, fire: 78, hit: 88, end: 123 }).marks
const hub: Vec3 = [0, 56, 0]
const target: Vec3 = [0, 56, 36]
const tilt = 40, tip = 20.15, pitch = tilt * Math.PI / 180
const gold = '#ffb74d', teal = '#20ded5', white = '#fffac5'
const steel = tile('river', [9, 36], (x, y) => {
  if (x === 4 || Math.abs(x - 4) + Math.abs(y - 6) === 2) return '#ffffff'
  if (!x || x === 8) return '#bcffff'
  return ['#13b8ca', '#55f6ec', '#117198', '#31dacd'][(x < 4 ? 0 : 2) + Number((x + y) % 15 < 3)]
})
const enamel = tile('reed', [9, 45], (x, y) => {
  const d = Math.abs(x - 4)
  if (d + Math.abs(y - 10) === 3 || y === 39 - d) return gold
  if (x === 4 && y > 10 && y < 34) return teal
  return ['#082541', '#12617c', '#309aa7', '#143858', '#0b1f39'][d]
})

function sword(b: Bone) {
  b.box('hilt', { center: [0, 4, 0], size: [1.6, 7, 1.7], paint: '#59203f' })
  for (let j = 0; j < 3; j++) b.box('wrap' + j, {
    center: [0, 2 + 1.55 * j, 0], size: [1.84, .62, 1.84], paint: gold,
  })
  b.box('pommel', { center: [0, 7.4, 0], origin: [0, 7.4, 0], rotation: [0, 0, 45], size: [2.5, 2.5, 2], paint: gold })
  b.box('pommelgem', { center: [0, 7.4, 0], size: [1.25, 1.25, 2.4], paint: teal })
  b.box('blade', { center: [0, -9, 0], size: [3.2, 17, 1], paint: teal, faces: { north: steel, south: steel } })
  b.box('point', { center: [0, -18, 0], size: [2, 2, .9], paint: '#adfffb' })
  b.box('edge', { center: [0, .65 - tip, 0], size: [.85, 1.3, .75], paint: '#ffffff' })
  for (const sign of [-1, 1]) {
    const center: Vec3 = [sign * 3.5, .65, 0]
    b.box(sign < 0 ? 'left' : 'right', { center, origin: center, rotation: [0, 0, sign * 22.5], size: [5.7, 1.45, 2.5], paint: gold })
    b.box(sign < 0 ? 'sun' : 'moon', { center: [sign * 5.6, 1.5, 0], size: [1.7, 1.7, 2.8], paint: white })
  }
  b.box('guard', { center: origin, size: [3.8, 3.8, 3.6], rotation: [0, 0, 45], paint: gold })
  b.box('jasper', { center: origin, size: [2.35, 2.35, 4], rotation: [0, 0, 45], paint: '#064060' })
  b.box('glint', { center: origin, size: [1.5, 1.5, 4.3], rotation: [0, 0, 45], paint: teal })
}

// 围绕中心顺序拔剑，随后每四把一组，从不同深度刺向前方同一点。
const spin = follow(t => 4 * Math.max(0, t - 2) - 2.6 * Math.max(0, t - 34) + 27 * glide(t, lock, fire), end, { period: 6 })
function stroke(i: number, t: number) {
  const start = draw + i * 3
  const pull = progress(t, start, start + 9, ease.outCubic)
  const delay = 3 * (i % 3)
  const travel = progress(t, fire + delay, hit + delay, ease.inQuad)
  const ready = glide(t, start + 10, start + 19)
  // 命中后以剑尖为缩放中心，剑柄沿原方向追至落点。
  const size = 1 - glide(t, hit + delay, hit + delay + 3)
  const radius = lerp(33 + 22 * pull - 17 * ready + 4 * glide(t, lock, fire), tip * size * Math.cos(pitch), travel)
  const z = lerp(4 * (i % 3 - 1) + 4 * ready, target[2] - tip * size * Math.sin(pitch), travel)
  return { radius, z, size }
}

const asset = model('swords', m => {
  const c = m.clip('cast', end)
  m.bone('wheel', { origin: hub })
  c.sample('wheel', 'rotation', [0, hit + 6], 1, t => [0, 0, spin(t)])
  for (let i = 0; i < 12; i++) {
    const start = draw + i * 3, impact = hit + 3 * (i % 3)
    const id = 'jian' + i, sheath = 'case' + i, parent = 'seat' + i
    m.bone(parent, { parent: 'wheel', origin: hub, rotation: [0, 0, i * 30] })
    const b = m.bone(sheath, { parent, origin })
    b.box('lacquer', { center: [0, -10.7, 0], size: [4, 19.5, 2.25], paint: '#13517a', faces: { south: enamel, north: enamel } })
    b.box('mouth', { center: [0, -1.8, 0], size: [4.5, 1.4, 2.7], paint: gold })
    b.box('cap', { center: [0, -20.3, 0], size: [3.6, 1.7, 2.4], paint: gold })
    c.sample(sheath, 'position', [start + 5, start + 12], 1, t => [0, hub[1] + 33 - 14 * glide(t, start + 5, start + 12), 4 * (i % 3 - 1)])
    c.sample(sheath, 'scale', [start + 6, start + 12], 1, t => unit(1 - glide(t, start + 6, start + 12)))
    sword(m.bone(id, { parent, origin }))
    c.sample(id, 'position', [start, impact + 3], 1, t => {
      const { radius, z } = stroke(i, t)
      return [0, hub[1] + radius, z]
    })
    c.sample(id, 'rotation', [lock, fire], 1, t => [-tilt * glide(t, lock, fire), 0, 0])
    c.sample(id, 'scale', [impact, impact + 3], 1, t => unit(stroke(i, t).size))

    // 剑穗出鞘时一闪，冲刺时沿剑脊拉长。碎金和绸带共用一个部件。
    const ribbon = 'ribbon' + i
    const tail = m.bone(ribbon, { parent: id, origin: [0, 8, 0] })
    tail.box('silk', { center: [0, 15, 0], size: [.8, 14, .8], paint: teal })
    tail.box('silkedge', { center: [1, 16, 0], size: [.42, 10, .5], paint: white })
    for (let j = 0; j < 4; j++) tail.box('bead' + j, {
      center: [j % 2 ? -.8 : .9, 23 + j * 2, j % 2], size: unit(1.2 - j * .2), paint: j % 2 ? gold : teal,
    })
    c.track(ribbon, 'scale', [[start, unit(0)], [start + 5, unit(.52)], [start + 12, unit(.14)],
      [fire - 2, unit(.14)], [impact - 3, [1, 1.5, 1]], [impact + 1, unit(0)]])
    c.track(ribbon, 'rotation', [[start, [0, 0, 20]], [start + 9, [0, 0, -72]], [fire, [0, 0, -12]], [impact, origin]])
  }
  const dial = m.bone('dial', { origin: hub })
  ring(dial, 'line', hub, 10, .7, .8, [gold, '#a15136'])
  ring(dial, 'mark', hub, 10, 2.8, 1.2, [white, '', gold, ''], 'xy', .8)
  star(dial, 'north', hub, 16, teal)
  c.sample('dial', 'rotation', [2, hit], 2, t => [0, 0, -2 * (t - 2)])
  c.sample('dial', 'scale', [0, hit], 1, t => unit((1 + .65 * glide(t, draw, lock)) * (1 - glide(t, fire, hit))))
  const light = m.bone('nova', { origin: target })
  star(light, 'sun', target, 74, gold)
  c.track('nova', 'scale', [[hit - 2, unit(0)], [hit, unit(.8)], [hit + 3, unit(.4)], [hit + 6, unit(1)], [end - 1, unit(0)]])
  c.sample('nova', 'rotation', [hit, end], 2, t => [0, 0, 23 + t * 2])
  // 命中后两拨断环飞散，单独收细每片，避免圆环停留到片尾。
  for (let i = 0; i < 16; i++) {
    const id = 'wave' + i, t = hit - 1 + i % 2 * 6
    const b = m.bone(id, { origin })
    b.box('rim', { center: origin, size: [13, 1, 1], paint: i % 2 ? gold : teal })
    b.box('tip', { center: [5, 0, 0], size: [4, 1.4, 1.4], paint: white })
    for (let j = 0; j < 6; j++) b.box('shard' + j, {
      center: [j * 4 - 10, (j * 13 + i * 7) % 23 - 11, (i * 5 + j * 3) % 15 - 7],
      size: [1.3 + j % 3, .85, 1], paint: [gold, white, teal][j % 3],
    })
    const angle = (u: number) => i * 22.5 + (i % 2 ? 1 : -1) * u * 54
    c.sample(id, 'position', [t, t + 24], 1, (_, u) => {
      const a = angle(u) * Math.PI / 180, r = 41 * ease.outCubic(u)
      return add(target, [-r * Math.sin(a), r * Math.cos(a), r * .35 * Math.cos(a + i % 2 * Math.PI)])
    })
    c.sample(id, 'rotation', [t, t + 24], 1, (_, u) => [0, 0, angle(u) + 55 * u * u])
    c.track(id, 'scale', [[t, unit(0)], [t + 5, unit(1)], [t + 14, unit(.8)], [t + 24, unit(0)]])
  }
}, { effectOnly: true })

const focus = blocks(hub)
export const swords = effect(asset, '十二剑 · 潮生', end, '#08172a', {
  court: shot(focus, 46, [0, [0, 3.5, 10.8]]),
  flank: shot(focus, 48, [0, [8.3, 6, 8.3]]),
  zenith: shot([0, 3.5, 1], 46, [0, [1.5, 13.8, 4.4]]),
  sortie: shot(focus, 46, [0, [-4.8, 4.8, 6.2]], [20, [-2.8, 4, 10.4]], [49, [0, 3.5, 10.8]],
    [65, [1.5, 3.9, 8.9]], [80, [6.8, 5, 7.8], 48, [0, 3.5, .5]],
    [91, [5.6, 4.4, 8.9], 48, [0, 3.5, 1.45]], [103, [3.8, 4.1, 10.3], 48, blocks(target)],
    [122, [2, 3.5, 10.6], 47, blocks(target)]),
})
