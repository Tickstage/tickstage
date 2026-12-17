import { curve, ease, follow, lerp, progress, TAU, timeline, trail, type ModelWriter, type Vec3 } from '#stage'
import { arm, folded, links, sides, tailRest } from './frame.ts'

// 20 tick/s。演出从半个呼吸周期开始，独立动作则从各自的第零帧开始。
export const score = timeline({
  start: 0, takeoff: 24, jump: 36, fly: 56, attack: 104, bite: 122,
  land: 152, contact: 170, rest: 184, end: 208,
})
const { start, takeoff, jump, fly, attack, bite, land, contact, rest, end } = score.marks
const ramp = (t: number, a: number, b: number) => progress(t, a, b, ease.inOutSine)
const envelope = (t: number, a: number, b: number, c: number, d: number) =>
  ramp(t, a, b) - ramp(t, c, d)
const arc = (...points: [number, number][]) =>
  curve(points.map(([t, v]) => [t, v, ease.inOutSine]))
const lift = curve([
  [jump, 0, ease.outQuad], [fly, 26, ease.inOutSine], [fly+30, 30, ease.inOutSine],
  [attack, 26, ease.inOutSine], [bite-7, 32, ease.inOutSine], [bite, 17, ease.inOutSine],
  [bite+16, 28, ease.inOutSine], [land, 26, ease.inQuad], [contact, 0],
])
const advance = arc([jump, 0], [fly, 4], [attack, 8], [bite-7, 3], [bite, 19], [land, 10], [contact, 12])
const crouch = arc([takeoff, 0], [jump-4, -4], [jump, 1], [jump+5, 0], [contact-6, 0],
  [contact, 1], [contact+4, -4], [rest-5, .65], [rest, 0])
const recoil = arc([attack, 0], [bite-6, 1], [bite, -1], [bite+6, .3], [bite+16, 0])
const gape = arc([attack+4, 0], [bite-4, 43], [bite-2, 39], [bite, 0], [bite+4, 9], [bite+12, 0])
const bank = arc([fly, 0], [fly+12, 11], [fly+32, -13], [attack, 0], [bite-7, 14], [bite+2, -8], [bite+16, 0])
// 第一记下压紧跟蹬地，最后一次回拍在爪着地前完成。
const flare = arc([takeoff, 0], [jump-2, 1], [jump+6, 0], [land+5, 0], [contact, 1], [rest, 0])

// 预跑一周，让弹簧和末节尾刃在循环接缝处也有速度。横摆 48 刻，拍翼 16 刻。
const period = 48
const warm = period
const wave = (t: number) => TAU * t / period
const sweep = follow(t => 6 * Math.sin(wave(t)), warm + period, { period: 14, damping: .65 })
const pitch = follow(t => 2.5 * Math.cos(wave(t) * 3), warm + period, { period: 10 })
const tailWave = trail(t => [pitch(t), sweep(t)], links, 2)
const cycle = (time: number) => tailWave(warm + (time % period + period) % period)
const lash = trail(follow(t => recoil(t) * 7, end, { period: 10, damping: .6 }), links, 1.5)

// 由踝点反求髋、膝，再抵消脚掌的合成俯仰。蓄力和着地时脚爪保持贴地。
function leg(height: number, stride: number, raise: number, tuck: number) {
  const y = 13 + height - raise, z = 1 + stride
  const a = Math.hypot(7, 5), b = Math.hypot(6, 4), d = Math.hypot(y, z)
  const offset = (u: number, v: number) => Math.acos((u*u + d*d - v*v) / (2*u*d))
  const hip = Math.atan2(5, 7) - Math.atan2(z, y) - offset(a, b)
  const knee = Math.atan2(-4, 6) - Math.atan2(z, y) + offset(b, a)
  const degrees = 360 / TAU
  return [lerp(hip*degrees, 91, tuck), lerp((knee-hip)*degrees, -34, tuck), lerp(-knee*degrees, 64, tuck)]
}

type Pose = Record<string, Vec3>
type Mode = 'show' | 'walk' | 'death'
function pose(t: number, mode: Mode): Pose {
  const stride = mode === 'walk' ? 3.7 : 0
  const step = stride ? TAU * t / 24 : 0
  const fall = mode === 'death' ? ramp(t, 3, 20) : 0
  const air = envelope(t, jump, fly-4, land+4, contact)
  const open = envelope(t, takeoff+1, jump, contact, rest)
  const tuck = envelope(t, jump+1, jump+12, land+5, contact-2)
  // 起飞与着陆各用相邻的呼吸相位，呼吸权重归零后才切换相位。
  let idleTime = t < fly ? t-takeoff : t-rest
  if (mode === 'walk') idleTime = 2*t
  if (mode === 'death') idleTime = Math.min(t, 20)
  const beat = wave(t-fly)*3
  const glide = envelope(t, fly+11, fly+18, fly+27, fly+34)
  const breath = mode === 'show' ? Math.sin(wave(idleTime))*(1-air) : 0
  const height = crouch(t) + air * (1-glide) * 1.9 * Math.sin(beat-1) - Math.sin(step)**2 - fall*5.5
  const lean = 3*breath + air*(6+3*(1-glide)*Math.cos(beat)) - flare(t)*12 - 13*recoil(t) + 14*fall
  const look = 9*breath - .75*bank(t) + 5*Math.sin(step)
  const bones: Pose = {
    pelvis: [0, height, -4*recoil(t)],
    chest: [lean, .4*look, bank(t)+3*Math.sin(step)+fall*11],
    neck: [16*air-26*recoil(t)-breath*5+fall*16, look, -.5*bank(t)],
    skull: [-15*air+32*recoil(t)+breath*4-18*fall, .5*look, -look*.5],
    jaw: [gape(t)+(1-air)*(3+breath*2)+fall*9, 0, 0],
  }

  // 肩先压下，肘尖晚两刻翻转。滑翔时肘部舒展，翼片转平。
  const up = envelope(t, takeoff+2, jump-2, jump+1, jump+6)
  const shoulder = lerp(18+29*Math.cos(beat)+flare(t)*25+recoil(t)*11, 62, up)
  const tip = lerp(-4+35*Math.cos(beat-TAU/8)+flare(t)*18+recoil(t)*20, 31, up)
  const armAngle = lerp(shoulder, 12, glide)
  const elbowAngle = lerp(tip, 3, glide) - armAngle
  const vaneAngle = lerp(64+17*Math.sin(beat-.8), 78, glide)
  for (const s of sides) {
    const p = arm(s)
    const [hip, shin, foot] = leg(height, -stride*s*Math.cos(step),
      2.6*Math.max(0, s*Math.sin(step)), tuck)
    bones[p+'_hip'] = [hip, 0, 0]
    bones[p+'_shin'] = [shin, 0, 0]
    bones[p+'_foot'] = [foot, 0, 0]

    const sweepAngle = lerp(-4, 1, glide)
    const rake = lerp(11-7*Math.sin(beat)-recoil(t)*15, 8, glide)
    bones[p] = [0, s*open*(sweepAngle-folded.sweep),
      s*lerp(2*breath+fall*11, armAngle-folded.shoulder, open)]
    bones[p+'_spar'] = [0, s*(open*(rake-folded.rake)-fall*12),
      s*lerp(-breath+fall*6, elbowAngle-folded.elbow, open)]
    bones[p+'_vanes'] = [open*(vaneAngle-folded.vanes), 0, 0]
  }

  // 咬击反冲沿尾链传递，进入着陆动作前消退，允许攻击后直接接飞行循环。
  const ground = cycle(idleTime), flying = cycle(t-fly)
  const snap = lash(t).map(v => v*(1-ramp(t, land-8, land)))
  for (let i = 0; i < links; i++) {
    const [x, y] = tailRest(i)
    bones['tail'+i] = [
      lerp(ground[i][0]*.22, flying[i][0]-x, air) - (i ? 0 : lean) + .5*snap[i],
      lerp(ground[i][1]*.7, flying[i][1]-y, air) + snap[i] - .16*bank(t) + fall*6,
      0,
    ]
  }
  return bones
}

export function animate(m: ModelWriter) {
  function clip(id: string, from: number, to: number, loop = false, mode: Mode = 'show') {
    const duration = to-from
    const track = m.clip(id, duration, { loop })
    const poses = Array.from({ length: duration+1 }, (_, tick) => pose(from+tick, mode))
    // 只在演出中烘焙世界位移。插件可以独立驱动实体升降和前移。
    if (id === 'show') track.sample('route', 'position', [0, duration], 1, t => [0, lift(t), advance(t)])
    for (const name of Object.keys(poses[0])) {
      // 在千分度/千分像素精度下只删共线中间键，保留每次变速及首尾帧。
      const values = poses.map(p => p[name].map(v => Math.round(v*1000)))
      const keys: [number, Vec3][] = []
      values.forEach((v, t) => {
        if (t && t < duration && v.every((n, i) => 2*n === values[t-1][i]+values[t+1][i])) return
        keys.push([t, v.map(n => n/1000) as Vec3])
      })
      track.track(name, name === 'pelvis' ? 'position' : 'rotation', keys)
    }
  }
  clip('idle', takeoff-period, takeoff, true)
  clip('walk', 0, 24, true, 'walk')
  clip('death', 0, 24, false, 'death')
  clip('takeoff', takeoff, fly)
  clip('fly', fly, attack, true)
  clip('attack', attack, land)
  clip('land', land, rest)
  clip('show', start, end)
}
