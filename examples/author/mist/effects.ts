import { model, type ModelWriter, type ModelAsset, type ProjectOptions, type Vec3 } from '#stage'
import { parts } from './materials.ts'
import { marks, impact, guard, warning } from './timing.ts'
export const models: ModelAsset[] = []
export const effects: NonNullable<ProjectOptions['fx']> = {}
function effect(id: string, durationTicks: number, draw: (m: ModelWriter) => void) {
  models.push(model(id, draw, { effectOnly: true }))
  effects[id] = {
    kind: 'model',
    bbmodel: 'models/' + id + '.bbmodel',
    durationTicks,
    anchor: { at: 'actor' },
    play: [{ animation: 'bloom', mode: 'once' }],
  }
}
function bloom(m: ModelWriter, n: number) {
  const clip = m.clip('bloom', n)
  const scale = (name: string, keys: [number, number][]) =>
    clip.track(
      name,
      'scale',
      keys.map(([t, v]) => [t, [v, v, v]]),
    )
  return { part: parts(m), scale, clip }
}
const rot = 'rotation',
  pos = 'position'
effect('noon', 48, (m) => {
  const dial = bloom(m, 48)
  dial.part('orbit', [0, 0, 0])
  dial.clip.track('orbit', rot, [
    [0, [0, 65, 0]],
    [2, [0, 65, 0]],
    [impact / 2, [0, 12, 0]],
    [Math.round(impact * 0.875), [0, 3, 0]],
    [impact, [0, 0, 0]],
    [impact + 8, [0, -19, 0]],
    [48, [0, -52, 0]],
  ])
  const paired = Number(marks) === 24
  const radius = Math.hypot(57 + 0.92 * 11.5, 0.92 * 14.5)
  const width = (29 * 12) / marks
  const rim = (Math.sqrt(radius ** 2 - ((0.92 * width) / 2) ** 2) - 57) / 0.92 - 0.5
  for (let i = 0; i < marks; i++) {
    const id = 'hour_' + i,
      angle = (i * 360) / marks,
      b = dial.part(id, [0, 0, 0], 'orbit', [0, -angle, 0])
    if (paired) {
      const long = i % 2 === 0,
        w = long ? 5.2 : 4.1
      b(long ? 'bronze' : 'sea', 0, 2, 0, w + 1, 1.8, long ? 17 : 8.5)
      b(long ? 'gold' : 'jade', 0, 3, 0, w, 1, long ? 16 : 7.5)
      b(long ? 'gleam' : 'spray', 0, 3.6, 0, w - 1.4, 0.7, long ? 14 : 6.5)
      b(long ? 'fire' : 'ice', 0, 4.2, 0, 1.1, 0.6, long ? 11 : 4)
      if (long) b('gold', 0, 3, -11.5, 2.1, 1.5, 2.1)
    } else {
      const major = i % 3 === 0,
        w = major ? 6 : 4
      b('bronze', 0, 2, 0, w + 1, 1.8, major ? 17 : 13)
      b('gold', 0, 3, 0, w, 1, major ? 16 : 12)
      b('fire', 0, 3.6, 0, w - 1.6, 0.7, major ? 13 : 9)
      b('ice', 0, 4.2, 0, 1.2, 0.6, major ? 11 : 7)
      b('spray', 0, 3, -10, 2.4, 2, 2.4)
      if (major) b('gold', 0, 3, -13, 1.4, 1.5, 1.4)
    }
    b('jade', 0, 1.8, rim, width, 0.7, 1)
    b('spray', 0, 2.3, rim, (26 * 12) / marks, 0.6, 0.8)
    b('gleam', 0, 1.7, -16, paired ? 8.5 : 18, 0.9, 0.85)
    const a = (angle * Math.PI) / 180,
      t = 2 + Math.floor((i * 12) / marks)
    const arrive = t + impact / 2 - 6,
      settle = Math.round((impact * 5) / 6)
    const p = (tt: number, r: number, y: number): [number, Vec3] => [tt, [-r * Math.sin(a), y, r * Math.cos(a)]]
    dial.clip.track(id, pos, [
      p(0, 7, 1),
      p(t, 7, 1),
      p(arrive, 52, 2),
      p(settle, 48, 0),
      p(impact - 2, 44, 2),
      p(impact, 51, 0),
      p(impact + 6, 57, 5),
      p(48, 68, 18),
    ])
    dial.scale(id, [
      [0, 0.005],
      [t, 0.005],
      [arrive, 1],
      [settle, 1],
      [impact - 2, 0.8],
      [impact, 1.16],
      [impact + 6, 0.92],
      [46, 0.05],
      [48, 0.005],
    ])
  }
})
effect('lamp', guard, (m) => {
  const ward = bloom(m, guard)
  ward.part('halo', [0, 0, 0])
  ward.clip.track('halo', rot, [
    [0, [0, 0, 0]],
    [2, [0, 0, 0]],
    [23, [0, -95, 0]],
    [guard - 7, [0, -190, 0]],
    [guard, [0, -225, 0]],
  ])
  ward.scale('halo', [
    [0, 0.01],
    [2, 0.01],
    [7, 1.1],
    [12, 1],
    [guard - 7, 1],
    [guard - 4, 1.12],
    [guard, 0.01],
  ])
  for (let i = 0; i < 6; i++) {
    let name = 'window_' + i,
      b = ward.part(name, [0, 0, 0], 'halo', [0, i * 60, 0])
    b('gold', 0, 6, 21, 22, 1.5, 1.5)
    b('fire', 0, 9, 21, 17, 0.8, 1.2)
    b('gold', 0, 30, 21, 22, 1.5, 1.5)
    b('gleam', 0, 27, 21, 17, 0.8, 1.2)
    b('gold', 0, 18, 21, 5, 13, 2.4)
    b('gold', 0, 18, 21, 9, 7, 2)
    b('spray', 0, 18, 21, 3, 9, 3)
    b('ice', 0, 18, 21, 6, 4, 3.5)
    b('gleam', 11, 18, 21, 0.9, 23, 0.9)
  }
})
effect('undertow', warning + 6, (m) => {
  const shock = bloom(m, warning + 6)
  shock.part('surge', [0, 0, 0])
  shock.scale('surge', [
    [0, 0.04],
    [2, 0.04],
    [warning - 4, 0.68],
    [warning, 1],
    [warning + 6, 1.15],
  ])
  shock.clip.track('surge', pos, [
    [0, [0, 1, 0]],
    [2, [0, 1, 0]],
    [warning, [0, 1, 0]],
    [warning + 6, [0, -10, 0]],
  ])
  for (let i = 0; i < 12; i++) {
    let b = shock.part('wave_' + i, [0, 0, 0], 'surge', [0, i * 30, 0])
    b('red', 0, 2, 65, 35, 3, 2.8)
    b('gold', 0, 4, 65, 30, 1.6, 2)
    b('fire', 0, 5, 65, 17, 1.5, 2)
    b('gleam', 0, 1, 57, 29, 1, 1)
  }
})
effect('breaker', 21, (m) => {
  const breaker = bloom(m, 21)
  breaker.part('froth', [0, 0, 0])
  breaker.clip.track('froth', rot, [
    [0, [0, 0, 0]],
    [2, [0, 0, 0]],
    [14, [0, -32, 0]],
    [21, [0, -56, 0]],
  ])
  for (let i = 0; i < 8; i++) {
    let id = 'drop_' + i,
      b = breaker.part(id, [0, 0, 0], 'froth', [0, i * 45, 0])
    b('jade', 0, 1, 13, 6, 2, 3)
    b('spray', 0, 3, 13, 4, 3 + (i % 3), 2)
    b('ice', 1, 6, 13, 1.5, 2, 1.5)
    b('ice', -2, 8 + (i % 3), 14, 1.3, 1.3, 1.3)
    breaker.scale(id, [
      [0, 0.01],
      [2, 0.01],
      [6 + (i % 3), 1.35],
      [14, 1],
      [18, 0.65],
      [21, 0.01],
    ])
    breaker.clip.track(id, pos, [
      [0, [0, 0, 0]],
      [2, [0, 0, 0]],
      [8 + (i % 3), [0, 3 + (i % 2), 0]],
      [21, [0, -2, 0]],
    ])
  }
})
