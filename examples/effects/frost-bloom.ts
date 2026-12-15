/**
 * 冰晶盛放 Frost Bloom
 * 冰湖中央，寒气向心凝结 → 冰枝逐拍向外分叉生长 → 三拍盛放 → 霜屑缓缓飘落到湖面。
 * 冷色板（深蓝/冰青/霜白/淡紫），慢速 72 BPM；节奏由疏到密，在盛放处达到峰值后归于静。
 * 全片 14.4 拍：72 BPM 时为 240 tick（12 秒），改 bpm 时整体伸缩。
 */
import { defineEffect, ease, gradient, hex, hueShift, lerp, param, polar, TAU } from '../../sdk/src/index.ts';
import type { RGB, Vec3 } from '../../sdk/src/index.ts';

export default defineEffect({
  id: 'frost-bloom',
  title: '冰晶盛放',
  description: '冰湖中心的冰晶从凝结、分叉生长到盛放，再化作霜屑飘落。',
  tags: ['cold', 'growth', 'fractal', 'slow'],
  defaultSeed: 7,
  params: {
    arms: param.int(6, 3, 9, '主冰枝数量'),
    armLength: param.number(6, 3, 10, '主冰枝长度（格）'),
    branchDepth: param.int(2, 0, 2, '分叉递归层数'),
    hue: param.number(0, -180, 180, '整体色相偏移（度）'),
    glitter: param.number(1, 0, 3, '尾声霜屑密度倍率'),
    bpm: param.number(72, 50, 120, '节拍速度'),
  },
  variants: {
    blizzard: { arms: 8, glitter: 2.5, hue: -15, bpm: 96 },
    dawn: { hue: 145, armLength: 7.5 },
    sparse: { arms: 3, branchDepth: 1, glitter: 0.4, armLength: 8.5 },
  },
  durationTicks: (p) => Math.round(14.4 * (1200 / p.bpm)),
  build(s, p, rng) {
    const shift = (c: RGB) => hueShift(c, p.hue);
    const deep = shift(hex('#2d5bff'));
    const ice = shift(hex('#8fe3ff'));
    const frost = shift(hex('#eef9ff'));
    const lilac = shift(hex('#c6b6ff'));
    const iceRamp = gradient([deep, ice, frost]);
    const beat = s.beat(p.bpm);
    const B = (n: number) => Math.round(n * beat);
    const core: Vec3 = [0, 2.2, 0];

    s.camera({
      eye: [13, 7.5, 15],
      target: [0, 2.5, 0],
      fov: 50,
      // 缓慢推近：从远景到盛放时贴近冰心，尾声再拉开
      keyframes: [
        { tick: 0, eye: [16, 9, 18], target: [0, 2, 0], fov: 50, ease: 'smooth' },
        { tick: B(10.5), eye: [10, 5.5, 12], target: [0, 2.6, 0], fov: 46, ease: 'smooth' },
        { tick: s.duration, eye: [12, 7, 14], target: [0, 1.5, 0], fov: 50 },
      ],
    });
    s.environment({ sky: [0.02, 0.035, 0.09], ground: [0.42, 0.52, 0.62] });

    // 冰湖（与地面齐平）、中央底座、环形冰棱
    s.block({ position: [0, -0.25, 0], size: [36, 0.5, 36], color: [0.55, 0.68, 0.8] });
    s.block({ position: [0, 0.4, 0], size: [3, 0.8, 3], color: [0.7, 0.85, 0.95] });
    s.block({ position: [0, 1.2, 0], size: [1.6, 0.8, 1.6], color: [0.8, 0.93, 1] });
    for (let i = 0; i < p.arms; i++) {
      const a = (i / p.arms) * TAU + Math.PI / p.arms;
      const h = rng.range(1.5, 3.5);
      const [x, , z] = polar(p.armLength + 3, a);
      s.block({ position: [x, h / 2, z], size: [0.6, h, 0.6], color: shift([0.62, 0.82, 0.95]) });
    }

    // 1. 凝结：三缕寒气沿螺旋汇入中心（motion 轨迹），中心小漩涡逐渐收紧
    s.phase('凝结', 0, B(3.6), (ph) => {
      for (let k = 0; k < 3; k++) {
        const a0 = (k / 3) * TAU;
        s.animate('trail', {
          start: ph.start + k * 6,
          end: ph.end,
          position: (t) => polar(lerp(9, 0.3, ease.inOutSine(t)), a0 + t * TAU * 0.75, lerp(0.6, core[1], t)),
          keys: 16,
          color: deep,
          colorEnd: ice,
          alphaEnd: 0,
          count: 2.5,
          radius: 0.15,
          speed: 0.02,
          lifetime: 26,
          size: 0.12,
          rise: 0.01,
          collide: false,
        });
      }
      s.animate('spiral', {
        start: ph.at(0.4),
        end: ph.end,
        segments: 4,
        position: core,
        radius: (t) => lerp(1.6, 0.4, t),
        count: (t) => lerp(1, 5, t),
        color: (t) => iceRamp(0.4 + t * 0.4),
        spin: (t) => lerp(0.3, 1.2, t),
        arms: 3,
        speed: 0.02,
        lifetime: 20,
        size: 0.1,
        alphaEnd: 0,
      });
    });

    // 2. 生长：主枝依次出发，沿途递归分叉；每根冰枝是一条沿直线移动的 trail
    const grow = (from: Vec3, angle: number, length: number, start: number, depth: number, dur: number) => {
      const to = polar(length, angle, from[1] + length * 0.12, [from[0], 0, from[2]]);
      s.animate('trail', {
        start,
        end: start + dur,
        position: (t) => [lerp(from[0], to[0], t), lerp(from[1], to[1], t), lerp(from[2], to[2], t)],
        keys: 2,
        ease: 'linear',
        color: iceRamp(0.45 + depth * 0.25),
        colorEnd: frost,
        alphaEnd: 0.2,
        count: 3 - depth,
        radius: 0.06,
        speed: 0.004,
        lifetime: 90 - depth * 20,
        size: 0.22 - depth * 0.05,
        sizeEnd: 0.06,
        drag: 0.2,
        collide: false,
      });
      if (depth >= p.branchDepth) return;
      for (const [f, sides] of [[0.45, 2], [0.75, 1]] as const) {
        const at: Vec3 = [lerp(from[0], to[0], f), lerp(from[1], to[1], f), lerp(from[2], to[2], f)];
        const side = rng.chance(0.5) ? 1 : -1;
        for (let k = 0; k < sides; k++) {
          const sgn = k === 0 ? side : -side;
          grow(at, angle + sgn * (Math.PI / 3), length * 0.42, start + Math.round(dur * f), depth + 1, Math.max(2, Math.round(dur * 0.55)));
        }
      }
    };
    s.phase('生长', B(3.6), B(8.4), (ph) => {
      const order = rng.shuffle([...Array(p.arms).keys()]);
      order.forEach((i, n) => {
        const start = ph.start + Math.round((n * B(2.4)) / p.arms);
        grow(core, (i / p.arms) * TAU, p.armLength, start, 0, B(2));
        s.burst({ start, position: core, color: frost, colorEnd: ice, alphaEnd: 0, count: 10, radius: 0.2, speed: 0.06, lifetime: 12, size: 0.1 });
      });
    });

    // 3. 盛放：三拍渐强——小环、中环、大环加爆发与上升的淡紫螺旋
    s.phase('盛放', B(8.4), B(10.5), (ph) => {
      s.repeat(ph.start, 3, beat, (tick, i) => {
        const big = i === 2;
        s.ring({
          start: tick,
          duration: 2,
          position: [0, core[1] + 0.3 * i, 0],
          color: big ? frost : ice,
          colorEnd: deep,
          alphaEnd: 0,
          count: 40 + i * 30,
          radius: 0.8 + i * 0.6,
          speed: 0.18 + i * 0.08,
          lifetime: 30,
          size: 0.16,
          sizeEnd: 0.05,
        });
        if (big) {
          s.burst({ start: tick, duration: 3, position: core, color: frost, colorEnd: lilac, alphaEnd: 0, count: 90, radius: 0.5, speed: 0.32, lifetime: 36, size: 0.2, gravity: 0.002 });
          s.spiral({ start: tick, end: ph.end, position: [0, 0.9, 0], color: lilac, colorEnd: frost, alphaEnd: 0, count: 6, radius: 2.4, speed: 0.04, rise: 0.12, spin: 0.6, arms: 6, lifetime: 40, size: 0.14 });
        }
      });
    });

    // 4. 余霜：霜屑自高处飘落到湖面后被摩擦定住；湖面泛起渐弱的寒环
    s.phase('余霜', B(10.5), s.duration, (ph) => {
      const flakes = Math.round(14 * p.glitter);
      for (let i = 0; i < flakes; i++) {
        const [x, , z] = polar(rng.range(0, 9), rng.range(0, TAU));
        s.burst({
          start: ph.start + rng.int(0, Math.max(0, ph.length - 24)),
          duration: rng.int(4, 8),
          position: [x, rng.range(4, 6.5), z],
          color: rng.chance(0.3) ? lilac : frost,
          count: 2,
          radius: 0.6,
          speed: 0.015,
          lifetime: 100,
          size: rng.range(0.06, 0.12),
          // 终端速度约 gravity/drag = 0.2 格/tick，约 60 tick 落到湖面后被摩擦定住
          gravity: 0.004,
          drag: 0.02,
          friction: 0.9,
        });
      }
      s.repeat(ph.start + 4, 4, Math.min(beat * 1.5, (ph.length - 12) / 4), (tick, i, f) => {
        s.ring({ start: tick, duration: 3, position: [0, 0.05, 0], color: iceRamp(1 - f * 0.6), colorEnd: deep, alphaEnd: 0, count: Math.round(lerp(30, 8, f)), radius: 1 + i, speed: 0.08, lifetime: 40, size: 0.12 });
      });
    });
  },
});
