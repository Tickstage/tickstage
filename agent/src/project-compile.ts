/** 原生编译器负责能力判定、落盘与复核。这里仅限制调用边界并汇总长报告。 */
import { mkdtempSync, rmSync } from 'node:fs';
import path from 'node:path';
import { validateProject } from './author-project.ts';
import { native } from './backend.ts';
import { MANIFEST, Project } from './project.ts';
import type { ToolDef, ToolEnv, ToolOutput } from './tools.ts';
import { EXIT, ToolError, ensureDir, rel, writeJson } from './util.ts';

const TARGETS = ['studio-combat', 'vanilla-fx', 'mythicmobs', 'modelengine', 'ember'];

export function checkCompilerInputs(p: Project) {
  const file = p.load(MANIFEST);
  if (file.syntax) throw new ToolError('manifest_invalid', file.syntax.message, EXIT.INVALID, { source: file.syntax });
  const manifest = file.value as any;
  if (!p.trusted && Object.values<any>(manifest?.fx ?? {}).some((fx) => fx?.kind === 'script')) {
    throw new ToolError('script_untrusted', '编译含脚本的工程需宿主显式指定 --trust-scripts', EXIT.RUNTIME);
  }
  if (manifest?.targets?.ember?.compiler) {
    throw new ToolError('compiler_path', '不能通过项目指定可执行程序。由宿主配置 EMBER_COMPILER_BIN。');
  }
}

function compile(args: any, env: ToolEnv): ToolOutput {
  const mode = args.mode ?? 'check';
  if (mode === 'capabilities') {
    const result = native('compiler', ['capabilities']);
    return { exitCode: EXIT.OK, data: { ...result, targets: result.targets.filter((t: any) => !args.targets || args.targets.includes(t.target)) } };
  }
  if (!args.project) throw new ToolError('usage', '需要 project');
  const p = Project.openRaw(path.resolve(env.cwd, args.project), env.ws);
  if (mode === 'verify') {
    if (!args.delivery || !/^out\/deliveries\/build-[a-zA-Z0-9]+$/.test(args.delivery)) throw new ToolError('usage', 'delivery 取自之前的 project_compile');
    const result = native('compiler', ['verify', p.resolve(args.delivery)]);
    return { exitCode: result.ok ? EXIT.OK : EXIT.INVALID, data: result };
  }
  checkCompilerInputs(p);
  if (!args.targets || args.targets.includes('studio-combat')) {
    const checked = validateProject(p.root, env);
    if (!checked.data.ok) return checked;
  }
  const argv = [mode, p.root];
  if (args.targets) argv.push('--targets', args.targets.join(','));
  else if (mode === 'compile') throw new ToolError('usage', 'compile 需指定 targets');
  if (args.modelProvider) argv.push('--model-provider', args.modelProvider);
  for (const a of args.accept ?? []) argv.push('--accept', a);
  const base = p.outDir('deliveries');
  ensureDir(base);
  const output = mkdtempSync(path.join(base, mode === 'compile' ? 'build-' : 'check-'));
  let retain = false;
  try {
    if (mode === 'compile') argv.push('--out', output);
    const result = native('compiler', argv, p.root);
    if (!result.targets) return { exitCode: EXIT.INVALID, data: result };
    const offset = args.offset ?? 0;
    const targets: Record<string, any> = {};
    const predictionScope: Record<string, any> = {};
    for (const [id, report] of Object.entries<any>(result.targets)) {
      const trackCounts: Record<string, number> = {};
      const degraded: any[] = [];
      for (const item of report.occurrences) {
        trackCounts[item.decision] = (trackCounts[item.decision] ?? 0) + 1;
        if (!['exported', 'baked', 'preview_only'].includes(item.decision)) degraded.push(item);
      }
      const published = mode === 'compile' && result.ok;
      const file = published ? path.join(output, result.projectId, id, 'compile-report.json') : path.join(output, id + '.json');
      if (!published) writeJson(file, report);
      predictionScope[id] = report.predictionScope;
      targets[id] = { implemented: report.implemented, status: report.status, plan: report.plan, predictionScope: report.predictionScope,
        accepted: report.accepted, acceptTemplate: report.acceptTemplate, trackCounts, degraded: degraded.slice(offset, offset + 40), degradationCount: degraded.length, nextOffset: degraded.length > offset + 40 ? offset + 40 : undefined,
        warnings: report.warnings.slice(0, 30), errors: report.errors.slice(0, 30), report: rel(p.root, file) };
    }
    const verification = result.ok && mode === 'compile' ? native('compiler', ['verify', output]) : undefined;
    const ok = result.ok && (!verification || verification.ok);
    retain = true;
    return { exitCode: ok ? EXIT.OK : EXIT.INVALID, data: {
      ok, status: !result.ok ? result.status : !ok ? 'invalid' : mode === 'compile' ? 'compiled' : 'checked',
      predictionScope, targets, code: result.code, error: result.error, acceptTemplate: result.acceptTemplate,
      delivery: verification?.ok ? rel(p.root, output) : undefined, verification, warnings: result.warnings,
      inGameVerified: false,
    } };
  } finally {
    if (!retain) rmSync(output, { recursive: true, force: true });
  }
}

export const COMPILE_TOOL: ToolDef = {
  name: 'project_compile', title: '检查降级、编译与复核', writes: 'outputs', idempotent: false,
  description: 'mode=capabilities 列出目标与实现状态。check 默认检查目标并列出降级，compile 指定 targets 编译至工程内新目录并独立 verify。绝不自动确认降级。verify 用 delivery 复核。未部署。',
  inputSchema: { type: 'object', additionalProperties: false, properties: {
    project: { type: 'string', minLength: 1 }, mode: { enum: ['check', 'compile', 'verify', 'capabilities'] },
    targets: { type: 'array', minItems: 1, uniqueItems: true, items: { enum: TARGETS } },
    accept: { type: 'array', items: { type: 'string', minLength: 1 }, description: '逐项确认。取自 acceptTemplate，替换 <reason> 为真实原因，如 studio-combat:model.spawn_lag:approximate:允许首帧延迟' },
    offset: { type: 'integer', minimum: 0, description: '各目标降级条目的起始下标，每页 40 条；完整记录在 report。' },
    modelProvider: { enum: ['modelengine', 'ember'] }, delivery: { type: 'string' },
  } },
  handler: compile,
};
