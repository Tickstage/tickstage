import { model, type Vec3 } from '#stage'
import { parts, type Paint } from './materials.ts'
import { impact } from './timing.ts'

const pos = 'position',
  rot = 'rotation',
  sc = 'scale'
// 原分镜使用 30 tick。22 tick 的蓄力提前一帧落位，让冲击前仍有停顿。
function beat(t: number) {
  return t === 22 ? Math.floor((t * impact) / 30) : Math.round((t * impact) / 30)
}
export const keeper = model(
  'keeper',
  (m) => {
    const bone = parts(m),
      anim = (name: string, ticks: number, loop = false) => m.clip(name, ticks, { loop })
    const idle = anim('idle', 64, true),
      cast = anim('cast', impact),
      dead = anim('dead', 24),
      relax = anim('resound', 12)

    const robe = bone('mantle', [0, 19, 0])
    robe('ink', 0, 13, 0, 13, 17, 11)
    robe('sea', 0, 12, 0, 16, 9, 13, 'cloth')
    robe('jade', 0, 7, 0, 19, 5, 15, 'cloth')
    robe('shade', 0, 4, 0, 21, 3, 17)
    robe('gold', 0, 5, 0, 21.5, 1, 17.5)
    robe('bronze', 0, 6, 0, 20, 1, 16)
    robe('sea', 0, 2, 0, 17, 2, 13)
    robe('spray', 0, 1, 0, 15, 0.6, 11)
    robe('rust', 0, 18, 0, 17, 3, 14)
    robe('gold', 0, 19.5, 0, 18, 1, 15)
    robe('gold', 0, 16, 0, 18, 1.2, 15)
    for (let s of [-1, 1]) {
      robe('bronze', s * 6, 12, 6.8, 1.2, 7, 1)
      robe('copper', s * 7.5, 7.6, 7.7, 1.5, 4, 1.1)
      robe('gleam', s * 6, 14, 7.5, 1.5, 1.5, 1)
      robe('shade', s * 6.2, 9, -7.8, 4, 13, 1, 'cloth')
      robe('gold', s * 6.2, 3, -7.9, 4, 1.5, 1.2)
    }
    robe('shade', 0, 10, 8, 6, 14, 1.2, 'ribbon')
    robe('gold', 0, 4, 8.8, 6, 1, 1.2)
    robe('gold', 0, 2.5, 8.8, 3, 2, 1.2)
    const torso = bone('tower', [0, 20, 0], 'mantle')
    torso('abyss', 0, 27, 0, 16, 14, 12, 'cloth')
    torso('sea', 0, 30, 0, 21, 9, 13)
    torso('ink', 0, 27, 6.5, 10, 13, 1)
    torso('bronze', 0, 34, 0, 22, 3, 14)
    torso('gold', 0, 35.5, 0, 24, 1.2, 15)
    torso('rust', 0, 33, 7.2, 15, 2, 1)
    torso('red', 0, 33, 7.95, 5, 2.5, 1)
    torso('gleam', 0, 33, 8.6, 2, 2, 0.6)
    for (let s of [-1, 1]) {
      torso('rust', s * 6.6, 26.3, 6, 3.1, 13, 3)
      torso('copper', s * 6.6, 26.3, 7.8, 2.2, 12, 1)
      for (let y of [21, 31]) torso('gold', s * 6.6, y, 7.9, 3.6, 2, 2)
      torso('gold', s * 4, 31, 7.2, 3, 2, 1)
      torso('patina', s * 9.2, 28, -5, 3, 8, 5)
    }
    torso('rust', 0, 27, -6.5, 13, 13, 2, 'metal')
    torso('bronze', 0, 27, -7.5, 11, 11, 1.5, 'metal')
    torso('ink', 0, 27, -8.4, 8, 8, 1, 'ribbon')
    const pend = bone('heart', [0, 32, 8], 'tower')
    pend('gold', 0, 28, 8, 1.3, 8, 1.3)
    pend('bronze', 0, 24.5, 8, 5, 5, 2)
    pend('gold', 0, 24.5, 8.4, 6.5, 3, 2)
    pend('gleam', 0, 24.5, 8.5, 3, 6.5, 2)
    pend('spray', 0, 24.5, 9.6, 3.2, 3.2, 1)
    pend('ice', 0, 24.5, 10.2, 1.6, 1.6, 0.7)
    const head = bone('beacon', [0, 36, 0], 'tower')
    head('shade', 0, 41.5, 0, 15, 12, 12)
    head('bronze', 0, 41.5, 0, 13, 15, 13)
    head('copper', 0, 41.5, 0, 17, 9, 11, 'metal')
    head('gold', 0, 41.5, 6, 15, 11, 2)
    head('gleam', 0, 41.5, 6, 11, 15, 2)
    head('ink', 0, 41.5, 7, 12, 10, 1)
    head('ink', 0, 41.5, 7, 9, 12, 1)
    head('sea', 0, 41.5, 7.5, 8, 8, 0.4)
    head('ink', 0, 41.5, 8, 10, 4, 1)
    for (let s of [-1, 1]) {
      head('spray', s * 2.7, 41.6, 8.6, 2.6, 2.8, 0.8)
      head('ice', s * 2.4, 41.8, 9, 1.4, 2, 0.5)
      head('gold', s * 5.8, 41.5, 8, 1.3, 1.3, 0.8)
      head('gold', 0, 41.5 + s * 5.4, 8, 1.4, 1.8, 0.9)
      head('rust', s * 9, 43, 0, 2, 8, 6)
      head('gold', s * 9, 46, 0, 2.3, 4, 4)
      head('gleam', s * 9, 49, 0, 1.5, 3, 2)
    }
    for (let s of [-1, 1]) {
      for (let i = 0; i < 2; i++) head('gleam', s * (i ? 4.9 : 3.2), 45.7 - i * 1.8, 8.4, 1, 1.2, 0.7)
      head('bronze', s * 3.7, 37.7, 8.3, 1.2, 1.3, 0.5)
      head('copper', s * 8, 41.7, -0.4, 2.7, 5, 5, 'metal')
      head('gold', s * 9.5, 41.7, -0.4, 1, 3, 3)
      head('spray', s * 10, 41.7, -0.4, 0.7, 1.6, 1.6)
    }
    head('gold', 0, 39.4, 8.3, 1.2, 1.7, 1)
    head('copper', 0, 38.7, 8.3, 2.5, 0.7, 1)
    head('rust', 0, 48, 0, 17, 1.5, 15)
    head('gold', 0, 49, 0, 19, 1, 16)
    head('jade', 0, 50.5, 0, 15, 2, 13, 'metal')
    head('sea', 0, 52, 0, 11, 1.5, 10)
    head('bronze', 0, 53, 0, 7, 1.5, 7)
    head('gold', 0, 54, 0, 4, 1.2, 4)
    head('spray', 0, 56, 0, 2.6, 3, 2.6)
    head('gleam', 0, 58, 0, 3, 1.3, 3)
    head('copper', 0, 59, 0, 1.1, 2, 1.1)
    idle.sample('mantle', pos, [0, 64], 16, (t) => [0, t % 32 ? 1.4 : 0, 0])
    idle.track('tower', rot, [
      [0, [-2, 0, -1]],
      [32, [2, 0, 1]],
      [64, [-2, 0, -1]],
    ])
    idle.track('beacon', rot, [
      [0, [3, 9, 0]],
      [18, [0, 0, 2]],
      [36, [3, -9, 0]],
      [53, [0, 0, -2]],
      [64, [3, 9, 0]],
    ])
    idle.sample('heart', rot, [0, 64], 16, (t) => [0, 0, t % 32 ? 19 : -19])
    cast.track('mantle', pos, [
      [0, [0, 0, 0]],
      [beat(5), [0, -1, 0]],
      [beat(22), [0, 4, 0]],
      [beat(26), [0, 5, 0]],
      [impact, [0, 0, 0]],
    ])
    cast.track('tower', rot, [
      [0, [0, 0, 0]],
      [beat(8), [9, 0, 0]],
      [beat(25), [-14, 0, 0]],
      [impact, [12, 0, 0]],
    ])
    cast.track('beacon', rot, [
      [0, [0, 0, 0]],
      [beat(8), [10, 0, 0]],
      [beat(22), [-8, 0, 0]],
      [impact, [5, 0, 0]],
    ])
    cast.track('heart', sc, [
      [0, [1, 1, 1]],
      [beat(22), [1.23, 1.23, 1.23]],
      [impact, [1, 1, 1]],
    ])
    dead.track('mantle', pos, [
      [0, [0, 0, 0]],
      [4, [0, 2, 0]],
      [15, [0, -2, 0]],
      [24, [0, -2, 0]],
    ])
    dead.track('tower', rot, [
      [0, [13, 0, 4]],
      [4, [9, 0, 0]],
      [17, [22, 0, 4]],
      [24, [18, 0, 4]],
    ])
    dead.track('beacon', rot, [
      [0, [12, 0, 0]],
      [8, [9, 0, 0]],
      [17, [29, 0, 0]],
      [24, [24, 0, 0]],
    ])
    dead.track('heart', sc, [
      [0, [1, 1, 1]],
      [16, [0.1, 0.1, 0.1]],
      [24, [0.01, 0.01, 0.01]],
    ])
    for (let s of [-1, 1]) {
      let k = s == 1 ? 'east' : 'west',
        arm = bone('arm_' + k, [s * 12, 32, 0], 'tower')
      arm('shade', s * 13, 28, 0, 5, 10, 6)
      arm('rust', s * 13, 32, 0, 9, 6, 12)
      arm('gold', s * 13, 30, 0, 10, 1.5, 13)
      arm('copper', s * 13, 33, 0, 9.6, 4, 12.6, 'metal')
      arm('gold', s * 13, 35, 0, 8, 1, 11)
      arm('jade', s * 13, 36, 0, 6, 1.5, 8)
      arm('gleam', s * 13, 33, 6.5, 3.5, 3.5, 1)
      arm('sea', s * 13, 33, 7, 2, 2, 1)
      arm('spray', s * 13, 25, 0, 4, 3, 4)
      let fist = bone('fist_' + k, [s * 13, 24, 0], 'arm_' + k)
      fist('sea', s * 13, 20.5, 0, 7, 8, 8, 'cloth')
      fist('bronze', s * 13, 23, 0, 8, 2, 9)
      fist('gold', s * 13, 18, 0, 8, 1.3, 9)
      fist('rust', s * 13, 16, 0, 6, 3, 7)
      for (let i = -1; i <= 1; i++) fist('copper', s * 13 + i * 2.2, 14, 2, 1.8, 4 - Math.abs(i), 3)
      fist('gleam', s * 10, 15, 3.8, 2, 3, 2)
      idle.track('arm_' + k, rot, [
        [0, [-6, 0, s * 4]],
        [32, [-11, 0, s * 9]],
        [64, [-6, 0, s * 4]],
      ])
      cast.track('arm_' + k, rot, [
        [0, [-6, 0, s * 4]],
        [beat(6), [-14, 0, 0]],
        [beat(23), [-40, 0, s * 63]],
        [beat(27), [-48, 0, s * 68]],
        [impact, [-66, 0, s * 21]],
      ])
      cast.track('fist_' + k, rot, [
        [0, [0, 0, 0]],
        [beat(15), [-33, 0, 0]],
        [beat(26), [-46, 0, 0]],
        [impact, [-8, 0, 0]],
      ])
      relax.track('arm_' + k, rot, [
        [0, [-66, 0, s * 21]],
        [12, [-6, 0, s * 4]],
      ])
      dead.track('arm_' + k, rot, [
        [0, [-6, 0, s * 4]],
        [6, [-8, 0, s * 15]],
        [20, [8, 0, s * 4]],
        [24, [8, 0, s * 4]],
      ])
      for (let j = 0; j < 2; j++) {
        let name = (j ? 'tide_' : 'sun_') + k,
          x = s * (j ? 10 : 7),
          y = j ? 26 : 30,
          z = j ? -9 : -13
        let leaf = bone(name, [x, y, z], 'tower')
        let panel = (
          p: Paint,
          u: number,
          v: number,
          dz: number,
          w: number,
          h: number,
          d: number,
          stamp = 'plain',
        ) => leaf(p, x + s * u, y + v, z + dz, w, h, d, stamp)
        panel('rust', 0, 14, 0, 6, 25, 3)
        panel('bronze', 0, 16, 0, 9, 17, 2.7)
        panel('copper', 0, 16, 0, 10.6, 10, 2.2)
        panel('gold', 0, 25, 0, 6, 5, 2.6)
        panel('gleam', 0, 29, 0, 3, 4, 2)
        panel('gold', 0, 8, 0, 8.8, 1.2, 3)
        panel('jade', 0, 22, 0, 9.5, 1, 2.8)
        panel('fire', 0, 31.5, 0, 1.5, 2, 1.5)
        panel('gold', 0, 5, 0, 7.5, 1.8, 4)
        panel('shade', 0, 1, 0, 6, 6, 4)
        for (let side of [-1, 1]) {
          for (let u of [-3.8, 3.8]) panel('patina', u, 16, side * 1.6, 0.75, 10, 1)
          panel('gold', 0, 1, side * 2.2, 4, 4, 1)
          panel('jade', 0, 1, side * 2.85, 2, 2, 0.5)
          panel('gold', 0, 16, side * 1.55, 7, 17, 0.7)
          panel('copper', 0, 16, side * 2, 6, 16, 0.45, 'foil')
          panel('rust', 0, 16, side * 2.3, 3.2, 11, 0.45)
          panel('jade', 0, 16, side * 2.55, 2.6, 9, 0.35)
          panel('spray', 0, 16, side * 2.85, 1.4, 6, 0.3)
          panel('ice', 0, 16, side * 3.1, 2.8, 2, 0.3)
        }
        let shut = j ? 157 : 15,
          open = j ? 112 : 54,
          delay = beat(3) + (s > 0 ? 3 : 0) + j * 6
        const r = (tick: number, a: number): [number, Vec3] => [tick, [0, 0, -s * a]]
        idle.track(name, rot, [
          r(0, shut),
          r(16, shut + (j ? -3 : 3)),
          r(32, shut),
          r(48, shut + (j ? -3 : 3)),
          r(64, shut),
        ])
        cast.track(name, rot, [
          r(0, shut),
          r(delay, shut),
          r(delay + beat(8), open + (j ? -9 : 9)),
          r(delay + beat(11), open),
          r(beat(26), open),
          r(impact, open + (j ? 4 : -4)),
        ])
        relax.track(name, rot, [r(0, open + (j ? 4 : -4)), r(4, open), r(12, shut)])
        dead.track(name, rot, [
          r(0, j ? 127 : 152),
          r(4, j ? 128 : 146),
          r(15 + j * 2, j ? 154 : 170),
          r(20, j ? 149 : 167),
          r(24, j ? 151 : 169),
        ])
        dead.track(name, sc, [
          [0, [0.88, 0.88, 0.88]],
          [15, [0.78, 0.78, 0.78]],
          [24, [0.78, 0.78, 0.78]],
        ])
      }
    }
    const shelter = anim('shelter', 15),
      stutter = anim('stutter', 12)
    shelter.track('tower', rot, [
      [0, [0, 0, 0]],
      [7, [9, 0, 0]],
      [15, [12, 0, 0]],
    ])
    shelter.track('beacon', rot, [
      [0, [0, 0, 0]],
      [11, [24, 0, 0]],
      [15, [14, 0, 0]],
    ])
    shelter.track('heart', sc, [
      [0, [1, 1, 1]],
      [8, [1.3, 1.3, 1.3]],
      [15, [1, 1, 1]],
    ])
    stutter.track('tower', rot, [
      [0, [0, 0, 0]],
      [4, [-13, 18, 0]],
      [8, [9, -14, 0]],
      [12, [0, 0, 0]],
    ])
    stutter.track('mantle', pos, [
      [0, [0, 0, 0]],
      [4, [0, 2, 0]],
      [6, [0, 0, 0]],
      [9, [0, 3, 0]],
      [12, [0, 0, 0]],
    ])
    for (let s of [-1, 1]) {
      let k = s === 1 ? 'east' : 'west'
      shelter.track('arm_' + k, rot, [
        [0, [-6, 0, 4 * s]],
        [9, [-50, 0, -16 * s]],
        [15, [-56, 0, -19 * s]],
      ])
      shelter.track('fist_' + k, rot, [
        [0, [0, 0, 0]],
        [9, [-32, 0, -22 * s]],
        [15, [-45, 0, -25 * s]],
      ])
      shelter.track('sun_' + k, rot, [
        [0, [0, 0, -s * 15]],
        [10, [0, 0, -s * 5]],
        [15, [0, 0, -s * 6]],
      ])
      shelter.track('tide_' + k, rot, [
        [0, [0, 0, -s * 157]],
        [10, [0, 0, -s * 169]],
        [15, [0, 0, -s * 165]],
      ])
      let first = s === 1 ? 68 : 27,
        last = 95 - first
      stutter.track('arm_' + k, rot, [
        [0, [-6, 0, 4 * s]],
        [4, [-46, 0, first * s]],
        [9, [-46, 0, last * s]],
        [12, [-66, 0, 21 * s]],
      ])
      stutter.track('sun_' + k, rot, [
        [0, [0, 0, -s * 15]],
        [4, [0, 0, -s * first]],
        [9, [0, 0, -s * last]],
        [12, [0, 0, -s * 54]],
      ])
      stutter.track('tide_' + k, rot, [
        [0, [0, 0, -s * 157]],
        [4, [0, 0, -s * (180 - last)]],
        [9, [0, 0, -s * (180 - first)]],
        [12, [0, 0, -s * 112]],
      ])
    }
    const tidal = anim('tidal', 24)
    const b = bone('crest', [0, 9, 0], undefined, undefined, 0.2)
    b('sea', 0, 2, 0, 33, 4.5, 10)
    b('jade', 0, 4, 1, 31, 4, 7)
    b('spray', 0, 6, 1, 29, 3, 4)
    for (let i = -3; i <= 3; i++) {
      let h = 9 - Math.abs(i) * 1.5 + 2 * (i % 2)
      b('patina', 4 * i, h * 0.5, 4, 4, h, 4)
      b('ice', 4 * i, h, 5, 4, 1.8, 4)
      b('spray', 4 * i, h + 3, 6 + (i % 2), 1.6, 1.6, 1.6)
      b('jade', 4 * i, 0.8, -7, 3.5, 1.5, 5 + (i % 2) * 2)
    }
    // Water is stored inside the pedestal while stowed.
    let rails = bone('foam', [0, 9, 0], undefined, undefined, 0.2)
    for (let s of [-1, 1]) for (let i = 0; i < 8; i++) rails('spray', s * 16, 1, 5 + i * 4, 1.3, 1.3, 3)
    tidal.track('crest', pos, [
      [0, [0, 0, 0]],
      [3, [0, -9, 12]],
      [14, [0, -9, 18]],
      [19, [0, -9, 22]],
      [21, [0, -9, 45]],
      [23, [0, -9, 92]],
      [24, [0, -9, 142]],
    ])
    tidal.track('crest', sc, [
      [0, [0.02, 0.02, 0.02]],
      [3, [1, 1, 1]],
      [14, [5, 5, 5]],
      [22, [5, 5, 5]],
      [24, [5, 3, 5]],
    ])
    tidal.track('foam', pos, [
      [0, [0, 0, 0]],
      [3, [0, -9, 0]],
      [24, [0, -9, 0]],
    ])
    tidal.track('foam', sc, [
      [0, [0.02, 0.02, 0.02]],
      [3, [5, 5, 1]],
      [10, [5, 5, 21]],
      [24, [5, 5, 21]],
    ])
    tidal.track('tower', rot, [
      [0, [0, 0, 0]],
      [16, [12, 0, 0]],
      [22, [-17, 0, 0]],
      [24, [-15, 0, 0]],
    ])
    for (let s of [-1, 1]) {
      let k = s === 1 ? 'east' : 'west'
      tidal.track('arm_' + k, rot, [
        [0, [5, 0, s * 5]],
        [14, [18, 0, s * 52]],
        [21, [84, 0, s * 6]],
        [24, [84, 0, s * 6]],
      ])
      tidal.track('sun_' + k, rot, [
        [0, [0, 0, -s * 15]],
        [12, [0, 0, -s * 44]],
        [24, [0, 0, -s * 15]],
      ])
      tidal.track('tide_' + k, rot, [
        [0, [0, 0, -s * 157]],
        [14, [0, 0, -s * 137]],
        [24, [0, 0, -s * 154]],
      ])
    }
  },
  {
    forward: '+z',
    hitbox: { mode: 'explicit', width: 1.7, height: 3.55, eyeHeight: 2.6 },
    actions: {
      idle: { anim: 'idle', mode: 'loop' },
      cast: { anim: 'cast', mode: 'progress' },
      dead: { anim: 'dead', mode: 'hold' },
      recover: { anim: 'resound', mode: 'progress' },
      release: { anim: 'resound', mode: 'progress' },
    },
  },
)
