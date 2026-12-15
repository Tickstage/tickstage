/**
 * 铜钟涟漪 Copper Bell Ripples
 * 黄昏水院中一口铜钟：渐快的三击溅起火花、在水面推开同心波 → 两侧石灯交替共鸣形成干涉波纹 →
 * 终鸣一击，巨大的涟漪铺满水面，余烬从水中缓缓升起。
 * 色板：铜橙/琥珀 对 铜绿/青；节奏是"击—散—击"的打击乐，而非连续流动。
 */
import { defineEffect, ease, gradient, hex, lerp, mix, param, polar, shade, TAU, tint } from '../../sdk/src/index.ts';
import type { RGB, SceneBuilder, Vec3 } from '../../sdk/src/index.ts';

const WATER_Y = 0.08;

/** 一组从 center 向外推开的同心涟漪：每圈晚 delay tick、半径更大、更暗 */
function ripple(
  s: SceneBuilder,
  o: { start: number; center: Vec3; rings: number; delay: number; r0: number; dr: number; from: RGB; to: RGB; count: number },
): void {
  const ramp = gradient([o.from, o.to]);
  for (let k = 0; k < o.rings; k++) {
    const f = o.rings === 1 ? 0 : k / (o.rings - 1);
    s.ring({
      start: o.start + k * o.delay,
      duration: 2,
      position: [o.center[0], WATER_Y, o.center[2]],
      color: ramp(f),
      colorEnd: o.to,
      alphaEnd: 0,
      count: Math.round(lerp(o.count, o.count * 0.25, ease.outQuad(f))),
      radius: o.r0 + k * o.dr,
      speed: 0.05,
      lifetime: 18,
      size: lerp(0.16, 0.09, f),
      gravity: 0,
      collide: false,
    });
  }
}

export default defineEffect({
  id: 'copper-bell',
  title: '铜钟涟漪',
  description: '铜钟渐快三击、双灯干涉共鸣、终鸣巨浪与水中升起的余烬。',
  tags: ['percussive', 'water', 'warm-cool', 'ripple'],
  defaultSeed: 3,
  params: {
    strikes: param.int(3, 1, 6, '开场击钟次数（渐快）'),
    rings: param.int(6, 3, 10, '每次涟漪圈数'),
    patina: param.number(0.5, 0, 1, '铜绿程度：0 全铜色，1 偏青绿'),
    embers: param.int(30, 0, 40, '终章余烬数量'),
    bpm: param.number(90, 60, 140, '共鸣段节拍'),
  },
  variants: {
    storm: { strikes: 5, rings: 9, bpm: 126, embers: 40 },
    verdigris: { patina: 0.95, embers: 18 },
    single: { strikes: 1, rings: 10, patina: 0.2 },
  },
  durationTicks: 280,
  build(s, p, rng) {
    const copper = hex('#d9822b');
    const amber = hex('#ffb347');
    const teal = hex('#3fbfa6');
    const verdigris = hex('#2a7f74');
    const metal = mix(copper, verdigris, p.patina);
    const warmToCool = gradient([tint(amber, 0.2), copper, teal, shade(verdigris, 0.3)]);
    const bell: Vec3 = [0, 5.2, 0];
    const lamps: Vec3[] = [
      [-6, 1.6, 2],
      [6, 1.6, 2],
    ];

    s.camera({ eye: [-12, 5.5, 11], target: [0, 3.2, 0], fov: 55 });
    // 镜头固定：打击乐靠画面内的节奏说话，不用运镜抢戏
    s.environment({ sky: [0.34, 0.19, 0.17], ground: [0.04, 0.14, 0.16] });

    // 水院：水面、钟架、钟体（上窄下宽的叠层）、两盏石灯
    s.block({ position: [0, -0.25, 0], size: [44, 0.5, 44], color: [0.05, 0.17, 0.2] });
    for (const x of [-2.4, 2.4]) s.block({ position: [x, 3.6, 0], size: [0.5, 7.2, 0.5], color: [0.22, 0.17, 0.14] });
    s.block({ position: [0, 7.4, 0], size: [5.8, 0.5, 0.7], color: [0.26, 0.2, 0.16] });
    const layers = [
      { y: 6.7, w: 0.8, h: 0.4 },
      { y: 6.1, w: 1.5, h: 0.8 },
      { y: 5.3, w: 2.0, h: 0.8 },
      { y: 4.6, w: 2.5, h: 0.6 },
    ];
    layers.forEach((l, i) => s.block({ position: [0, l.y, 0], size: [l.w, l.h, l.w], color: mix(metal, copper, i * 0.15) }));
    for (const l of lamps) {
      s.block({ position: [l[0], 0.6, l[2]], size: [0.8, 1.2, 0.8], color: [0.35, 0.33, 0.3] });
      s.block({ position: [l[0], 1.35, l[2]], size: [1.1, 0.3, 1.1], color: [0.28, 0.26, 0.24] });
    }

    const strike = (tick: number, power: number) => {
      // 钟口火花：向外爆开再落入水中
      s.burst({ start: tick, duration: 2, position: [0, 4.4, 0], color: tint(amber, 0.25), colorEnd: copper, alphaEnd: 0.3, count: Math.round(40 * power), radius: 1.2, speed: 0.18 * power, lifetime: 28, size: 0.12, gravity: 0.012, bounce: 0.25, friction: 0.6 });
      // 钟体震颤：贴着钟身的短促螺旋
      s.spiral({ start: tick, duration: 6, position: bell, color: copper, colorEnd: metal, alphaEnd: 0, count: 6, radius: 1.4, speed: 0.08, spin: 4, arms: 4, lifetime: 10, size: 0.1, collide: false });
      ripple(s, { start: tick + 3, center: [0, 0, 0], rings: p.rings, delay: 3, r0: 1.5, dr: 1.4 * power, from: amber, to: mix(teal, verdigris, 0.5), count: Math.round(36 * power) });
    };

    // 1. 初击：间隔逐次缩短（渐快），力度逐次增强
    s.phase('初击', 0, 100, (ph) => {
      const gaps = Array.from({ length: p.strikes - 1 }, (_, i) => lerp(34, 14, p.strikes === 2 ? 0 : i / (p.strikes - 2)));
      const fit = Math.min(1, 72 / Math.max(1, gaps.reduce((a, b) => a + b, 0)));
      let t = ph.start + 6;
      for (let i = 0; i < p.strikes; i++) {
        strike(Math.round(t), 0.7 + (0.3 * i) / Math.max(1, p.strikes - 1));
        t += (gaps[i] ?? 0) * fit;
      }
    });

    // 2. 共鸣：两盏石灯交替发出小涟漪，形成干涉纹；钟体持续低鸣
    s.phase('共鸣', 100, 196, (ph) => {
      const beat = s.beat(p.bpm);
      const n = Math.floor((ph.length - 24) / beat);
      s.repeat(ph.start, n, beat, (tick, i, f) => {
        const lamp = lamps[i % 2];
        const warm = i % 2 === 0;
        s.trail({ start: tick, duration: 4, position: lamp, color: warm ? amber : teal, alphaEnd: 0, count: 3, radius: 0.25, speed: 0.02, rise: 0.06, lifetime: 20, size: 0.12, sizeEnd: 0.04 });
        ripple(s, {
          start: tick + 1,
          center: lamp,
          rings: Math.max(3, p.rings - 2),
          delay: 2,
          r0: 0.8,
          dr: 1.1,
          from: warm ? copper : teal,
          to: warm ? shade(copper, 0.5) : shade(verdigris, 0.4),
          count: Math.round(lerp(18, 30, ease.bell(f))),
        });
      });
      s.animate('spiral', {
        start: ph.start,
        end: ph.end,
        segments: 8,
        position: bell,
        radius: (t) => 1.6 + 0.35 * Math.sin(t * TAU * 4),
        count: (t) => lerp(1, 4, ease.bell(t)),
        color: (t) => warmToCool(0.2 + 0.5 * t),
        spin: (t) => 0.5 + 0.3 * Math.sin(t * TAU * 2),
        arms: 2,
        speed: 0.03,
        rise: 0.02,
        lifetime: 24,
        size: 0.1,
        alphaEnd: 0,
        collide: false,
      });
    });

    // 3. 终鸣：最强的一击，满池巨浪，余烬从水面升起
    s.phase('终鸣', 196, 280, (ph) => {
      const hit = ph.start + 10;
      s.burst({ start: hit, duration: 3, position: bell, color: [1, 0.92, 0.75], colorEnd: copper, alphaEnd: 0.2, count: 120, radius: 1.5, speed: 0.34, lifetime: 30, size: 0.16, sizeEnd: 0.06, gravity: 0.01, bounce: 0.3, friction: 0.5 });
      ripple(s, { start: hit + 2, center: [0, 0, 0], rings: p.rings + 4, delay: 4, r0: 1.5, dr: 1.6, from: tint(amber, 0.4), to: verdigris, count: 60 });
      for (let i = 0; i < p.embers; i++) {
        const pos = polar(rng.range(2, 14), rng.range(0, TAU), WATER_Y + 0.1);
        const start = hit + 12 + rng.int(0, 40);
        s.trail({
          start,
          duration: rng.int(6, 14),
          position: pos,
          color: rng.chance(0.6) ? amber : mix(copper, teal, rng.next() * p.patina),
          colorEnd: shade(copper, 0.5),
          alphaEnd: 0,
          count: 1,
          radius: 0.15,
          speed: 0.01,
          rise: 0.05,
          lifetime: 50,
          size: rng.range(0.07, 0.13),
          sizeEnd: 0.03,
          drag: 0.01,
        });
      }
    });
  },
});
