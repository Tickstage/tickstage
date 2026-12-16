/**
 * 唯一的工具注册表：CLI 子命令与 MCP tools 都从这里生成（同名、同描述、同 JSON Schema、同 handler）。
 * 约束：不提供任意 shell；不部署、不外发；所有写入限定在工作区内的项目目录，产物只进 out/ 与 .studio-agent/。
 */
import { cpSync, existsSync, mkdtempSync, readFileSync, readdirSync, rmSync } from 'node:fs';
import path from 'node:path';
import Ajv from 'ajv';
import * as be from './backend.ts';
import { enrich, summarize } from './diagnose.ts';
import { deliveryBudget, deliveryCaps, preflight, previewBudget } from './export-budget.ts';
import { layerExportGuide } from './export-layers.ts';
import type { Diagnostic } from './diagnose.ts';
import * as eng from './engine.ts';
import { splitPointer, joinPointer, parseWithPositions, JsonSyntaxError } from './jsonpos.ts';
import { BALANCE_TOOL } from './project-balance.ts';
import { COMPILE_TOOL } from './project-compile.ts';
import { AUTHOR_TOOLS, editDefinition } from './author-project.ts';
import { CombatUnavailable } from './combat-backend.ts';
import { COMBAT_TOOLS } from './combat-tools.ts';
import { ITERATE_TOOLS } from './iterate-tools.ts';
import { PENDING, probeLayerKinds } from './modules.ts';
import { diffImages, readPng, writePng } from './png.ts';
import { EXPORT_TARGET, MANIFEST, Project, effectManifest, resolveIdPointer } from './project.ts';
import type { Workspace } from './project.ts';
import { STATUS_VOCABULARY, topics } from './schema.ts';
import { AGENT_VERSION, EXIT, ToolError, guardOutputs, ensureDir, isDir, isFile, isInside, realish, rel, stableStringify, tryReadJson, writeAtomic, writeJson } from './util.ts';

export interface ToolEnv { ws: Workspace; cwd: string; traceFile?: string }

export interface ToolOutput {
  data: Record<string, any>;
  exitCode: number;
  /** MCP 可附带的图片（项目内路径）。 */
  images?: string[];
  /** 已复核的图片，防止验收与 MCP 附图之间再次按路径取到别的内容。 */
  imageBytes?: Buffer[];
}

export interface ToolDef {
  name: string;
  title: string;
  description: string;
  inputSchema: Record<string, any>;
  /** none：只读；project：写项目源文件；outputs：只写 out/ 与 .studio-agent/。 */
  writes: 'none' | 'project' | 'outputs';
  idempotent?: boolean;
  handler: (args: any, env: ToolEnv) => ToolOutput;
}

export const EXAMPLES_DIR = path.join(be.STUDIO_ROOT, 'examples/projects');

const projectArg = { type: 'string', description: '项目目录（相对当前工作目录或绝对路径，必须在工作区内）' };
const nameList = (what: string) => ({ oneOf: [{ type: 'string' }, { type: 'array', items: { type: 'string' } }], description: `${what}名，或数组；"*" 表示全部；省略用 defaults` });
const timeSpec = { oneOf: [{ type: 'number' }, { type: 'string' }], description: 'tick 数、"2.5s"、"50%" 或 "end"' };

function exitFor(status: string | undefined, ok: boolean): number {
  if (ok) return EXIT.OK;
  if (status === 'unavailable') return EXIT.RUNTIME;
  return EXIT.INVALID;
}

function open(args: { project: string; fx?: string }, env: ToolEnv, raw = false): { p: Project; run: eng.Run } {
  if (typeof args.project !== 'string' || !args.project) throw new ToolError('usage', '需要 project');
  const dir = path.resolve(env.cwd, args.project);
  const p = raw ? Project.openRaw(dir, env.ws) : Project.open(dir, env.ws, args.fx);
  return { p, run: new eng.Run(p, args.project) };
}

function tag(ds: Diagnostic[], target: string): Diagnostic[] {
  return ds.map((d) => ({ target, ...d }));
}

/** 同一内容诊断在多机位/多输出下只保留一份；「缺字段」若由同元素的拼写错误引起，只保留改名修复。 */
function dedupe(ds: Diagnostic[]): Diagnostic[] {
  const seen = new Set<string>();
  const renames = new Map<string, Diagnostic>();
  for (const d of ds) {
    const ops = (d.fix?.args as any)?.ops;
    if ((d.code === 'unknown_field' || d.code === 'unrendered_field') && ops?.length === 2) renames.set(`${(d.fix!.args as any).file}#${ops[1].pointer}`, d);
  }
  for (const d of ds) {
    const ops = (d.fix?.args as any)?.ops;
    if (d.code !== 'missing_field' || ops?.length !== 1) continue;
    const r = renames.get(`${(d.fix!.args as any).file}#${ops[0].pointer}`);
    if (r) {
      delete d.fix;
      d.suggestion = `很可能是同一元素里的 "${r.scene?.pointer.split('/').at(-1)}" 拼错导致：用那条诊断的 fix 改名即可`;
      d.causedBy = r.scene?.pointer;
    }
  }
  return ds.filter((d) => {
    const k = stableStringify({ c: d.code, m: d.message, s: d.source, p: d.scene });
    if (seen.has(k)) return false;
    seen.add(k);
    return true;
  });
}

function stagesSummary(run: eng.Run) {
  const by: Record<string, { hit: number; miss: number; always: number }> = {};
  for (const s of run.stages) {
    by[s.stage] ??= { hit: 0, miss: 0, always: 0 };
    by[s.stage][s.cache]++;
  }
  return { events: run.stages.map((s) => ({ ...s, key: s.key.slice(0, 12) })), byStage: by };
}

// ---------------- 能力发现 ----------------

function capabilities(args: { probeGpu?: boolean }, env: ToolEnv): ToolOutput {
  const tc = be.toolchain();
  ensureDir(env.cwd);
  const dir = mkdtempSync(path.join(env.cwd, '.probe-'));
  try {
    return capabilityReport(args, env, tc, dir);
  } finally { rmSync(dir, { recursive: true, force: true }); }
}

function capabilityReport(args: { probeGpu?: boolean }, env: ToolEnv, tc: be.Toolchain, dir: string): ToolOutput {
  const layers = probeLayerKinds(dir);
  let gpu: Record<string, unknown> = { status: 'unknown', note: '传 probeGpu:true 做一次 64×36 的真实渲染探测' };
  if (args.probeGpu && tc.studio.available) {
    const scene = path.join(dir, 'probe-gpu.json');
    writeAtomic(scene, JSON.stringify({ version: 1, id: 'probe-gpu', seed: 1, durationTicks: 4, camera: { eye: [0, 3, 6], target: [0, 0, 0], fov: 60 }, environment: { sky: [0.5, 0.6, 0.8], ground: [0.3, 0.3, 0.3] }, blocks: [{ position: [0, 0.5, 0], size: [1, 1, 1], color: [0.8, 0.2, 0.2] }], emitters: [] }));
    const r = be.studio(['png', scene, '--at', '0', '--size', '64x36', '--out', path.join(dir, 'probe-gpu.png')]);
    gpu = r.ok ? { status: 'available', ms: r.ms } : { status: 'unavailable', errors: be.backendErrors(r, 'gpu') };
  }
  let exportCaps: any;
  if (tc.studioFx.available) {
    const r = be.studioFx(['capabilities']);
    exportCaps = r.json;
  }
  let limits: unknown = 'sdk 不可用';
  try {
    limits = be.sdkLimits() ?? limits;
  } catch {
    /* 留默认 */
  }
  const trustedHere = env.ws.trustedScriptRoots.length ? env.ws.trustedScriptRoots.map((r) => rel(env.cwd, r) || '.') : [];
  return {
    exitCode: EXIT.OK,
    data: {
      ok: true,
      tool: { name: 'studio-agent', version: AGENT_VERSION, interfaces: ['cli: node agent/src/cli.ts <tool> --json {…}', 'mcp: node agent/src/mcp.ts（stdio）'] },
      projectWorkflow: [
        'project_schema topic=guide → project_create 在空目录创建统一工程（无需范例）',
        'project_apply 一次提交原创 models、fx、combat 和 edits。read_file 看源文件，project_validate 校验全部拆分定义',
        'encounter_simulate → encounter_query 按 release、phase 定位 tick → encounter_direct mode=still 返回镜头 PNG。render 选 fx 单独看模型动画',
        'project_balance 指定 seeds → project_apply 调参 → project_balance against=旧 id，encounter_diff 比较同种子的 runId',
        'project_compile mode=capabilities/check 查看目标与降级；明确同意后再 compile 并验证交付。不部署',
      ],
      workflow: [
        'schema / examples：读格式与范例',
        'create_project：在空目录建一个可修改的原创项目（数据文件）',
        'validate：合成并校验，错误定位到 文件:行:字段 与 tick，附修复建议和可直接调用的 fix',
        'patch_json / write_file：修改源文件',
        'render：mode=full 整片作品目录 / frames 指定帧 / range 时间段片段；变体×机位×输出批量；按哈希只重跑变化部分',
        'versions / report：读取视频、封面、关键帧路径与统计',
        'compare：两个版本的参数、统计与逐像素差异',
        'select：选定交付版本',
        'export：检查导出目标并产出交付包；verify_package：独立复核',
        'iterate_*：目标 + 受约束参数表 → 真实出帧并量化（出框/覆盖/遮挡/过曝/对比/时间覆盖）→ 外部模型带理由修改（iterate_step）或内置有界搜索（iterate_auto）→ 保留最佳、可回退 → iterate_apply 写回并出版本，再 export / verify_package；事件流 out/iterations/<runId>/events.jsonl',
      ],
      backends: {
        project: { available: tc.project.available, sha256: tc.project.sha256?.slice(0, 16), hint: tc.project.hint },
        compiler: { available: tc.compiler.available, sha256: tc.compiler.sha256?.slice(0, 16), hint: tc.compiler.hint },
        studio: { available: tc.studio.available, sha256: tc.studio.sha256?.slice(0, 16), hint: tc.studio.available ? undefined : tc.studio.hint, role: 'core 校验 / 仿真统计 / GPU 离线渲染（PNG、MP4、作品目录）' },
        studioFx: { available: tc.studioFx.available, sha256: tc.studioFx.sha256?.slice(0, 16), hint: tc.studioFx.available ? undefined : tc.studioFx.hint, role: '导出：from-scene → build → verify' },
        sdk: { available: tc.sdk.available, role: '可信 TS 脚本构建（仅 ts 项目且目录已授信）' },
        node: { version: tc.node.version },
        ffmpeg: { available: tc.ffmpeg.available, version: tc.ffmpeg.version, role: 'MP4 编码（后端内部）与 range 片段编码' },
        gpu,
      },
      inputs: {
        data: { available: true, default: true, note: 'JSON 数据文件：base + include 片段 + 变体 set/remove + 机位 + 输出' },
        ts: {
          available: tc.sdk.available,
          trustedRoots: trustedHere,
          note: trustedHere.length ? '只有位于这些目录内的 ts 项目会执行脚本（脚本有完整 Node 权限）' : '宿主未授信任何目录：ts 项目一律不执行（启动参数 --trust-scripts <dir> 才能开启，工具调用无法自行授信）',
        },
      },
      modules: {
        particles: { available: tc.studio.available, note: 'ring/burst/spiral/trail 发射器' },
        displays: { available: tc.studio.available, note: '可动长方体；导出时成为物品展示实体' },
        cameraKeyframes: { available: tc.studio.available, note: '仅预览（导出目标无镜头控制）' },
        layers: { available: layers.available, kinds: layers.kinds, reason: layers.reason, note: `场景 x-layers；种类由后端实测得到（字段以后端 validate 的诊断为准，参见 docs/scene-layers.md）。能否进导出包以 studio-fx 自报为准，见 targets["${EXPORT_TARGET}"].layers（含可实跑的导出范例与命令）` },
        ...Object.fromEntries(PENDING.map((m) => [m.name, { ...m.probe(), adapterPoint: m.adapterPoint }])),
      },
      targets: {
        preview: { status: tc.studio.available ? 'available' : 'unavailable', level: 'preview', note: '离线 GPU 预览，只近似 Minecraft 观感（report.render.verified=false）', budget: previewBudget() },
        [EXPORT_TARGET]: { status: tc.studioFx.available ? 'available' : 'unavailable', level: 'exported', requires: ['至少一个模型：displays 元素，或被导出的分层（纯分层零 displays 也可）', '对 approximate/requires_mod/unsupported 能力在 targets.vanillaFx.accept 中显式确认'], capabilities: exportCaps?.features?.map((f: any) => ({ feature: f.feature, level: f.level })), layers: layerExportGuide(exportCaps, be.STUDIO_ROOT), budget: deliveryBudget(EXPORT_TARGET, exportCaps) },
        inGame: { status: 'unavailable', note: '本工具不启动游戏/服务器，也不部署；实机验证需由外部流程提供证据' },
      },
      statuses: STATUS_VOCABULARY,
      limits,
      limitsScope: `limits 是 studio-core/SDK 的预览与 validate 上限（如 maxDisplays），不是导出上限；导出目标的交付预算见 targets["${EXPORT_TARGET}"].budget（如实体总数），validate 的 exportPreflight 会按目标预检`,
      policy: {
        shell: '不提供任意命令执行',
        network: 'MCP 不做任何部署或外发；后端只读写本地文件',
        writes: '只写工作区内的项目目录：源文件经 write_file/patch_json，产物只进 <project>/out 与 <project>/.studio-agent，版本目录按哈希命名、永不覆盖',
        workspaceRoots: env.ws.roots.map((r) => rel(env.cwd, r) || '.'),
      },
      next: ['schema {"topic":"project"}', 'examples {}', 'create_project {"dir":"<空目录>"}'],
    },
  };
}

// ---------------- schema / examples ----------------

function schema(args: { topic?: string }): ToolOutput {
  let fx: unknown;
  if (args.topic === 'export' && be.toolchain().studioFx.available) fx = be.studioFx(['capabilities']).json;
  const all = topics(fx);
  if (!args.topic) {
    return { exitCode: EXIT.OK, data: { ok: true, topics: Object.keys(all), hint: '用 {"topic":"project"} 等取详情；先看 project、base、include、shot、output、export' } };
  }
  if (!(args.topic in all)) throw new ToolError('usage', `未知 topic "${args.topic}"，可选：${Object.keys(all).join(', ')}`);
  return { exitCode: EXIT.OK, data: { ok: true, topic: args.topic, content: all[args.topic] } };
}

function listExampleDirs(): string[] {
  if (!isDir(EXAMPLES_DIR)) return [];
  return readdirSync(EXAMPLES_DIR).filter((n) => {
    const m = effectManifest(tryReadJson(path.join(EXAMPLES_DIR, n, MANIFEST)));
    return m && !(m.source.kind === 'data' && m.source.model);
  }).sort();
}

function walkFiles(dir: string): string[] {
  const out: string[] = [];
  const w = (d: string) => {
    for (const e of readdirSync(d, { withFileTypes: true }).sort((a, b) => a.name.localeCompare(b.name))) {
      if (e.name.startsWith('.') || e.name === 'out') continue;
      const p = path.join(d, e.name);
      if (e.isDirectory()) w(p);
      else out.push(rel(dir, p));
    }
  };
  w(dir);
  return out;
}

function examples(args: { name?: string }): ToolOutput {
  const names = listExampleDirs();
  if (!args.name) {
    return {
      exitCode: EXIT.OK,
      data: {
        ok: true,
        examples: names.map((n) => {
          const m = effectManifest(tryReadJson(path.join(EXAMPLES_DIR, n, MANIFEST)));
          return { name: n, title: m?.title, kind: m?.source?.kind, note: m?.note, variants: Object.keys(m?.variants ?? {}), shots: Object.keys(m?.shots ?? {}), outputs: Object.keys(m?.outputs ?? {}), exportable: !!m?.export };
        }),
        next: ['examples {"name":"<名字>"} 看全部文件', 'create_project {"dir":"<空目录>","example":"<名字>"}'],
      },
    };
  }
  if (!names.includes(args.name)) throw new ToolError('usage', `没有范例 "${args.name}"，可选：${names.join(', ')}`);
  const dir = path.join(EXAMPLES_DIR, args.name);
  const files: Record<string, string> = {};
  for (const f of walkFiles(dir)) files[f] = readFileSync(path.join(dir, f), 'utf8');
  return { exitCode: EXIT.OK, data: { ok: true, name: args.name, files } };
}

// ---------------- 项目与文件 ----------------

function createProject(args: { dir: string; example?: string; id?: string; title?: string }, env: ToolEnv): ToolOutput {
  const target = realish(path.resolve(env.cwd, args.dir));
  if (!env.ws.roots.some((r) => isInside(target, r))) throw new ToolError('outside_workspace', `${args.dir} 不在工作区内`, EXIT.USAGE);
  if (existsSync(target) && (!isDir(target) || readdirSync(target).length > 0)) {
    throw new ToolError('dir_not_empty', `${args.dir} 已存在且非空；create_project 只在空目录或新目录中创建，不会覆盖任何文件`, EXIT.USAGE);
  }
  const names = listExampleDirs();
  const example = args.example ?? names[0];
  if (!example || !names.includes(example)) throw new ToolError('usage', `没有范例 "${example}"，可选：${names.join(', ')}`);
  const src = path.join(EXAMPLES_DIR, example);
  const m = effectManifest(tryReadJson(path.join(src, MANIFEST)));
  if (m?.source?.kind === 'ts' && !env.ws.trustedScriptRoots.some((r) => isInside(target, r))) {
    throw new ToolError('script_untrusted', `范例 ${example} 是 ts 项目，但 ${args.dir} 不在宿主授信目录内；脚本将无法运行。请选 data 范例`, EXIT.USAGE);
  }
  ensureDir(target);
  for (const f of walkFiles(src)) cpSync(path.join(src, f), path.join(target, f));
  if (args.id || args.title) {
    if (args.id && !/^[a-z][a-z0-9-]{0,47}$/.test(args.id)) {
      rmSync(target, { recursive: true, force: true });
      throw new ToolError('usage', `id "${args.id}" 不合法：小写字母开头，只含 a-z0-9-`);
    }
    const mf = path.join(target, MANIFEST);
    const man = JSON.parse(readFileSync(mf, 'utf8'));
    if (args.id) {
      man.id = args.id;
      if (man.targets?.vanillaFx) {
        const namespace = args.id.replace(/-/g, '_').slice(0, 32);
        man.namespace = namespace === 'minecraft' ? 'minecraft_' : namespace.padEnd(2, '_');
      }
    }
    if (args.title) man.title = args.title;
    writeAtomic(mf, JSON.stringify(man, null, 2) + '\n');
  }
  const p = Project.open(target, env.ws);
  return {
    exitCode: EXIT.OK,
    data: {
      ok: true, project: args.dir, from: example, id: p.manifest.id, title: p.manifest.title,
      files: p.sourceFiles(),
      variants: Object.keys(p.manifest.variants), shots: Object.keys(p.manifest.shots), outputs: Object.keys(p.manifest.outputs),
      next: [`validate {"project":"${args.dir}"}`, `read_file {"project":"${args.dir}","path":"${MANIFEST}"}`],
    },
  };
}

function readFile(args: { project: string; path?: string }, env: ToolEnv): ToolOutput {
  const { p } = open(args, env, true);
  if (!args.path) return { exitCode: EXIT.OK, data: { ok: true, files: p.sourceFiles(), outputs: 'out/（产物）与 .studio-agent/（中间件）不在此列' } };
  const abs = p.resolve(args.path);
  if (!isFile(abs)) throw new ToolError('file_missing', `没有文件 ${args.path}`, EXIT.USAGE);
  const text = readFileSync(abs, 'utf8');
  if (text.length > 512 * 1024) throw new ToolError('too_large', `${args.path} 超过 512 KiB`, EXIT.USAGE);
  return { exitCode: EXIT.OK, data: { ok: true, path: args.path, content: text, lines: text.split('\n').length } };
}

const WRITABLE = /\.(json|md|txt)$/i;

function writeFile(args: { project: string; path: string; content: string }, env: ToolEnv): ToolOutput {
  const { p } = open(args, env, true);
  const abs = p.resolve(args.path, true);
  const isTs = /\.(ts|mts)$/i.test(args.path);
  if (!WRITABLE.test(args.path) && !(isTs && p.trusted)) {
    throw new ToolError('write_denied', isTs ? 'ts 文件只能写在宿主授信的目录内' : `只能写 .json/.md/.txt（得到 ${args.path}）`, EXIT.USAGE);
  }
  const warnings: unknown[] = [];
  if (/\.json$/i.test(args.path)) {
    try {
      parseWithPositions(args.content);
    } catch (e) {
      if (e instanceof JsonSyntaxError) warnings.push({ code: 'json_syntax', message: e.message, line: e.line, column: e.column, note: '已按原样写入；validate 会报这个错误' });
    }
  }
  const existed = isFile(abs);
  writeAtomic(abs, args.content);
  return { exitCode: EXIT.OK, data: { ok: true, path: args.path, bytes: Buffer.byteLength(args.content), created: !existed, warnings, next: [`validate {"project":"${args.project}"}`] } };
}

interface PatchOp { op: 'set' | 'remove' | 'append'; pointer: string; value?: unknown }

function patchJson(args: { project: string; file: string; ops: PatchOp[] }, env: ToolEnv): ToolOutput {
  const { p } = open(args, env, true);
  const abs = p.resolve(args.file, true);
  if (!/\.json$/i.test(args.file)) throw new ToolError('usage', 'patch_json 只处理 .json');
  if (!isFile(abs)) throw new ToolError('file_missing', `没有文件 ${args.file}`, EXIT.USAGE);
  let doc: any;
  try {
    doc = parseWithPositions(readFileSync(abs, 'utf8')).value;
  } catch (e) {
    if (e instanceof JsonSyntaxError) throw new ToolError('json_syntax', `${args.file}:${e.line}:${e.column} ${e.message}；先用 write_file 修正语法`, EXIT.INVALID);
    throw e;
  }
  const applied: unknown[] = [];
  for (const [i, op] of args.ops.entries()) {
    const resolved = resolveIdPointer(doc, op.pointer);
    if (typeof resolved !== 'string') throw new ToolError('patch_failed', `ops[${i}] ${op.pointer}：${resolved.error}（文件未修改）`, EXIT.INVALID);
    const segs = splitPointer(resolved);
    const parent = segs.slice(0, -1).reduce((a: any, s) => (a == null ? a : a[s]), doc);
    const last = segs.at(-1);
    if (op.op === 'append') {
      const arr = segs.reduce((a: any, s) => (a == null ? a : a[s]), doc);
      if (!Array.isArray(arr)) throw new ToolError('patch_failed', `ops[${i}] ${op.pointer} 不是数组（文件未修改）`, EXIT.INVALID);
      arr.push(op.value);
      applied.push({ op: 'append', pointer: joinPointer([...segs, arr.length - 1]) });
      continue;
    }
    if (!segs.length) {
      if (op.op !== 'set') throw new ToolError('patch_failed', '不能删除整个文件', EXIT.INVALID);
      doc = op.value;
      applied.push({ op: 'set', pointer: '' });
      continue;
    }
    if (parent == null || typeof parent !== 'object') throw new ToolError('patch_failed', `ops[${i}] ${op.pointer} 的父节点不存在（文件未修改）`, EXIT.INVALID);
    if (op.op === 'set') {
      const before = Array.isArray(parent) ? parent[Number(last)] : parent[last!];
      if (Array.isArray(parent)) {
        if (!/^\d+$/.test(last!) || Number(last) > parent.length) throw new ToolError('patch_failed', `ops[${i}] 下标 ${last} 越界（文件未修改）`, EXIT.INVALID);
        parent[Number(last)] = op.value;
      } else parent[last!] = op.value;
      applied.push({ op: 'set', pointer: resolved, before });
    } else if (op.op === 'remove') {
      if (Array.isArray(parent)) {
        if (!/^\d+$/.test(last!) || Number(last) >= parent.length) throw new ToolError('patch_failed', `ops[${i}] ${op.pointer}：数组下标 ${last} 不存在（文件未修改）`, EXIT.INVALID);
        parent.splice(Number(last), 1);
      } else if (last! in parent) delete parent[last!];
      else throw new ToolError('patch_failed', `ops[${i}] ${op.pointer} 不存在（文件未修改）`, EXIT.INVALID);
      applied.push({ op: 'remove', pointer: resolved });
    }
  }
  writeAtomic(abs, JSON.stringify(doc, null, 2) + '\n');
  return { exitCode: EXIT.OK, data: { ok: true, file: args.file, applied, next: [`validate {"project":"${args.project}"}`] } };
}

// ---------------- validate ----------------

interface Target { variant: string; shot: string; c: eng.ContentResult; s?: eng.SceneResult; v?: eng.ValidateResult }

function prepare(run: eng.Run, variants: string[], shots: string[]): { targets: Target[]; diagnostics: Diagnostic[] } {
  const targets: Target[] = [];
  const diags: Diagnostic[] = [];
  for (const variant of variants) {
    const c = eng.content(run, variant);
    diags.push(...tag(c.diagnostics, variant));
    for (const shot of shots) {
      const t: Target = { variant, shot, c };
      if (c.ok) {
        t.s = eng.composeScene(run, c, shot);
        diags.push(...tag(t.s.diagnostics, `${variant}.${shot}`));
        if (t.s.ok) {
          t.v = eng.validate(run, t.s);
          diags.push(...tag(t.v.diagnostics, `${variant}.${shot}`));
        }
      }
      targets.push(t);
    }
  }
  return { targets, diagnostics: diags };
}

function validateTool(args: { project: string; variants?: string | string[]; shots?: string | string[]; insights?: boolean }, env: ToolEnv): ToolOutput {
  const { p, run } = open(args, env);
  const variants = p.pick('variant', args.variants);
  const shots = p.pick('shot', args.shots);
  const { targets, diagnostics } = prepare(run, variants, shots);
  const results = [];
  for (const t of targets) {
    const ok = !!t.v?.ok;
    const r: Record<string, unknown> = { target: `${t.variant}.${t.shot}`, variant: t.variant, ok, sceneId: t.s?.scene?.id, sceneFile: t.s?.sceneFile ? run.rel(t.s.sceneFile) : undefined, sceneSha256: t.s?.sceneSha?.slice(0, 16), inputsSha256: t.v?.inputsSha256?.slice(0, 16), summary: t.v?.summary };
    if (ok && args.insights !== false && t.shot === shots[0]) {
      const st = eng.stats(run, t.c, t.s!, t.v?.inputsSha256);
      r.simulation = { peak: st.peak, samples: st.samples, stateHash: st.stateHash };
      diagnostics.push(...tag(st.diagnostics, t.variant));
    }
    results.push(r);
  }
  // 导出预检（按变体，内容级）：不改变 ok/status/exitCode；确定超出交付预算时加一条 warning
  const budget = deliveryBudget(p.manifest.export?.target ?? EXPORT_TARGET, deliveryCaps());
  const contents = [...new Map(targets.filter((t) => t.c.ok && t.c.scene).map((t) => [t.variant, t.c])).values()];
  const exportPreflight = contents.map((c) => {
    const pf = preflight({ variant: c.variant, scene: c.scene!, budget, configured: !!p.manifest.export, accept: p.manifest.export?.accept, map: c.map, where: (f, ptr) => p.where(f, ptr) });
    const exceeded = pf.checks.filter((x) => x.status === 'exceeded');
    if (pf.verdict === 'blocked') {
      diagnostics.push({ target: c.variant, code: 'export_budget_exceeded', severity: 'warning', stage: 'export-preflight', message: `变体 ${c.variant} 超出 ${budget.target} 交付预算：${exceeded.map((x) => `${x.key} ${x.used}/${x.max}`).join('，')}`, suggestion: '预览仍可渲染；直接 export 会失败。按 exportPreflight[].suggestions 调整，或另建导出用变体', exceeded: exceeded.map((x) => ({ key: x.key, used: x.used, max: x.max, over: x.over, source: x.source })) });
    }
    return { ...pf, previewValid: targets.filter((t) => t.variant === c.variant).every((t) => t.v?.ok) };
  });
  const preflightNext = exportPreflight.filter((x) => x.verdict === 'blocked').map((x) => `export 预检：变体 ${x.variant} 超出交付预算，直接 export 会失败（见 exportPreflight）`);
  const ds = dedupe(diagnostics);
  const ok = targets.every((t) => t.v?.ok);
  const fixes = ds.filter((d) => d.fix).map((d) => d.fix);
  return {
    exitCode: ok ? EXIT.OK : EXIT.INVALID,
    data: {
      ok, status: ok ? 'valid' : 'invalid', project: { id: p.manifest.id, fx: p.manifest.fxId, title: p.manifest.title, kind: p.manifest.source.kind },
      targets: results, counts: summarize(ds), diagnostics: ds, stages: stagesSummary(run), exportPreflight,
      next: [...(ok ? [`render {"project":"${args.project}"}`] : fixes.length ? ['按 diagnostics[].fix 调用 patch_json，然后再 validate'] : ['按 diagnostics[].source 打开文件修改（read_file / write_file），然后再 validate']), ...preflightNext],
    },
  };
}

// ---------------- render ----------------

function renderTool(args: { project: string; variants?: string | string[]; shots?: string | string[]; outputs?: string | string[]; mode?: 'full' | 'frames' | 'range'; ticks?: (string | number)[]; from?: string | number; to?: string | number; dryRun?: boolean }, env: ToolEnv): ToolOutput {
  const { p, run } = open(args, env);
  const mode = args.mode ?? 'full';
  const variants = p.pick('variant', args.variants);
  const shots = p.pick('shot', args.shots);
  const outputs = p.pick('output', args.outputs);
  if (mode === 'frames' && !args.ticks?.length) throw new ToolError('usage', 'mode=frames 需要 ticks（例如 [0, "50%", "end"]）');
  if (mode === 'range' && (args.from === undefined || args.to === undefined)) throw new ToolError('usage', 'mode=range 需要 from 与 to');
  const { targets, diagnostics } = prepare(run, variants, shots);
  const items: Record<string, unknown>[] = [];
  let failed = 0;
  for (const t of targets) {
    if (!t.v?.ok) {
      failed++;
      items.push({ target: `${t.variant}.${t.shot}`, status: 'invalid' });
      continue;
    }
    const dur = Number(t.s!.scene!.durationTicks);
    for (const output of outputs) {
      const label = `${t.variant}.${t.shot}.${output}`;
      if (args.dryRun) {
        const rk = eng.renderKey(t.s!.sceneSha!, t.v.inputsSha256, eng.settings(p.manifest.outputs[output]));
        const vid = `${label}@${rk.slice(0, 10)}`;
        items.push({ target: label, versionId: vid, wouldRender: !isFile(p.outDir('versions', vid, 'version.json')) });
        continue;
      }
      if (mode === 'full') {
        const r = eng.renderFull(run, t.c, t.s!, t.v, output);
        diagnostics.push(...tag(r.diagnostics, label));
        if (!r.record) {
          failed++;
          items.push({ target: label, status: 'failed' });
          continue;
        }
        const rec = r.record;
        items.push({ target: label, versionId: rec.versionId, status: rec.status, cache: r.cache, dir: rec.workDir, artifacts: rec.artifacts, stats: pickStats(rec.stats) });
      } else if (mode === 'frames') {
        const ticks = args.ticks!.map((x) => eng.resolveTick(x, dur));
        const f = eng.frames(run, t.s!, t.v, output, ticks);
        diagnostics.push(...tag(f.diagnostics, label));
        if (!f.ok) failed++;
        items.push({ target: label, status: f.ok ? 'preview' : 'failed', mode, dir: f.dir, frames: f.frames });
      } else {
        const from = eng.resolveTick(args.from!, dur);
        const to = eng.resolveTick(args.to!, dur);
        const c = eng.clip(run, t.s!, t.v, output, from, to);
        diagnostics.push(...tag(c.diagnostics, label));
        if (!c.ok) failed++;
        items.push({ target: label, status: c.ok ? 'preview' : 'failed', mode, clip: c.file, cache: c.cache, range: { from, to, frames: c.ticks?.length }, framesDir: c.frames?.dir, encoder: 'studio png 帧 + ffmpeg libx264（后端没有区间视频命令）' });
      }
    }
  }
  const ds = dedupe(diagnostics);
  const ok = failed === 0;
  return {
    exitCode: ok ? EXIT.OK : EXIT.INVALID,
    images: ok && mode === 'frames' && !args.dryRun ? items.flatMap((i: any) => (i.frames ?? []).map((f: any) => f.file)).slice(0, 6) : undefined,
    data: {
      ok, status: ok ? (args.dryRun ? 'planned' : 'preview') : 'invalid', mode, dryRun: !!args.dryRun,
      items, counts: summarize(ds), diagnostics: ds, stages: stagesSummary(run),
      note: '状态 preview = 离线 GPU 预览，未在游戏内验证',
      next: ok ? [`versions {"project":"${args.project}"}`, `report {"project":"${args.project}","version":"<versionId>"}`, 'compare {"a":…,"b":…}'] : ['先修 diagnostics 再 render'],
    },
  };
}

function pickStats(s: any): Record<string, unknown> | undefined {
  if (!s) return undefined;
  return { frames: s.frames, durationSeconds: s.durationSeconds, peakParticles: s.peakParticles, peakParticlesTick: s.peakParticlesTick, meanParticles: s.meanParticles, blankFrames: s.blankFrames, coverTick: s.cover?.tick, effectPixelRatio: s.cover?.effectPixelRatio, frameDigest: s.frameDigest };
}

// ---------------- versions / report ----------------

function versionsTool(args: { project: string }, env: ToolEnv): ToolOutput {
  const { p } = open(args, env);
  const sel = tryReadJson<any>(p.outDir('selection.json'));
  const vs = eng.listVersions(p).map((v) => ({ versionId: v.versionId, variant: v.variant, shot: v.shot, output: v.output, status: v.status, dir: v.workDir, selected: sel?.selected === v.versionId, peakParticles: v.stats?.peakParticles }));
  // 只列出包与它 delivery.json 的自述，不复核、不与版本绑定：已验证与否看 report 的 packageBinding 或 verify_package
  const pk = isDir(p.outDir('packages')) ? readdirSync(p.outDir('packages')).filter((n) => !n.includes('.damaged-')).map((n) => {
    const d = tryReadJson<any>(p.outDir('packages', n, 'delivery.json'));
    return { package: rel(p.root, p.outDir('packages', n)), ...pick(d, ['status', 'variant', 'formatVersion']), ...(d?.levels ? { selfReportedLevels: d.levels } : {}), checked: false };
  }) : [];
  const fr = isDir(p.outDir('frames')) ? readdirSync(p.outDir('frames')).map((n) => rel(p.root, p.outDir('frames', n))) : [];
  const cl = isDir(p.outDir('clips')) ? readdirSync(p.outDir('clips')).map((n) => rel(p.root, p.outDir('clips', n))) : [];
  return { exitCode: EXIT.OK, data: { ok: true, selected: sel?.selected, versions: vs, packages: pk, frames: fr, clips: cl } };
}

function pick(o: any, keys: string[]): Record<string, unknown> {
  const r: Record<string, unknown> = {};
  for (const k of keys) if (o?.[k] !== undefined) r[k] = o[k];
  return r;
}

/** 旧版本的合成场景。含 x-layers 时外部依赖可能已改：重新让后端哈希，不一致就拒绝补帧，免得用新依赖冒充旧版本。 */
function sceneFor(run: eng.Run, rec: eng.VersionRecord): { s: eng.SceneResult; v: eng.ValidateResult } {
  const p = run.project;
  const file = p.stateDir('scenes', `${rec.keys.scene.slice(0, 16)}.json`);
  if (!isFile(file)) throw new ToolError('missing_scene', `版本 ${rec.versionId} 的合成场景缺失（.studio-agent 被清理过？）`, EXIT.RUNTIME);
  const scene = JSON.parse(readFileSync(file, 'utf8'));
  const s: eng.SceneResult = { ok: true, variant: rec.variant, shot: rec.shot, label: `${rec.variant}.${rec.shot}`, sceneSha: rec.keys.scene, sceneFile: file, scene, diagnostics: [], hasLayers: Array.isArray(scene['x-layers']) && scene['x-layers'].length > 0 };
  if (s.hasLayers && rec.keys.inputs) {
    const now = eng.validate(run, s);
    if (now.inputsSha256 !== rec.keys.inputs) {
      throw new ToolError('stale_dependencies', `版本 ${rec.versionId} 渲染后，它的 x-layers 引用的文件已被修改：无法按该版本补渲关键帧/比较帧（只能读它已有的视频、封面、条带）`, EXIT.USAGE, { recorded: rec.keys.inputs.slice(0, 16), current: now.inputsSha256?.slice(0, 16) });
    }
  }
  return { s, v: { ok: true, key: '', inputsSha256: rec.keys.inputs, diagnostics: [] } };
}

function reportTool(args: { project: string; version: string; keyframes?: boolean; images?: boolean }, env: ToolEnv): ToolOutput {
  const { p, run } = open(args, env);
  const rec = eng.findVersion(p, args.version);
  const report = tryReadJson<any>(path.join(p.root, rec.report));
  if (!report) throw new ToolError('missing_report', `${rec.report} 不存在或损坏`, EXIT.RUNTIME);
  const strip = report.stats?.filmstrip ?? {};
  let keyframes: any[] = (strip.ticks ?? []).map((t: number, i: number) => ({ tick: t, particles: strip.particles?.[i] }));
  if (args.keyframes) {
    const { s, v } = sceneFor(run, rec);
    const f = eng.frames(run, s, v, rec.output, keyframes.map((k) => k.tick));
    if (f.ok) keyframes = f.frames.map((x) => ({ tick: x.tick, particles: x.particles, file: x.file, cache: x.cache }));
  }
  const binding = eng.bindPackage(run, rec);
  const bound = binding.status === 'verified';
  const images = args.images ? [rec.artifacts.cover, rec.artifacts.filmstrip, ...(args.keyframes ? keyframes.map((k) => k.file).filter(Boolean) : [])].filter(Boolean) : undefined;
  return {
    exitCode: EXIT.OK,
    images,
    data: {
      ok: true, versionId: rec.versionId, status: report.status, variant: rec.variant, shot: rec.shot, output: rec.output,
      paths: { dir: rec.workDir, ...rec.artifacts, report: rec.report, version: rel(p.root, p.outDir('versions', rec.versionId, 'version.json')) },
      video: { frames: report.stats?.video?.frames, fps: report.fps, size: `${report.width}x${report.height}`, codec: report.stats?.video?.codec, durationSeconds: report.stats?.durationSeconds },
      stats: pickStats(report.stats),
      keyframes,
      cover: report.stats?.cover,
      warnings: rec.warnings,
      levels: { validated: true, preview: report.status === 'preview', exported: bound, packageVerified: bound, inGameVerified: false },
      package: bound ? binding.package : undefined,
      packageBinding: binding,
      render: report.render,
      keys: { content: rec.keys.content.slice(0, 12), scene: rec.keys.scene.slice(0, 12), inputs: rec.keys.inputs.slice(0, 12), render: rec.keys.render.slice(0, 12) },
      stages: stagesSummary(run),
    },
  };
}

// ---------------- compare ----------------

function diffJson(a: any, b: any, ptr = '', out: { pointer: string; a: unknown; b: unknown }[] = [], limit = 60): typeof out {
  if (out.length >= limit) return out;
  if (stableStringify(a) === stableStringify(b)) return out;
  if (a && b && typeof a === 'object' && typeof b === 'object' && Array.isArray(a) === Array.isArray(b)) {
    const keys = new Set([...Object.keys(a), ...Object.keys(b)]);
    for (const k of keys) diffJson(a[k], b[k], `${ptr}/${k}`, out, limit);
    return out;
  }
  const short = (x: unknown) => { const s = JSON.stringify(x); return s && s.length > 120 ? s.slice(0, 117) + '…' : x; };
  out.push({ pointer: ptr || '/', a: short(a), b: short(b) });
  return out;
}

function flatNum(o: any, pre = '', out: Record<string, number> = {}): Record<string, number> {
  for (const [k, v] of Object.entries(o ?? {})) {
    if (/sha256|digest/i.test(k)) continue;
    if (typeof v === 'number') out[pre + k] = v;
    else if (v && typeof v === 'object' && !Array.isArray(v)) flatNum(v, `${pre}${k}.`, out);
  }
  return out;
}

function compareTool(args: { project: string; a: string; b: string; ticks?: (string | number)[]; images?: boolean }, env: ToolEnv): ToolOutput {
  const { p, run } = open(args, env);
  const A = eng.findVersion(p, args.a);
  const B = eng.findVersion(p, args.b);
  const sa = sceneFor(run, A);
  const sb = sceneFor(run, B);
  const dur = Math.min(Number(sa.s.scene!.durationTicks), Number(sb.s.scene!.durationTicks));
  const ticks = (args.ticks?.length ? args.ticks : ['25%', '50%', '75%']).map((x) => eng.resolveTick(x, dur));
  const fa = eng.frames(run, sa.s, sa.v, A.output, ticks);
  const fb = eng.frames(run, sb.s, sb.v, B.output, ticks);
  if (!fa.ok || !fb.ok) {
    return { exitCode: EXIT.RUNTIME, data: { ok: false, status: 'failed', diagnostics: [...fa.diagnostics, ...fb.diagnostics] } };
  }
  const outDir = p.outDir('compare', `${A.versionId}__${B.versionId}`);
  ensureDir(outDir);
  const pixel = [];
  const imgs: string[] = [];
  for (let i = 0; i < ticks.length; i++) {
    const ia = readPng(path.join(p.root, fa.frames[i].file));
    let ib = readPng(path.join(p.root, fb.frames[i].file));
    let scaled = false;
    if (ia.width !== ib.width || ia.height !== ib.height) {
      const tmp = path.join(outDir, `scaled_b_${i}.png`);
      be.requireBackend('ffmpeg');
      const r = be.ffmpeg(['-i', path.join(p.root, fb.frames[i].file), '-vf', `scale=${ia.width}:${ia.height}:flags=bilinear`, tmp]);
      if (!r.ok) throw new ToolError('encode_failed', `缩放失败：${r.stderr.slice(-300)}`, EXIT.RUNTIME);
      ib = readPng(tmp);
      rmSync(tmp, { force: true });
      scaled = true;
    }
    const d = diffImages(ia, ib);
    const tname = String(ticks[i]).replace('.', '_');
    const heat = path.join(outDir, `diff_t${tname}.png`);
    const side = path.join(outDir, `side_t${tname}.png`);
    writePng(heat, d.heat);
    writePng(side, d.side);
    imgs.push(rel(p.root, side), rel(p.root, heat));
    pixel.push({ tick: ticks[i], ...d.stats, scaledB: scaled || undefined, particles: { a: fa.frames[i].particles, b: fb.frames[i].particles }, a: fa.frames[i].file, b: fb.frames[i].file, sideBySide: rel(p.root, side), heatmap: rel(p.root, heat) });
  }
  const statsA = flatNum(A.stats);
  const statsB = flatNum(B.stats);
  const statDiff: Record<string, { a?: number; b?: number; delta?: number }> = {};
  for (const k of new Set([...Object.keys(statsA), ...Object.keys(statsB)])) {
    if (statsA[k] !== statsB[k]) statDiff[k] = { a: statsA[k], b: statsB[k], delta: statsA[k] !== undefined && statsB[k] !== undefined ? Math.round((statsB[k] - statsA[k]) * 1e4) / 1e4 : undefined };
  }
  const sceneDiff = diffJson(sa.s.scene, sb.s.scene);
  const identicalVideo = !!A.stats?.frameDigest && A.stats?.frameDigest === B.stats?.frameDigest;
  const result = {
    ok: true,
    a: { versionId: A.versionId, variant: A.variant, shot: A.shot, output: A.output, cover: A.artifacts.cover, preview: A.artifacts.preview },
    b: { versionId: B.versionId, variant: B.variant, shot: B.shot, output: B.output, cover: B.artifacts.cover, preview: B.artifacts.preview },
    sameContent: A.keys.content === B.keys.content,
    sameScene: A.keys.scene === B.keys.scene,
    identicalVideoFrames: identicalVideo,
    settingsDiff: diffJson(A.settings, B.settings),
    sceneDiff: { count: sceneDiff.length, truncated: sceneDiff.length >= 60, changes: sceneDiff },
    statsDiff: statDiff,
    pixel,
    dir: rel(p.root, outDir),
    stages: stagesSummary(run),
    next: [`select {"project":"${args.project}","version":"<A 或 B 的 versionId>"}`],
  };
  writeJson(path.join(outDir, 'compare.json'), result);
  return { exitCode: EXIT.OK, data: result, images: args.images ? imgs : undefined };
}

function selectTool(args: { project: string; version: string; note?: string }, env: ToolEnv): ToolOutput {
  const { p } = open(args, env);
  const rec = eng.findVersion(p, args.version);
  const f = p.outDir('selection.json');
  const sel = tryReadJson<any>(f) ?? { history: [] };
  sel.selected = rec.versionId;
  sel.history.push({ versionId: rec.versionId, note: args.note ?? '' });
  writeJson(f, sel);
  return { exitCode: EXIT.OK, data: { ok: true, selected: rec.versionId, variant: rec.variant, file: rel(p.root, f), next: [`export {"project":"${args.project}","version":"selected"}`] } };
}

// ---------------- export ----------------

function exportTool(args: { project: string; variant?: string; version?: string }, env: ToolEnv): ToolOutput {
  const { p, run } = open(args, env);
  let variant = args.variant;
  let fromVersion: string | undefined;
  if (args.version) {
    const rec = eng.findVersion(p, args.version);
    variant = rec.variant;
    fromVersion = rec.versionId;
  }
  variant = p.pick('variant', variant)[0];
  const c = eng.content(run, variant);
  const diags = [...c.diagnostics];
  if (!c.ok) return { exitCode: EXIT.INVALID, data: { ok: false, status: 'invalid', variant, diagnostics: diags, stages: stagesSummary(run) } };
  if (fromVersion) {
    const rec = eng.findVersion(p, fromVersion);
    if (rec.keys.content !== c.key) {
      diags.push({ code: 'stale_version', severity: 'warning', stage: 'export', message: `所选版本 ${fromVersion} 之后内容已修改：导出用的是当前内容，不是该版本渲染时的内容`, suggestion: '重新 render 并 select 后再导出，保证交付与预览一致' });
    }
  }
  const r = eng.exportPackage(run, c);
  const all = dedupe([...diags, ...r.diagnostics]);
  return {
    exitCode: exitFor(r.status, r.ok),
    data: {
      ok: r.ok, status: r.status, variant, fromVersion, package: r.packageDir, cache: r.cache,
      delivery: r.delivery ? pick(r.delivery, ['status', 'levels', 'note', 'target', 'namespace', 'resourcePack', 'accepted', 'notExported', 'verify', 'layerSupport']) : undefined,
      contents: r.contents,
      blocked: r.blocked,
      acceptTemplate: r.status === 'blocked' ? {
        note: '工具不会替你确认降级。把每条 reason 换成真实理由（不能以 < 开头）后，再用 patch_json 调用',
        tool: 'patch_json',
        args: { project: args.project, file: MANIFEST, ops: [{ op: 'set', pointer: '/targets/vanillaFx/accept', value: [...(p.manifest.export?.accept ?? []), ...(r.blocked ?? [])] }] },
      } : undefined,
      counts: summarize(all), diagnostics: all, stages: stagesSummary(run),
      next: r.ok ? [`verify_package {"project":"${args.project}","package":"${r.packageDir}"}`] : r.status === 'blocked' ? ['对 blocked 的能力二选一：填好 acceptTemplate 里的 reason 后调用 patch_json 显式确认；或修改内容去掉相关字段（diagnostics[].likelySceneFields）。然后再 export'] : ['先修 diagnostics'],
    },
  };
}

function verifyTool(args: { project: string; package: string }, env: ToolEnv): ToolOutput {
  const { run } = open(args, env);
  const r = eng.verifyPackage(run, args.package);
  return { exitCode: r.ok ? EXIT.OK : EXIT.INVALID, data: { ok: r.ok, status: r.ok ? 'exported' : 'invalid', package: args.package, checks: r.checks, contents: r.contents, diagnostics: r.diagnostics, note: '通过 = 包内文件与登记哈希一致、studio-fx verify 通过、交付说明与包内实际内容一致；只核对包本身，不说明它对应哪个预览版本（见 report 的 packageBinding）；仍未在游戏内验证' } };
}

// ---------------- 注册表 ----------------

const P = { project: projectArg, fx: { type: 'string', description: '要处理的 scene / script / model id，多特效工程请显式选择' } };

export const TOOLS: ToolDef[] = [
  {
    name: 'capabilities', title: '能力与限制', writes: 'none',
    description: '第一步调用。返回工作流、各后端是否可用（studio 渲染、studio-fx 导出、ffmpeg、GPU 探测）、已接通与未接入的模块（combat/director 按真实后端探测，经 encounter_* 工具接入）、预览/导出/实机三个目标的差异、状态词表、资源上限和安全策略。只读。',
    inputSchema: { type: 'object', additionalProperties: false, properties: { probeGpu: { type: 'boolean', description: '做一次真实的小尺寸渲染确认 GPU 可用' } } },
    handler: capabilities,
  },
  {
    name: 'schema', title: '格式自描述', writes: 'none',
    description: '查询文件格式与约定。无参数时列出 topic；topic 可为 project（tickstage.project.json 的 JSON Schema）、base、include、scene（字段范围）、variant、shot、output、export（含目标平台能力表）、time、pointer、errors（错误码与含义）、statuses、version、delivery。只读。',
    inputSchema: { type: 'object', additionalProperties: false, properties: { topic: { type: 'string' } } },
    handler: schema,
  },
  {
    name: 'examples', title: '范例项目', writes: 'none',
    description: '列出内置原创范例项目；给 name 时返回该范例的全部文件内容，可照着写或直接 create_project 复制。只读。',
    inputSchema: { type: 'object', additionalProperties: false, properties: { name: { type: 'string' } } },
    handler: examples,
  },
  {
    name: 'create_project', title: '创建项目', writes: 'project',
    description: '在工作区内的空目录（或新目录）中，从范例复制出一个可修改的数据项目，可改 id/title。目录非空时拒绝，不覆盖任何文件。',
    inputSchema: { type: 'object', additionalProperties: false, required: ['dir'], properties: { dir: { type: 'string' }, example: { type: 'string', description: '范例名，默认第一个' }, id: { type: 'string', pattern: '^[a-z][a-z0-9-]{0,47}$' }, title: { type: 'string' } } },
    handler: createProject,
  },
  {
    name: 'read_file', title: '读项目文件', writes: 'none',
    description: '读取项目内一个源文件；不给 path 时列出全部源文件。只读，不能越出项目目录。',
    inputSchema: { type: 'object', additionalProperties: false, required: ['project'], properties: { project: projectArg, path: { type: 'string' } } },
    handler: readFile,
  },
  {
    name: 'write_file', title: '写项目文件', writes: 'project',
    description: '写入/新建项目内的 .json/.md/.txt 源文件（ts 只在宿主授信目录内允许）。不能写 out/ 与 .studio-agent/，不能越出项目。已登记的战斗定义先校验整份工程。其余 JSON 可按原样写草稿；成组修订用 project_apply。',
    inputSchema: { type: 'object', additionalProperties: false, required: ['project', 'path', 'content'], properties: { project: projectArg, path: { type: 'string' }, content: { type: 'string' } } },
    handler: writeFile,
  },
  {
    name: 'patch_json', title: '按 pointer 修改 JSON', writes: 'project',
    description: '对项目内一个 JSON 源文件做原子修改：ops 为 [{op:"set"|"remove"|"append", pointer, value}]，pointer 支持 @<id> 段。任一 op 失败则整个文件不变。validate 诊断里的 fix 可原样传入。',
    inputSchema: {
      type: 'object', additionalProperties: false, required: ['project', 'file', 'ops'],
      properties: { project: projectArg, file: { type: 'string' }, ops: { type: 'array', minItems: 1, items: { type: 'object', additionalProperties: false, required: ['op', 'pointer'], properties: { op: { enum: ['set', 'remove', 'append'] }, pointer: { type: 'string' }, value: {} } } } },
    },
    handler: patchJson,
  },
  {
    name: 'validate', title: '合成并校验', writes: 'outputs',
    description: '合成场景并交给 studio-core 校验（不用 GPU），再做一次仿真统计。诊断定位到 源文件:行:列 + 字段 pointer + 相关 tick，附建议与可直接调用的 fix（patch_json 参数）。按哈希缓存，未变化的目标直接命中。',
    inputSchema: { type: 'object', additionalProperties: false, required: ['project'], properties: { ...P, variants: nameList('变体'), shots: nameList('机位'), insights: { type: 'boolean', description: '默认 true：给出空白时段、结尾留白等 tick 级洞察' } } },
    handler: validateTool,
  },
  {
    name: 'render', title: '渲染（整片/指定帧/时间段，可批量）', writes: 'outputs',
    description: '对 变体×机位×输出 批量渲染。mode=full：整片作品目录（preview.mp4、cover.png、filmstrip.png、report.json）；mode=frames：ticks 指定帧 PNG（逐帧缓存）；mode=range：from..to 时间段 MP4（后端出帧 + ffmpeg 编码）。按缓存键只重跑变化部分：换机位/输出只重渲，不重跑内容合成与导出。版本目录按哈希命名，永不覆盖。dryRun 只报告将命中还是重渲。',
    inputSchema: {
      type: 'object', additionalProperties: false, required: ['project'],
      properties: { ...P, variants: nameList('变体'), shots: nameList('机位'), outputs: nameList('输出'), mode: { enum: ['full', 'frames', 'range'] }, ticks: { type: 'array', items: timeSpec }, from: timeSpec, to: timeSpec, dryRun: { type: 'boolean' } },
    },
    handler: renderTool,
  },
  {
    name: 'versions', title: '版本列表', writes: 'none',
    description: '列出项目已有的渲染版本、帧目录、片段、交付包和当前选定版本。只读。',
    inputSchema: { type: 'object', additionalProperties: false, required: ['project'], properties: { ...P } },
    handler: versionsTool,
  },
  {
    name: 'report', title: '读取版本报告', writes: 'outputs',
    description: '读取一个版本的可观察结果：视频/封面/关键帧条带/场景/report 路径、帧数与时长、粒子统计、警告、各级状态（preview/exported/packageVerified/inGameVerified）。exported/packageVerified 只在 packageBinding.status=verified 时为 true：包须与该版本的导出视图、当前 export 配置、逐层依赖哈希、目录键、包内实际实体/模型逐项对上并通过独立复核；否则 packageBinding 给出逐包原因。不自动导出。keyframes:true 时把条带对应的 tick 渲染成单独 PNG（缓存）；images:true 时 MCP 附带图片。version 可写 "selected"。',
    inputSchema: { type: 'object', additionalProperties: false, required: ['project', 'version'], properties: { ...P, version: { type: 'string' }, keyframes: { type: 'boolean' }, images: { type: 'boolean' } } },
    handler: reportTool,
  },
  {
    name: 'compare', title: '比较两个版本', writes: 'outputs',
    description: '比较版本 a 与 b：内容/场景/设置差异（pointer 列表）、统计差、在相同 tick 上的逐像素差（平均差、变化像素占比）并输出并排图与差异热图。默认 tick 为 25%/50%/75%。',
    inputSchema: { type: 'object', additionalProperties: false, required: ['project', 'a', 'b'], properties: { ...P, a: { type: 'string' }, b: { type: 'string' }, ticks: { type: 'array', items: timeSpec }, images: { type: 'boolean' } } },
    handler: compareTool,
  },
  {
    name: 'select', title: '选定版本', writes: 'outputs',
    description: '把一个版本标为选定（写 out/selection.json 并保留历史），export 与 report 可用 "selected" 引用它。',
    inputSchema: { type: 'object', additionalProperties: false, required: ['project', 'version'], properties: { ...P, version: { type: 'string' }, note: { type: 'string' } } },
    handler: selectTool,
  },
  {
    name: 'export', title: '导出检查与打包', writes: 'outputs',
    description: '检查导出目标（minecraft-java-1.21.11+paper）能力并产出可验证的交付包：studio-fx from-scene → build → verify。不支持的能力报 blocked，附可粘贴的 accept 条目，工具不会替你确认。机位只用于预览，导出键不含相机。成功 = exported（包已独立复核），仍未在游戏内验证。不部署、不上传。',
    inputSchema: { type: 'object', additionalProperties: false, required: ['project'], properties: { ...P, variant: { type: 'string' }, version: { type: 'string', description: '按版本选变体，可为 "selected"' } } },
    handler: exportTool,
  },
  {
    name: 'verify_package', title: '复核交付包', writes: 'none',
    description: '对交付包重新计算 delivery.json 登记的全部文件哈希、检查多余文件、再跑一次 studio-fx verify，并把交付说明（逐层结论、实体、模型、降级）与包内实际内容逐项核对。返回 checks 与可机读 contents（逐层结论、实际实体/模型、降级、文件指针）。只读。',
    inputSchema: { type: 'object', additionalProperties: false, required: ['project', 'package'], properties: { ...P, package: { type: 'string', description: 'export 返回的 package 路径（项目内相对路径）' } } },
    handler: verifyTool,
  },
  // 战斗（studio.encounter）工具追加在原有 15 个之后，原工具的名称、顺序、schema 与行为不变
  ...COMBAT_TOOLS,
  // 迭代（iterate_*）追加在战斗工具之后，前面工具的名称、顺序与行为不变
  ...ITERATE_TOOLS,
  ...AUTHOR_TOOLS,
  COMPILE_TOOL, BALANCE_TOOL,
];

const ajv = new Ajv({ allErrors: true, strict: false });
export function toolRegistry(tools: ToolDef[]) {
  const validators = new Map(tools.map((t) => [t.name, ajv.compile(t.inputSchema)]));
  return { tools, call: (name: string, args: unknown, env: ToolEnv) => invoke(tools, validators, name, args, env) };
}

export const registry = toolRegistry(TOOLS);
export const callTool = registry.call;

/** 统一调用入口：参数校验 → handler → 错误归一。CLI 与 MCP 都走这里。 */
function invoke(tools: ToolDef[], validators: Map<string, import('ajv').ValidateFunction>, name: string, args: unknown, env: ToolEnv): ToolOutput {
  const tool = tools.find((t) => t.name === name);
  if (!tool) return { exitCode: EXIT.USAGE, data: { ok: false, status: 'usage', errors: [{ code: 'unknown_tool', message: `没有工具 "${name}"，可用：${tools.map((t) => t.name).join(', ')}` }] } };
  const a = args ?? {};
  const v = validators.get(name)!;
  if (!v(a)) {
    return { exitCode: EXIT.USAGE, data: { ok: false, status: 'usage', errors: (v.errors ?? []).map((e) => ({ code: 'invalid_argument', pointer: e.instancePath || '/', message: `${e.instancePath || '参数'} ${e.message}${e.params && 'additionalProperty' in e.params ? `：${(e.params as any).additionalProperty}` : ''}` })), inputSchema: tool.inputSchema } };
  }
  try {
    const project = (a as any).project;
    if (typeof project === 'string' && tools === TOOLS) {
      const root = realish(path.resolve(env.cwd, project));
      if (!env.ws.roots.some((r) => isInside(root, r))) throw new ToolError('outside_workspace', '项目目录不在工作区内');
      guardOutputs(root);
      if (['write_file', 'encounter_write', 'patch_json'].includes(name)) {
        const checked = editDefinition(a, env);
        if (checked) return checked;
      }
    }
    return tool.handler(a, env);
  } catch (e) {
    if (e instanceof ToolError) {
      const status = e.code === 'script_untrusted' ? 'unavailable' : e.exitCode === EXIT.INVALID ? 'invalid' : e.exitCode === EXIT.USAGE ? 'usage' : 'error';
      return { exitCode: e.exitCode, data: { ok: false, status, errors: [{ code: e.code, message: e.message, ...e.details }] } };
    }
    if (e instanceof be.BackendUnavailable || e instanceof CombatUnavailable) {
      return { exitCode: EXIT.RUNTIME, data: { ok: false, status: 'unavailable', errors: [{ code: 'unavailable', backend: e.backend, message: e.message }] } };
    }
    return { exitCode: EXIT.RUNTIME, data: { ok: false, status: 'error', errors: [{ code: 'internal_error', message: String((e as Error)?.stack ?? e).slice(0, 2000) }] } };
  }
}

/** 相对路径的解析基准：cwd 在工作区内时用 cwd，否则用第一个工作区根（MCP 主机常在别处启动服务器）。 */
export function toolEnv(cwd: string, roots: string[] = [], trusted: string[] = []): ToolEnv {
  const ws = defaultWorkspace(cwd, roots, trusted);
  const real = realish(cwd);
  return { ws, cwd: ws.roots.some((r) => isInside(real, r)) ? real : ws.roots[0] };
}

export function defaultWorkspace(cwd: string, roots: string[] = [], trusted: string[] = []): Workspace {
  return {
    roots: (roots.length ? roots : [cwd]).map((r) => realish(path.resolve(cwd, r))),
    trustedScriptRoots: trusted.map((r) => realish(path.resolve(cwd, r))),
  };
}

export { enrich };
