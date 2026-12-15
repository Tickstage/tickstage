/**
 * 验收演示：一个只依赖工具自描述的调用方，经 stdio MCP 从空目录走完
 * 创作 → 错误定位修正 → 多版本渲染 → 选择对比 → 交付检查，并演示缓存命中与单依赖修改。
 *
 * 每一步的参数都取自前一步工具的输出（范例名来自 examples、修复来自 diagnostics[].fix、
 * 版本 id 来自 render、降级确认模板来自 export 的 acceptTemplate）。唯一由脚本「拍板」的是创作内容本身
 * 与降级理由——这正是调用方（AI）应当做的决定。它不是独立大模型的盲测，见 docs/agent.md。
 *
 *   node agent/scripts/demo.ts [--out out/agent-demo]
 */
import { mkdirSync, readFileSync, readdirSync, rmSync, statSync, writeFileSync } from 'node:fs';
import { createHash } from 'node:crypto';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { Client } from '@modelcontextprotocol/sdk/client/index.js';
import { StdioClientTransport } from '@modelcontextprotocol/sdk/client/stdio.js';

const STUDIO = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const outArg = process.argv.indexOf('--out');
const OUT = path.resolve(STUDIO, outArg > 0 ? process.argv[outArg + 1] : 'out/agent-demo');
const WORK = 'work';
const PROJECT = `${WORK}/ember-lantern`;

rmSync(path.join(OUT, WORK), { recursive: true, force: true });
rmSync(path.join(OUT, 'calls'), { recursive: true, force: true });
mkdirSync(path.join(OUT, WORK), { recursive: true });
mkdirSync(path.join(OUT, 'calls'), { recursive: true });

const trace: any[] = [];
let n = 0;

const transport = new StdioClientTransport({
  command: process.execPath,
  args: [path.join(STUDIO, 'agent/src/mcp.ts'), '--root', '.'],
  cwd: OUT,
  stderr: 'pipe',
});
const client = new Client({ name: 'demo-driver', version: '0.1.0' });
await client.connect(transport);
const server = client.getServerVersion();
const instructions = client.getInstructions();
const listed = await client.listTools();
trace.push({ step: n++, kind: 'handshake', server, protocol: 'initialize + notifications/initialized + tools/list', tools: listed.tools.map((t) => t.name), instructions });

function summarize(tool: string, d: any): any {
  const s: any = { ok: d.ok, status: d.status };
  if (d.stages?.byStage) s.stages = d.stages.byStage;
  if (d.counts) s.counts = d.counts;
  if (d.diagnostics?.length) s.diagnostics = d.diagnostics.map((x: any) => ({ code: x.code, severity: x.severity, file: x.source?.file, line: x.source?.line, pointer: x.source?.pointer, tick: x.tick, ticks: x.ticks, suggestion: x.suggestion, fix: x.fix ? x.fix.effect : undefined }));
  if (d.items) s.items = d.items.map((x: any) => ({ target: x.target, versionId: x.versionId, status: x.status, cache: x.cache, clip: x.clip, frames: x.frames?.map((f: any) => `${f.tick}:${f.cache}`) }));
  if (tool === 'compare') s.pixel = d.pixel?.map((p: any) => ({ tick: p.tick, meanAbsDiff: p.meanAbsDiff, changedRatio: p.changedRatio, sideBySide: p.sideBySide })), s.statsDiff = d.statsDiff;
  if (tool === 'report') s.paths = d.paths, s.keyframes = d.keyframes, s.levels = d.levels;
  if (tool === 'export') s.package = d.package, s.blocked = d.blocked, s.levels = d.delivery?.levels, s.cache = d.cache;
  if (d.errors) s.errors = d.errors;
  return s;
}

async function call(tool: string, args: Record<string, unknown>, why: string): Promise<any> {
  const t0 = Date.now();
  const r: any = await client.callTool({ name: tool, arguments: args });
  const data = r.structuredContent ?? JSON.parse(r.content[0].text);
  const ms = Date.now() - t0;
  const i = n++;
  writeFileSync(path.join(OUT, 'calls', `${String(i).padStart(2, '0')}-${tool}.json`), JSON.stringify({ tool, args, isError: !!r.isError, ms, result: data }, null, 2) + '\n');
  trace.push({ step: i, tool, why, args, isError: !!r.isError, ms, images: r.content.filter((c: any) => c.type === 'image').length || undefined, result: summarize(tool, data) });
  process.stderr.write(`[${i}] ${tool} ${r.isError ? 'ERROR' : 'ok'} ${ms}ms — ${why}\n`);
  return data;
}

function sourceHashes(dir: string): Record<string, string> {
  const out: Record<string, string> = {};
  const walk = (d: string) => {
    for (const e of readdirSync(d, { withFileTypes: true })) {
      if (e.name === 'out' || e.name.startsWith('.')) continue;
      const p = path.join(d, e.name);
      if (e.isDirectory()) walk(p);
      else out[path.relative(dir, p)] = createHash('sha256').update(readFileSync(p)).digest('hex');
    }
  };
  walk(dir);
  return out;
}

function dirHash(d: string): string {
  const h = createHash('sha256');
  const walk = (x: string) => {
    for (const e of readdirSync(x, { withFileTypes: true }).sort((a, b) => a.name.localeCompare(b.name))) {
      const p = path.join(x, e.name);
      if (e.isDirectory()) walk(p);
      else h.update(path.relative(d, p) + '\0').update(readFileSync(p));
    }
  };
  walk(d);
  return h.digest('hex');
}

const checks: Record<string, unknown> = {};

// 1. 发现能力与格式
const caps = await call('capabilities', { probeGpu: true }, '了解后端、模块、目标与限制');
checks.unavailableModules = Object.entries(caps.modules).filter(([, v]: any) => v.available === false).map(([k]) => k);
await call('schema', {}, '列出可查的格式 topic');
await call('schema', { topic: 'project' }, '读项目清单 schema');
await call('schema', { topic: 'include' }, '读片段格式（准备新写一个片段）');
const ex = await call('examples', {}, '找范例');
const exampleName = ex.examples[0].name;

// 2. 在空目录建项目，并写入原创内容
const created = await call('create_project', { dir: PROJECT, example: exampleName, id: 'ember-lantern', title: '余烬灯笼' }, '从范例复制出可修改的项目');
const variants: string[] = created.variants;
const manifest = JSON.parse((await call('read_file', { project: PROJECT, path: 'tickstage.project.json' }, '看清单结构')).content);
// 以下目标全部从清单推导：数据源的 include 列表、默认机位的相机文件、带独有片段的变体
const fxId = Object.keys(manifest.fx)[0];
const includePtr = Array.isArray(manifest.fx[fxId].include) ? `/fx/${fxId}/include` : undefined;
const mainShot: string = manifest.preview.defaults?.shot ?? Object.keys(manifest.preview.shots)[0];
const mainCamFile: string = manifest.preview.shots[mainShot];
const [depVariant, depVariantDef] = Object.entries<any>(manifest.preview.fxVariants).find(([, v]) => v.include?.length) ?? [];
if (!includePtr || typeof mainCamFile !== 'string' || !depVariant) throw new Error('范例清单缺少演示需要的结构');
// 新的原创片段：萤火环绕 + 收尾的上升螺旋；故意带两个错误（字段拼写、结束 tick 越界），模拟真实创作中的失误
const fireflies = {
  note: '萤火：三束绕灯芯的轨迹光点，结尾一道上升螺旋',
  emitters: [
    { id: 'firefly-a', kind: 'trail', start: 10, end: 100, position: [1.6, 2.6, 0], color: [0.75, 1.0, 0.55], alphaEnd: 0, count: 1.5, radius: 0.2, speed: 0.01, lifetime: 26, size: 0.09, gravity: 0, motion: [{ tick: 10, offset: [0, 0, 0] }, { tick: 40, offset: [-1.6, 0.4, 1.6] }, { tick: 70, offset: [-3.2, 0, 0] }, { tick: 100, offset: [-1.6, 0.6, -1.6] }] },
    { id: 'firefly-b', kind: 'trail', start: 20, end: 110, position: [-1.4, 3.0, 0.6], color: [0.6, 0.95, 0.8], alphaEnd: 0, count: 1.5, radius: 0.2, speed: 0.01, lifetme: 26, size: 0.09, gravity: 0, motion: [{ tick: 20, offset: [0, 0, 0] }, { tick: 65, offset: [2.8, -0.3, -1.2] }, { tick: 110, offset: [0.4, 0.5, 1.4] }] },
    { id: 'ascend', kind: 'spiral', start: 96, end: 132, position: [0, 3.2, 0], color: [1.0, 0.85, 0.5], colorEnd: [1.0, 0.4, 0.2], alphaEnd: 0, count: 6, radius: 0.5, speed: 0.04, rise: 0.12, lifetime: 20, size: 0.11, gravity: 0, spin: 1.5, arms: 2 },
  ],
};
await call('write_file', { project: PROJECT, path: 'scene/fireflies.json', content: JSON.stringify(fireflies, null, 2) + '\n' }, '写入原创片段');
await call('patch_json', { project: PROJECT, file: 'tickstage.project.json', ops: [{ op: 'append', pointer: includePtr, value: 'scene/fireflies.json' }] }, '把片段接入清单');

// 3. 校验 → 按诊断里的 fix 修正 → 再校验
const v1 = await call('validate', { project: PROJECT }, '首次校验（预期报错）');
checks.firstValidate = { status: v1.status, located: v1.diagnostics.map((d: any) => `${d.code} @ ${d.source?.file}:${d.source?.line} ${d.source?.pointer ?? ''}${d.tick !== undefined ? ` tick=${d.tick}` : ''}`) };
for (const d of v1.diagnostics) {
  if (d.fix) await call(d.fix.tool, d.fix.args, `应用诊断 ${d.code} 的修复：${d.fix.effect}`);
}
const v2 = await call('validate', { project: PROJECT, variants: '*' }, '修正后全部变体复校');
checks.secondValidate = v2.status;
if (!v2.ok) throw new Error('修正后仍未通过：' + JSON.stringify(v2.diagnostics));

// 4. 批量多版本渲染
const before = sourceHashes(path.join(OUT, PROJECT));
const r1 = await call('render', { project: PROJECT, variants: '*', shots: '*', outputs: 'draft' }, '变体×机位批量出草稿');
const r1b = await call('render', { project: PROJECT, variants: '*', shots: '*', outputs: 'draft' }, '原样重跑：应全部命中缓存');
checks.rerunAllHit = r1b.items.every((x: any) => x.cache === 'hit');
checks.sourcesUnchangedByRender = JSON.stringify(before) === JSON.stringify(sourceHashes(path.join(OUT, PROJECT)));
await call('render', { project: PROJECT, variants: variants[0], mode: 'frames', ticks: [0, '50%', 'end'] }, '渲染指定帧');
await call('render', { project: PROJECT, variants: variants[0], mode: 'range', from: '2s', to: '3.5s' }, '渲染指定时间段');

// 5. 读报告、比较、选择
const ids = r1.items.map((x: any) => x.versionId);
const front = r1.items.filter((x: any) => x.target.split('.')[1] === mainShot);
await call('report', { project: PROJECT, version: front[0].versionId, keyframes: true }, '读首个版本的路径、统计与关键帧');
const cmp = await call('compare', { project: PROJECT, a: front[0].versionId, b: front[front.length - 1].versionId }, '比较默认与最后一个变体');
const pick = (cmp.statsDiff.peakParticles?.delta ?? 0) > 0 ? cmp.b.versionId : cmp.a.versionId;
await call('select', { project: PROJECT, version: pick, note: '峰值更饱满的一版' }, '选定交付版本');

// 6. 交付检查
const e1 = await call('export', { project: PROJECT, version: 'selected' }, '首次导出（预期被能力校验拦下）');
if (e1.status === 'blocked') {
  const args = structuredClone(e1.acceptTemplate.args);
  for (const a of args.ops[0].value) if (String(a.reason).startsWith('<')) a.reason = `原版里该效果只能${a.action === 'omit' ? '省略' : '近似'}，作品的主体（灯芯与粒子节奏）不受影响`;
  await call('patch_json', args, '显式确认降级（填写真实理由）');
}
const e2 = await call('export', { project: PROJECT, version: 'selected' }, '确认后导出交付包');
const vp = await call('verify_package', { project: PROJECT, package: e2.package }, '独立复核交付包');
checks.export = { first: e1.status, second: e2.status, verify: vp.status, inGameVerified: e2.delivery?.levels?.inGameVerified };

// 7. 缓存：换机位 / 改单个依赖
const oldDirs = Object.fromEntries(ids.map((id: string) => [id, dirHash(path.join(OUT, PROJECT, 'out/versions', id))]));
const cam = JSON.parse((await call('read_file', { project: PROJECT, path: mainCamFile }, `读 ${mainShot} 机位文件`)).content);
const eye = cam.eye.map((x: number, i: number) => (i === 1 ? x + 0.6 : x * 0.85));
await call('patch_json', { project: PROJECT, file: mainCamFile, ops: [{ op: 'set', pointer: '/eye', value: eye }] }, `只改 ${mainShot} 机位`);
const r2 = await call('render', { project: PROJECT, variants: '*', shots: '*', outputs: 'draft' }, `换机位后重跑：只重渲 ${mainShot} 机位`);
const e3 = await call('export', { project: PROJECT, version: 'selected' }, '换机位后导出：应命中（导出键不含相机）');
const depFile: string = depVariantDef.include[0];
const dep = JSON.parse((await call('read_file', { project: PROJECT, path: depFile }, `读 ${depVariant} 变体独有的片段`)).content);
const depEmitter = dep.emitters[0];
await call('patch_json', { project: PROJECT, file: depFile, ops: [{ op: 'set', pointer: `/emitters/@${depEmitter.id}/count`, value: depEmitter.count + 1 }] }, `只改 ${depVariant} 变体独有的依赖文件`);
const r3 = await call('render', { project: PROJECT, variants: '*', shots: '*', outputs: 'draft' }, `改单个依赖后重跑：只应重渲 ${depVariant}`);
await call('versions', { project: PROJECT }, '列出全部版本');
const oldIntact = Object.entries(oldDirs).every(([id, h]) => dirHash(path.join(OUT, PROJECT, 'out/versions', id)) === h);
checks.cameraChange = { shot: mainShot, file: mainCamFile, content: r2.stages.byStage.content, render: r2.stages.byStage.render, rerendered: r2.items.filter((x: any) => x.cache === 'miss').map((x: any) => x.target), exportCache: e3.cache };
checks.dependencyChange = { variant: depVariant, file: depFile, content: r3.stages.byStage.content, rerendered: r3.items.filter((x: any) => x.cache === 'miss').map((x: any) => x.target) };
checks.oldVersionsIntact = oldIntact;

await client.close();
writeFileSync(path.join(OUT, 'trace.json'), JSON.stringify({ project: PROJECT, checks, trace }, null, 2) + '\n');
writeFileSync(path.join(OUT, 'trace.jsonl'), trace.map((t) => JSON.stringify(t)).join('\n') + '\n');
const md: string[] = [
  '# studio-agent 验收演示轨迹',
  '',
  `由 \`node agent/scripts/demo.ts\` 生成：调用方经 stdio MCP（服务器 ${server?.name}@${server?.version}）从空目录 \`${PROJECT}\` 走完全流程。`,
  '这是确定性脚本驱动的轨迹（不是独立模型盲测）：脚本写死的只有原创片段内容、降级理由和机位/数量的改法；',
  '项目名、片段接入位置、机位文件、变体依赖文件、版本号、修复补丁都取自工具输出。完整请求/响应见 `calls/NN-<tool>.json`，机器可读轨迹见 `trace.jsonl`。',
  '',
  '| # | 工具 | 目的 | 结果 | 阶段缓存（hit/miss） | 耗时 |',
  '|---|---|---|---|---|---|',
  ...trace.filter((t) => t.tool).map((t) => {
    const st = t.result.stages ? Object.entries(t.result.stages).map(([k, v]: any) => `${k} ${v.hit + v.always}/${v.miss}`).join('，') : '';
    return `| ${t.step} | \`${t.tool}\` | ${t.why} | ${t.isError ? '✗ ' : ''}${t.result.status ?? (t.result.ok ? 'ok' : 'error')} | ${st} | ${t.ms} ms |`;
  }),
  '',
  '## 检查项',
  '',
  '```json',
  JSON.stringify(checks, null, 2),
  '```',
  '',
];
writeFileSync(path.join(OUT, 'summary.md'), md.join('\n'));
process.stderr.write('\nchecks ' + JSON.stringify(checks, null, 2) + '\n');
void statSync;
