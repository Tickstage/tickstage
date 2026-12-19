import { synchronous } from './synchronous.ts';
import { isAsyncFunction } from 'node:util/types';
import { createHash } from 'node:crypto';
import { SceneBuilder } from './builder.ts';
import type { PhaseInfo } from './builder.ts';
import { describeSchema, resolveParams } from './params.ts';
import type { ParamInput, ParamSchema, ParamValues } from './params.ts';
import { Rng, deriveSeed } from './rng.ts';
import { checkInputSize, collapseIssues, validateScene } from './validate.ts';
import { checkPaper, parseTargets } from './delivery.ts';
import type { DeliveryCheck, Target } from './delivery.ts';
import type { RigReport } from './rig.ts';
import { sourceFromStack } from './source.ts';
import type { SceneStats } from './validate.ts';
import type { Scene, SceneIssue } from './types.ts';

export const SDK_VERSION = '0.1.0';
const EFFECT_MARK = 'mcmodels.effect/v1';
const EFFECT_ID_RE = /^[a-z0-9][a-z0-9-]{0,40}$/;
const VARIANT_RE = /^[a-z0-9][a-z0-9-]{0,20}$/;

export interface EffectDef<P extends ParamSchema> {
  id: string;
  title: string;
  description?: string;
  tags?: string[];
  params: P;
  variants?: Record<string, ParamInput>;
  durationTicks: number | ((p: ParamValues<P>) => number);
  defaultSeed?: number;
  targets?: Target[] | ((p: ParamValues<P>) => Target[]);
  build: (s: SceneBuilder, p: ParamValues<P>, rng: Rng) => void;
}

export interface Effect<P extends ParamSchema = ParamSchema> extends EffectDef<P> {
  readonly __kind: typeof EFFECT_MARK;
}

export function defineEffect<P extends ParamSchema>(def: EffectDef<P>): Effect<P> {
  return { ...def, __kind: EFFECT_MARK };
}

export function isEffect(x: unknown): x is Effect {
  return typeof x === 'object' && x !== null && (x as { __kind?: unknown }).__kind === EFFECT_MARK;
}

export interface BuildOptions {
  seed?: number;
  variant?: string;
  params?: ParamInput;
  id?: string;
  meta?: boolean;
  targets?: Target[];
}

export interface SceneManifest {
  sdkVersion: string;
  effect: string;
  title: string;
  file?: string;
  variant: string;
  seed: number;
  sceneId: string;
  params: ParamInput;
  phases: PhaseInfo[];
  stats?: SceneStats;
  sha256?: string;
  warnings: SceneIssue[];
  targets?: Target[];
  rigs?: RigReport[];
  delivery?: { paper: DeliveryCheck };
}

export interface BuildResult {
  ok: boolean;
  scene?: Scene;
  json?: string;
  manifest: SceneManifest;
  errors: SceneIssue[];
  warnings: SceneIssue[];
}

export function variantNames<P extends ParamSchema>(effect: Effect<P>): string[] {
  return ['default', ...Object.keys(effect.variants ?? {}).filter((v) => v !== 'default')];
}

function issue(code: string, message: string, extra: Partial<SceneIssue> = {}): SceneIssue {
  return { code, severity: 'error', path: '', message, ...extra };
}

export function stackSource(err: unknown): string | undefined {
  return sourceFromStack(err instanceof Error ? err.stack : undefined);
}

function withDeterminismGuard<T>(fn: () => T): T {
  const rand = Math.random;
  const now = Date.now;
  Math.random = () => {
    throw new Error('NONDETERMINISM: 效果脚本中禁止使用 Math.random()，请使用 build 的 rng 参数（rng.next()/rng.range()）');
  };
  Date.now = () => {
    throw new Error('NONDETERMINISM: 效果脚本中禁止使用 Date.now()，场景必须只依赖 seed 与参数');
  };
  try {
    return fn();
  } finally {
    Math.random = rand;
    Date.now = now;
  }
}

export function buildEffect<P extends ParamSchema>(effect: Effect<P>, opts: BuildOptions = {}, file?: string): BuildResult {
  const variant = opts.variant ?? 'default';
  const seed = opts.seed ?? effect.defaultSeed ?? 1;
  const errors: SceneIssue[] = [];
  const warnings: SceneIssue[] = [];
  const manifest: SceneManifest = {
    sdkVersion: SDK_VERSION,
    effect: effect.id,
    title: effect.title,
    file,
    variant,
    seed,
    sceneId: opts.id ?? `${effect.id}.${variant}.${seed}`,
    params: {},
    phases: [],
    warnings,
  };
  const fail = (): BuildResult => ({ ok: false, manifest, errors, warnings });

  if (!EFFECT_ID_RE.test(effect.id)) errors.push(issue('effect_id', `效果 id "${effect.id}" 应为小写字母数字和 -`, { source: file }));
  if (!Number.isSafeInteger(seed) || seed < 0) {
    errors.push(issue('invalid_seed', 'seed 必须是 0..9007199254740991 的整数', { path: 'seed', value: seed }));
  }
  if (variant !== 'default' && !effect.variants?.[variant]) {
    errors.push(issue('variant_unknown', `未知变体 "${variant}"`, { hint: `可用: ${variantNames(effect).join(', ')}` }));
  } else if (!VARIANT_RE.test(variant)) {
    errors.push(issue('variant_name', `变体名 "${variant}" 应为小写字母数字和 -`));
  }
  if (errors.length) return fail();

  const resolved = resolveParams(effect.params, [
    { label: `变体 ${variant}`, values: variant === 'default' ? effect.variants?.default : effect.variants?.[variant] },
    { label: '覆盖参数', values: opts.params },
  ]);
  manifest.params = resolved.raw;
  if (resolved.errors.length) {
    errors.push(...resolved.errors);
    return fail();
  }
  const p = resolved.values as ParamValues<P>;

  let builder: SceneBuilder;
  let targets: Target[];
  try {
    builder = withDeterminismGuard(() => {
      targets = parseTargets(opts.targets ?? (typeof effect.targets === 'function' ? effect.targets(p) : (effect.targets ?? ['preview'])));
      const duration = typeof effect.durationTicks === 'function' ? effect.durationTicks(p) : effect.durationTicks;
      if (!Number.isInteger(duration) || duration < 1) {
        throw new Error(`durationTicks 必须是正整数，得到 ${duration}`);
      }
      const b = new SceneBuilder(manifest.sceneId, seed, duration, new Rng(deriveSeed(seed, effect.id)));
      if (isAsyncFunction(effect.build)) throw new Error('effect.build must be synchronous');
      synchronous('effect.build', effect.build(b, p, b.rng));
      b.finalize();
      return b;
    });
  } catch (err) {
    const msg = err instanceof Error ? err.message : String(err);
    errors.push(
      issue(msg.startsWith('NONDETERMINISM') ? 'nondeterminism' : 'script_error', msg, {
        source: stackSource(err) ?? file,
        hint: '修正脚本后重跑；栈顶帧见 source',
      }),
    );
    return fail();
  }

  manifest.phases = builder.phases;
  manifest.targets = targets!;
  if (builder.rigs.length) manifest.rigs = builder.rigs.flatMap((r) => (r.report ? [r.report] : []));
  for (const i of builder.issues()) (i.severity === 'error' ? errors : warnings).push(i);

  const scene = builder.toScene(
    opts.meta === false
      ? undefined
      : { sdk: `mcfx@${SDK_VERSION}`, effect: effect.id, title: effect.title, variant, params: resolved.raw, phases: builder.phases },
  );
  const attach = (i: SceneIssue): SceneIssue => {
    const m = /^(emitters|blocks|displays)\[(\d+)\](?:\.keyframes\[(\d+)\])?/.exec(i.path);
    if (!m) return i;
    const n = Number(m[2]);
    const src =
      m[1] === 'emitters'
        ? builder.emitterSources[n]
        : m[1] === 'blocks'
          ? builder.blockSources[n]
          : ((m[3] !== undefined ? builder.displayTracks[n]?.keySources[Number(m[3])] : undefined) ?? builder.displaySources[n]);
    return src ? { ...i, source: src } : i;
  };
  const raw = validateScene(scene, { collapse: false });
  const skipCamera = errors.some((e) => e.code === 'missing_camera');
  const tooMany = raw.errors.find((i) => i.code === 'limit_exceeded' && i.path === 'emitters' && /发射器数/.test(i.message));
  if (tooMany) tooMany.hint = `${tooMany.hint}。发射器最多的脚本位置: ${topSources(builder.emitterSources)}`;
  const tooManyDisplays = raw.errors.find((i) => i.code === 'limit_exceeded' && i.path === 'displays');
  if (tooManyDisplays) tooManyDisplays.hint = `${tooManyDisplays.hint}。展示体最多的脚本位置: ${topSources(builder.displaySources)}`;
  errors.push(...collapseIssues(raw.errors.filter((i) => !(skipCamera && i.path.startsWith('camera'))).map(attach)));
  warnings.push(...collapseIssues(raw.warnings.map(attach)));
  manifest.stats = raw.stats;
  if (raw.errors.length === 0) {
    const paper = checkPaper(scene);
    manifest.delivery = { paper: { ...paper, issues: collapseIssues(paper.issues.map(attach)) } };
    if (targets!.includes('paper')) errors.push(...manifest.delivery.paper.issues);
  }
  if (errors.length) return { ...fail(), scene };

  const json = formatScene(scene);
  const tooLarge = checkInputSize(json);
  if (tooLarge) {
    errors.push(tooLarge);
    return { ...fail(), scene };
  }
  manifest.sha256 = sha256(json);
  return { ok: true, scene, json, manifest, errors, warnings };
}

function topSources(sources: readonly (string | undefined)[]): string {
  const n = new Map<string, number>();
  for (const s of sources) n.set(s ?? '?', (n.get(s ?? '?') ?? 0) + 1);
  return [...n.entries()]
    .sort((a, b) => b[1] - a[1])
    .slice(0, 3)
    .map(([s, c]) => `${s} ×${c}`)
    .join(', ');
}

export function sha256(text: string): string {
  return createHash('sha256').update(text).digest('hex');
}

export function formatScene(scene: Scene): string {
  const j = JSON.stringify;
  const list = (items: unknown[]) => (items.length === 0 ? '[]' : `[\n${items.map((x) => `    ${j(x)}`).join(',\n')}\n  ]`);
  const display = ({ keyframes, ...head }: NonNullable<Scene['displays']>[number]) =>
    `    ${j(head).slice(0, -1)},"keyframes":[\n${keyframes.map((k) => `      ${j(k)}`).join(',\n')}\n    ]}`;
  const displays = scene.displays?.length ? `[\n${scene.displays.map(display).join(',\n')}\n  ]` : undefined;
  const tail = [displays === undefined ? undefined : `  "displays": ${displays}`, scene.meta === undefined ? undefined : `  "meta": ${j(scene.meta)}`].filter(
    (x): x is string => x !== undefined,
  );
  return (
    [
      '{',
      `  "version": ${j(scene.version)},`,
      `  "id": ${j(scene.id)},`,
      `  "seed": ${j(scene.seed)},`,
      `  "durationTicks": ${j(scene.durationTicks)},`,
      `  "camera": ${j(scene.camera)},`,
      `  "environment": ${j(scene.environment)},`,
      `  "blocks": ${list(scene.blocks)},`,
      `  "emitters": ${list(scene.emitters)}${tail.length ? ',' : ''}`,
      ...tail.map((x, i) => (i < tail.length - 1 ? `${x},` : x)),
      '}',
    ].join('\n') + '\n'
  );
}

export function describeEffect<P extends ParamSchema>(effect: Effect<P>, file?: string): Record<string, unknown> {
  return {
    id: effect.id,
    title: effect.title,
    description: effect.description,
    tags: effect.tags ?? [],
    file,
    defaultSeed: effect.defaultSeed ?? 1,
    params: describeSchema(effect.params),
    variants: Object.fromEntries(variantNames(effect).map((v) => [v, effect.variants?.[v] ?? {}])),
  };
}
