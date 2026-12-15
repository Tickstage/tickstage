/**
 * 星云仪式 Nebula Rite
 * 黑曜石祭坛的石柱逐拍点燃 → 金色光流沿弧线汇入天心 → 紫红星云旋升铺满穹顶 → 坍缩成一点并冲击波四散。
 * 暖暗色板（靛黑/紫罗兰/品红/金），100 BPM 的仪式鼓点；全片 28 拍，时长随 bpm 伸缩。
 * 镜头由平视石柱缓缓仰向天心。
 */
import { bezier2, ease, gradient, hex, hueShift, lerp, mix, param, polar, TAU, tint } from '../../sdk/src/index.ts';
import { defineEffect } from '../../sdk/src/index.ts';
import type { RGB, Vec3 } from '../../sdk/src/index.ts';

const BEATS = 28;

export default defineEffect({
  id: 'nebula-rite',
  title: '星云仪式',
  description: '石柱环阵依鼓点点燃，光流汇聚成旋升星云，最后坍缩爆发。',
  tags: ['ritual', 'cosmic', 'rhythmic', 'converge'],
  defaultSeed: 11,
  params: {
    pillars: param.int(8, 3, 16, '石柱数量'),
    ringRadius: param.number(8, 5, 12, '石柱环半径'),
    nebulaRadius: param.number(6, 3, 9, '星云半径'),
    stars: param.int(40, 0, 80, '星云阶段闪烁星点数'),
    hue: param.number(0, -180, 180, '整体色相偏移（度）'),
    bpm: param.number(100, 70, 140, '鼓点速度'),
    clockwise: param.bool(true, '点燃顺序是否顺时针；否则随机'),
  },
  variants: {
    ember: { hue: 40, stars: 25 },
    grand: { pillars: 12, ringRadius: 11, nebulaRadius: 8.5, stars: 80 },
    chaos: { clockwise: false, bpm: 128, hue: -60 },
  },
  durationTicks: (p) => Math.round(BEATS * (1200 / p.bpm)),
  build(s, p, rng) {
    const shift = (c: RGB) => hueShift(c, p.hue);
    const indigo = shift(hex('#2a1466'));
    const violet = shift(hex('#7a3cff'));
    const magenta = shift(hex('#ff4fd8'));
    const gold = shift(hex('#ffc65a'));
    const nebulaRamp = gradient([indigo, violet, magenta, tint(magenta, 0.4)]);
    const beat = s.beat(p.bpm);
    const B = (n: number) => Math.round(n * beat);
    const heart: Vec3 = [0, 9, 0];

    s.camera({
      eye: [0, 3.2, 19],
      target: [0, 6.5, 0],
      fov: 62,
      // 召唤时平视石柱，星云时仰望天心，坍缩时略微后撤迎接冲击波
      keyframes: [
        { tick: 0, eye: [0, 2.6, 19], target: [0, 3.5, 0], fov: 60, ease: 'smooth' },
        { tick: B(14), eye: [0, 3.2, 18], target: [0, 7.5, 0], fov: 64, ease: 'smooth' },
        { tick: B(23), eye: [0, 3.6, 17], target: [0, 8.5, 0], fov: 66, ease: 'smooth' },
        { tick: s.duration, eye: [0, 4, 21], target: [0, 6, 0], fov: 64 },
      ],
    });
    s.environment({ sky: [0.015, 0.005, 0.04], ground: [0.07, 0.05, 0.09] });

    // 祭坛：三层台阶 + 石柱环 + 金色柱顶
    s.block({ position: [0, -0.25, 0], size: [40, 0.5, 40], color: [0.09, 0.07, 0.11] });
    for (let k = 0; k < 3; k++) {
      const w = 7 - k * 2;
      s.block({ position: [0, 0.2 + k * 0.4, 0], size: [w, 0.4, w], color: mix([0.12, 0.1, 0.16], indigo, k * 0.25) });
    }
    const caps: Vec3[] = [];
    for (let i = 0; i < p.pillars; i++) {
      // 偏转半格，让镜头正前方留出缺口，不被石柱挡住天心
      const a = (i / p.pillars) * TAU - Math.PI / 2 + Math.PI / p.pillars;
      const h = 4 + (i % 2) * 0.8;
      const [x, , z] = polar(p.ringRadius, a);
      s.block({ position: [x, h / 2, z], size: [0.9, h, 0.9], color: [0.08, 0.06, 0.12] });
      s.block({ position: [x, h + 0.15, z], size: [1.2, 0.3, 1.2], color: mix(gold, [0.3, 0.2, 0.05], 0.4) });
      caps.push([x, h + 0.6, z]);
    }
    const order = p.clockwise ? [...caps.keys()] : rng.shuffle([...caps.keys()]);

    // 1. 召唤：8 拍内逐个点燃柱顶，点燃后持续冒出金色细烟
    s.phase('召唤', 0, B(8), (ph) => {
      order.forEach((idx, n) => {
        const t = ph.start + Math.round((n / order.length) * B(8));
        const cap = caps[idx];
        s.burst({ start: t, duration: 2, position: cap, color: tint(gold, 0.3), colorEnd: magenta, alphaEnd: 0, count: 35, radius: 0.3, speed: 0.16, lifetime: 18, size: 0.14, gravity: 0.004 });
        s.trail({ start: t + 1, end: B(11), position: cap, color: gold, colorEnd: violet, alphaEnd: 0, count: 1, radius: 0.2, speed: 0.01, rise: 0.04, lifetime: 30, size: 0.1, sizeEnd: 0.03 });
      });
      // 每拍一次的低沉鼓点：地面暗紫环
      s.repeat(ph.start, 8, beat, (tick, i) => {
        s.ring({ start: tick, duration: 2, position: [0, 1.25, 0], color: mix(indigo, violet, i / 7), alphaEnd: 0, count: 24, radius: 2.5, speed: 0.12, lifetime: 14, size: 0.12, spin: 0.25 });
      });
    });

    // 2. 汇聚：每根柱顶沿弧线向天心送出光流，半拍交错；天心小漩涡逐渐变大
    s.phase('汇聚', B(8), B(14), (ph) => {
      order.forEach((idx, n) => {
        const start = ph.start + Math.round((n * B(3)) / order.length);
        const cap = caps[idx];
        const ctrl: Vec3 = [cap[0] * 0.2, heart[1] + 4, cap[2] * 0.2];
        s.animate('trail', {
          start,
          end: start + B(3),
          position: (t) => bezier2(cap, ctrl, heart, ease.inOutQuad(t)),
          keys: 14,
          color: gold,
          colorEnd: magenta,
          alphaEnd: 0,
          count: 3,
          radius: 0.12,
          speed: 0.02,
          lifetime: 22,
          size: 0.16,
          sizeEnd: 0.06,
          collide: false,
        });
      });
      s.animate('spiral', {
        start: ph.at(0.2),
        end: ph.end,
        segments: 4,
        position: heart,
        radius: (t) => lerp(0.4, 2.2, ease.inQuad(t)),
        count: (t) => lerp(2, 8, t),
        color: (t) => mix(gold, magenta, t),
        spin: (t) => lerp(0.4, 1.5, t),
        arms: 2,
        speed: 0.03,
        lifetime: 24,
        size: 0.14,
        alphaEnd: 0,
        collide: false,
      });
    });

    // 3. 星云：三层反相旋升云带 + 拍点上随机闪烁的星
    s.phase('星云', B(14), B(21), (ph) => {
      for (let layer = 0; layer < 3; layer++) {
        const yBase = 2 + layer * 2.5;
        s.animate('spiral', {
          start: ph.start + B(layer * 0.5),
          end: ph.end,
          segments: 4,
          position: [0, yBase, 0],
          radius: (t) => p.nebulaRadius * (0.55 + 0.45 * ease.bell(t)) * (1 - layer * 0.18),
          count: (t) => lerp(4, 10, ease.bell(t)),
          color: (t) => nebulaRamp(0.25 + layer * 0.2 + t * 0.2),
          colorEnd: nebulaRamp(0.1 + layer * 0.15),
          alphaEnd: 0,
          spin: layer % 2 === 0 ? 0.35 : -0.35,
          arms: 3 + layer,
          speed: 0.03,
          rise: 0.05 + layer * 0.02,
          lifetime: 48,
          size: 0.2 - layer * 0.03,
          sizeEnd: 0.32 - layer * 0.05,
          collide: false,
        });
      }
      for (let i = 0; i < p.stars; i++) {
        const a = rng.range(0, TAU);
        const elev = rng.range(0.15, 1.2);
        const r = rng.range(3, p.nebulaRadius + 3);
        const pos = polar(r * Math.cos(elev), a, heart[1] + r * Math.sin(elev) * 0.6);
        s.burst({
          start: ph.start + B(rng.int(0, 12) * 0.5),
          duration: 2,
          position: pos,
          color: rng.chance(0.7) ? tint(gold, 0.5) : [1, 1, 1],
          alphaEnd: 0,
          count: 3,
          radius: 0.05,
          speed: 0.01,
          lifetime: 26,
          size: 0.08,
        });
      }
    });

    // 4. 坍缩：漩涡半径收拢至一点，第 23 拍爆发，冲击环沿地面三连扩散，留 5 拍让余波散尽
    s.phase('坍缩', B(21), s.duration, (ph) => {
      const hit = B(23);
      s.animate('spiral', {
        start: ph.start,
        end: hit,
        segments: 4,
        position: heart,
        radius: (t) => lerp(p.nebulaRadius * 0.7, 0.3, ease.inCubic(t)),
        count: (t) => lerp(10, 18, t),
        color: (t) => mix(magenta, [1, 0.95, 0.9], t),
        spin: (t) => lerp(0.6, 3, t),
        arms: 4,
        speed: 0.01,
        lifetime: 16,
        size: 0.16,
        alphaEnd: 0,
        collide: false,
      });
      s.burst({ start: hit, duration: 3, position: heart, color: [1, 0.96, 0.88], colorEnd: magenta, alphaEnd: 0, count: 160, radius: 0.4, speed: 0.45, lifetime: 34, size: 0.22, sizeEnd: 0.05, gravity: 0.003 });
      s.burst({ start: hit + 1, duration: 4, position: heart, color: gold, colorEnd: violet, alphaEnd: 0, count: 60, radius: 0.8, speed: 0.22, lifetime: 40, size: 0.16, gravity: 0.006, bounce: 0.4 });
      s.repeat(hit + 2, 3, beat / 2, (tick, i) => {
        s.ring({ start: tick, duration: 2, position: [0, 1.3, 0], color: i === 0 ? tint(magenta, 0.3) : violet, colorEnd: indigo, alphaEnd: 0, count: 80 - i * 20, radius: 1 + i * 2, speed: 0.35 - i * 0.07, lifetime: 30, size: 0.15 });
      });
    });
  },
});
