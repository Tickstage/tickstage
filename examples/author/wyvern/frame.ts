import type { AtlasBox, ModelWriter, Paint, Vec3 } from '#stage'
import { bearing, bone, brass, dark, iron, kiln, lens, light, sail, shell } from './enamel.ts'

export const sides = [-1, 1]
export const arm = (s: number) => s < 0 ? 'port' : 'starboard'
export const links = 7
export const tailRest = (i: number): Vec3 => [i === 0 ? -15 : 4, i < 3 ? -5 : 15, 0]
export const folded = { shoulder: 62, elbow: -86, sweep: 19, rake: 35, vanes: 49 }

// 一律在绑定姿态下装配。默认绕零件本身旋转，铰链另传轴心。
function joint(m: ModelWriter, name: string, parent: string, origin: Vec3, rotation?: Vec3) {
  const group = m.bone(name, { parent, origin, rotation })
  return (id: string, center: Vec3, size: Vec3, paint: Paint, rotation?: Vec3,
          pivot = center, faces?: AtlasBox['faces']) =>
    group.box(id, { center, size, paint, rotation, origin: pivot, faces })
}

function skull(m: ModelWriter) {
  const neck = joint(m, 'neck', 'chest', [0, 19, 7])
  neck('pipe', [0,24,12], [7,7,16], iron, [-45,0,0])
  for (let i = 0; i < 3; i++) {
    neck('collar'+i, [0,21+i*3,9+i*3], [10-i,9-i,3.2], i === 1 ? brass : shell, [-45,0,0])
    neck('crest'+i, [0,26+i*3,5+i*3], [1.7,6,3], bone, [-45,0,0])
  }
  const head = joint(m, 'skull', 'neck', [0,29,17])
  head('brain', [0,29,20], [11,9,10], iron)
  head('crown', [0,33,21], [8,3,10], shell)
  head('forehead', [0,32,25], [4,3,8], brass, [22.5,0,0])
  head('muzzle', [0,29,28], [8,4,9], shell)
  head('beak', [0,28.6,32], [5.6,3,3], brass, [22.5,0,0])
  head('hook', [0,27.7,33.5], [2.6,3.3,2], bone, [-22.5,0,0])
  head('ridge', [0,35,19], [2,6,4], shell, [-45,0,0])
  const jaw = joint(m, 'jaw', 'skull', [0,26,21])
  jaw('chin', [0,24.9,26.5], [7,2.5,12], iron)
  jaw('kiln', [0,26.3,27], [5,.7,10], kiln)
  jaw('lip', [0,25,32], [6,2,2], brass)
  for (const s of sides) {
    const p = arm(s)
    head(p+'horn', [s*6,36,15], [3.2,3.4,13], bone, [45,0,0])
    head(p+'socket', [s*5,33.3,17.5], [4.2,4.3,5], brass, [45,0,0])
    head(p+'tip', [s*6,41.2,7], [1.9,2,10], brass, [22.5,0,0])
    head(p+'ear', [s*7,28,15], [2,4,11], shell, [0,-s*22.5,0])
    head(p+'optic', [s*4.9,30,24], [3.6,3.1,6], lens, [0,0,s*22.5])
    head(p+'cheek', [s*5.5,27.6,23], [2.1,2,7], brass, [0,0,s*22.5])
    head(p+'whisker', [s*8,26.4,18], [1.3,1.6,10], bone, [0,-s*22.5,0])
    head(p+'brow', [s*5,32,24], [4.8,2.1,8], shell, [0,0,s*22.5])
    head(p+'vent', [s*2.5,30.9,31.7], [1.6,1.1,2.6], dark, [22.5,0,0])
    head(p+'fang', [s*3.6,25.5,30], [1.2,4,1.6], bone, [-22.5,0,0])
    head(p+'hinge', [s*5.7,26.7,20], [2,5,5], brass, undefined, undefined, { east:bearing, west:bearing })
    jaw(p+'tooth', [s*3.2,26.4,27], [1,2.1,1.4], bone)
  }
}

function wing(m: ModelWriter, s: number) {
  const p = arm(s)
  const upper = joint(m, p, 'chest', [s*6,21,5], [0,s*folded.sweep,s*folded.shoulder])
  upper('beam', [s*16,21,5], [20,4,4], iron)
  upper('guard', [s*15,23,5], [15,2,5], shell)
  upper('rod', [s*16,17.6,5], [17,1.6,2], brass)
  upper('piston', [s*12,17.6,5], [8,2.6,3], iron)
  upper('inlay', [s*17,21,7.1], [11,.65,.4], light)
  upper('fulcrum', [s*6,21,5], [8,8,9], iron, undefined, undefined, { south:bearing })
  for (let i = 0; i < 3; i++) {
    const x = s*(10+i*5.6), length = 15+3*i
    upper('fan'+i, [x,20-length/2,4], [5.6,length,1.4], shell, [45,0,0], [x,20,4])
  }
  const outer = joint(m, p+'_spar', p, [s*26,21,5], [0,s*folded.rake,s*folded.elbow])
  outer('spar', [s*42,21,5], [33,3,3], iron)
  outer('rail', [s*41,22.6,5], [29,1.1,4], brass)
  outer('hook', [s*60,19,5], [11,2.5,3], bone, [0,0,-s*22.5])
  outer('pin', [s*26,21,5], [7,7,8], brass, undefined, undefined, { south:bearing, north:bearing })
  outer('spur', [s*26,26,5], [2,7,2], bone, [0,0,-s*22.5])
  const fan = joint(m, p+'_vanes', p+'_spar', [s*26,21,5], [folded.vanes,0,0])
  const cloth = sail(s)
  // 一片翼羽分为宽叶、窄叶和尖端，UV 保持连续。
  for (const [i, length] of [27,24,29,24,19,13].entries()) {
    const x = s*(28.75+5.5*i)
    const u = (s > 0 ? i : 5-i)*11
    for (const [j, [a,b,w]] of [[0,32,11],[32,42,8],[42,48,4]].entries()) {
      // 主翼面按实长取 UV，徽记在羽片长短交错时仍能对齐。
      const v = (n: number) => n <= 32 ? n*length/30 : n
      const face = { tile:cloth, uv:[u,v(a),u+w,v(b)] as [number,number,number,number] }
      fan('vane_'+i+'_'+j, [x,21-(a+b)*length/96,5], [w/2,(b-a)*length/48,1.15],
        dark, undefined, undefined, { south:face, north:{ ...face, flipU:true } })
    }
    fan('clamp'+i, [x,19.4,5], [3.5,5,2], i%2 ? brass : shell)
  }
}

function leg(m: ModelWriter, s: number) {
  const p = arm(s), x = s*5.6
  const thigh = joint(m, p+'_hip', 'pelvis', [x,16,-4])
  thigh('haunch', [x,12.5,-1.5], [6,10,6], shell, [-22.5,0,0])
  thigh('knee', [x,9,1], [6.3,5,5], iron, undefined, undefined, { east:bearing, west:bearing })
  const shin = joint(m, p+'_shin', p+'_hip', [x,9,1])
  shin('shank', [x,6,-1], [3.5,8,4], iron, [22.5,0,0])
  shin('cuff', [x,5,-1.6], [4.5,2,4.8], brass, [22.5,0,0])
  const foot = joint(m, p+'_foot', p+'_shin', [x,3,-3])
  foot('pad', [x,1.7,-1], [5,3,7], iron)
  foot('heel', [x,2,-5.5], [1.8,1.8,4], bone)
  for (let i = -1; i <= 1; i++) {
    foot('talon'+(i+1), [x+2*i,1,3-Math.abs(i)], [1.6,2,6], bone, [0,i*22.5,0])
  }
}

export function assemble(m: ModelWriter) {
  m.bone('route', { origin:[0,0,0] })
  m.bone('pelvis', { parent:'route', origin:[0,16,-4] })
  const chest = joint(m, 'chest', 'pelvis', [0,16,-4])
  chest('tank', [0,17,-1], [13,12,22], iron)
  chest('carapace', [0,21,2], [15,7,16], shell)
  chest('belly', [0,12,4], [10,5,11], brass)
  chest('reactor', [0,16,10], [9,9,3], brass, undefined, undefined, { south:bearing })
  for (let i = 0; i < 4; i++) {
    chest('spike'+i, [0,25-i*.75,5-i*4.5], [2,6,3], brass, [-22.5,0,0])
    for (const s of sides) {
      chest(arm(s)+'rib'+i, [s*6.5,16,6-i*4], [2.5,8,2.8], i === 0 ? bone : iron, [-22.5,0,0])
    }
  }
  skull(m)
  for (const s of sides) {
    wing(m, s)
    leg(m, s)
  }
  for (let i = 0; i < links; i++) {
    const z = -10-6*i, w = 7-i*.72
    const tail = joint(m, 'tail'+i, i ? 'tail'+(i-1) : 'chest', [0,17,z], tailRest(i))
    tail('axle', [0,17,z-3], [w*.78,w*.78,7], iron)
    tail('scale', [0,17,z-2.8], [w,w,4.4], i%3 === 2 ? brass : shell)
    tail('fin', [0,18+w/2,z-3], [1.4,4,2.7], bone, [-45,0,0])
    if (i === links-1) {
      tail('lance', [0,17,z-10], [2.1,3,12], brass)
      tail('hotedge', [0,17,z-15], [1.3,1.5,9], light)
      for (const s of sides) tail(arm(s)+'barb', [0,17+s*2.4,z-10], [1.6,2,9], shell, [-s*45,0,0])
    }
  }
}
