/**
 * 最小模板：复制为 examples/effects/<id>.ts 后修改（文件名以 _ 开头的不会出现在 list 中）。
 * 运行：node sdk/src/cli.ts inspect examples/effects/<id>.ts
 */
import { defineEffect, hex, param, polar, TAU } from '../../sdk/src/index.ts';

export default defineEffect({
  id: 'my-effect',
  title: '我的特效',
  params: {
    petals: param.int(5, 3, 12, '花瓣数'),
    tint: param.color('#ffcc66', '主色'),
  },
  variants: { dense: { petals: 10 } },
  durationTicks: 100,
  build(s, p, rng) {
    s.camera({ eye: [0, 5, 12], target: [0, 1.5, 0], fov: 55 });
    s.environment({ sky: [0.05, 0.05, 0.1], ground: [0.2, 0.2, 0.22] });
    s.block({ position: [0, 0.5, 0], size: [2, 1, 2], color: hex('#555566') });

    s.phase('绽开', 0, 60, (ph) => {
      for (let i = 0; i < p.petals; i++) {
        const a = (i / p.petals) * TAU;
        s.animate('trail', {
          start: ph.start + i * 4,
          end: ph.start + i * 4 + 30,
          position: (t) => polar(t * 4, a + t, 1.2 + t),
          color: p.tint,
          alphaEnd: 0,
          count: 3,
          lifetime: 25,
        });
      }
    });
    s.phase('收束', 60, 100, (ph) => {
      s.burst({ start: ph.start, duration: 3, position: [0, 2, 0], color: p.tint, colorEnd: [1, 1, 1], alphaEnd: 0, count: 60, speed: 0.25, lifetime: 30, size: 0.18 });
      s.ring({ start: ph.at(0.3), duration: 2, position: [0, 1.1, 0], color: p.tint, count: 40, radius: 1.5, speed: rng.range(0.15, 0.25) });
    });
  },
});
