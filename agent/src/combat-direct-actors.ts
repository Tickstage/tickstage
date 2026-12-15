/**
 * 导演层模型演员（visuals 里 `archetype: "model"` 的演员绑定，docs/director-actors.md）：
 * - 收集绑定（byId / byModel / byRole / byTeam / default 或任意位置的 archetype=model 对象），交给 directorDeps 核对 model / sidecar 文件；
 * - 按 director 的 look_for 规则算出这一局里哪些演员走模型绑定；
 * - 拿 director 自己的诊断（validate 或 render 报告）核对：每个模型演员都真的载入了与依赖哈希一致的资产，没有 actor.model.fallback。
 *   director 载入失败只记一条 warn 并改画回退外观、退出码仍为 0，所以不核对就会把回退外观当成模型作品交付。
 * - encounter_write 写 .bbmodel 的受控校验：严格 JSON、大小上限、贴图只认内嵌 PNG、不接受外部路径。
 */
import { readFileSync } from 'node:fs';

export const ACTOR_GROUPS = ['byId', 'byModel', 'byRole', 'byTeam'] as const;

export const BBMODEL_LIMITS = {
  maxBytes: 4 * 1024 * 1024,
  maxTextures: 32,
  maxTextureBytes: 2 * 1024 * 1024,
  maxTextureSide: 1024,
  maxElements: 4096,
  maxAnimations: 256,
};

export interface ActorBinding {
  /** JSON pointer（visuals 内）。 */
  ptr: string;
  /** director 诊断里的来源串（actors.byModel.<键> / actors.default）；不在 actors 分组下的绑定为 undefined（director 不会用它画演员）。 */
  source?: string;
  model?: string;
  sidecar?: string;
  rig?: any;
}

const unesc = (s: string) => s.replace(/~1/g, '/').replace(/~0/g, '~');

/** JSON pointer → director look 来源串。 */
export function bindingSource(ptr: string): string | undefined {
  const segs = ptr.split('/').slice(1).map(unesc);
  if (segs[0] !== 'actors') return undefined;
  if (segs.length === 2 && segs[1] === 'default') return 'actors.default';
  if (segs.length === 3 && (ACTOR_GROUPS as readonly string[]).includes(segs[1])) return `actors.${segs[1]}.${segs[2]}`;
  return undefined;
}

/** rig 里引用的模型动画名（值），用于静态提示缺失动画（director 同样会报 actor.anim.missing）。 */
export function rigAnimationNames(rig: any): { where: string; name: string }[] {
  const out: { where: string; name: string }[] = [];
  if (!rig || typeof rig !== 'object') return out;
  for (const k of ['clips', 'anims', 'actions', 'abilities', 'events'] as const) {
    const m = rig[k];
    if (m && typeof m === 'object') for (const [kk, v] of Object.entries(m)) if (typeof v === 'string') out.push({ where: `rig.${k}.${kk}`, name: v });
  }
  if (rig.phases && typeof rig.phases === 'object') {
    for (const [ph, v] of Object.entries<any>(rig.phases)) {
      if (!v || typeof v !== 'object') continue;
      for (const n of Array.isArray(v.layers) ? v.layers : []) if (typeof n === 'string') out.push({ where: `rig.phases.${ph}.layers`, name: n });
      if (typeof v.enter === 'string') out.push({ where: `rig.phases.${ph}.enter`, name: v.enter });
      if (v.clips && typeof v.clips === 'object') for (const [kk, n] of Object.entries(v.clips)) if (typeof n === 'string') out.push({ where: `rig.phases.${ph}.clips.${kk}`, name: n });
    }
  }
  if (typeof rig.fallback === 'string') out.push({ where: 'rig.fallback', name: rig.fallback });
  return out;
}

/** 按 director 的 look_for（byId → byModel → byRole → byTeam → default）算出每个演员的绑定来源。 */
export function lookSources(vis: any, actors: { id: string; model?: string; role?: string; team?: string }[]): Map<string, string> {
  const a = vis?.actors ?? {};
  const has = (g: string, k: unknown) => typeof k === 'string' && a[g] && typeof a[g] === 'object' && Object.hasOwn(a[g], k);
  const out = new Map<string, string>();
  for (const x of actors) {
    if (has('byId', x.id)) out.set(x.id, `actors.byId.${x.id}`);
    else if (has('byModel', x.model)) out.set(x.id, `actors.byModel.${x.model}`);
    else if (has('byRole', x.role)) out.set(x.id, `actors.byRole.${x.role}`);
    else if (has('byTeam', x.team)) out.set(x.id, `actors.byTeam.${x.team}`);
    else out.set(x.id, 'actors.default');
  }
  return out;
}

/** 回放文件里的演员定义（index 不带 model 字段，这里只取 actors 数组）。 */
export function replayActors(replayFile: string): { id: string; model?: string; role?: string; team?: string }[] {
  const doc = JSON.parse(readFileSync(replayFile, 'utf8'));
  return (Array.isArray(doc?.actors) ? doc.actors : []).map((x: any) => ({ id: String(x.id), model: typeof x.model === 'string' ? x.model : undefined, role: x.role, team: x.team }));
}

export interface ActorDepInfo {
  source: string;
  ptr: string;
  model: { path: string; sha256: string };
  sidecar?: { path: string; sha256: string };
  /** visuals 里写的原始字符串（director 按它去重并写进诊断）。 */
  modelRaw: string;
  sidecarRaw?: string;
}

export interface ActorRow {
  actor: string;
  binding: string;
  model: string;
  sidecar: string | null;
  sha256: string;
  sidecarSha256: string | null;
}

export interface ActorCheck {
  ok: boolean;
  /** 本局走模型绑定的演员。 */
  actors: ActorRow[];
  /** 本局走程序化原型的演员数。 */
  procedural: number;
  errors: { code: string; message: string; binding?: string; actor?: string; hint?: string }[];
  evidence: string;
}

/**
 * 用 director 的诊断核对模型演员：
 * - 走模型绑定的演员不得出现 actor.model.fallback（载入/解析失败后改画了回退外观）；
 * - 每个用到的 (model, sidecar) 都有 actor.asset，且其中 sha256 与依赖核对时的文件哈希一致（中途被改即不一致）；
 * - 报告给了 replay.actors[].look 时，与按 look_for 推算的绑定一致。
 */
export function verifyActors(diags: any[], looks: Map<string, string>, infos: ActorDepInfo[], evidence: string, reportActors?: { id: string; look?: string }[]): ActorCheck {
  const bySource = new Map(infos.map((i) => [i.source, i]));
  const errors: ActorCheck['errors'] = [];
  const rows: ActorRow[] = [];
  let procedural = 0;
  const list = Array.isArray(diags) ? diags : [];
  const assetMsgs = list.filter((d) => d?.code === 'actor.asset').map((d) => String(d.message ?? ''));
  const fallbacks = list.filter((d) => d?.code === 'actor.model.fallback');
  for (const d of fallbacks) {
    errors.push({ code: 'actor_model_fallback', binding: d.path, message: `director 没能载入模型，改画了回退外观：${d.message}`, hint: '按 deps / 消息修好模型或 sidecar（必须能被 studio-model 解析）后重试；不会把回退外观当作模型演员交付' });
  }
  if (reportActors) {
    for (const a of reportActors) {
      const want = looks.get(a.id);
      if (a.look && want && a.look !== want) errors.push({ code: 'actor_binding_mismatch', actor: a.id, message: `director 报告里 ${a.id} 的绑定是 ${a.look}，按 visuals 推算应为 ${want}` });
    }
  }
  const checkedKeys = new Set<string>();
  for (const [actor, src] of looks) {
    const info = bySource.get(src);
    if (!info) {
      procedural++;
      continue;
    }
    rows.push({ actor, binding: src, model: info.model.path, sidecar: info.sidecar?.path ?? null, sha256: info.model.sha256, sidecarSha256: info.sidecar?.sha256 ?? null });
    const key = `${info.modelRaw}|${info.sidecarRaw ?? ''}`;
    if (checkedKeys.has(key)) continue;
    checkedKeys.add(key);
    const cands = assetMsgs.filter((m) => m.startsWith(`${info.modelRaw} sha256=`));
    if (!cands.length) {
      if (!fallbacks.some((f) => f.path === src)) errors.push({ code: 'actor_asset_unconfirmed', binding: src, message: `director 没有报告 ${info.modelRaw} 已载入（缺 actor.asset），无法确认 ${actor} 画的是模型` });
      continue;
    }
    const matches = (msg: string) => {
      const m = /sha256=([0-9a-f]{64}) sidecar=([0-9a-f]{64}|-)/.exec(msg);
      return !!m && m[1] === info.model.sha256 && (m[2] === '-' ? null : m[2]) === (info.sidecar?.sha256 ?? null);
    };
    if (!cands.some(matches)) {
      const msg = cands[0];
      errors.push({ code: 'actor_asset_mismatch', binding: src, message: `director 载入的 ${info.modelRaw} 与依赖核对时的文件不同（director：${msg}；核对：model ${info.model.sha256.slice(0, 16)} sidecar ${info.sidecar?.sha256.slice(0, 16) ?? '-'}）；文件在核对后被改动`, hint: '重新发起同一请求（缓存键按新哈希重算）' });
    }
  }
  return { ok: !errors.length, actors: rows, procedural, errors, evidence };
}

// ---------------- .bbmodel 写入校验 ----------------

export interface BbIssue { severity: 'error' | 'warning'; pointer: string; message: string }

function pngSize(buf: Buffer): { w: number; h: number } | undefined {
  const sig = [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a];
  if (buf.length < 24 || sig.some((b, i) => buf[i] !== b) || buf.toString('latin1', 12, 16) !== 'IHDR') return undefined;
  return { w: buf.readUInt32BE(16), h: buf.readUInt32BE(20) };
}

/**
 * encounter_write 写 .bbmodel 前的校验（全部是数据检查，不执行任何内容）：
 * 严格 JSON（语法错误不写）、≤ maxBytes、对象根、meta.format_version、elements 非空且立方体坐标有限、
 * 贴图只认 data:image/png;base64 内嵌且是真 PNG（尺寸上限）、不带外部贴图路径、animations 为数组。
 */
export function checkBbmodelText(text: string): { doc?: any; issues: BbIssue[] } {
  const issues: BbIssue[] = [];
  const e = (pointer: string, message: string) => issues.push({ severity: 'error', pointer, message });
  const bytes = Buffer.byteLength(text, 'utf8');
  if (bytes > BBMODEL_LIMITS.maxBytes) {
    e('', `.bbmodel 有 ${bytes} 字节，超过上限 ${BBMODEL_LIMITS.maxBytes}`);
    return { issues };
  }
  let doc: any;
  try {
    doc = JSON.parse(text);
  } catch (x) {
    e('', `.bbmodel 必须是严格 JSON：${(x as Error).message}`);
    return { issues };
  }
  if (!doc || typeof doc !== 'object' || Array.isArray(doc)) {
    e('', '.bbmodel 的根必须是对象');
    return { issues };
  }
  if (typeof doc.meta?.format_version !== 'string') e('/meta/format_version', '缺少 meta.format_version（Blockbench 模型格式版本）');
  if (!Array.isArray(doc.elements) || !doc.elements.length) e('/elements', 'elements 必须是非空数组（没有可绘制的元素）');
  else {
    if (doc.elements.length > BBMODEL_LIMITS.maxElements) e('/elements', `elements 超过上限 ${BBMODEL_LIMITS.maxElements}`);
    doc.elements.forEach((el: any, i: number) => {
      if (!el || typeof el !== 'object' || Array.isArray(el)) return e(`/elements/${i}`, '元素必须是对象');
      if (el.type === undefined || el.type === 'cube') {
        for (const k of ['from', 'to'] as const) {
          if (!Array.isArray(el[k]) || el[k].length !== 3 || !el[k].every((n: unknown) => typeof n === 'number' && Number.isFinite(n))) e(`/elements/${i}/${k}`, `立方体的 ${k} 必须是 3 个有限数`);
        }
      }
    });
  }
  const tex = doc.textures ?? [];
  if (!Array.isArray(tex)) e('/textures', 'textures 必须是数组');
  else {
    if (tex.length > BBMODEL_LIMITS.maxTextures) e('/textures', `贴图数超过上限 ${BBMODEL_LIMITS.maxTextures}`);
    tex.forEach((t: any, i: number) => {
      const at = `/textures/${i}`;
      if (!t || typeof t !== 'object') return e(at, '贴图必须是对象');
      for (const k of ['path', 'relative_path'] as const) if (typeof t[k] === 'string' && t[k]) e(`${at}/${k}`, `贴图不接受外部路径（${k}="${t[k].slice(0, 80)}"）；只认内嵌 PNG，把 ${k} 置空`);
      const src = typeof t.source === 'string' ? t.source : '';
      const m = /^data:image\/png;base64,([A-Za-z0-9+/=\s]*)$/.exec(src);
      if (!m) return e(`${at}/source`, '贴图必须内嵌为 data:image/png;base64,…（studio-model 不读外部贴图）');
      const buf = Buffer.from(m[1], 'base64');
      if (buf.length > BBMODEL_LIMITS.maxTextureBytes) return e(`${at}/source`, `内嵌贴图 ${buf.length} 字节，超过上限 ${BBMODEL_LIMITS.maxTextureBytes}`);
      const sz = pngSize(buf);
      if (!sz) return e(`${at}/source`, '内嵌数据不是 PNG（签名或 IHDR 不对）');
      if (!sz.w || !sz.h || sz.w > BBMODEL_LIMITS.maxTextureSide || sz.h > BBMODEL_LIMITS.maxTextureSide) e(`${at}/source`, `贴图尺寸 ${sz.w}×${sz.h} 不在 1–${BBMODEL_LIMITS.maxTextureSide}`);
    });
  }
  if (doc.animations !== undefined) {
    if (!Array.isArray(doc.animations)) e('/animations', 'animations 必须是数组');
    else if (doc.animations.length > BBMODEL_LIMITS.maxAnimations) e('/animations', `动画数超过上限 ${BBMODEL_LIMITS.maxAnimations}`);
  }
  return { doc, issues };
}
