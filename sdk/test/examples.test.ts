import { test } from 'node:test';
import assert from 'node:assert/strict';
import { buildEffect, listEffectFiles, loadEffect, validateScene, variantNames, LIMITS } from '../src/index.ts';
import type { BuildResult, Effect, Scene } from '../src/index.ts';

const WORKS = ['frost-bloom', 'nebula-rite', 'copper-bell'];
const effects = new Map<string, Effect>();
for (const id of WORKS) {
  const r = await loadEffect(id);
  assert.ok(r.effect, JSON.stringify(r.error));
  effects.set(id, r.effect);
}
const built = new Map<string, BuildResult>();
for (const [id, e] of effects) built.set(id, buildEffect(e));
const scene = (id: string): Scene => built.get(id)!.scene!;

test('示例目录至少包含三件作品', () => {
  const ids = listEffectFiles().map((f) => f.split('/').pop()!.replace(/\.ts$/, ''));
  for (const id of WORKS) assert.ok(ids.includes(id), id);
});

for (const id of WORKS) {
  test(`${id}: 所有变体在多个种子下通过校验、字节可重现、预算内`, () => {
    const e = effects.get(id)!;
    assert.ok(variantNames(e).length >= 3, '至少 3 个变体');
    for (const variant of variantNames(e)) {
      for (const seed of [1, 7, 4294967295]) {
        const r = buildEffect(e, { seed, variant });
        assert.equal(r.ok, true, `${variant}/${seed}: ${JSON.stringify(r.errors)}`);
        assert.deepEqual(r.warnings, [], `${variant}/${seed} 不应有警告`);
        assert.equal(buildEffect(e, { seed, variant }).json, r.json);
        const v = validateScene(JSON.parse(r.json!));
        assert.equal(v.ok, true);
        assert.ok(v.stats!.peakParticles < LIMITS.warnPeakParticles, `峰值 ${v.stats!.peakParticles}`);
      }
    }
  });

  test(`${id}: 参数取极值仍能构建`, () => {
    const e = effects.get(id)!;
    for (const pick of ['min', 'max'] as const) {
      const params: Record<string, number | boolean> = {};
      for (const [k, spec] of Object.entries(e.params)) {
        if ((spec.type === 'number' || spec.type === 'int') && spec[pick] !== undefined) params[k] = spec[pick]!;
        if (spec.type === 'bool') params[k] = pick === 'max';
      }
      const r = buildEffect(e, { params });
      assert.equal(r.ok, true, `${pick}: ${JSON.stringify(r.errors)}`);
    }
  });

  test(`${id}: 至少 3 个命名阶段，并用到至少 3 种发射器`, () => {
    const r = built.get(id)!;
    assert.ok(r.manifest.phases.length >= 3);
    const kinds = new Set(scene(id).emitters.map((e) => e.kind));
    assert.ok(kinds.size >= 3, [...kinds].join());
    // 每个阶段内都要有发射活动
    for (const ph of r.manifest.phases) {
      assert.ok(
        scene(id).emitters.some((e) => e.start < ph.end && e.end > ph.start),
        `阶段 ${ph.name} 没有发射器`,
      );
    }
  });
}

test('三件作品的相机、环境、色板、阶段节奏彼此不同', () => {
  const avgColor = (s: Scene) => {
    const sum = [0, 0, 0];
    let w = 0;
    for (const e of s.emitters) {
      const k = e.count * (e.end - e.start);
      for (let i = 0; i < 3; i++) sum[i] += e.color[i] * k;
      w += k;
    }
    return sum.map((x) => x / w);
  };
  const dist = (a: number[], b: number[]) => Math.hypot(...a.map((x, i) => x - b[i]));
  for (let i = 0; i < WORKS.length; i++) {
    for (let j = i + 1; j < WORKS.length; j++) {
      const a = scene(WORKS[i]);
      const b = scene(WORKS[j]);
      const tag = `${WORKS[i]} vs ${WORKS[j]}`;
      assert.ok(dist(a.camera.eye, b.camera.eye) > 3, `${tag} 相机过于相似`);
      assert.ok(dist(a.environment.sky, b.environment.sky) > 0.05, `${tag} 天空色过于相似`);
      assert.ok(dist(avgColor(a), avgColor(b)) > 0.15, `${tag} 粒子平均色过于相似`);
      assert.notDeepEqual(
        built.get(WORKS[i])!.manifest.phases.map((p) => p.name),
        built.get(WORKS[j])!.manifest.phases.map((p) => p.name),
      );
    }
  }
});
