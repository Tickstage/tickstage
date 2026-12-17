import { add, len, lerp3, model, sub, timeline, type Vec3 } from '#stage'
import { effect, origin, ring, shot, star, unit } from './stagecraft.ts'

const { charge, relay, crest, strike, echo, end } = timeline({
  charge: 13, relay: 28, crest: 43, strike: 58, echo: 76, end: 112,
}).marks
const hits = [charge, relay, crest, strike]
const poles: Vec3[] = [[-62, 82, -18], [-24, 31, 12], [16, 79, -12], [59, 39, 8]]
const ultraviolet = '#6333ff', blue = '#307aff', frost = '#9afaff', gold = '#ffbd47'

// 折点沿主方向推进，横向交错回折。分岔直接从同一个折点向外生长。
function channel(a: Vec3, b: Vec3, side: number) {
  const [x, y] = sub(b, a)
  return [0, 4, -6, 9, -3, 5, -4, 0].map((d, j) => {
    const u = [0, .22, .32, .48, .55, .77, .8, 1][j]
    const k = side * d / Math.hypot(x, y)
    return add(lerp3(a, b, u), [-k * y, k * x, d * .52])
  })
}

const asset = model('lightning', m => {
  const c = m.clip('cast', end)
  // 将局部 +X 指向下个折点，保持整段长度，只让截面随电流脉冲起伏。
  function bolt(id: string, points: Vec3[], start: number, back: number, branch = false) {
    for (let j = 0; j < points.length - 1; j++) {
      const a = points[j], b = points[j + 1], delta = sub(b, a)
      const [x, y, z] = delta, length = len(delta) + .75
      const degrees = 180 / Math.PI
      const part = id + '_' + j
      const wire = m.bone(part, { origin: a, rotation: [0, -Math.asin(z / len(delta)) * degrees, Math.atan2(y, x) * degrees] })
      const center = add(a, [length / 2 - .35, 0, 0])
      wire.box('aura', { center, size: [length, 3.4, 1.2], paint: branch ? ultraviolet : blue })
      wire.box('arc', { center, size: [length, 2, 1.7], paint: branch ? blue : frost })
      wire.box('filament', { center, size: [length, .92, 2.2], paint: branch ? frost : '#ffffff' })
      const t = start + j, r = back - j
      const width = (v: number): Vec3 => {
        const w = v * (branch ? .76 - j * .2 : 1.18)
        return [1, w, w]
      }
      c.track(part, 'scale', [
        [t, unit(0)], [t + 1, width(1.1)], [t + 4, width(.38)], [t + 7, width(1.35)],
        [t + 10, width(.72)], [t + 16, width(branch ? .5 : .62)], [r, width(.71)], [r + 1, width(1.48)],
        [r + 4, width(.72)], [r + 10, unit(0)],
      ])
    }
  }
  for (let i = 0; i < poles.length; i++) {
    const p = poles[i], t = hits[i], flash = echo + (3 - i) * 7
    const dial = 'pole' + i, core = 'core' + i, wave = 'impact' + i
    const b = m.bone(dial, { origin: p })
    ring(b, 'orbit', p, 8, .78, 1, [ultraviolet, blue, frost, ''])
    ring(b, 'prong', p, 9, 5, 2, [gold, '', '', ''], 'xy', .57)
    b.box('seed', { center: p, rotation: [0, 0, 45], size: [4.8, 4.8, 4], paint: ultraviolet })
    b.box('spark', { center: p, rotation: [0, 0, 45], size: [3, 3, 5], paint: frost })
    c.track(dial, 'rotation', [[2, origin], [t, [0, 0, t * 2]], [t + 9, [0, 0, t * 2 + 119]], [end, [0, 0, 330]]])
    c.track(dial, 'scale', [[2, unit(.54)], [t - 6, unit(.76)], [t, unit(1.4)],
      [t + 5, unit(.88)], [flash, unit(1.08)], [flash + 13, unit(0)]])
    star(m.bone(core, { origin: p }), 'flare', p, i === 3 ? 55 : 41, gold)
    c.track(core, 'rotation', [[t, [0, 0, -13]], [flash + 9, [0, 0, 58]]])
    c.track(core, 'scale', [[t - 4, unit(0)], [t, unit(1)], [t + 4, unit(.3)], [t + 7, unit(.63)],
      [t + 10, unit(.16)], [flash - 3, unit(.22)], [flash, unit(.95)], [flash + 10, unit(0)]])
    const shock = m.bone(wave, { origin: p })
    ring(shock, 'shock', p, 16, .65, .8, [frost, blue, '', gold], 'xy', .18)
    ring(shock, 'spray', p, 20, 5, 1, ['', frost, '', ultraviolet], 'xy', .85)
    for (let j = 0; j < 16; j++) shock.box('ion' + j, {
      center: add(p, [0, 12 + j % 3 * 5, j % 5 * 2 - 4]), rotation: [0, 0, j * 22.5],
      size: [.7, 1 + j % 4, .8], paint: j % 3 ? frost : gold,
    })
    c.track(wave, 'scale', [[t, unit(0)], [t + 6, unit(1)], [t + 12, unit(1.21)], [t + 16, unit(0)]])
    c.track(wave, 'rotation', [[t, origin], [t + 16, [0, 0, 70]]])
    if (!i) continue
    const sign = i % 2 ? 1 : -1
    const path = channel(poles[i - 1], p, sign)
    const back = flash + 6
    bolt('link' + i, path, t - 7, back)
    for (const j of [2, 5]) {
      const a = path[j], side = j === 2 ? -1 : 1
      const fork = [[0, 0, 0], [13, 4, -6], [10, 10, -8], [21, 17, -15]]
        .map(([x, y, z]) => add(a, [side * x, sign * side * y, side * z]))
      bolt('fork' + i + '_' + j, fork, t - 7 + j, back - j + 3, true)
    }
  }
}, { effectOnly: true })

const center: Vec3 = [0, 3.5, 0]
export const lightning = effect(asset, '连锁闪电 · 惊弦', end, '#100927', {
  storm: shot(center, 42, [0, [0, 3.5, 11.9]]),
  ridge: shot(center, 45, [0, [-5.4, 7.2, 11.5]]),
  summit: shot(center, 43, [0, [1, 12, 8.3]]),
  returnstroke: shot(center, 42, [0, [-4.5, 4.7, 11.6]], [23, [-2, 4.2, 12.8]],
    [36, [0, 3.7, 12.4]], [57, [3.1, 4.2, 12.6]], [67, [3.6, 5, 13.2]],
    [76, [1, 4, 12.6]], [93, [-2, 4.9, 11.4]], [111, [-4.1, 5, 8.5], 39, [-2.4, 4.4, -.6]]),
})
