/**
 * 星莲机关 Astral Lotus —— 零粒子、层级驱动的机关法阵
 * 地面八枚阵石错峰升起、整组缓转；上方花冠从合拢的花苞升起，外八瓣、内六瓣分层错峰绽开，
 * 每瓣由瓣身与瓣尖两节铰接（绕各自根部 pivot 开合与卷曲），内外两层反向多圈旋转；
 * 倾斜的星环一边进动一边自转，六颗星珠各自翻滚；守灯人绕阵行走，提灯只跟随手的位置与朝向（yaw），
 * 头顶的灵火只跟随位置。全部运动用 rig 层级表达，构建时自适应烘焙成 displays，可直接交付 Paper。
 */
import { curve, defineEffect, hex, mix, param, progress, spinDeg, stagger } from '../../sdk/src/index.ts';
import type { RGB } from '../../sdk/src/index.ts';

const DURATION = 240;
const PALETTES: Record<string, { petal: RGB; tip: RGB; heart: RGB; stone: RGB; bead: RGB; keeper: RGB; lamp: RGB; sky: RGB; ground: RGB }> = {
  moon: { petal: hex('#cfd8f6'), tip: hex('#7f9cf0'), heart: hex('#ffe9a8'), stone: hex('#56607e'), bead: hex('#9fe6ff'), keeper: hex('#3b3f55'), lamp: hex('#ffd36b'), sky: hex('#0b1024'), ground: hex('#1b2033') },
  ember: { petal: hex('#ffc59a'), tip: hex('#e2553a'), heart: hex('#fff1c2'), stone: hex('#5d4236'), bead: hex('#ffb347'), keeper: hex('#4a2f2a'), lamp: hex('#fff0a0'), sky: hex('#1d0d0a'), ground: hex('#2b1a14') },
  jade: { petal: hex('#c9f2de'), tip: hex('#3fae84'), heart: hex('#fdfbd8'), stone: hex('#3f5a50'), bead: hex('#a6ffe0'), keeper: hex('#2c3d37'), lamp: hex('#e9ff9e'), sky: hex('#06140f'), ground: hex('#14231e') },
};

export default defineEffect({
  id: 'astral-lotus',
  title: '星莲机关',
  description: '零粒子层级作品：阵石、两层分节花瓣、进动星环与守灯人，全部由 rig 父子变换烘焙',
  tags: ['rig', 'displays', 'zero-particle', 'paper'],
  params: {
    palette: param.choice(['moon', 'ember', 'jade'], 'moon', '色板'),
    open: param.number(78, 40, 88, '花瓣绽开角（度，相对合拢）'),
    spread: param.number(0.5, 0, 0.7, '错峰占比：0 齐开，越大越像波浪'),
    spin: param.number(36, 0, 90, '外层转速（度/秒），内层反向 1.5 倍'),
    keeper: param.bool(true, '守灯人（8 个部件）'),
  },
  variants: { ember: { palette: 'ember', spin: 60, spread: 0.7 }, jade: { palette: 'jade', open: 60, spread: 0.2 }, solo: { keeper: false, spin: 20 } },
  durationTicks: DURATION,
  targets: ['preview', 'paper'],
  build(s, p) {
    const c = PALETTES[p.palette];
    s.camera({ eye: [0, 5.4, 10.5], target: [0, 1.9, 0], fov: 50 });
    s.environment({ sky: c.sky, ground: c.ground });
    s.phase('唤阵', 0, 50);
    s.phase('绽放', 50, 110);
    s.phase('周天', 110, 190);
    s.phase('合拢', 190, 240);

    const rig = s.rig('lotus');
    // 法阵：八枚阵石错峰升起、整组缓转，合拢时逆序沉回
    const ring = rig.node('ring', { pose: (t) => ({ translation: [0, 0, 0], rotation: [0, spinDeg(t, -10), 0] }) });
    for (let i = 0; i < 8; i++) {
      const arm = rig.node(`stone-arm${i}`, { parent: ring, pose: { rotation: [0, i * 45, 0] } });
      rig.part(`stone${i}`, {
        parent: arm, color: mix(c.stone, c.tip, (i % 2) * 0.25), size: [1.1, 0.18, 0.6],
        pose: (t) => {
          // 窗口 21 tick、相邻错开 3 tick：起点落在整 tick，带初速的缓动也不会在 tick 中间产生拐点
          const up = stagger(t, i, 8, 0, 42, 0.5, 'outCubic') * (1 - stagger(t, 7 - i, 8, 196, 238, 0.5, 'inOutSine'));
          return { translation: [0, 0.1 + 0.25 * up, 3.6], rotation: [90 * (1 - up), 0, 0], scale: up };
        },
      });
    }

    // 花冠：升起、轻浮、整体偏航；合拢后沉下
    const rise = curve([[0, 0.4], [50, 2.6, 'outCubic'], [195, 2.6], [240, 0.9, 'inOutSine']]);
    const crown = rig.node('crown', { pose: (t) => ({ translation: [0, rise(t) + 0.08 * Math.sin(t / 9), 0], rotation: [0, spinDeg(t, 12), 0] }) });
    const bloom = (t: number, i: number, n: number, outer: boolean) =>
      stagger(t, i, n, outer ? 50 : 70, outer ? 100 : 110, p.spread, 'inOutSine') * (1 - stagger(t, i, n, outer ? 200 : 186, outer ? 238 : 224, p.spread, 'inOutSine'));
    for (const [layer, n, r0, len, tipLen, dir] of [['outer', 8, 0.35, 1.3, 0.8, 1], ['inner', 6, 0.2, 0.95, 0.55, -1.5]] as const) {
      const spinNode = rig.node(layer, { parent: crown, pose: (t) => ({ rotation: [0, spinDeg(t, p.spin * dir, 110) * progress(t, 100, 130), 0] }) });
      for (let i = 0; i < n; i++) {
        const az = (360 / n) * i + (layer === 'inner' ? 30 : 0);
        const arm = rig.node(`${layer}-arm${i}`, { parent: spinNode, pose: { rotation: [0, az, 0] } });
        const k = (t: number) => bloom(t, i, n, layer === 'outer');
        const petal = rig.part(`${layer}${i}`, {
          parent: arm, color: c.petal, size: [layer === 'outer' ? 0.55 : 0.42, 0.06, len],
          pose: (t) => ({ translation: [0, 0, r0 + len / 2], pivot: [0, 0, -len / 2], rotation: [-(86 - p.open * k(t)) * (layer === 'outer' ? 1 : 1.05), 0, 0], scale: progress(t, 10, 40, 'outCubic') }),
        });
        rig.part(`${layer}${i}-tip`, {
          parent: petal, color: mix(c.petal, c.tip, 0.85), size: [layer === 'outer' ? 0.42 : 0.3, 0.05, tipLen],
          pose: (t) => ({ translation: [0, 0, len / 2 + tipLen / 2], pivot: [0, 0, -tipLen / 2], rotation: [-28 + 40 * k(t) + 8 * k(t) * Math.sin((t - 110) / 7 + i), 0, 0] }),
        });
      }
    }
    rig.part('heart', {
      parent: crown, color: c.heart, size: [0.5, 0.8, 0.5],
      pose: (t) => ({ translation: [0, 0.35, 0], spin: { axis: [0.35, 1, 0], deg: spinDeg(t, 90) }, scale: progress(t, 20, 60, 'outBack') * (1 + 0.12 * Math.sin(t / 5)) * (1 - progress(t, 215, 238)) }),
    });

    // 星环：倾斜并绕世界 Y 进动，环自身自转，六颗星珠各自翻滚
    const tilt = rig.node('halo-tilt', { parent: crown, pose: (t) => ({ translation: [0, 0.6, 0], rotation: [24 * progress(t, 60, 110, 'inOutSine'), spinDeg(t, -30), 0] }) });
    const halo = rig.node('halo', { parent: tilt, pose: (t) => ({ spin: { axis: [0, 1, 0], deg: spinDeg(t, 50) }, scale: progress(t, 55, 100, 'outCubic') * (1 - progress(t, 185, 215, 'inOutSine')) }) });
    for (let i = 0; i < 6; i++) {
      const arm = rig.node(`bead-arm${i}`, { parent: halo, pose: { rotation: [0, i * 60, 0] } });
      rig.part(`bead${i}`, { parent: arm, color: mix(c.bead, c.heart, i % 2 ? 0.4 : 0), size: [0.28, 0.28, 0.28], pose: (t) => ({ translation: [0, 0, 3], spin: { axis: [1, 1, 0], deg: spinDeg(t, 60 + 10 * i) } }) });
    }

    if (!p.keeper) return;
    // 守灯人：沿半径 5.2 的圆行走，朝向切线；提灯挂在右手，只继承朝向的 yaw；灵火只跟随头部位置
    const walk = (t: number) => -60 + spinDeg(t, 22);
    const keeper = rig.node('keeper', { pose: (t) => {
      const a = (walk(t) * Math.PI) / 180;
      return { translation: [5.2 * Math.sin(a), 0, 5.2 * Math.cos(a)], rotation: [0, walk(t) + 90, 0] };
    } });
    const step = (t: number) => Math.sin(t / 3.2);
    const body = rig.part('body', { parent: keeper, color: c.keeper, size: [0.5, 0.75, 0.3], pose: (t) => ({ translation: [0, 1.08 + 0.03 * Math.abs(step(t)), 0] }) });
    const head = rig.part('head', { parent: body, color: mix(c.keeper, c.petal, 0.5), size: [0.34, 0.34, 0.34], pose: { translation: [0, 0.58, 0] } });
    for (const side of [-1, 1]) {
      rig.part(side < 0 ? 'leg-l' : 'leg-r', { parent: keeper, color: c.keeper, size: [0.16, 0.7, 0.18], pose: (t) => ({ translation: [0.13 * side, 0.35, 0], pivot: [0, 0.35, 0], rotation: [28 * side * step(t), 0, 0] }) });
    }
    rig.part('arm-l', { parent: body, color: c.keeper, size: [0.13, 0.6, 0.13], pose: (t) => ({ translation: [-0.33, 0.06, 0], pivot: [0, 0.3, 0], rotation: [24 * step(t), 0, 0] }) });
    const armR = rig.part('arm-r', { parent: body, color: c.keeper, size: [0.13, 0.6, 0.13], pose: (t) => ({ translation: [0.33, 0.06, 0], pivot: [0, 0.3, 0], rotation: [-55 + 6 * step(t), 0, 0] }) });
    const hand = rig.node('hand', { parent: armR, pose: { translation: [0, -0.3, 0] } });
    rig.part('lantern', { parent: hand, inherit: { rotation: 'yaw' }, color: c.lamp, size: [0.22, 0.3, 0.22], pose: { translation: [0, -0.2, 0] } });
    rig.part('wisp', { parent: head, inherit: { rotation: 'none', scale: false }, color: mix(c.lamp, c.bead, 0.5), size: [0.14, 0.14, 0.14], pose: (t) => ({ translation: [0.45 * Math.cos(t / 6), 0.55 + 0.08 * Math.sin(t / 4), 0.45 * Math.sin(t / 6)], spin: { axis: [0, 1, 1], deg: spinDeg(t, 180) } }) });
  },
});
