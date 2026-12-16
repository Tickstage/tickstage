import type { Vec3 } from '#stage'
const camera = { mode: 'fixed', eye: [4, 80, 15], target: [0, 61.1, 0], fov: 51 }
const features: object[] = []
function fill(x: number, z: number, r: number, t: number, material: string, height = 64) {
  features.push({ kind: 'fill', min: [x, z], max: [r + 1, t + 1], height, material })
}
fill(-32, -32, 31, 31, 'water', 63)
for (let z = -11; z <= 10; z++) {
  let size = Math.round(Math.sqrt(121 - (z + 0.5) ** 2))
  fill(-size, z, size - 1, z, 'stone')
  if (Math.abs(z + 0.5) < 9.6) {
    let a = Math.round(Math.sqrt(9.6 ** 2 - (z + 0.5) ** 2))
    fill(-a, z, a - 1, z, 'tile')
  }
}
for (let i = 0; i < 12; i++) {
  let a = (Math.PI * i) / 6,
    x = Math.floor(10 * Math.sin(a) + 0.001),
    z = Math.floor(10 * Math.cos(a) + 0.001)
  fill(x, z, x, z, 'rune')
}
fill(-1, -1, 0, 0, 'rune')
for (let i = 0; i < 4; i++) {
  let x = i % 2 ? 1 : -1,
    z = i < 2 ? 1 : -1
  for (let [u, v] of [
    [5, 7],
    [6, 6],
    [7, 5],
    [8, 3],
    [3, 8],
  ]) {
    let a = x > 0 ? u : -u - 1,
      b = z > 0 ? v : -v - 1
    fill(a, b, a, b, 'wood')
  }
}
for (let s of [-1, 1]) {
  let x = s === 1 ? 0 : -1
  for (let z of [-10, 8]) fill(x, z, x, z + 1, 'wood')
  for (let r of [-10, 8]) fill(r, x, r + 1, x, 'wood')
}
for (let s of [-1, 1]) {
  fill(s * 12 - 1, -18, s * 12 + 1, 16, 'wood')
  for (let z of [-14, -9, -4, 1, 6, 11, 16]) fill(s * 12, z, s * 12, z, 'wood', 66)
}

for (let k of [-1, 1]) {
  for (let z of [-15, -5, 5, 15]) {
    let x = 12 * k
    fill(x - 1, z - 1, x + 1, z + 1, 'stone', 65)
    fill(x, z, x, z, 'wood', 67)
  }
  for (let [x, z, y] of [
    [19 * k, -22, 8],
    [26 * k, -8, 5],
    [13 * k, 24, 7],
  ]) {
    fill(x - 3, z - 3, x + 3, z + 3, 'stone', 64)
    fill(x - 2, z - 2, x + 2, z + 2, 'wood', 66)
    fill(x - 1, z - 1, x + 1, z + 1, 'tile', 64 + y)
    fill(x, z, x, z, 'rune', 66 + y)
  }
}
const marks: Record<string, object[]> = {}
for (let name of ['haze', 'haze#1', 'surf', 'toll', 'fade', 'clash', 'clash#1', 'ebb', 'ebb#1']) {
  marks[name] = [
    {
      kind: 'sparks',
      anchor: name.startsWith('haze') ? 'actorChest' : 'actorFeet',
      duration: 12,
      color: name.startsWith('clash') ? [1, 0.55, 0.15] : [0.32, 1, 0.9],
    },
  ]
}

const output = { width: 1280, height: 720, fps: 20 }
const shot = (eye: Vec3, target: Vec3, fov: number) => ({
  camera: { mode: 'fixed', eye, target, fov },
  particles: true,
  hud: false,
  output,
})
export const shots = {
  auto: { camera, output },
  portrait: shot([3.6, 67.5, 7.4], [0, 65.8, 0], 41),
  dial: shot([0.1, 76, 3], [0, 64.4, 0], 48),
}
export const stage = { features, floorDepth: 12, id: 'harbour' }
export const visuals = { fx: marks }
