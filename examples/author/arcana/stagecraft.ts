import {
  add, defineEffect, ease, hex, optimizeModel, progress, scale, scene,
  type Camera, type ModelAsset, type ModelWriter, type Vec3,
} from '#stage'

export type Bone = ReturnType<ModelWriter['bone']>
export const origin: Vec3 = [0, 0, 0]
export const unit = (k: number): Vec3 => [k, k, k]
export const blocks = (v: Vec3) => scale(v, 1 / 16)
export const glide = (t: number, a: number, b: number) => progress(t, a, b, ease.inOutSine)

// 每段绕同一圆心转动。22.5° 的倍数经 optimizeModel 折回可合批的单轴角。
export function ring(b: Bone, name: string, center: Vec3, r: number, width: number,
  depth: number, palette: string[], plane: 'xy' | 'xz' = 'xy', gap = 0) {
  const flat = plane === 'xz'
  for (let i = 0; i < 16; i++) {
    const paint = palette[i % palette.length]
    if (!paint) continue
    const length = .398 * r * (1 - gap)
    b.box(name + i, {
      origin: center, center: add(center, flat ? [0, 0, r] : [0, r, 0]),
      rotation: flat ? [0, i * 22.5, 0] : [0, 0, i * 22.5],
      size: flat ? [length, depth, width] : [length, width, depth], paint,
    })
  }
}

export function star(b: Bone, id: string, center: Vec3, size: number, edge: string) {
  const ray = (name: string, w: number, h: number, z: number, paint: string, angle = 0) =>
    b.box(id + name, { center, origin: center, rotation: [0, 0, angle], size: scale([w, h, z], size), paint })
  ray('halo', .27, .27, .24, edge, 45)
  ray('long', .065, 1, .15, edge)
  ray('short', .78, .065, .16, edge)
  ray('beam', .034, .73, .26, '#ffffed')
  ray('cross', .58, .034, .27, '#ffffed')
  ray('heart', .14, .14, .29, '#ffffff', 45)
}

export function shot(target: Vec3, fov: number, ...path: [number, Vec3, number?, Vec3?][]): Camera {
  const keyframes = path.map(([tick, eye, angle, focus]) => ({ tick, eye, target: focus ?? target, fov: angle ?? fov }))
  return { eye: path[0][1], target, fov, ...(path.length > 1 && { keyframes }) }
}

export function effect(asset: ModelAsset, title: string, durationTicks: number, sky: string,
  cameras: Record<string, Camera>) {
  const { id } = asset
  const base = 'fx/' + id + '.json'
  const layer = { kind: 'model', id, model: '../models/' + id + '.bbmodel', play: [{ animation: 'cast', mode: 'once' }] }
  const data = scene(defineEffect({
    id, title, durationTicks, params: {},
    build(s) {
      s.camera(Object.values(cameras)[0])
      s.environment({ sky: hex(sky), ground: hex(sky), groundHalfExtent: 0, clouds: false })
    },
  })).bake(723) as object
  return {
    asset: optimizeModel(asset).model,
    fx: { [id]: { kind: 'scene' as const, base } },
    files: { [base]: { ...data, 'x-layers': [layer] } },
    shots: Object.fromEntries(Object.entries(cameras).map(([key, camera]) => [key, { camera }])),
  }
}
