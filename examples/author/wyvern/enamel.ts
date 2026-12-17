import { tile } from '#stage'

// 阳面抛光、阴面氧化，左上铆钉和两处磕痕故意不做镜像。
function plate(id: string, [black, shade, base, light, rim]: string[]) {
  return tile(id, [16, 10], (x, y) => {
    if (!y || !x) return rim
    if (x === 15 || y === 9) return black
    if ((x === 2 && y === 2) || (x === 13 && y === 7)) return '#ffe7ad'
    if ((x === 3 && y === 3) || (y === 8 && x < 4) || (x === 10 && y < 3)) return shade
    if (x + y === 7 || y === 1) return light
    return y > 6 || x + y > 19 ? shade : base
  })
}

export const iron = plate('gunmetal', ['#0b1021','#14203a','#263952','#416080','#7395a8'])
export const shell = plate('cinnabar', ['#421735','#821939','#c73232','#fa5740','#ff9862'])
export const brass = plate('bronze', ['#582538','#a4492c','#ea9234','#ffce64','#fff0aa'])
export const bone = plate('ceramic', ['#603d42','#ac7960','#efc68e','#ffe7b3','#fffade'])
export const light = '#57fff5'
export const dark = '#0e1224'

export const bearing = tile('bearing', [16, 16], (x, y) => {
  const a = Math.abs(x - 7.5), b = Math.abs(y - 7.5)
  const r = Math.max(a, b, (a + b) * .72)
  if (r < 2) return '#fffee5'
  if (r < 3) return light
  if (r < 4 || r > 7) return dark
  if (a + b === 6 && a < 2) return '#fff9ca'
  if (a === b || (b < 1 && x > 8)) return '#783738'
  return x + y < 15 ? '#ffda76' : '#c76b2b'
})

// 每侧用一幅连续的翼面图。左舷有三道白色识别杠，右舷有断环日纹与缝补线。
export function sail(side: number) {
  return tile(side > 0 ? 'sun' : 'stripes', [66, 48], (x, y) => {
    const u = side > 0 ? x : 65 - x
    const edge = y + Math.floor(u / 4)
    const r = Math.abs(u - 28) + Math.abs(y - 15)
    if (side > 0) {
      if (r < 4 || (r >= 8 && r < 11 && (u > 26 || y < 19))) return '#fff0b2'
      if (u > 46 && y === 11 + u % 3) return '#202435'
    } else if (u > 14 && u < 42 && (u + y) % 9 < 4 && edge > 15 && edge < 25) return '#fff1bf'
    if (u % 11 === 0 || y === 0) return dark
    if (u % 11 === 1) return '#ffba53'
    if (edge < 11) return '#711d3c'
    if (edge < 26) return u % 11 < 5 ? '#ee3e35' : '#bd213a'
    if (edge < 29 || (edge > 37 && u % 11 === 3)) return '#ffd670'
    if (edge < 38) return '#ff7733'
    return u % 11 < 6 ? '#6d1938' : '#371e37'
  })
}

// 眼梢压暗，让狭长瞳孔在正面、侧面都能辨识。
export const lens = tile('lens', [12, 6], (x, y) => {
  if (!y || y === 5 || !x || x === 11) return dark
  if (x === 5 || x === 6) return y === 1 ? '#fffbd7' : '#123048'
  return x + y < 7 ? '#efffff' : y > 3 ? '#00a6b5' : light
})

export const kiln = tile('kiln', [8, 16], (x, y) => {
  if (x === 0 || x === 7 || y > 13) return dark
  if (y % 4 === 1) return '#075063'
  return x === 3 || x === 4 ? '#e3ffed' : light
})
