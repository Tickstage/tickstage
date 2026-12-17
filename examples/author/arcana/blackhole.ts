import { add, arcPath, ease, model, polar, progress, timeline, trail, type Vec3 } from '#stage'
import { blocks, effect, glide, origin, ring, shot, star, unit } from './stagecraft.ts'

const { open, feed, fall, flash, end } = timeline({ open: 21, feed: 71, fall: 88, flash: 93, end: 127 }).marks
const hub: Vec3 = [0, 56, 0]
const ink = '#03020a', grape = '#6b238f', rose = '#ff2871', red = '#fc442c'
const amber = '#ff962a', ivory = '#ffefa2', white = '#fffceb'

// 每条流束先在吸积盘外侧绕行，随后沿弧长加速沉入中心。尾迹复用此前的采样。
function stream(i: number) {
  const curve = arcPath(u => {
    const a = i * 2.4 - u * 7.9
    return polar(61 - 55 * u, a, (i % 2 ? -1 : 1) * (1 - u) * (24 + 7 * Math.sin(a)), hub)
  })
  const start = 3 + i * 6, stop = start + 40
  const pose = trail(t => curve.at(progress(t, start, stop, ease.inQuad)), 4, 1.6)
  return { start, stop, pose }
}

const asset = model('blackhole', m => {
  const c = m.clip('cast', end)
  // 分层切片接近球面，侧视依然能遮挡背面的吸积盘。
  const shadow = m.bone('shadow', { origin: hub })
  for (let y = -15; y <= 15; y += 2) {
    const r = Math.sqrt(16.2 ** 2 - y * y)
    for (let j = 0; j < 4; j++) shadow.box('slice' + (y + 15) + '_' + j, {
      center: add(hub, [0, y, 0]), rotation: [0, j * 22.5, 0], size: [r * .75, 2.05, r * 1.91], paint: ink,
    })
  }
  const halo = m.bone('halo', { origin: hub, parent: 'shadow' })
  c.track('halo', 'rotation', [[2, [-23, 0, 0]], [feed, [-12, 0, 0]], [fall, [-23, 0, 0]]])
  ring(halo, 'rim', hub, 16.9, 1.75, 3, [white, ivory, white, amber])
  ring(halo, 'corona', hub, 18.6, 1.7, 2.4, [red, amber, rose, red])
  c.track('shadow', 'scale', [[2, unit(.19)], [open, unit(1)], [feed, unit(1.14)], [fall - 4, unit(1.34)], [fall, unit(0)]])

  m.bone('plane', { origin: hub, rotation: [13, 0, 12] })
  // 内圈炽白且快，外圈冷却成断续的紫红色。所有角度均保留累计圈数。
  for (let i = 0; i < 3; i++) {
    const id = 'disk' + i, band = m.bone(id, { parent: 'plane', origin: hub })
    const colors = [[ivory, white, amber, ivory], [red, amber, rose, amber], [rose, grape, red, '']][i]
    const r = 21 + i * 6
    ring(band, 'disk', hub, r, 3.1 - i * .5, 1.2, colors, 'xz', i * .06)
    ring(band, 'lace', hub, r + 2.7, 1.1, 1.4, [colors[2], '', colors[0], colors[1]], 'xz', .1)
    for (let j = 0; j < 32; j++) {
      const radius = r + 3 + j % 12 * 1.53
      const angle = (j * 5 + i * 2) * Math.PI / 16
      band.box('cinder' + j, { center: polar(radius, angle, (j % 7 - 3) * 1.55, hub),
        size: unit(.55 + .23 * (j % 4)), paint: colors[j % 3] })
    }
    for (let j = 0; j < 16; j++) {
      const radius = r + 4 + j * 1.09
      band.box('wake' + j, { center: add(hub, [0, 1.3 * Math.sin(j), radius]),
        rotation: [0, (i * 5 - j) * 22.5, 0], size: [radius * (.36 - j * .015), 1, 1.65 - .064 * j],
        paint: colors[j % 3] })
    }
    c.track(id, 'rotation', [[2, origin], [feed, [0, 660 - i * 180, 0]], [fall, [0, 1050 - i * 220, 0]]])
    c.sample(id, 'scale', [2, fall], 2, t => unit((.1 + .9 * glide(t, 2 + i * 4, open + i * 5))
      * (1 + .08 * Math.sin(t * .22 + i)) * (1 - glide(t, feed + 5 - i * 2, fall))))
  }
  for (let i = 0; i < 8; i++) {
    const { start, stop, pose } = stream(i)
    for (let j = 0; j < 4; j++) {
      const id = 'ember' + i + '_' + j
      const b = m.bone(id, { origin })
      const w = 2.95 - .67 * j
      b.box('coal', { center: origin, size: [w, w, w * (1.3 + j)], paint: [ivory, amber, rose, grape][j] })
      if (!j) {
        b.box('spine', { center: origin, size: [w / 2, w / 2, 8], paint: white })
        b.box('glint', { center: origin, size: [.8, 6, .8], paint: ivory })
      }
      const from = start + j, to = stop + 2 * j
      c.sample(id, 'position', [from, to], 1, t => pose(t)[j].position)
      c.sample(id, 'rotation', [from, to], 2, t => pose(t)[j].rotation)
      c.track(id, 'scale', [[from, unit(0)], [from + 6, unit(1)], [to - 6, unit(1)], [to, unit(0)]])
    }
  }

  // 坍缩后短暂留黑，再以双向喷流、断环和径向碎片爆发。
  const jet = m.bone('jet', { origin: hub, rotation: [0, 0, 12] })
  star(jet, 'sun', hub, 53, amber)
  jet.box('beam', { center: hub, size: [1.2, 96, 1.2], paint: white })
  jet.box('horizon', { center: hub, size: [118, .9, 1], paint: ivory })
  c.track('jet', 'scale', [[flash - 3, unit(0)], [flash, unit(1)], [flash + 4, unit(.46)],
    [flash + 7, unit(.65)], [end - 6, unit(0)]])
  for (let i = 0; i < 2; i++) {
    const id = 'shock' + i, start = flash + i * 3
    const wave = m.bone(id, { origin: hub, rotation: [i ? 62 : 9, 0, 12] })
    ring(wave, 'shell', hub, 38, 1.2, 1.6, i ? [ivory, amber, red] : [rose, red, amber], 'xy', .09)
    c.track(id, 'scale', [[start, unit(0)], [start + 6, unit(.95)], [start + 15, unit(1.34)], [start + 23, unit(0)]])
    c.track(id, 'rotation', [[start, origin], [start + 23, [0, 0, i ? -102 : 95]]])
  }
  for (let i = 0; i < 16; i++) {
    const id = 'ray' + i, start = flash - 1 + i % 4, a = i * Math.PI / 8
    const b = m.bone(id, { origin, rotation: [0, 0, i * 22.5] })
    for (let j = 0; j < 5; j++) b.box('dust' + j, {
      center: [j % 2 * 3, -j * 5, j % 3 * 2], size: [1.25, j ? 2 : 8, 1.45],
      paint: [white, amber, red, rose, grape][j],
    })
    c.sample(id, 'position', [start, end - 1], 2, (_, u) => {
      const r = (44 + i % 3 * 6) * ease.outCubic(u)
      return add(hub, [-r * Math.sin(a), r * Math.cos(a), r * Math.sin(a * 3) * .44])
    })
    c.track(id, 'scale', [[start, unit(0)], [start + 5, unit(1)], [start + 14, unit(.84)], [end - 1, unit(0)]])
  }
}, { effectOnly: true })

const focus = blocks(hub)
export const blackhole = effect(asset, '引力黑洞 · 烬海', end, '#130923', {
  eclipse: shot(focus, 44, [0, [0, 4.1, 12]]),
  limb: shot(focus, 44, [0, [6, 6.7, 10.8]]),
  pole: shot(focus, 45, [0, [2.2, 14.8, 4]]),
  infall: shot(focus, 43, [0, [-1.7, 6.4, 7.1]], [16, [-3.6, 7.4, 11.6]], [30, [-3, 7, 10.5]], [52, [-1, 4, 9.2]],
    [71, [2, 4.2, 8.3]], [88, [3, 4.4, 7]], [96, [1, 5, 11.6]], [126, [-1, 5.3, 12.3]]),
})
