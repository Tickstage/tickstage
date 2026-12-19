import { writeFileSync } from 'node:fs';
import path from 'node:path';
import * as be from './backend.ts';
import { aiRuntime, combatToolchain, probeDirector } from './combat-backend.ts';

export interface ModuleAdapter {
  name: string;
  probe(): { available: boolean; reason?: string; detail?: unknown };
  adapterPoint: string;
}

function safeProbe(f: () => { available: boolean; reason?: string; detail?: unknown }): { available: boolean; reason?: string; detail?: unknown } {
  try {
    return f();
  } catch (e) {
    return { available: false, reason: `探测失败：${(e as Error).message}` };
  }
}

export const PENDING: ModuleAdapter[] = [
  {
    name: 'combat',
    adapterPoint: 'studio.encounter 已经由 encounter_* 工具（agent/src/combat-tools.ts、combat-runtime.ts）接到 combat/core、bridge-core 的 BridgeMain（utility）与 StudioAi 运行时（studio-ai，后端由 STUDIO_COMBAT_AI_RUNTIME 指定）；特效项目（tickstage.project.json）的场景合成里仍没有战斗轨道，接入时在合成阶段把回放编成 x-layers 轨道',
    probe: () => safeProbe(() => {
      const tc = combatToolchain();
      const available = tc.java.available && tc.core.available && be.toolchain().project.available;
      const sai = aiRuntime();
      return {
        available,
        reason: available
          ? `经 encounter_* 工具使用真实 combat/core（studio.encounter v1 → studio.replay v1）；策略 builtin、utility${tc.bridge.available ? '' : '（bridge jar 缺失，不可用）'}、studio-ai（${sai.available ? `可用，${sai.source === 'env' ? 'STUDIO_COMBAT_AI_RUNTIME' : '共享 bridge jar'}` : `不可用：${sai.reason}`}）；不进入特效项目的渲染与导出`
          : !be.toolchain().project.available ? '缺少 tickstage-project，使用 local/build.sh --out DIR 构建' : `combat/core 后端不可用：${!tc.java.available ? `java 缺失（${tc.java.hint}）` : `${tc.core.path} 不存在（${tc.core.hint}）`}`,
        detail: {
          tools: 'encounter_capabilities', coreJar: tc.core.sha256?.slice(0, 16), coreJarStale: tc.core.stale, bridgeJar: tc.bridge.sha256?.slice(0, 16), externalPolicy: tc.java.available && tc.bridge.available,
          studioAi: { available: sai.available, source: sai.source, sha256: sai.sha256?.slice(0, 16), reason: sai.available ? undefined : sai.reason },
        },
      };
    }),
  },
  {
    name: 'director',
    adapterPoint: '战斗回放经 encounter_direct 交给 combat/director 的 validate/plan/still/render（含 archetype=model 演员资产核对与可选 studio-combat-sound 配音）；特效项目 shots 的 {"director": …} 形态尚未接线',
    probe: () => safeProbe(() => {
      const d = probeDirector();
      return {
        available: !!d.available,
        reason: d.available
          ? `经 encounter_direct 使用 combat/director（validate / plan${d.renderAvailable ? ' / still / render' : '；二进制没有 render/still'}，只读同一份回放）；特效项目的场景合成不含导演轨道`
          : String(d.reason ?? 'director 不可用'),
        detail: { tools: 'encounter_direct', commands: d.commands, wired: d.wired, sha256: d.sha256 },
      };
    }),
  },
];

let layerProbe: { key: string; value: ReturnType<typeof probeLayerKindsUncached> } | undefined;

function probeLayerKindsUncached(dir: string): { available: boolean; kinds: string[]; reason?: string } {
  const tc = be.toolchain();
  if (!tc.studio.available) return { available: false, kinds: [], reason: `studio 二进制缺失（${be.BUILD_HINTS.studio}）` };
  const f = path.join(dir, 'probe-layers.json');
  writeFileSync(f, JSON.stringify({
    version: 1, id: 'probe', seed: 1, durationTicks: 20,
    camera: { eye: [0, 4, 8], target: [0, 0, 0], fov: 60 },
    environment: { sky: [0.5, 0.6, 0.8], ground: [0.3, 0.3, 0.3] },
    blocks: [], emitters: [],
    'x-layers': [{ kind: '__probe__', id: 'p' }],
  }));
  const r = be.studio(['validate', f]);
  const warn = [...(r.json?.warnings ?? []), ...(r.json?.errors ?? [])].find((w: any) => /layer/.test(String(w.code)));
  if (!warn) return { available: false, kinds: [], reason: '当前 studio 二进制不识别 x-layers（未出现分层诊断）' };
  const m = /[（(]已接通[：:]\s*([^）)]+)[）)]/.exec(String(warn.message));
  const kinds = m ? m[1].split(/[,，]\s*/).map((s) => s.trim()).filter(Boolean) : [];
  return { available: kinds.length > 0, kinds };
}

export function probeLayerKinds(dir: string): { available: boolean; kinds: string[]; reason?: string } {
  const key = be.toolchain().studio.sha256 ?? 'none';
  if (layerProbe?.key !== key) layerProbe = { key, value: probeLayerKindsUncached(dir) };
  return layerProbe.value;
}
