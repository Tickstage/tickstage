import { tile, type Tile, type ModelWriter, type Vec3 } from '#stage'
const color = {
  ink: '#132130',
  abyss: '#172c37',
  sea: '#21515a',
  jade: '#30877e',
  patina: '#56b993',
  spray: '#97ffde',
  ice: '#eefff1',
  rust: '#73372d',
  shade: '#482530',
  bronze: '#b05c35',
  copper: '#df7941',
  gold: '#fcb953',
  gleam: '#ffdd86',
  fire: '#fff2a2',
  red: '#e54a34',
}
export type Paint = keyof typeof color
function noise(x: number, y: number, k: number) {
  let h = Math.imul(x + 1023, 6091) ^ Math.imul(y + 811, 85811) ^ Math.imul(k + 17, 934127)
  h = Math.imul(h ^ (h >>> 16), 0x21f0aaad)
  h = Math.imul(h ^ (h >>> 15), 0x735a2d97)
  return ((h ^ (h >>> 15)) >>> 0) / 4294967296
}
const rgb = (paint: Paint) => [1, 3, 5].map((i) => parseInt(color[paint].slice(i, i + 2), 16))
function pigment(p: Paint, style: string, w: number, h: number, u: number, v: number, k: number) {
  const metal = ['bronze', 'gold', 'copper', 'gleam', 'rust'].includes(p)
  const enamel = ['jade', 'sea', 'abyss', 'shade', 'ink'].includes(p)
  const light = ['ice', 'fire', 'spray'].includes(p)
  const x = Math.min(u, w - 1 - u),
    y = Math.min(v, h - 1 - v)
  const e = Math.min(x, y),
    rand = noise(u, v, k),
    cloud = noise(u >> 1, v >> 1, k),
    large = noise(u >> 2, v >> 2, k)
  let shade = 1 + (cloud - 0.5) * 0.1 + (rand - 0.5) * 0.08
  let ink = p
  if (metal || enamel) {
    shade -= (v / Math.max(h - 1, 1)) * 0.17
    shade += 0.07
    if (w > 3 && h > 3) {
      if (e === 0) shade *= v === 0 ? 1.22 : u === 0 ? 1.06 : 0.66
      if (e === 1 && v !== 1) shade *= 0.89
      if (e === 1 && v === 1) shade *= 1.08
      if ((u === 1 || u === w - 2) && (v === 1 || v === h - 2) && metal && w >= 7 && h >= 5) ink = 'gleam'
    }
    if (metal) {
      if ((u + Math.floor(v * 0.36) + k) % 13 < 2) shade += 0.125
      if (large * 0.4 + cloud * 0.45 + rand * 0.15 > 0.76 && v > h * 0.38 && w > 5 && h > 3)
        ink = rand > 0.6 ? 'jade' : 'sea'
      if (rand > 0.983 && v > h * 0.25) shade *= 0.68
    }
    if (enamel && rand > 0.945 && h > 5) shade *= 1.34
    if (style === 'cloth' && w >= 6 && h > 3) {
      if (u % 5 === 3) shade *= 0.78
      if (v === h - 2 - Math.abs(2 - (u % 5))) ink = 'patina'
      if (v === 1 && w > 10) ink = 'jade'
    }
    if (style === 'ribbon' && w >= 5 && h > 5) {
      const a = Math.abs((w - 1) / 2 - u),
        b = Math.abs((h - 1) / 2 - v)
      if (Math.abs(a + b * 0.6 - w * 0.38) < 0.57) ink = 'gold'
      if (a < 0.9 && b < h * 0.28) ink = 'jade'
      if (a < 1.1 && b < 1) ink = 'spray'
      if (x === 0) ink = 'bronze'
    }
    if (style === 'foil' && h > 9) {
      if ((v + x) % 6 === 2) ink = 'gleam'
      if (x === 0 && v % 4 === 1) ink = 'gold'
    }
  } else if (light) shade = e === 0 ? 0.94 : 1.14
  const [r, g, b] = rgb(ink).map((c) => Math.min(255, Math.round(c * shade)))
  return [r, g, b, 255] as [number, number, number, number]
}

// 同材质、同分辨率共用纹样。图集布局、边缘扩展和编码由 SDK 完成。
export function parts(m: ModelWriter) {
  const textures = new Map<string, Tile>()
  function surface(p: Paint, style: string, w: number, h: number) {
    const id = [p, style, w, h].join('_')
    let pattern = textures.get(id)
    if (!pattern) {
      const seed = textures.size
      pattern = tile(id, [w, h], (u, v) => pigment(p, style, w, h, u, v, seed))
      textures.set(id, pattern)
    }
    return pattern
  }
  return (name: string, origin: Vec3, parent?: string, rotation?: Vec3, scale = 1) => {
    const bone = m.bone(name, { origin, parent, rotation })
    let index = 0
    return (p: Paint, x: number, y: number, z: number, w: number, h: number, d: number, style = 'plain') => {
      const size: Vec3 = [w * scale, h * scale, d * scale]
      const [a, b, c] = size.map((n) => Math.max(2, Math.round(n * 1.5)))
      const cap = surface(p, style, a, c),
        side = surface(p, style, c, b)
      const center: Vec3 = [x * scale, y * scale, z * scale]
      // 收纳状态的浪头和水轨按局部坐标绘制，展开由 tidal 驱动。
      if (scale !== 1) for (let i = 0; i < 3; i++) center[i] += origin[i]
      bone.box(p + '_' + style + '_' + index++, {
        center,
        size,
        paint: surface(p, style, a, b),
        faces: { up: cap, down: cap, east: side, west: side },
      })
    }
  }
}
