#!/usr/bin/env node
// 最小端到端：只调用现有 studio-agent CLI（与 MCP 同一工具表），后端全部取自一个 local 构建目录。
//   node local/lib/e2e.mjs <构建目录> <新工作区> [--seeds 7,11] [--film-seeds 7,11] [--no-film] [--no-fx]
// 工作区必须不存在或为空；每次调用的请求与响应写在 <工作区>/calls/，汇总写 <工作区>/e2e.json 与 summary.md。
// 特效：create_project → 写原创片段 → validate（按诊断 fix 修）→ render → select → export（blocked 时按 acceptTemplate 显式确认）→ verify_package
// 战斗：encounter_create paper-party-ai → encounter_validate → encounter_simulate（studio-ai，各种子）→ encounter_direct render + sound
import { spawnSync } from 'node:child_process';
import { existsSync, mkdirSync, readdirSync, readFileSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const STUDIO = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const argv = process.argv.slice(2);
const [buildArg, workArg] = argv;
if (!buildArg || !workArg) {
  console.error('用法：e2e.mjs <构建目录> <新工作区> [--seeds 7,11] [--film-seeds 7,11] [--no-film] [--no-fx]');
  process.exit(2);
}
const opt = (k, d) => {
  const i = argv.indexOf(k);
  return i >= 0 ? argv[i + 1] : d;
};
const BUILD = path.resolve(buildArg);
const WORK = path.resolve(workArg);
const SEEDS = opt('--seeds', '7,11').split(',').map(Number);
const FILM = argv.includes('--no-film') ? [] : opt('--film-seeds', '7,11').split(',').map(Number);
const DO_FX = !argv.includes('--no-fx');
// 胜负、tick、摘要沿用 Paper 对照值。指纹使用当前拆分工程物化后的配置与输入字节。
const REFERENCE = { 11: { durationTicks: 1714, digest: '741a7ee1b897edf8', winner: 'party', fingerprint: 'ff41660926b98e69' } };

if (existsSync(WORK) && readdirSync(WORK).length) {
  console.error(`${WORK} 已存在且非空：端到端只写新目录`);
  process.exit(2);
}
mkdirSync(path.join(WORK, 'calls'), { recursive: true });

const envOut = spawnSync('/bin/bash', ['-c', 'set -a; source "$1"; env -0', '_', path.join(BUILD, 'env.sh')], { encoding: 'utf8' });
if (envOut.status !== 0) {
  console.error(`读取 ${BUILD}/env.sh 失败`);
  process.exit(3);
}
const ENV = Object.fromEntries(envOut.stdout.split('\0').filter(Boolean).map((l) => [l.slice(0, l.indexOf('=')), l.slice(l.indexOf('=') + 1)]));
const manifest = JSON.parse(readFileSync(path.join(BUILD, 'manifest.json'), 'utf8'));
const builtShas = Object.fromEntries(Object.entries(manifest.artifacts).filter(([, a]) => a.built).map(([k, a]) => [k, a.sha256]));

const trace = [];
const checks = [];
const check = (name, ok, detail) => {
  checks.push({ name, ok: !!ok, detail });
  console.error(`${ok ? '✓' : '✗'} ${name}${detail !== undefined ? ` — ${typeof detail === 'string' ? detail : JSON.stringify(detail)}` : ''}`);
};
let n = 0;
function call(tool, args, why) {
  n += 1;
  const cliArgs = [path.join(STUDIO, 'agent/src/cli.ts'), tool, '--root', WORK, '--json', JSON.stringify(args)];
  const t0 = Date.now();
  const r = spawnSync(process.execPath, cliArgs, { cwd: WORK, env: ENV, encoding: 'utf8', maxBuffer: 512 * 1024 * 1024, timeout: 40 * 60 * 1000 });
  const ms = Date.now() - t0;
  let data;
  try {
    data = JSON.parse(r.stdout);
  } catch {
    data = { parseError: true, stdout: r.stdout.slice(-4000) };
  }
  const file = `calls/${String(n).padStart(2, '0')}-${tool}.json`;
  writeFileSync(path.join(WORK, file), JSON.stringify({ tool, args, why, exit: r.status, ms, response: data, stderr: (r.stderr ?? '').slice(-4000) }, null, 2) + '\n');
  trace.push({ n, tool, why, exit: r.status, status: data?.status, ok: data?.ok, ms, file });
  console.error(`[${n}] ${tool} → exit ${r.status} status=${data?.status ?? '-'} (${ms} ms) ${why}`);
  return { exit: r.status, data, file };
}

/** 响应里出现的所有长十六进制串，用来判断它引用了哪个后端产物。 */
function hexes(v) {
  return new Set(JSON.stringify(v).match(/\b[0-9a-f]{16,64}\b/g) ?? []);
}
function backendsSeen(v) {
  const hs = [...hexes(v)];
  return Object.fromEntries(Object.entries(builtShas).map(([k, s]) => [k, hs.some((h) => s.startsWith(h))]).filter(([, seen]) => seen));
}
function sharedTargetRefs(v) {
  const s = JSON.stringify(v);
  return [...new Set(s.match(/[^"\s]*\/(?:combat\/(?:core|director|paper|ai\/bridge-core)|delivery\/packer)\/target[^"\s]*/g) ?? [])].filter((p) => !p.includes(BUILD));
}

const t0 = Date.now();
const summary = { build: BUILD, work: WORK, manifestTree: manifest.source.tree, fx: {}, combat: {} };

// ---------------- 特效 ----------------
if (DO_FX) {
  const caps = call('capabilities', {}, '能力与后端身份');
  check('capabilities 成功', caps.exit === 0, caps.data?.status);
  check('capabilities 不引用共享 target', sharedTargetRefs(caps.data).length === 0, sharedTargetRefs(caps.data));
  const ex = call('examples', {}, '找特效范例');
  const exName = ex.data?.examples?.[0]?.name ?? ex.data?.examples?.[0]?.id ?? 'lantern-orbit';
  const created = call('create_project', { dir: 'fx', example: exName, id: 'frost-halo', title: '霜环' }, '空目录建项目');
  check('create_project', created.exit === 0, created.data?.status);
  const man = JSON.parse(call('read_file', { project: 'fx', path: 'tickstage.project.json' }, '读清单').data?.content ?? '{}');
  const fxId = Object.keys(man.fx ?? {})[0];
  const includePtr = Array.isArray(man.fx?.[fxId]?.include) ? `/fx/${fxId}/include` : undefined;
  // 原创片段：贴地一圈冷色螺旋 + 两道交错上升的光迹
  const frag = {
    note: '霜环：贴地冷色双臂螺旋，两道交错上升的光迹在顶端汇合',
    emitters: [
      { id: 'frost-ring', kind: 'spiral', start: 0, end: 90, position: [0, 0.2, 0], color: [0.55, 0.85, 1.0], colorEnd: [0.85, 0.95, 1.0], alphaEnd: 0, count: 5, radius: 1.8, speed: 0.02, rise: 0.03, lifetime: 24, size: 0.08, gravity: 0, spin: -1.2, arms: 2 },
      { id: 'rime-a', kind: 'trail', start: 12, end: 100, position: [1.2, 0.4, 0], color: [0.7, 0.9, 1.0], alphaEnd: 0, count: 1.5, radius: 0.15, speed: 0.01, lifetime: 22, size: 0.07, gravity: 0, motion: [{ tick: 12, offset: [0, 0, 0] }, { tick: 56, offset: [-1.2, 1.4, 1.2] }, { tick: 100, offset: [-1.2, 2.8, 0] }] },
      { id: 'rime-b', kind: 'trail', start: 18, end: 100, position: [-1.2, 0.4, 0], color: [0.6, 0.8, 1.0], alphaEnd: 0, count: 1.5, radius: 0.15, speed: 0.01, lifetime: 22, size: 0.07, gravity: 0, motion: [{ tick: 18, offset: [0, 0, 0] }, { tick: 60, offset: [1.2, 1.4, -1.2] }, { tick: 100, offset: [1.2, 2.8, 0] }] },
    ],
  };
  call('write_file', { project: 'fx', path: 'scene/frost-halo.json', content: JSON.stringify(frag, null, 2) + '\n' }, '写原创片段');
  if (includePtr) call('patch_json', { project: 'fx', file: 'tickstage.project.json', ops: [{ op: 'append', pointer: includePtr, value: 'scene/frost-halo.json' }] }, '接入清单');
  let v = call('validate', { project: 'fx', variants: '*' }, '校验');
  for (let i = 0; i < 3 && v.data?.status === 'invalid'; i++) {
    const fixes = (v.data?.diagnostics ?? []).filter((d) => d.fix?.tool);
    if (!fixes.length) break;
    for (const d of fixes) call(d.fix.tool, d.fix.args, `按诊断 ${d.code} 修正`);
    v = call('validate', { project: 'fx', variants: '*' }, '复校');
  }
  check('validate 通过', v.data?.status === 'valid', v.data?.status);
  const r = call('render', { project: 'fx', variants: '*', shots: '*', outputs: 'draft' }, '离线 GPU 预览（变体×机位）');
  const items = r.data?.items ?? [];
  check('render 出预览', r.exit === 0 && items.length > 0 && items.every((x) => x.status === 'preview'), `${items.length} 个版本，状态 ${[...new Set(items.map((x) => x.status))].join('/')}`);
  const pick = items[0]?.versionId;
  if (pick) call('select', { project: 'fx', version: pick, note: '本机端到端：第一版' }, '选定');
  let e = call('export', { project: 'fx', version: 'selected' }, '导出检查');
  const blockedFirst = e.data?.status === 'blocked';
  if (blockedFirst && e.data?.acceptTemplate?.args) {
    const args = structuredClone(e.data.acceptTemplate.args);
    for (const a of args.ops?.[0]?.value ?? []) if (String(a.reason ?? '').startsWith('<')) a.reason = `原版里这一项只能${a.action === 'omit' ? '省略' : '近似'}；霜环的主体（贴地螺旋与上升光迹）仍可辨认`;
    call('patch_json', args, '显式确认降级（逐条写理由）');
    e = call('export', { project: 'fx', version: 'selected' }, '确认后导出');
  }
  check('export 生成交付包', e.data?.status === 'exported' && !!e.data?.package, e.data?.status);
  const vp = e.data?.package ? call('verify_package', { project: 'fx', package: e.data.package }, '独立复核交付包') : undefined;
  check('verify_package 通过', vp?.exit === 0 && vp?.data?.ok !== false, vp?.data?.status);
  // 渲染版本的 version.json 记录了 studio 的哈希；交付包不记录打包器哈希，studio-fx 身份只能取 capabilities 的报告
  const vjson = pick ? path.join(WORK, 'fx/out/versions', pick, 'version.json') : '';
  const vSeen = existsSync(vjson) ? backendsSeen(readFileSync(vjson, 'utf8')) : {};
  check('选定版本由本构建的 studio 渲染（version.json）', !!vSeen.studio, { version: pick, seen: Object.keys(vSeen) });
  const fxSha = String(caps.data?.backends?.studioFx?.sha256 ?? '');
  check('导出用的 studio-fx 是本构建的（capabilities 报告；交付包本身不记录打包器哈希）', fxSha.length >= 16 && !!builtShas.fx?.startsWith(fxSha.slice(0, 16)), fxSha.slice(0, 16));
  summary.fx = { example: exName, versions: items.length, selected: pick, exportFirst: blockedFirst ? 'blocked' : e.data?.status, export: e.data?.status, package: e.data?.package, verify: vp?.data?.status ?? vp?.data?.ok, inGameVerified: false };
}

// ---------------- 战斗 ----------------
const ecaps = call('encounter_capabilities', {}, '战斗后端身份');
const sai = ecaps.data?.backends?.studioAi;
check('studio-ai 后端可用且就是本构建的 Paper 插件 jar', sai?.available && builtShas.paper?.startsWith(String(sai.sha256 ?? '').slice(0, 16)), { available: sai?.available, sha256: sai?.sha256, path: sai?.path });
check('encounter_capabilities 不引用共享 target', sharedTargetRefs(ecaps.data).length === 0, sharedTargetRefs(ecaps.data));
const ec = call('encounter_create', { dir: 'party', example: 'paper-party-ai' }, '空目录建 paper-party-ai');
check('encounter_create paper-party-ai', ec.exit === 0, ec.data?.status);
const ev = call('encounter_validate', { project: 'party' }, '物化并校验（含 StudioAi validate）');
check('encounter_validate', ev.exit === 0, ev.data?.status);
const runs = {};
for (const seed of SEEDS) {
  const s = call('encounter_simulate', { project: 'party', seed }, `studio-ai 单局 seed ${seed}`);
  const o = s.data?.outcome ?? {};
  const fp = s.data?.versions?.fingerprint ?? s.data?.runtime?.fingerprint?.combined ?? s.data?.runtime?.fingerprint;
  runs[seed] = { runId: s.data?.runId ?? s.data?.run, winner: o.winner, reason: o.reason, durationTicks: o.durationTicks, digest: o.digest, fingerprint: typeof fp === 'string' ? fp : undefined, aiRuntime: s.data?.versions?.aiRuntime, coreJar: s.data?.versions?.coreJar, cache: s.data?.cache, file: s.file };
  check(`seed ${seed} 模拟成功`, s.exit === 0 && !!runs[seed].runId, { status: s.data?.status, winner: o.winner, ticks: o.durationTicks, digest: o.digest });
  check(`seed ${seed} 用的是本构建的 StudioAi（Paper jar）`, !!runs[seed].aiRuntime && builtShas.paper?.startsWith(runs[seed].aiRuntime), runs[seed].aiRuntime);
  const ref = REFERENCE[seed];
  if (ref) {
    const same = runs[seed].durationTicks === ref.durationTicks && runs[seed].digest === ref.digest && runs[seed].winner === ref.winner && (!runs[seed].fingerprint || runs[seed].fingerprint.startsWith(ref.fingerprint));
    check(`seed ${seed} 战斗结果与 Paper 对照值一致且物化指纹匹配`, same, { got: { durationTicks: runs[seed].durationTicks, digest: runs[seed].digest, winner: runs[seed].winner, fingerprint: runs[seed].fingerprint }, reference: ref });
  }
}
summary.combat.runs = runs;

const films = {};
for (const seed of FILM) {
  const run = runs[seed]?.runId;
  if (!run) {
    check(`seed ${seed} 有声片`, false, '没有可用的 run');
    continue;
  }
  const d = call('encounter_direct', { project: 'party', run, mode: 'render', sound: true }, `seed ${seed} 整场出片 + 原创配音`);
  const take = d.data?.takes?.[0] ?? d.data;
  const work = take?.sound?.work ?? d.data?.sound?.work;
  // 工具返回的产物路径相对项目目录
  const workAbs = work ? path.resolve(WORK, 'party', work) : undefined;
  let audioStreams;
  if (workAbs && existsSync(path.join(workAbs, 'preview.mp4'))) {
    const p = spawnSync(ENV.STUDIO_FFPROBE ?? 'ffprobe', ['-v', 'error', '-select_streams', 'a', '-show_entries', 'stream=codec_name', '-of', 'csv=p=0', path.join(workAbs, 'preview.mp4')], { encoding: 'utf8' });
    audioStreams = p.status === 0 ? p.stdout.trim().split('\n').filter(Boolean) : undefined;
  }
  const seen = backendsSeen(d.data);
  films[seed] = { run, exit: d.exit, status: d.data?.status, ok: d.data?.ok, video: take?.video, sound: take?.sound ? { ok: take.sound.ok, cache: take.sound.cache, work } : d.data?.sound, audioStreams, directorSha: d.data?.versions?.director, backendsSeen: seen, file: d.file, ms: trace.at(-1)?.ms };
  check(`seed ${seed} 有声片生成`, d.exit === 0 && d.data?.ok !== false && !!audioStreams?.length, { status: d.data?.status, work, audioStreams });
  check(`seed ${seed} 出片用的是本构建的 studio-director`, !!seen.director, d.data?.versions?.director);
  check(`seed ${seed} 出片结果不引用共享 target`, sharedTargetRefs(d.data).length === 0, sharedTargetRefs(d.data));
}
summary.combat.films = films;

summary.ms = Date.now() - t0;
summary.checks = checks;
summary.passed = checks.filter((c) => c.ok).length;
summary.failed = checks.filter((c) => !c.ok).map((c) => c.name);
summary.trace = trace;
writeFileSync(path.join(WORK, 'e2e.json'), JSON.stringify(summary, null, 2) + '\n');
const md = [
  `# studio local 端到端`,
  '',
  `- 构建目录：\`${BUILD}\`（源码快照树 \`${manifest.source.tree.slice(0, 16)}\`）`,
  `- 工作区：\`${WORK}\``,
  `- 用时：${(summary.ms / 1000).toFixed(1)} s；检查 ${summary.passed}/${checks.length} 通过`,
  '',
  '| # | 工具 | 退出码 | 状态 | 用时 ms | 目的 |',
  '|---|---|---|---|---|---|',
  ...trace.map((t) => `| ${t.n} | ${t.tool} | ${t.exit} | ${t.status ?? ''} | ${t.ms} | ${t.why} |`),
  '',
  '## 检查',
  '',
  ...checks.map((c) => `- ${c.ok ? '✓' : '✗'} ${c.name}${c.detail !== undefined ? `：\`${typeof c.detail === 'string' ? c.detail : JSON.stringify(c.detail)}\`` : ''}`),
  '',
].join('\n');
writeFileSync(path.join(WORK, 'summary.md'), md);
process.stdout.write(JSON.stringify({ ok: summary.failed.length === 0, passed: summary.passed, total: checks.length, failed: summary.failed, work: WORK }, null, 2) + '\n');
process.exit(summary.failed.length === 0 ? 0 : 1);
