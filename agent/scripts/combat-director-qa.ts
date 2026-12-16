#!/usr/bin/env node
/**
 * 导演出片验收轨迹：官方 SDK 客户端连上真实 stdio MCP 服务器，在新目录里走完
 * 建项目（核对导演资产闭包）→ 基线 seed7 整场出片 → seed342 tick1563 双倒下多机位片段 + 单帧
 * → 只换机位（复用回放、只画新机位）→ 改骨骼/外观与改编排资产（只重画、战斗命中）→ 依赖错名/丢失被拒 → web 扫描作品目录。
 * 参数尽量取自上一步输出。产物写在 out/agent-director-qa/<名字>/ 下；目录已存在且非空时拒绝（不清空、不覆盖）。
 *
 *   node agent/scripts/combat-director-qa.ts [名字]        # 试错用 .trial-<n> 这类点前缀名字
 */
import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { existsSync, mkdirSync, readFileSync, readdirSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { backendEnv } from '../test/helpers.ts';
import { Client } from '@modelcontextprotocol/sdk/client/index.js';
import { StdioClientTransport } from '@modelcontextprotocol/sdk/client/stdio.js';

const STUDIO = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const name = process.argv[2] ?? `run-${new Date().toISOString().replace(/[-:]/g, '').replace(/\..*/, '').replace('T', '-')}`;
// 正式验收用普通名字；试错放点前缀子目录（如 .trial-1），作品库默认扫描会跳过它们
if (!/^\.?[a-z0-9][a-z0-9-]{0,63}$/i.test(name)) throw new Error(`名字不合法：${name}`);
const QA = path.join(STUDIO, 'out/agent-director-qa', name);
if (existsSync(QA) && readdirSync(QA).length) {
  process.stderr.write(`拒绝：${QA} 已存在且非空（本脚本不清空、不覆盖任何目录；换一个名字）\n`);
  process.exit(2);
}
mkdirSync(path.join(QA, 'calls'), { recursive: true });
mkdirSync(path.join(QA, 'work'), { recursive: true });

const RENDER_TIMEOUT_MS = 20 * 60 * 1000;
const client = new Client({ name: 'director-qa', version: '0' });
const transport = new StdioClientTransport({ command: process.execPath, args: [path.join(STUDIO, 'agent/src/mcp.ts'), '--root', QA], cwd: STUDIO, env: backendEnv(), stderr: 'pipe' });
const t0 = Date.now();
await client.connect(transport);
const listed = await client.listTools();

interface Step { n: number; tool: string; args: unknown; ok: boolean; status?: string; ms: number; bytes: number; note?: string }
const steps: Step[] = [];
const checks: { name: string; pass: boolean; evidence: unknown }[] = [];
let rssMaxKb = 0;
function sampleRss() {
  const pid = (transport as any).pid;
  if (!pid) return;
  const r = spawnSync('ps', ['-o', 'rss=', '-p', String(pid)], { encoding: 'utf8' });
  const kb = Number(r.stdout.trim());
  if (kb > rssMaxKb) rssMaxKb = kb;
}
async function call(tool: string, args: Record<string, unknown>, note?: string): Promise<any> {
  const s = Date.now();
  const r: any = await client.callTool({ name: tool, arguments: args }, undefined, { timeout: RENDER_TIMEOUT_MS });
  const ms = Date.now() - s;
  sampleRss();
  const data = r.structuredContent;
  const bytes = JSON.stringify(r.content).length;
  const step: Step = { n: steps.length + 1, tool, args, ok: !r.isError, status: data?.status, ms, bytes, note };
  steps.push(step);
  writeFileSync(path.join(QA, 'calls', `${String(step.n).padStart(2, '0')}-${tool}.json`), JSON.stringify({ request: { tool, arguments: args }, isError: r.isError, ms, response: data }, null, 2) + '\n');
  return data;
}
function check(name: string, pass: boolean, evidence: unknown) {
  checks.push({ name, pass: !!pass, evidence });
}
const sha = (f: string) => createHash('sha256').update(readFileSync(f)).digest('hex');
const takeBrief = (t: any) => t && ({
  take: t.take, cache: t.cache, camera: t.camera, range: t.range, video: t.video && { file: t.video.file, frames: t.video.frames, ffprobeFrames: t.video.ffprobeFrames, verified: t.video.verified, seconds: t.video.seconds, codec: t.video.codec, bytes: t.video.bytes },
  visibility: t.visibility, eventSync: t.eventSync, keyMoments: t.keyMoments, assets: t.assets, warnings: t.diagnostics?.warnings, work: t.work,
});

const P = 'work/prism';
const names = listed.tools.map((t) => t.name);
check('握手：工具名唯一且支持统一工程和导演', new Set(names).size === names.length && names.includes('project_apply') && names.includes('encounter_direct'), { count: names.length });

const caps = await call('encounter_capabilities', {});
const dirProbe = caps.backends.director;
check('director 二进制接线：validate/plan/render/still；fixture 不接', ['validate', 'plan', 'render', 'still'].every((c) => dirProbe.wired?.includes(c)) && !caps.unsupported.some((u: any) => /director render/.test(u.feature)), { binary: dirProbe.binary, sha256: dirProbe.sha256, stale: dirProbe.stale, wired: dirProbe.wired, notWired: dirProbe.notWired });

const created = await call('encounter_create', { dir: P, example: 'prism-choir' });
const deps = created.director?.deps;
const originals: Record<string, string> = { 'models/prism_ward.bbmodel': 'examples/models/prism_ward.bbmodel', 'choreography/star_rite.json': 'examples/choreography/star_rite.json' };
const sameBytes = (deps?.files ?? []).every((f: any) => originals[f.path] && sha(path.join(QA, P, f.path)) === sha(path.join(STUDIO, originals[f.path])));
check('建项目：visuals 引用的模型与编排随项目复制，与仓库原件逐字节一致', deps?.ok && deps.files.length === 2 && sameBytes, { files: deps?.files, originals });

// ---- 基线 seed7：整场 auto ----
const s7 = await call('encounter_simulate', { project: P, seed: 7 });
const plan7 = await call('encounter_direct', { project: P, run: s7.runId, mode: 'render', dryRun: true }, '只计划：片长与帧数');
const r7 = await call('encounter_direct', { project: P, run: s7.runId, mode: 'render', outDir: 'gallery/seed7' }, '整场 auto，清单镜头 1280×720@30');
const t7 = r7.takes?.[0];
const rep7 = JSON.parse(readFileSync(path.join(QA, 'gallery/seed7/auto/director.report.json'), 'utf8'));
const assetEvents = rep7.events.filter((e: any) => e.prims.some((x: string) => x === 'model' || x === 'choreography')).map((e: any) => ({ tick: e.tick, type: e.type, ability: e.ability, prims: e.prims.filter((x: string) => x === 'model' || x === 'choreography'), sync: e.sync }));
check('真实资产确实上屏：整场里 model（prism_ward.bbmodel）与 choreography（star_rite.json）基元在事件帧上激活，且没有资产加载失败', assetEvents.some((e: any) => e.prims.includes('model')) && assetEvents.some((e: any) => e.prims.includes('choreography')) && assetEvents.every((e: any) => e.sync === 'active') && !rep7.diagnostics.some((x: any) => x.code === 'gpu'), { assetEvents });
check('基线 seed7 整场真出片：视频帧数经 ffprobe 核对，与计划一致', r7.status === 'directed' && t7?.video?.verified === true && t7.video.frames === plan7.takes?.[0]?.frames, { run: s7.runId, outcome: s7.outcome, planned: plan7.takes?.[0] && { frames: plan7.takes[0].frames, seconds: plan7.takes[0].seconds }, take: takeBrief(t7), directorMs: r7.perf?.directorMs, adapterNote: r7.notes });

// ---- seed342：tick1563 双倒下 ----
const s342 = await call('encounter_simulate', { project: P, seed: 342 });
const deaths = await call('encounter_query', { project: P, run: s342.runId, types: ['death'], from: 1400 });
const t1563 = deaths.items.filter((e: any) => e.tick === 1563);
const victims = t1563.map((e: any) => e.actor).sort();
check('seed342 回放可查询到 tick1563 同时击倒', victims.join(',') === 'binder,colossus', { run: s342.runId, outcome: s342.outcome, deaths: deaths.items.map((e: any) => ({ tick: e.tick, actor: e.actor, by: e.by, ability: e.ability })) });
const focusTick = t1563[0]?.tick ?? 1563;
const cams = [{ mode: 'auto' }, { mode: 'orbit', actor: victims[0] ?? 'binder', label: 'orbit' }, { mode: 'third_person', actor: 'starcaller' }];
const slowmo = [{ fromTick: focusTick - 8, toTick: focusTick + 7, rate: 0.25 }];
const r342 = await call('encounter_direct', { project: P, run: s342.runId, mode: 'render', focus: { tick: focusTick }, slowmo, cameras: cams, outDir: 'gallery/seed342' }, 'focus 取自 death 查询；三个机位一次渲染');
const auto342 = r342.takes?.find((t: any) => t.camera?.mode === 'auto');
const km = auto342?.keyMoments?.find((k: any) => k.tick === focusTick);
check('seed342 tick1563 多机位片段真出片：三个 take 视频均核对通过；auto 机位击倒当帧两人同框', r342.status === 'directed' && r342.takes.length === 3 && r342.takes.every((t: any) => t.video?.verified === true) && km?.pass === true, { takes: r342.takes?.map(takeBrief), cache: r342.cache, directorMs: r342.perf?.directorMs });
check('镜头可见性如实返回（含不通过的机位，不美化）', r342.takes?.every((t: any) => typeof t.visibility?.ratio === 'number' && Array.isArray(t.keyMoments)), r342.takes?.map((t: any) => ({ take: t.take, visibility: t.visibility, keyMoment1563: t.keyMoments.find((k: any) => k.tick === focusTick), warnings: t.diagnostics?.top?.map((w: any) => w.code) })));

const still = await call('encounter_direct', { project: P, run: s342.runId, mode: 'still', tick: focusTick, particles: false, cameras: [{ mode: 'auto' }, { mode: 'overview' }] }, '单帧、关粒子');
check('单帧 tick1563（关粒子，两个机位）：PNG 与主体可见数', still.status === 'directed' && still.takes.every((t: any) => t.visibility?.visible > 0 && !t.visibility.blank), still.takes?.map((t: any) => ({ take: t.take, image: t.image, size: [t.width, t.height], visibility: t.visibility })));

// ---- 只换机位：复用回放与已有 take ----
const swap = await call('encounter_direct', { project: P, run: s342.runId, mode: 'render', focus: { tick: focusTick }, slowmo, cameras: [{ mode: 'auto' }, { mode: 'follow', actor: 'warden' }] }, '把后两个机位换成 follow warden');
const sim342b = await call('encounter_simulate', { project: P, seed: 342 });
check('只换机位：战斗命中缓存（同一 run），已有机位命中，只画新机位', sim342b.cache === 'hit' && sim342b.runId === s342.runId && swap.takes?.map((t: any) => t.cache).join(',') === 'hit,miss' && swap.simulation?.replaySha256 === r342.simulation?.replaySha256, { takes: swap.takes?.map((t: any) => [t.take, t.cache]), cache: swap.cache, directorMs: swap.perf?.directorMs, simulate: sim342b.cache });

// ---- 改骨骼/外观（visuals）与改编排资产：只重画 ----
const one = { project: P, run: s342.runId, mode: 'render', focus: { tick: focusTick }, slowmo, camera: { mode: 'auto' } };
await call('encounter_write', { project: P, path: 'director/visuals.json', ops: [{ op: 'set', pointer: '/actors/byRole/binder/scale', value: 1.25 }], note: '缚灵师体型放大（骨骼缩放）' });
const rig = await call('encounter_direct', one, '改 visuals 后同参出片');
const simRig = await call('encounter_simulate', { project: P, seed: 342 });
check('改骨骼/外观（visuals）：只重画，战斗命中', rig.takes?.[0]?.cache === 'miss' && rig.takes[0].video?.verified === true && simRig.cache === 'hit', { take: takeBrief(rig.takes?.[0]), simulate: simRig.cache, versions: rig.versions });
await call('encounter_write', { project: P, path: 'choreography/star_rite.json', ops: [{ op: 'set', pointer: '/meta/note', value: 'QA：间接依赖变更（编排资产）' }] });
const dep = await call('encounter_direct', one, '改编排资产后同参出片');
const simDep = await call('encounter_simulate', { project: P, seed: 342 });
const depSha = dep.deps?.files?.find((f: any) => f.path === 'choreography/star_rite.json')?.sha256;
const rigSha = rig.deps?.files?.find((f: any) => f.path === 'choreography/star_rite.json')?.sha256;
check('改间接依赖（编排资产）：缓存键变化、只重画，战斗命中', dep.takes?.[0]?.cache === 'miss' && dep.takes[0].key !== rig.takes?.[0]?.key && depSha !== rigSha && simDep.cache === 'hit', { keys: [rig.takes?.[0]?.key, dep.takes?.[0]?.key], depSha: [rigSha, depSha], simulate: simDep.cache });
const repeat = await call('encounter_direct', one, '同参再来一次');
check('同参重复：命中，不重画', repeat.takes?.[0]?.cache === 'hit' && !repeat.perf?.directorMs, { cache: repeat.cache, ms: repeat.perf?.ms });

// ---- 依赖错名 / 丢失 ----
const visuals = JSON.parse(readFileSync(path.join(QA, P, 'director/visuals.json'), 'utf8'));
let modelPtr = '';
const walk = (v: any, ptr: string) => {
  if (modelPtr) return;
  if (Array.isArray(v)) v.forEach((x, i) => walk(x, `${ptr}/${i}`));
  else if (v && typeof v === 'object') {
    if (v.kind === 'model' && typeof v.path === 'string') modelPtr = `${ptr}/path`;
    for (const [k, x] of Object.entries(v)) walk(x, `${ptr}/${k}`);
  }
};
walk(visuals, '');
const origPath = visuals && modelPtr.split('/').slice(1).reduce((o: any, k) => o?.[k], visuals);
await call('encounter_write', { project: P, path: 'director/visuals.json', ops: [{ op: 'set', pointer: modelPtr, value: '../models/Prism_Ward.bbmodel' }], note: '错名（大小写）' });
const caseBad = await call('encounter_direct', { ...one, dryRun: true });
await call('encounter_write', { project: P, path: 'director/visuals.json', ops: [{ op: 'set', pointer: modelPtr, value: '../models/prism_wrd.bbmodel' }], note: '丢失（拼错）' });
const missBad = await call('encounter_direct', { ...one });
await call('encounter_write', { project: P, path: 'director/visuals.json', ops: [{ op: 'set', pointer: modelPtr, value: origPath }], note: '恢复' });
const restored = await call('encounter_direct', one);
const cd = caseBad.deps?.diagnostics?.find((x: any) => x.severity === 'error');
const md0 = missBad.deps?.diagnostics?.find((x: any) => x.code === 'dep_missing');
check('依赖错名/丢失：拒绝出片（不画占位物），定位到 visuals 行列并给出近似文件；恢复后命中', caseBad.status === 'invalid' && ['dep_case_mismatch', 'dep_missing'].includes(cd?.code) && missBad.status === 'invalid' && /prism_ward/.test(md0?.hint ?? '') && restored.takes?.[0]?.cache === 'hit', { caseMismatch: cd && { code: cd.code, message: cd.message, source: cd.source }, missing: md0 && { message: md0.message, hint: md0.hint, source: md0.source }, restored: restored.takes?.[0]?.cache });

// ---- web 作品目录 ----
const { scanLibrary, publicEntry } = await import(path.join(STUDIO, 'web/lib/scan.mjs'));
const lib = await scanLibrary([path.join(QA, 'gallery')]);
const entries = lib.entries.map(publicEntry);
check('web 作品库只读扫描：每个 take 一个作品；有预览、关键帧可点击、未导出、未实机验证、无查看器警告', entries.length === 4 && entries.every((e: any) => e.state === 'preview' && e.hasPreview && e.exported === false && e.verification?.verified === false && Array.isArray(e.keyframeTicks) && e.notes.length === 0), entries.map((e: any) => ({ key: e.key, title: e.title, durationSec: e.durationSec, keyframeTicks: e.keyframeTicks, files: Object.keys(e.files ?? {}), replay: e.replay?.label, notes: e.notes })));
const sampleReport = JSON.parse(readFileSync(path.join(QA, 'gallery/seed342/auto/report.json'), 'utf8'));
check('作品 report 如实标注：真实模拟回放（非夹具）、离线预览、未导出、未实机；不含本机路径', sampleReport.source.replayKind === 'simulation' && sampleReport.render.exported === false && sampleReport.render.inGame === false && !readFileSync(path.join(QA, 'gallery/seed342/auto/report.json'), 'utf8').includes(QA) && !readFileSync(path.join(QA, 'gallery/seed342/auto/director.report.json'), 'utf8').includes(QA), { source: { replayKind: sampleReport.source.replayKind, note: sampleReport.source.replayKindNote, replayRange: sampleReport.source.replayRange, params: sampleReport.source.params }, render: sampleReport.render, stats: sampleReport.stats });

sampleRss();
await client.close();
const totalMs = Date.now() - t0;
const passed = checks.filter((c) => c.pass).length;
const trace = { name, createdAt: new Date().toISOString(), host: `${process.platform}/${process.arch} node ${process.versions.node}`, server: `node agent/src/mcp.ts --root out/agent-director-qa/${name}`, totalMs, serverRssMaxKb: rssMaxKb || undefined, steps, checks, summary: { checks: checks.length, passed } };
writeFileSync(path.join(QA, 'trace.json'), JSON.stringify(trace, null, 2) + '\n');
writeFileSync(path.join(QA, 'trace.jsonl'), steps.map((s) => JSON.stringify(s)).join('\n') + '\n');
const vid = (t: any) => (t?.video ? `${t.video.frames} 帧（ffprobe ${t.video.ffprobeFrames}）${t.video.seconds}s` : '—');
const km1563 = (t: any) => {
  const k = t?.keyMoments?.find((x: any) => x.tick === focusTick);
  return k ? `${k.pass ? '同框' : '不同框'}（${k.atEvent.map((e: any) => `${e.victim}:${e.status}${e.missing ? `缺${e.missing.join('+')}` : ''}`).join('，')}）` : '—';
};
const takeRows = [
  ...(t7 ? [['seed7 整场', t7]] : []),
  ...(r342.takes ?? []).map((t: any) => [`seed342 T${focusTick}`, t]),
  ...((swap.takes ?? []).filter((t: any) => t.cache === 'miss').map((t: any) => [`seed342 T${focusTick} 换机位`, t])),
] as [string, any][];
const md = [
  `# 导演出片验收轨迹 ${name}`,
  '',
  `真实 stdio MCP（官方 SDK 客户端）→ studio-agent encounter_* → combat/core jar（模拟）→ combat/director 二进制（render/still，GPU）。${steps.length} 次调用，${(totalMs / 1000).toFixed(1)} s，服务器进程 RSS 峰值约 ${rssMaxKb ? `${Math.round(rssMaxKb / 1024)} MB` : '未采样'}（不含子进程）。`,
  '',
  `检查 ${passed}/${checks.length} 通过。产物是**离线渲染预览**：回放来自真实模拟（combat/core simulate），不是手写夹具；没有导出安装包，没有游戏内实机验证。`,
  '',
  '| 检查 | 结果 |',
  '|---|---|',
  ...checks.map((c) => `| ${c.name} | ${c.pass ? '通过' : '**失败**'} |`),
  '',
  '## 出片',
  '',
  '| 片段 | take | 缓存 | 区间（回放 tick） | 视频 | 主体可见率 | 空帧 | 事件同步 | 资产事件（激活/总数） | T1563 关键时刻 |',
  '|---|---|---|---|---|---|---|---|---|---|',
  ...takeRows.map(([label, t]) => `| ${label} | ${t.take} | ${t.cache} | ${t.range ? `${t.range.fromTick}–${t.range.toTick}` : '—'} | ${vid(t)} | ${t.visibility?.ratio ?? '—'} | ${t.visibility?.blankFrames ?? '—'} | ${t.eventSync ? `${t.eventSync.active}/${t.eventSync.checked}` : '—'} | ${Object.entries(t.assets ?? {}).map(([k, v]: [string, any]) => `${k} ${v.active}/${v.events}`).join('，') || '片段内无'} | ${km1563(t)} |`),
  '',
  `作品目录（web 约定）：\`gallery/seed7/<take>/\`、\`gallery/seed342/<take>/\`，各含 report.json、preview.mp4、cover.png、filmstrip.png、replay.json、director.report.json。查看：\`node studio/web/serve.mjs studio/out/agent-director-qa/${name}/gallery\`。`,
  '',
  '## 调用',
  '',
  '| # | 工具 | 状态 | ms | 返回字节 | 说明 |',
  '|---|---|---|---|---|---|',
  ...steps.map((s) => `| ${s.n} | ${s.tool} | ${s.status ?? (s.ok ? 'ok' : 'error')} | ${s.ms} | ${s.bytes} | ${s.note ?? ''} |`),
  '',
  '证据：`calls/NN-<tool>.json`（每次调用的完整请求与响应）、`trace.json`（检查项与证据）、`work/prism/out/encounter/director/<runId>/`（director 原始产物：mp4、报告、关键帧、联络表、result.json）、`work/prism/.studio-agent/encounter/director-shots/`（合成后的镜头请求）。',
  '',
].join('\n');
writeFileSync(path.join(QA, 'summary.md'), md);
process.stdout.write(`${QA}\n检查 ${passed}/${checks.length} 通过，${steps.length} 次调用，${(totalMs / 1000).toFixed(1)} s\n`);
for (const c of checks.filter((x) => !x.pass)) process.stdout.write(`失败：${c.name} ${JSON.stringify(c.evidence).slice(0, 600)}\n`);
process.exitCode = passed === checks.length ? 0 : 1;
