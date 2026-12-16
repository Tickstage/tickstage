import { mkdirSync, realpathSync } from 'node:fs';
import path from 'node:path';
import { BackendUnavailable } from '../backend.ts';
import { MANIFEST, Project } from '../project.ts';
import { defaultWorkspace } from '../tools.ts';
import { EXIT, ToolError, readJson } from '../util.ts';
import { encounterFrames } from './encounter.ts';
import { sceneFrames } from './scene.ts';
import { makeSheet } from './sheet.ts';
import type { Request, ReviewOptions, ReviewResult } from './shared.ts';
export type { ReviewOptions, ReviewResult } from './shared.ts';

function select(doc: Request['manifest'], o: ReviewOptions): ReviewOptions {
  if ([o.fx, o.model, o.encounter].filter(x => x !== undefined).length > 1 ||
      (o.clip !== undefined && !o.model) || (o.event !== undefined && !o.encounter)) {
    throw new ToolError('invalid_argument', 'fx、model、encounter 只能选一个，clip 需要 model，event 需要 encounter');
  }
  for (const key of ['fx', 'model', 'encounter', 'clip', 'event'] as const) {
    if (o[key] !== undefined && (typeof o[key] !== 'string' || !o[key].trim())) throw new ToolError('invalid_argument', key + ' 不能为空');
  }
  if (o.fx || o.model || o.encounter) return o;
  const ids = Object.keys(doc.fx ?? {});
  const fx = ids.find(k => doc.fx[k].kind === 'scene') ?? ids.find(k => doc.fx[k].kind === 'model');
  if (fx) return { ...o, fx };
  const model = Object.keys(doc.models ?? {})[0];
  if (model) return { ...o, model };
  if (doc.combat?.encounters?.length && doc.preview?.director) return o;
  const particles = ids.find(k => doc.fx[k].kind === 'vanilla' && doc.fx[k].particles?.length);
  if (particles) return { ...o, fx: particles };
  throw new ToolError('no_visual_asset', '没有可预览的场景、模型、粒子或带导演配置的遭遇');
}

/** projectDir 是调用方准备的可写副本。工具缓存留在副本，交付文件全部独立放入 outDir。 */
export function review(projectDir: string, outDir: string, options: ReviewOptions): ReviewResult {
  try {
    return runReview(projectDir, outDir, options);
  } catch (e) {
    if (e instanceof BackendUnavailable) throw new ToolError('unavailable', e.message, EXIT.RUNTIME, { backend: e.backend });
    if (e instanceof Error && 'code' in e) throw e;
    const code = e instanceof SyntaxError ? 'json_syntax' : 'review_failed';
    throw new ToolError(code, e instanceof Error ? e.message : String(e), EXIT.RUNTIME);
  }
}

function runReview(projectDir: string, outDir: string, options: ReviewOptions): ReviewResult {
  if (!path.isAbsolute(projectDir) || !path.isAbsolute(outDir)) throw new ToolError('invalid_argument', '工程和产物目录必须为绝对路径');
  const root = realpathSync(projectDir);
  const project = Project.openRaw(root, defaultWorkspace(root));
  const manifest = readJson<Request['manifest']>(project.resolve(MANIFEST));
  if (manifest?.format !== 'tickstage.project' || manifest.version !== 1) throw new ToolError('manifest_invalid', '需要 tickstage.project v1');
  if (Object.values<any>(manifest.fx ?? {}).some(f => f?.kind === 'script')) throw new ToolError('script_untrusted', 'review 只接受纯数据工程，不运行作者脚本');
  const o = select(manifest, options);
  const [width, height] = (o.size ?? '640x360').split('x').map(Number);
  if (!/^\d+x\d+$/.test(o.size ?? '640x360') || width < 64 || height < 64 || width > 1920 || height > 1080 || width % 2 || height % 2) {
    throw new ToolError('bad_output', 'size 需为 64x64 至 1920x1080 的偶数宽高');
  }
  if (o.seed !== undefined && (!Number.isSafeInteger(o.seed) || o.seed < 0)) throw new ToolError('invalid_argument', 'seed 应为非负整数');
  if (o.ticks !== undefined && (!Array.isArray(o.ticks) || !o.ticks.length || !o.ticks.every(Number.isSafeInteger))) throw new ToolError('bad_range', 'ticks 应为非空整数数组');
  if (o.views !== undefined && (!Array.isArray(o.views) || !o.views.length || !o.views.every(v => typeof v === 'string' && /^[\w.-]+$/.test(v)))) throw new ToolError('bad_camera', 'views 应为非空镜头名数组');
  const views = o.views && [...new Set(o.views)];
  const ticks = o.ticks && [...new Set(o.ticks)];
  if ((ticks?.length ?? 1) * (views?.length ?? 1) > 240) throw new ToolError('too_many_frames', '一次最多检查 240 张静帧');
  const dir = path.join(realpathSync(outDir), 'frames');
  mkdirSync(dir);
  const warnings = new Set<string>();
  const req: Request = { ...o, project, manifest, views, ticks, dir, width, height, warnings };
  const result = (o.fx || o.model) ? sceneFrames(req) : encounterFrames(req);
  if (!result.frames.length) throw new ToolError('missing_frame', '后端没有返回图片');
  if (result.frames.length > 1) result.sheet = makeSheet(dir, result.frames, width, height);
  return { ...result, warnings: [...warnings] };
}
