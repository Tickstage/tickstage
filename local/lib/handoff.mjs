#!/usr/bin/env node
// local/ 的辅助命令（只读源码；只写调用方给的构建目录）。stdout 一个 JSON，退出码 0 通过 / 1 未通过 / 2 用法错误。
//   preflight <studio> [parts]            前置条件：工具链版本、agent 依赖、Maven 离线缓存
//   snapshot  <studio> <out>              源码快照到 <out>/src（保持相对布局，排除 target*/node_modules/点目录），写 <out>/source.json
//   drift     <out>                       快照与现在的源码比对（构建后源码是否被改）
//   view      <studio> <out>              生成 STUDIO_ROOT 视图 <out>/root：软链回源码，agent/.cache 等写入落在构建目录
//   artifacts <out> <parts>               核对并登记产物 sha256、StudioAi 条目、Paper 内嵌 core，写 <out>/manifest.json
//   rehash    <out>                       不写文件：产物字节是否仍与 manifest 一致
//   reconcile <out>                       用 env.sh 同样的环境跑 agent capabilities / encounter_capabilities，核对实际使用的后端
//   mcp-smoke <out> <workspace>           stdio MCP：initialize → tools/list → capabilities → 关闭（子进程，不监听端口）
import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { cpSync, existsSync, lstatSync, mkdirSync, readdirSync, readFileSync, statSync, symlinkSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import { pathToFileURL } from 'node:url';

export const ALL_PARTS = ['studio', 'project', 'compiler', 'fx', 'preview', 'director', 'actor-pack', 'core', 'ai', 'bridge', 'fx-player', 'paper'];

export const SNAPSHOT_ROOTS = [
  'Cargo.toml', 'Cargo.lock', 'crates',
  'delivery/packer', 'delivery/plugin',
  'combat/core', 'combat/ai', 'combat/director', 'combat/actor-pack', 'combat/paper',
  // Paper 插件打包时读取的内置场景与 AI 配置
  'examples/combat', 'examples/combat-paper-ai',
];

/** 构建产物：part → 构建目录内的固定位置。 */
export const ARTIFACTS = {
  studio: 'bin/studio',
  project: 'bin/tickstage-project',
  compiler: 'bin/tickstage-compile',
  fx: 'bin/studio-fx',
  preview: 'bin/studio-fx-preview',
  director: 'bin/studio-director',
  'actor-pack': 'bin/studio-actor-pack',
  core: 'jars/studio-combat-core-1.0.0.jar',
  ai: 'jars/combat-ai-0.1.0.jar',
  bridge: 'jars/combat-ai-bridge-core-0.1.0.jar',
  'fx-player': 'jars/studio-fx-player-0.1.0.jar',
  paper: 'jars/studio-combat-paper-0.1.0.jar',
};

const TICKSTAGE_BIN = 'bin/tickstage';
const STUDIO_AI_ENTRY = 'studio/combat/ai/bridge/runtime/StudioAi.class';
const skipName = (n) => n.startsWith('.') || n === 'node_modules' || n === '__pycache__' || /^target($|-)/.test(n);

const sha = (buf) => createHash('sha256').update(buf).digest('hex');
const fileSha = (f) => sha(readFileSync(f));
const out = (v, code = 0) => {
  process.stdout.write(JSON.stringify(v, null, 2) + '\n');
  process.exit(code);
};

function walk(root, relBase, acc) {
  const abs = path.join(root, relBase);
  let st;
  try {
    st = lstatSync(abs);
  } catch {
    return acc;
  }
  if (st.isSymbolicLink()) return acc;
  if (st.isFile()) {
    acc.push(relBase);
    return acc;
  }
  if (!st.isDirectory()) return acc;
  for (const n of readdirSync(abs).sort()) {
    if (skipName(n)) continue;
    walk(root, path.posix.join(relBase, n), acc);
  }
  return acc;
}

function listSources(studio) {
  const files = [];
  for (const r of SNAPSHOT_ROOTS) walk(studio, r, files);
  return files.sort();
}

function treeHash(entries) {
  return sha(entries.map(([f, h]) => `${f}\0${h}`).join('\n'));
}

function run(cmd, args, opts = {}) {
  const r = spawnSync(cmd, args, { encoding: 'utf8', maxBuffer: 256 * 1024 * 1024, ...opts });
  return { status: r.status, stdout: r.stdout ?? '', stderr: r.stderr ?? '', error: r.error ? String(r.error.code ?? r.error.message) : undefined };
}

function firstLine(cmd, args) {
  const r = run(cmd, args);
  if (r.status !== 0) return undefined;
  return `${r.stdout}${r.stderr}`.split('\n').map((s) => s.trim()).find(Boolean);
}

function which(cmd) {
  const r = run('/usr/bin/which', [cmd]);
  return r.status === 0 ? r.stdout.trim() : undefined;
}

const cmpVer = (a, b) => {
  const pa = a.split('.').map(Number);
  const pb = b.split('.').map(Number);
  for (let i = 0; i < Math.max(pa.length, pb.length); i++) {
    if ((pa[i] ?? 0) !== (pb[i] ?? 0)) return (pa[i] ?? 0) - (pb[i] ?? 0);
  }
  return 0;
};

// ---------------- preflight ----------------

function preflight(studio, partsArg) {
  const parts = new Set((partsArg ?? ALL_PARTS.join(',')).split(',').filter(Boolean));
  const needRust = ['studio', 'project', 'compiler', 'fx', 'preview', 'director', 'actor-pack'].some((p) => parts.has(p));
  const needJava = ['core', 'ai', 'bridge', 'fx-player', 'paper'].some((p) => parts.has(p));
  const needPaperApi = parts.has('fx-player') || parts.has('paper');
  const checks = [];
  const add = (name, ok, detail, hint, required = true) => checks.push({ name, ok, required, detail, hint: ok ? undefined : hint });

  const nodeMajor = Number(process.versions.node.split('.')[0]);
  add('node>=24', nodeMajor >= 24, `${process.execPath} v${process.versions.node}`, '安装 Node 24+（agent 直接运行 .ts）');

  if (needRust) {
    const cargo = which('cargo');
    const rustc = firstLine('rustc', ['--version']);
    const rv = /rustc (\d+\.\d+\.\d+)/.exec(rustc ?? '')?.[1];
    add('cargo', !!cargo, cargo ?? '不在 PATH', '安装 Rust 工具链（rustup）');
    add('rustc>=1.87', !!rv && cmpVer(rv, '1.87.0') >= 0, rustc ?? '不在 PATH', 'rustup update（studio-render 需要 1.87）');
  }

  const java = which('java');
  const jv = java ? run('java', ['-XshowSettings:properties', '-version']) : undefined;
  const spec = jv ? /java\.specification\.version = (\d+)/.exec(jv.stderr + jv.stdout)?.[1] : undefined;
  const javaOk = !!spec && Number(spec) >= 21;
  add('java>=21', javaOk, java ? `${java}（specification ${spec ?? '?'}）` : '不在 PATH', '安装 JDK 21 并放入 PATH（战斗后端与构建都需要）');
  if (needJava) {
    add('javac', !!which('javac'), which('javac') ?? '不在 PATH', '需要 JDK（不是只有 JRE）');
    const mvn = firstLine('mvn', ['-v']);
    add('maven', !!mvn, mvn ?? '不在 PATH', '安装 Maven 3.9+');
  }

  const repo = process.env.STUDIO_LOCAL_M2 ?? path.join(process.env.HOME ?? '', '.m2/repository');
  if (needJava) {
    const plugins = [
      'org/apache/maven/plugins/maven-compiler-plugin/3.13.0',
      'org/apache/maven/plugins/maven-jar-plugin/3.4.1',
      'org/apache/maven/plugins/maven-resources-plugin/3.3.1',
      'org/codehaus/mojo/build-helper-maven-plugin/3.6.1',
    ];
    if (parts.has('paper')) plugins.push('org/apache/maven/plugins/maven-antrun-plugin/3.2.0');
    const missing = plugins.filter((p) => !existsSync(path.join(repo, p)));
    add('maven 离线缓存（插件）', missing.length === 0, missing.length ? `缺 ${missing.join('、')}（${repo}）` : repo, '在有网络的环境里对同一工程跑一次 mvn package 预热 ~/.m2，或设置 STUDIO_LOCAL_M2 指向已有仓库（本入口只做离线构建）');
  }
  if (needPaperApi) {
    const api = path.join(repo, 'io/papermc/paper/paper-api/1.21.11-R0.1-SNAPSHOT');
    const jars = existsSync(api) ? readdirSync(api).filter((n) => n.endsWith('.jar')) : [];
    add('paper-api 1.21.11 离线缓存', jars.length > 0, jars.length ? `${api}（${jars.length} 个 jar）` : `${api} 不存在或没有 jar`, '需要先在联网环境解析一次 paper-api 1.21.11-R0.1-SNAPSHOT；本入口不联网');
  }

  const pkg = JSON.parse(readFileSync(path.join(studio, 'agent/package.json'), 'utf8'));
  const depIssues = [];
  for (const [name, want] of Object.entries(pkg.dependencies ?? {})) {
    const pj = path.join(studio, 'agent/node_modules', name, 'package.json');
    if (!existsSync(pj)) depIssues.push(`${name} 缺失`);
    else {
      const have = JSON.parse(readFileSync(pj, 'utf8')).version;
      if (have !== want) depIssues.push(`${name} ${have} ≠ 锁定 ${want}`);
    }
  }
  add('agent/node_modules 与 package.json 锁定版本一致', depIssues.length === 0, depIssues.length ? depIssues.join('；') : Object.entries(pkg.dependencies ?? {}).map(([k, v]) => `${k}@${v}`).join(', '), '在 agent/ 下 npm ci（需要 npm 缓存或网络；本入口不替你安装）');

  for (const [tool, args] of [['python3', ['--version']], ['ffmpeg', ['-version']], ['ffprobe', ['-version']]]) {
    const v = firstLine(tool, args);
    add(tool, !!v, v ?? '不在 PATH', tool === 'python3' ? '有声片（combat/sound、audio）需要 python3' : `出片编码与有声片需要 ${tool}；也可设 STUDIO_FFMPEG / STUDIO_FFPROBE`, false);
  }

  const srcMissing = SNAPSHOT_ROOTS.filter((r) => !existsSync(path.join(studio, r)));
  add('源码完整', srcMissing.length === 0, srcMissing.length ? `缺 ${srcMissing.join('、')}` : `${SNAPSHOT_ROOTS.length} 个源码根都在`, '确认 Tickstage 工作区完整');

  const failed = checks.filter((c) => !c.ok && c.required);
  return { ok: failed.length === 0, parts: [...parts], checks, failed: failed.map((c) => c.name), warnings: checks.filter((c) => !c.ok && !c.required).map((c) => c.name) };
}

// ---------------- snapshot / drift ----------------

function snapshot(studio, outDir) {
  const dest = path.join(outDir, 'src');
  if (existsSync(dest)) out({ ok: false, error: `${dest} 已存在：快照只写新目录` }, 1);
  const files = listSources(studio);
  const entries = [];
  for (const f of files) {
    const from = path.join(studio, f);
    const to = path.join(dest, f);
    mkdirSync(path.dirname(to), { recursive: true });
    cpSync(from, to, { preserveTimestamps: true, errorOnExist: true, force: false });
    const st = statSync(from);
    if (st.mode & 0o111) spawnSync('/bin/chmod', ['+x', to]);
    const h = fileSha(to);
    if (fileSha(from) !== h) out({ ok: false, error: `复制期间 ${f} 被改动，快照不一致；稍后重试` }, 1);
    entries.push([f, h]);
  }
  const source = { format: 'studio-local-source', version: 1, studio: '<studio>', roots: SNAPSHOT_ROOTS, files: entries.length, tree: treeHash(entries), createdAt: new Date().toISOString(), entries: Object.fromEntries(entries) };
  writeFileSync(path.join(outDir, 'source.json'), JSON.stringify(source, null, 2) + '\n');
  return { ok: true, files: entries.length, tree: source.tree, dir: dest };
}

function drift(outDir, studio) {
  const source = JSON.parse(readFileSync(path.join(outDir, 'source.json'), 'utf8'));
  const changed = [];
  const removed = [];
  for (const [f, h] of Object.entries(source.entries)) {
    const live = path.join(studio, f);
    if (!existsSync(live)) removed.push(f);
    else if (fileSha(live) !== h) changed.push(f);
  }
  const known = new Set(Object.keys(source.entries));
  const added = listSources(studio).filter((f) => !known.has(f));
  const n = changed.length + removed.length + added.length;
  return { ok: n === 0, snapshotTree: source.tree, snapshotAt: source.createdAt, changed: changed.length, removed: removed.length, added: added.length, sample: [...changed.map((f) => `M ${f}`), ...removed.map((f) => `D ${f}`), ...added.map((f) => `A ${f}`)].slice(0, 30), note: n ? '源码在快照之后有变化：本构建的产物对应快照时的源码，不是现在的源码；要相配请重新构建' : '源码与快照一致' };
}

// ---------------- STUDIO_ROOT 视图 ----------------

const VIEW_LINKS = ['audio', 'schemas', 'combat', 'crates', 'delivery', 'docs', 'examples', 'fixtures', 'sdk', 'web', 'Cargo.toml', 'Cargo.lock'];
const AGENT_LINKS = ['src', 'scripts', 'test', 'package.json', 'package-lock.json', 'node_modules'];

function view(studio, outDir) {
  const root = path.join(outDir, 'root');
  if (existsSync(root)) out({ ok: false, error: `${root} 已存在` }, 1);
  mkdirSync(path.join(root, 'agent'), { recursive: true });
  const linked = [];
  for (const n of VIEW_LINKS) if (existsSync(path.join(studio, n))) (symlinkSync(path.join(studio, n), path.join(root, n)), linked.push(n));
  for (const n of AGENT_LINKS) if (existsSync(path.join(studio, 'agent', n))) (symlinkSync(path.join(studio, 'agent', n), path.join(root, 'agent', n)), linked.push(`agent/${n}`));
  return { ok: true, root, linked, notLinked: ['target', 'out', 'tickstage / studio 启动脚本（会往共享 target 构建）', 'agent/.cache（视图内自有）'] };
}

// ---------------- 产物登记 ----------------

async function zipHasEntry(studio, file, entry) {
  const mod = await import(pathToFileURL(path.join(studio, 'agent/src/combat-backend.ts')).href);
  return mod.zipHasEntry(file, entry);
}

async function artifacts(outDir, partsArg, studio) {
  const parts = partsArg.split(',').filter(Boolean);
  const items = {};
  const problems = [];
  for (const p of ALL_PARTS) {
    const f = path.join(outDir, ARTIFACTS[p]);
    if (!parts.includes(p)) {
      items[p] = { built: false, path: ARTIFACTS[p], note: '本次未选这个部件；env.sh 仍指向这个不存在的位置，agent 会如实报 unavailable，不回退共享 target' };
      continue;
    }
    if (!existsSync(f)) {
      problems.push(`${p}: ${ARTIFACTS[p]} 不存在`);
      items[p] = { built: false, path: ARTIFACTS[p] };
      continue;
    }
    items[p] = { built: true, path: ARTIFACTS[p], sha256: fileSha(f), bytes: statSync(f).size };
  }
  const checks = {};
  if (items.paper?.built) {
    checks.paperHasStudioAi = await zipHasEntry(studio, path.join(outDir, ARTIFACTS.paper), STUDIO_AI_ENTRY);
    if (!checks.paperHasStudioAi) problems.push(`Paper 插件 jar 不含 ${STUDIO_AI_ENTRY}`);
    const embedded = path.join(outDir, 'src/combat/paper/target/core-embedded.jar');
    checks.paperEmbedsBuiltCore = existsSync(embedded) && items.core?.sha256 === fileSha(embedded);
    if (!checks.paperEmbedsBuiltCore) problems.push('Paper 插件内嵌的 core 与本次构建的 core jar 不是同一份');
  }
  if (items.studio?.built) {
    // Tickstage 主命令与兼容入口 bin/studio 同源同批构建
    const main = path.join(outDir, TICKSTAGE_BIN);
    checks.tickstageBin = existsSync(main) ? { path: TICKSTAGE_BIN, sha256: fileSha(main), bytes: statSync(main).size } : false;
    if (!checks.tickstageBin) problems.push(`studio: ${TICKSTAGE_BIN} 不存在`);
  }
  if (items.bridge?.built) checks.bridgeHasStudioAi = await zipHasEntry(studio, path.join(outDir, ARTIFACTS.bridge), STUDIO_AI_ENTRY);
  const source = JSON.parse(readFileSync(path.join(outDir, 'source.json'), 'utf8'));
  const toolchain = {
    node: process.versions.node,
    rustc: firstLine('rustc', ['--version']),
    cargo: firstLine('cargo', ['--version']),
    java: (() => {
      const r = run('java', ['-version']);
      return `${r.stderr}${r.stdout}`.split('\n')[0]?.trim();
    })(),
    maven: firstLine('mvn', ['-v']),
    ffmpeg: firstLine('ffmpeg', ['-version']),
    python3: firstLine('python3', ['--version']),
    platform: `${process.platform}-${process.arch}`,
  };
  const manifest = { format: 'studio-local-build', version: 1, createdAt: new Date().toISOString(), source: { tree: source.tree, files: source.files, roots: source.roots }, parts, artifacts: items, checks, toolchain, problems };
  writeFileSync(path.join(outDir, 'manifest.json'), JSON.stringify(manifest, null, 2) + '\n');
  return { ok: problems.length === 0, ...manifest };
}

/** 不写文件：产物是否仍与 manifest 登记的字节一致（被替换、被删都会报）。 */
function rehash(outDir) {
  const manifest = JSON.parse(readFileSync(path.join(outDir, 'manifest.json'), 'utf8'));
  const rows = Object.entries(manifest.artifacts).filter(([, a]) => a.built).map(([part, a]) => {
    const f = path.join(outDir, a.path);
    const now = existsSync(f) ? fileSha(f) : null;
    return { part, path: a.path, ok: now === a.sha256, sha256: a.sha256.slice(0, 16), now: now?.slice(0, 16) ?? '缺失' };
  });
  return { ok: rows.every((r) => r.ok), rows, notBuilt: Object.entries(manifest.artifacts).filter(([, a]) => !a.built).map(([p]) => p) };
}

// ---------------- 与 agent 实际使用的后端对账 ----------------

function agentEnv(outDir) {
  const r = spawnSync('/bin/bash', ['-c', 'set -a; source "$1"; env -0', '_', path.join(outDir, 'env.sh')], { encoding: 'utf8' });
  if (r.status !== 0) out({ ok: false, error: `读取 env.sh 失败：${r.stderr}` }, 1);
  return Object.fromEntries(r.stdout.split('\0').filter(Boolean).map((l) => [l.slice(0, l.indexOf('=')), l.slice(l.indexOf('=') + 1)]));
}

function agentCli(studio, env, args, cwd) {
  const r = spawnSync(process.execPath, [path.join(studio, 'agent/src/cli.ts'), ...args], { encoding: 'utf8', env, cwd, maxBuffer: 256 * 1024 * 1024 });
  let json;
  try {
    json = JSON.parse(r.stdout);
  } catch {
    json = undefined;
  }
  return { status: r.status, json, stderr: r.stderr };
}

function reconcile(outDir, studio) {
  const env = agentEnv(outDir);
  const manifest = JSON.parse(readFileSync(path.join(outDir, 'manifest.json'), 'utf8'));
  const a = manifest.artifacts;
  const rows = [];
  const row = (backend, part, reported, field) => {
    const want = a[part];
    const absWant = path.join(outDir, want.path);
    const pathOk = !!reported.path && path.resolve(reported.path) === absWant;
    const h = reported.sha256 ?? '';
    const shaOk = want.built ? !!h && want.sha256.startsWith(h) && h.length >= 16 : !reported.available;
    rows.push({ backend, part, via: field, available: !!reported.available, path: reported.path, pathInBuild: pathOk, sha256Reported: h ? h.slice(0, 16) : null, sha256Built: want.sha256?.slice(0, 16) ?? null, ok: pathOk && shaOk && (!!reported.available === !!want.built) });
  };
  const caps = agentCli(studio, env, ['capabilities'], outDir);
  const tb = caps.json?.backends ?? caps.json?.toolchain ?? {};
  const ecaps = agentCli(studio, env, ['encounter_capabilities'], outDir);
  const eb = ecaps.json?.backends ?? {};
  // 直接调 agent 自己的探测函数（与 CLI/MCP 同一进程逻辑），拿完整路径与哈希
  const probe = spawnSync(process.execPath, ['--input-type=module', '-e', `
    const be = await import(${JSON.stringify(pathToFileURL(path.join(studio, 'agent/src/backend.ts')).href)});
    const cb = await import(${JSON.stringify(pathToFileURL(path.join(studio, 'agent/src/combat-backend.ts')).href)});
    const tc = be.toolchain(); const ct = cb.combatToolchain(); const ai = cb.aiRuntime();
    process.stdout.write(JSON.stringify({ root: be.STUDIO_ROOT, studio: tc.studio, project: tc.project, compiler: tc.compiler, studioFx: tc.studioFx, ffmpeg: tc.ffmpeg, java: ct.java, core: ct.core, bridge: ct.bridge, director: ct.director, ai }));
  `], { encoding: 'utf8', env, cwd: outDir });
  let p;
  try {
    p = JSON.parse(probe.stdout);
  } catch {
    out({ ok: false, error: 'agent 探测失败', stderr: probe.stderr.slice(-2000) }, 1);
  }
  row('studio', 'studio', p.studio, 'backend.toolchain().studio');
  row('tickstage-project', 'project', p.project, 'backend.toolchain().project');
  row('tickstage-compile', 'compiler', p.compiler, 'backend.toolchain().compiler');
  row('studio-fx', 'fx', p.studioFx, 'backend.toolchain().studioFx');
  row('combat core', 'core', p.core, 'combatToolchain().core');
  row('bridge-core', 'bridge', p.bridge, 'combatToolchain().bridge');
  row('studio-director', 'director', p.director, 'combatToolchain().director');
  row('studio-ai runtime (Paper 插件 jar)', 'paper', { ...p.ai, available: p.ai.available }, 'aiRuntime()');
  const viewOk = path.resolve(p.root) === path.join(outDir, 'root');
  // CLI 输出里的短哈希与上面一致（capabilities / encounter_capabilities 只给前 16 位）
  const cliCross = [];
  const cross = (label, got, part) => {
    const want = a[part]?.sha256;
    if (!got || !want) return cliCross.push({ label, ok: !a[part]?.built, got: got ?? null, want: want?.slice(0, 16) ?? null });
    cliCross.push({ label, ok: want.startsWith(String(got).slice(0, 16)), got: String(got).slice(0, 16), want: want.slice(0, 16) });
  };
  cross('capabilities.backends.studio.sha256', tb.studio?.sha256, 'studio');
  cross('capabilities.backends.project.sha256', tb.project?.sha256, 'project');
  cross('capabilities.backends.compiler.sha256', tb.compiler?.sha256, 'compiler');
  cross('capabilities.backends.studioFx.sha256', tb.studioFx?.sha256, 'fx');
  cross('encounter_capabilities.backends.core.sha256', eb.core?.sha256, 'core');
  cross('encounter_capabilities.backends.bridge.sha256', eb.bridge?.sha256, 'bridge');
  cross('encounter_capabilities.backends.director.sha256', eb.director?.sha256, 'director');
  cross('encounter_capabilities.backends.studioAi.sha256', eb.studioAi?.sha256, 'paper');
  const ok = rows.every((r) => r.ok) && viewOk && cliCross.every((c) => c.ok) && caps.status === 0 && ecaps.status === 0;
  return {
    ok,
    studioRoot: { reported: p.root, isBuildView: viewOk },
    rows,
    cliCross,
    studioAi: { available: p.ai.available, source: p.ai.source, kind: p.ai.kind, entry: p.ai.entry, commands: p.ai.commands, reason: p.ai.reason },
    java: p.java?.version,
    ffmpeg: p.ffmpeg?.version ?? p.ffmpeg?.hint,
    exit: { capabilities: caps.status, encounter_capabilities: ecaps.status },
    stderr: [caps.stderr, ecaps.stderr].filter(Boolean).map((s) => s.slice(-800)),
  };
}

// ---------------- MCP 冒烟 ----------------

async function mcpSmoke(outDir, studio, workspace) {
  const base = path.join(studio, 'agent/node_modules/@modelcontextprotocol/sdk/dist/esm/client');
  const { Client } = await import(pathToFileURL(path.join(base, 'index.js')).href);
  const { StdioClientTransport } = await import(pathToFileURL(path.join(base, 'stdio.js')).href);
  // 走 README 给 MCP 主机的同一个入口：local/agent.sh <构建目录> mcp --root <工作区>
  const entry = path.join(studio, 'local/agent.sh');
  const transport = new StdioClientTransport({ command: entry, args: [outDir, 'mcp', '--root', workspace], env: { PATH: process.env.PATH ?? '', HOME: process.env.HOME ?? '' }, cwd: workspace, stderr: 'pipe' });
  const client = new Client({ name: 'studio-local-smoke', version: '0.0.0' });
  const t0 = Date.now();
  await client.connect(transport);
  const server = client.getServerVersion();
  const tools = (await client.listTools()).tools.map((t) => t.name);
  const caps = await client.callTool({ name: 'capabilities', arguments: {} }, undefined, { timeout: 120_000 });
  const sc = caps.structuredContent ?? JSON.parse(caps.content?.[0]?.text ?? '{}');
  await client.close();
  const manifest = JSON.parse(readFileSync(path.join(outDir, 'manifest.json'), 'utf8'));
  const studioSha = sc.backends?.studio?.sha256 ?? sc.toolchain?.studio?.sha256;
  const want = manifest.artifacts.studio?.sha256;
  const shaOk = want ? !!studioSha && want.startsWith(String(studioSha).slice(0, 16)) : true;
  return { ok: tools.length > 0 && !caps.isError && shaOk, entry: `local/agent.sh <构建目录> mcp --root <工作区>`, server, tools: tools.length, toolNames: tools, capabilitiesIsError: !!caps.isError, studioSha256: studioSha ? String(studioSha).slice(0, 16) : null, studioSha256Matches: shaOk, ms: Date.now() - t0 };
}

// ---------------- main ----------------

const [cmd, ...args] = process.argv.slice(2);
const studioFromEnv = process.env.STUDIO_LOCAL_SOURCE;
try {
  switch (cmd) {
    case 'preflight': {
      const r = preflight(args[0], args[1]);
      out(r, r.ok ? 0 : 1);
      break;
    }
    case 'snapshot':
      out(snapshot(args[0], args[1]));
      break;
    case 'drift': {
      const r = drift(args[0], args[1] ?? studioFromEnv);
      out(r, r.ok ? 0 : 1);
      break;
    }
    case 'view':
      out(view(args[0], args[1]));
      break;
    case 'artifacts': {
      const r = await artifacts(args[0], args[1], args[2] ?? studioFromEnv);
      out(r, r.ok ? 0 : 1);
      break;
    }
    case 'rehash': {
      const r = rehash(args[0]);
      out(r, r.ok ? 0 : 1);
      break;
    }
    case 'reconcile': {
      const r = reconcile(args[0], args[1] ?? studioFromEnv);
      out(r, r.ok ? 0 : 1);
      break;
    }
    case 'mcp-smoke': {
      const r = await mcpSmoke(args[0], args[2] ?? studioFromEnv, args[1]);
      out(r, r.ok ? 0 : 1);
      break;
    }
    default:
      out({ ok: false, error: `未知子命令 ${cmd ?? ''}` }, 2);
  }
} catch (e) {
  out({ ok: false, error: e?.stack ?? String(e) }, 1);
}
