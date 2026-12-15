/**
 * 星盘 Star Astrolabe —— 零粒子、纯展示体作品
 * 夜色石台上方，一枚多层星盘从一点展开：内核翻滚，六根指针伸出，四重圆环由内向外逐段铺开、
 * 各自倾斜成套环；运转段每环以不同速度正反旋转，两环缓慢进动、一环点头摆动，行星珠沿环追逐，
 * 外环齿牙与远处星点明灭；收束段先让所有环放平成同一平面，再由外向内逐环收拢回内核。
 * 不使用任何发射器：所有运动都是 displays 关键帧，可用 studio-sim frame 逐帧检验。
 */
import { clamp, composeEuler, defineEffect, ease, eulerToMatrix, hex, lerp, mix, mulMat3, param, rotateVec, TAU } from '../../sdk/src/index.ts';
import type { RGB, Vec3 } from '../../sdk/src/index.ts';

const DURATION = 320;
const CENTER: Vec3 = [0, 7, 0];
/** 关键帧采样间隔（tick） */
const STEP = 4;
/** 段的局部轴：x → 环法线（薄）、y → 径向（厚）、z → 切向（长），即 Rz(90)·Rx(180) */
const SEGMENT_BASE: Vec3 = [180, 0, 90];

const PALETTES: Record<string, { rings: RGB[]; tooth: RGB; core: RGB; halo: RGB; planet: RGB[]; mote: RGB[]; stone: RGB; inlay: RGB }> = {
  brass: {
    rings: [hex('#c9a24a'), hex('#4fa39a'), hex('#efe6cf'), hex('#2f56b0')],
    tooth: hex('#e2c06a'),
    core: hex('#ffd27a'),
    halo: hex('#3a62c4'),
    planet: [hex('#c23a52'), hex('#e8ecf2'), hex('#7cd6c8'), hex('#f0a63c'), hex('#9a7ce0')],
    mote: [hex('#f4ead2'), hex('#a9c4ff')],
    stone: hex('#2a2d3a'),
    inlay: hex('#8f7436'),
  },
  nocturne: {
    rings: [hex('#cfd6e0'), hex('#5b6fd8'), hex('#9fb3d9'), hex('#28337a')],
    tooth: hex('#e6ecf5'),
    core: hex('#bcd2ff'),
    halo: hex('#7b5ad6'),
    planet: [hex('#ff7aa8'), hex('#ffffff'), hex('#7fe0ff'), hex('#b8a1ff'), hex('#ffd166')],
    mote: [hex('#dfe8ff'), hex('#b49cff')],
    stone: hex('#1c1f2e'),
    inlay: hex('#5866a6'),
  },
  jade: {
    rings: [hex('#3f9f7f'), hex('#c8b273'), hex('#a8dcc4'), hex('#1f5f58')],
    tooth: hex('#d9c98d'),
    core: hex('#eafff2'),
    halo: hex('#2e8a73'),
    planet: [hex('#e05a3a'), hex('#f5f0dc'), hex('#5fd3b0'), hex('#d4a84a'), hex('#7aa6ff')],
    mote: [hex('#e8fff4'), hex('#c8e6a0')],
    stone: hex('#24302c'),
    inlay: hex('#6f8a52'),
  },
};

/** 四重环（由内到外）：半径、段数、倾角、自转圈数（正负为方向）、进动角、点头幅度 */
const RINGS = [
  { radius: 2.3, segments: 14, tilt: 58, turns: -1.4, precess: -120, nod: 0 },
  { radius: 3.2, segments: 18, tilt: -38, turns: 1.0, precess: 0, nod: 12 },
  { radius: 4.1, segments: 22, tilt: 30, turns: -0.75, precess: 90, nod: 0 },
  { radius: 5.0, segments: 28, tilt: -18, turns: 0.5, precess: 0, nod: 0 },
];

const smooth = (a: number, b: number, t: number) => ease.inOutSine(clamp((t - a) / (b - a)));
const add3 = (a: Vec3, b: Vec3): Vec3 => [a[0] + b[0], a[1] + b[1], a[2] + b[2]];
const mul3 = (a: Vec3, k: number): Vec3 => [a[0] * k, a[1] * k, a[2] * k];
const uniform = (k: number): Vec3 => [k, k, k];

/**
 * 时间扭曲 g(tick) = ∫ env：env 在展开时升到 1、收束时降回 0。
 * 所有转动角 = 速度 × g，因此星盘缓起缓停，没有突变。
 */
function timeWarp(): { g: (t: number) => number; total: number } {
  const dt = 0.25;
  const env = (t: number) => smooth(20, 100, t) * (1 - smooth(250, 310, t));
  const table = [0];
  for (let t = dt; t <= DURATION + 1e-9; t += dt) table.push(table[table.length - 1] + ((env(t - dt) + env(t)) / 2) * dt);
  const g = (t: number) => {
    const x = clamp(t / dt, 0, table.length - 1);
    const i = Math.min(Math.floor(x), table.length - 2);
    return lerp(table[i], table[i + 1], x - i);
  };
  return { g, total: table[table.length - 1] };
}

export default defineEffect({
  id: 'star-astrolabe',
  title: '星盘',
  description: '零粒子的多层旋转星盘：部件展开、多环异速运转与进动、逐环收束，全部由展示体关键帧完成。',
  tags: ['displays-only', 'mechanical', 'night', 'orbit'],
  defaultSeed: 7,
  params: {
    rings: param.int(4, 2, 4, '圆环层数（由内向外取）'),
    density: param.number(1, 0.6, 1.2, '每环分段数倍率'),
    speed: param.number(1, 0.5, 2, '运转速度倍率'),
    tilt: param.number(1, 0.4, 1.3, '倾角倍率（单环上限 65°）'),
    palette: param.choice(['brass', 'nocturne', 'jade'], 'brass', '配色'),
  },
  variants: {
    nocturne: { palette: 'nocturne', speed: 0.7, tilt: 1.2 },
    jade: { palette: 'jade', density: 0.8, rings: 3 },
    swift: { speed: 1.8, tilt: 0.6, density: 1.2 },
  },
  durationTicks: DURATION,
  build(s, p, rng) {
    const pal = PALETTES[p.palette];
    const { g, total } = timeWarp();
    const spinFrac = (t: number) => (g(t) / total) * p.speed;
    const rings = RINGS.slice(0, p.rings);
    const K = rings.length;

    s.camera({
      eye: [0, 8, 17],
      target: CENTER,
      fov: 50,
      keyframes: [
        { tick: 0, eye: [0, 7.5, 16], target: [0, 6.6, 0], fov: 48, ease: 'smooth' },
        { tick: 150, eye: [11, 10.5, 11], target: CENTER, fov: 50, ease: 'smooth' },
        { tick: 320, eye: [-4, 8.5, 15], target: [0, 6.4, 0], fov: 46 },
      ],
    });
    s.environment({ sky: hex('#070815'), ground: hex('#14161f') });

    // 静态石台与地面镶嵌（方块，不发粒子）
    s.block({ id: 'plinth-1', position: [0, 0.3, 0], size: [8, 0.6, 8], color: pal.stone });
    s.block({ id: 'plinth-2', position: [0, 0.9, 0], size: [5.5, 0.6, 5.5], color: mix(pal.stone, [1, 1, 1], 0.06) });
    s.block({ id: 'column', position: [0, 2.5, 0], size: [1.1, 2.6, 1.1], color: mix(pal.stone, [1, 1, 1], 0.1) });
    s.block({ id: 'cup', position: [0, 3.95, 0], size: [2.1, 0.3, 2.1], color: pal.inlay });
    for (let i = 0; i < 16; i++) {
      const a = (i / 16) * TAU;
      s.block({ position: [Math.cos(a) * 6.4, 0.05, Math.sin(a) * 6.4], size: [0.9, 0.1, 0.9], color: i % 2 ? pal.inlay : mix(pal.stone, pal.rings[3], 0.35) });
    }

    /** 第 k 环在 tick 的环框架旋转 Q = Ry(ψ)·Rz(φ)，以及附加相位 */
    const ringFrame = (k: number, t: number) => {
      const r = rings[k];
      const f = spinFrac(t);
      // 倾角：展开时由平放升起，收束开始时先回到同一平面
      const tiltEnv = smooth(10 + 12 * k, 50 + 12 * k, t) * (1 - smooth(248, 282, t));
      const tilt = clamp(r.tilt * p.tilt, -65, 65) + r.nod * Math.sin(TAU * 1.5 * f);
      return { psi: r.precess * f, phi: tilt * tiltEnv, theta: 360 * r.turns * f };
    };
    /** 环上相位 angle（度）处的点：方向向量与段姿态 */
    const onRing = (frame: { psi: number; phi: number; theta: number }, angle: number) => {
      const q: Vec3[] = [[0, frame.psi, 0], [0, 0, frame.phi], [0, frame.theta + angle, 0]];
      const dir = rotateVec(q.map(eulerToMatrix).reduce(mulMat3), [1, 0, 0]);
      return { dir, rotation: composeEuler(...q, SEGMENT_BASE) };
    };

    // 展开进度：第 k 环 [10+12k, …)，环内按相位逐段延迟；收束：外环先、内环后
    const unfoldAt = (k: number, i: number, n: number, t: number) => ease.outCubic(clamp((t - (10 + 12 * k) - 12 * (i / n)) / 28));
    const foldAt = (k: number, i: number, n: number, t: number) => ease.inCubic(clamp((t - (262 + 7 * (K - 1 - k)) - 10 * (1 - i / n)) / 24));

    s.phase('展开', 0, 90);
    s.phase('运转', 90, 250);
    s.phase('收束', 250, DURATION);

    // 内核：翻滚的立方体 + 两片反向旋转的光环板
    s.display('core', { color: pal.core, size: [0.9, 0.9, 0.9] }).path(0, DURATION, (u) => {
      const t = u * DURATION;
      const grow = ease.outBack(clamp(t / 24));
      const pulse = 1 + 0.1 * Math.sin((TAU * t) / 40) * smooth(30, 60, t);
      const settle = lerp(1, 0.38, smooth(296, 316, t));
      return { translation: CENTER, rotation: [t * 1.6, t * 2.3, 35 + t * 0.7], scale: uniform(Math.max(0, grow * pulse * settle)) };
    }, { step: STEP });
    for (const [j, dirSign] of [[0, 1], [1, -1]] as const) {
      s.display(`halo-${j}`, { color: mix(pal.halo, pal.core, 0.15 * j), size: [1.9, 0.05, 1.9] }).path(0, DURATION, (u) => {
        const t = u * DURATION;
        const open = ease.outCubic(clamp((t - 6 - 6 * j) / 26)) * (1 - ease.inCubic(clamp((t - 290 - 4 * j) / 20)));
        return { translation: CENTER, rotation: [0, 45 + dirSign * 400 * spinFrac(t), dirSign * 22], scale: uniform(open) };
      }, { step: STEP });
    }

    // 六根水平指针：自内核伸出，与外环反向缓转
    for (let i = 0; i < 6; i++) {
      const len = i % 2 ? 2.2 : 3.3;
      s.display(`pointer-${i}`, { color: i % 2 ? pal.tooth : pal.rings[0], size: [0.1, 0.1, len] }).path(0, DURATION, (u) => {
        const t = u * DURATION;
        const ext = ease.outCubic(clamp((t - 8 - 3 * i) / 28)) * (1 - ease.inCubic(clamp((t - 284 - 2 * i) / 20)));
        const yaw = i * 60 - 150 * spinFrac(t);
        const a = (yaw * Math.PI) / 180;
        const dir: Vec3 = [Math.sin(a), 0, Math.cos(a)];
        return { translation: add3(CENTER, mul3(dir, (len / 2) * ext + 0.45)), rotation: [0, yaw, 0], scale: [Math.min(1, ext * 4), Math.min(1, ext * 4), ext] };
      }, { step: STEP });
    }

    // 圆环：每环 n 段，各段沿环排布；外环附带齿牙
    rings.forEach((r, k) => {
      const n = Math.max(8, Math.round(r.segments * p.density));
      const chord = 2 * r.radius * Math.sin(Math.PI / n);
      const color = pal.rings[k];
      for (let i = 0; i < n; i++) {
        const shade = mix(color, [1, 1, 1], i % 2 ? 0.08 : 0);
        s.display(`ring${k}-seg${i}`, { color: shade, size: [0.16, 0.3, chord * 1.04] }).path(0, DURATION, (u) => {
          const t = u * DURATION;
          const open = unfoldAt(k, i, n, t) * (1 - foldAt(k, i, n, t));
          const { dir, rotation } = onRing(ringFrame(k, t), (360 * i) / n);
          return { translation: add3(CENTER, mul3(dir, r.radius * open)), rotation, scale: uniform(open) };
        }, { step: STEP });
      }
      if (k === K - 1) {
        for (let i = 0; i < 12; i++) {
          s.display(`tooth-${i}`, { color: pal.tooth, size: [0.12, 0.4, 0.22] }).path(0, DURATION, (u) => {
            const t = u * DURATION;
            const open = ease.outBack(clamp((t - 66 - i) / 14)) * (1 - ease.inCubic(clamp((t - 250 - i * 0.8) / 12)));
            const { dir, rotation } = onRing(ringFrame(k, t), i * 30 + 15);
            return { translation: add3(CENTER, mul3(dir, (r.radius + 0.35) * Math.min(1, unfoldAt(k, n - 1, n, t)))), rotation, scale: uniform(Math.max(0, open)) };
          }, { step: STEP });
        }
      }
    });

    // 行星珠：沿各环追逐，比所在环转得更快
    for (let j = 0; j < 5; j++) {
      const k = j % K;
      const lap = (j % 2 ? -1 : 1) * (1.2 + 0.35 * j);
      const phase0 = rng.range(0, 360);
      s.display(`planet-${j}`, { color: pal.planet[j], size: uniform(0.34 - 0.03 * j) }).path(0, DURATION, (u) => {
        const t = u * DURATION;
        const show = ease.outBack(clamp((t - 58 - 4 * j) / 16)) * (1 - ease.inCubic(clamp((t - 255 - 3 * j) / 14)));
        const { dir } = onRing(ringFrame(k, t), phase0 + 360 * lap * spinFrac(t));
        return { translation: add3(CENTER, mul3(dir, rings[k].radius + 0.02)), rotation: [t * 3, t * 4.5, 20 * j], scale: uniform(Math.max(0, show)) };
      }, { step: STEP });
    }

    // 远处星点：斐波那契球面上 24 颗小方块，整体缓慢公转、错相明灭
    for (let i = 0; i < 24; i++) {
      const y = 1 - (2 * (i + 0.5)) / 24;
      const rad = Math.sqrt(1 - y * y);
      const a0 = i * 137.508;
      const twinkle = rng.range(0, TAU);
      s.display(`mote-${i}`, { color: pal.mote[i % 2] }).path(0, DURATION, (u) => {
        const t = u * DURATION;
        const a = ((a0 + 25 * spinFrac(t) * 4) * Math.PI) / 180;
        const pos: Vec3 = [CENTER[0] + Math.cos(a) * rad * 8, CENTER[1] + y * 4.5, CENTER[2] + Math.sin(a) * rad * 8];
        const vis = smooth(3 * i, 3 * i + 20, t) * (1 - smooth(266 + i, 296 + i, t));
        const k = vis * (0.12 + 0.07 * Math.sin((TAU * t) / 34 + twinkle));
        return { translation: pos, rotation: [45, 45 + t * 1.5, 0], scale: uniform(Math.max(0, k)) };
      }, { step: STEP * 2 });
    }
  },
});
