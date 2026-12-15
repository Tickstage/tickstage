// 有声作品的真实交接实测：只读扫描 calibration-02 的原创与本机原版样例 → 经 HTTP 下载作品 ZIP 与便携包 ZIP
// → 解压到 web/ 下点前缀的新目录（移位）→ 用现有 target/release/studio 校验（validate --strict）并按清单重渲
// → 对照 WAV 与原作品 report.audio 记录 → 回扫重渲产物。本机原版样例只下载、核对 ZIP 里没有原版声音，不重渲、不复制。
// 用法（在任意目录）：node studio/web/test/audio-qa.mjs [--keep] [--no-render]
// 证据：web/test/evidence/audio-portable/summary.json（另存 HTTP 头、ZIP 清单、CLI 输出）。
import { execFileSync, spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import fs from 'node:fs';
import http from 'node:http';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { verifyPackage } from '../lib/portable.mjs';
import { publicEntry, scanLibrary } from '../lib/scan.mjs';
import { createGalleryServer } from '../lib/server.mjs';

const WEB = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const ROOT = path.resolve(WEB, '..');
const CAL = path.join(ROOT, 'out/acceptance/calibration-02.YXB4s4');
const ORIGINAL_ROOT = path.join(CAL, 'original');
const VANILLA_ROOT = path.join(CAL, '.qa/vanilla');
const BIN = path.join(ROOT, 'target/release/studio');
const EVIDENCE = path.join(WEB, 'test/evidence/audio-portable');
const keep = process.argv.includes('--keep');
const render = !process.argv.includes('--no-render');

const sha = (b) => createHash('sha256').update(b).digest('hex');
const shaFile = (f) => sha(fs.readFileSync(f));
const work = fs.mkdtempSync(path.join(WEB, '.audio-qa-'));
fs.mkdirSync(EVIDENCE, { recursive: true });
const summary = { startedAt: new Date().toISOString(), binary: { path: 'target/release/studio', sha256: shaFile(BIN) }, env: { STUDIO_ROOT: 'QA 临时目录（移位后的新位置）', STUDIO_AUDIO: 'audio/bin/studio-audio', vanillaEnv: ['STUDIO_AUDIO_ASSETS_ROOT', 'STUDIO_AUDIO_ASSET_INDEX'].filter((k) => process.env[k]).length ? '已设置（CLI 不加 --audio-vanilla 时会移除）' : '未设置' }, works: {}, vanilla: null, checks: [], warnings: [] };
const check = (name, ok, detail) => {
  summary.checks.push({ name, ok: !!ok, detail: detail ?? null });
  console.log(`${ok ? 'PASS' : 'FAIL'} ${name}${detail ? ` — ${typeof detail === 'string' ? detail : JSON.stringify(detail)}` : ''}`);
};
const rel = (p) => path.relative(ROOT, p).split(path.sep).join('/');
// 证据里不留本机绝对路径：QA 临时目录写成 <qa>，仓库根写成 <repo>。
const scrub = (text) => text.split(work).join('<qa>').split(ROOT).join('<repo>');

// 移位：STUDIO_ROOT 指向 QA 临时目录（不是仓库），CLI 的受控根就是接手方的新位置；studio-audio 仍用仓库里的同一份工具。
// 若 STUDIO_ROOT 留在仓库根，解压目录位于仓库内的点前缀目录，重渲后自动打包会按 portable_hidden_path 拒绝（见 notes）。
function studio(args, cwd, label, { root = work } = {}) {
  const env = { ...process.env, STUDIO_ROOT: root, STUDIO_AUDIO: path.join(ROOT, 'audio/bin/studio-audio') };
  const r = spawnSync(BIN, args, { cwd, env, encoding: 'utf8', maxBuffer: 64 << 20 });
  let json = null;
  try { json = JSON.parse(r.stdout); } catch { /* 下面记录原文 */ }
  fs.writeFileSync(path.join(EVIDENCE, `${label}.json`), `${scrub(JSON.stringify({ args, cwd: rel(cwd), status: r.status, stdout: json ?? r.stdout.slice(0, 20000), stderr: r.stderr.slice(-4000) }, null, 2))}\n`);
  return { status: r.status, json: json && JSON.parse(scrub(JSON.stringify(json))) };
}

function get(port, p) {
  return new Promise((resolve) => {
    const fail = (err) => resolve({ status: `error:${err.code ?? err.message}`, headers: {}, body: Buffer.alloc(0) });
    http.get({ host: '127.0.0.1', port, path: p, headers: { host: `127.0.0.1:${port}` } }, (res) => {
      const chunks = [];
      res.on('data', (c) => chunks.push(c));
      res.on('end', () => resolve({ status: res.statusCode, headers: res.headers, body: Buffer.concat(chunks) }));
      res.on('error', fail);
    }).on('error', fail);
  });
}
const pick = (h) => Object.fromEntries(Object.entries(h).filter(([k]) => k.startsWith('x-studio') || k === 'content-type' || k === 'content-disposition'));

function unzip(body, name, { save = false } = {}) {
  const dir = path.join(work, name);
  fs.mkdirSync(dir, { recursive: true });
  const f = path.join(dir, `${name}.zip`);
  fs.writeFileSync(f, body);
  execFileSync('unzip', ['-tq', f]);
  const names = execFileSync('unzip', ['-Z1', f], { encoding: 'utf8' }).trim().split('\n').sort();
  execFileSync('unzip', ['-q', f, '-d', path.join(dir, 'x')]);
  fs.writeFileSync(path.join(EVIDENCE, `${name}.zip.list.txt`), `${names.join('\n')}\n`);
  if (save) fs.copyFileSync(f, path.join(EVIDENCE, `${name}.zip`));
  return { dir: path.join(dir, 'x'), names, sha256: sha(body), bytes: body.length };
}

async function serve(root) {
  const { server } = createGalleryServer({ roots: [root] });
  await new Promise((r) => server.listen(0, '127.0.0.1', r));
  const lib = JSON.parse((await get(server.address().port, '/api/library')).body.toString());
  return { server, port: server.address().port, lib };
}

// 渲染参数取自清单 replay.render，去掉输入与 --audio（作品目录 / 包会自动使用包内音效配置）。
function renderOpts(manifest) {
  const a = manifest.replay.render.slice(2);
  const out = [];
  for (let i = 0; i < a.length; i++) {
    if (a[i] === '--audio') { i++; continue; }
    out.push(a[i]);
  }
  return out;
}

try {
  // ---------------- 原创有声作品 ----------------
  const { server, port, lib } = await serve(ORIGINAL_ROOT);
  for (const e of lib.entries) {
    const w = { key: e.key, replay: e.replay.state, audio: e.audio.state, markers: e.audio.markers, downloads: {} };
    summary.works[e.id] = w;
    check(`${e.id}: 作品库判为可独立重放、原创声音`, e.replay.state === 'ok' && e.audio.state === 'original', { replay: e.replay.state, problems: e.replay.problems, audio: e.audio.state });
    const original = JSON.parse(fs.readFileSync(path.join(ORIGINAL_ROOT, e.rel, 'report.json'), 'utf8'));
    const want = { wav: original.audio.outputs.wav.sha256, preview: original.audio.outputs.preview.sha256, frameDigest: original.stats?.frameDigest ?? null };
    w.original = want;

    const b = await get(port, `/bundle/${encodeURIComponent(e.key)}.zip`);
    const p = await get(port, `/portable/${encodeURIComponent(e.key)}.zip`);
    w.downloads.bundle = { status: b.status, headers: pick(b.headers) };
    w.downloads.portable = { status: p.status, headers: pick(p.headers) };
    check(`${e.id}: /bundle 200 且带便携包、带已核对的声音`, b.status === 200 && b.headers['x-studio-portable'] === 'included' && b.headers['x-studio-audio'] === 'included-verified', w.downloads.bundle);
    check(`${e.id}: /portable 200 verified`, p.status === 200 && p.headers['x-studio-portable'] === 'verified', w.downloads.portable);
    if (typeof b.status !== 'number' || typeof p.status !== 'number') continue;
    const bz = unzip(b.body, `${e.id}-bundle`, { save: true });
    const pz = unzip(p.body, `${e.id}-portable`, { save: true });
    Object.assign(w.downloads.bundle, { sha256: bz.sha256, bytes: bz.bytes, entries: bz.names.length });
    Object.assign(w.downloads.portable, { sha256: pz.sha256, bytes: pz.bytes, entries: pz.names.length });
    const workDir = path.join(bz.dir, e.id);
    const pkgDir = path.join(pz.dir, `${e.id}-portable`);
    for (const n of ['preview.mp4', 'preview.wav', 'portable/audio.json', 'portable/origin.audio.json', 'portable/portable.json']) {
      check(`${e.id}: 作品 ZIP 含 ${n}`, bz.names.includes(`${e.id}/${n}`));
    }
    check(`${e.id}: 作品 ZIP 里的 WAV 与记录一致`, shaFile(path.join(workDir, 'preview.wav')) === want.wav);
    const manifest = JSON.parse(fs.readFileSync(path.join(pkgDir, 'portable.json'), 'utf8'));
    check(`${e.id}: 便携包 ZIP 只含清单登记的文件`, pz.names.filter((n) => !n.endsWith('/')).length === (await verifyPackage(pkgDir)).order.length);

    // 移位后用现有 studio 校验
    for (const [label, cwd, input] of [['bundle', path.dirname(workDir), `./${e.id}`], ['portable', path.dirname(pkgDir), `./${e.id}-portable`]]) {
      const v = studio(['validate', input, '--strict'], cwd, `${e.id}-validate-${label}`);
      w[`validate_${label}`] = { status: v.status, ok: v.json?.ok ?? null, input: v.json?.input ?? null, audio: v.json?.audio ? { distribution: v.json.audio.distribution, summary: v.json.audio.summary, check: v.json.audio.check?.ok ?? null } : null };
      check(`${e.id}: 移位后 studio validate --strict（${label === 'bundle' ? '作品 ZIP' : '便携包 ZIP'}）`, v.status === 0 && v.json?.ok === true, w[`validate_${label}`]);
    }

    if (render) {
      const opts = renderOpts(manifest);
      for (const [label, cwd, input] of [['bundle', path.dirname(workDir), `./${e.id}`], ['portable', path.dirname(pkgDir), `./${e.id}-portable`]]) {
        const out = path.join(work, 'rerender', `${e.id}-${label}`);
        const r = studio(['render', input, ...opts, '--out', out], cwd, `${e.id}-render-${label}`);
        const dir = path.join(out, e.id);
        const got = fs.existsSync(path.join(dir, 'preview.wav')) ? shaFile(path.join(dir, 'preview.wav')) : null;
        const rep = fs.existsSync(path.join(dir, 'report.json')) ? JSON.parse(fs.readFileSync(path.join(dir, 'report.json'), 'utf8')) : null;
        w[`rerender_${label}`] = { status: r.status, wav: got, wavRecorded: rep?.audio?.outputs?.wav?.sha256 ?? null, frameDigest: rep?.stats?.frameDigest ?? null, distribution: rep?.audio?.distribution ?? null };
        check(`${e.id}: 从${label === 'bundle' ? '作品 ZIP' : '便携包 ZIP'}移位重渲，WAV 与原作品逐字节一致`, r.status === 0 && got === want.wav, w[`rerender_${label}`]);
        if (want.frameDigest && rep?.stats?.frameDigest !== want.frameDigest) summary.warnings.push(`${e.id}/${label}: 重渲帧摘要与原作品不同（${rep?.stats?.frameDigest} vs ${want.frameDigest}），画面差异来自渲染器版本，不影响声音结论`);
        if (r.status === 0) {
          const re = publicEntry((await scanLibrary([dir])).entries[0]);
          w[`rescan_${label}`] = { replay: re.replay.state, bindsTo: re.replay.bindsTo ?? null, audioBindsTo: re.replay.audioBindsTo ?? null, audio: re.audio.state };
          check(`${e.id}: 重渲产物回扫仍为可独立重放 + 原创声音`, re.replay.state === 'ok' && re.audio.state === 'original', w[`rescan_${label}`]);
        }
      }
      // 对照：STUDIO_ROOT 仍是仓库根时，位于仓库内点前缀目录的包重渲后自动打包会被拒绝（画面与声音照常产出）。
      const out = path.join(work, 'rerender', `${e.id}-repo-root`);
      const r = studio(['render', `./${e.id}-portable`, ...opts, '--out', out], path.dirname(pkgDir), `${e.id}-render-repo-root`, { root: ROOT });
      const wav = path.join(out, e.id, 'preview.wav');
      w.rerender_repo_root = { status: r.status, portableErrors: r.json?.portable?.errors?.map((x) => x.code) ?? null, wavMatches: fs.existsSync(wav) ? shaFile(wav) === want.wav : null };
      summary.warnings.push(`${e.id}: STUDIO_ROOT=仓库根时，从仓库内点前缀目录重渲：退出码 ${r.status}，自动打包错误 ${JSON.stringify(w.rerender_repo_root.portableErrors)}，WAV 一致=${w.rerender_repo_root.wavMatches}（CLI 的受控根规则，不是便携包内容问题）`);
    }
  }
  server.close();

  // ---------------- 本机原版（只读、只下载、不重渲） ----------------
  const v = await serve(VANILLA_ROOT);
  const e = v.lib.entries[0];
  const ringDir = path.join(VANILLA_ROOT, e.rel);
  const vanillaHashes = new Set(['preview.mp4', 'preview.wav'].map((f) => shaFile(path.join(ringDir, f))));
  const vs = { key: e.key, replay: e.replay.state, replayLabel: e.replay.label, audio: e.audio.state, label: e.audio.label, notice: e.audio.notice, blocked: e.audio.blocked, markers: e.audio.markers };
  summary.vanilla = vs;
  check('minimal-ring: 本机原版、便携包降为需本机资源', e.audio.distribution === 'local-only' && e.replay.state === 'needs-local', { audio: e.audio.state, replay: e.replay.state });
  const b = await get(v.port, `/bundle/${encodeURIComponent(e.key)}.zip`);
  vs.bundle = { status: b.status, headers: pick(b.headers) };
  check('minimal-ring: /bundle 不带成品视频与 WAV', b.status === 200 && b.headers['x-studio-audio'] === 'excluded-local-only', vs.bundle);
  const bz = unzip(b.body, 'minimal-ring-bundle');
  const leaked = [];
  for (const n of bz.names.filter((x) => !x.endsWith('/'))) {
    if (/\.(mp4|wav|ogg|m4a|mp3)$/i.test(n) || vanillaHashes.has(shaFile(path.join(bz.dir, n)))) leaked.push(n);
  }
  vs.bundle.entries = bz.names;
  check('minimal-ring: ZIP 里没有任何音视频条目，也没有与原版成品同哈希的条目', leaked.length === 0, leaked);
  check('minimal-ring: ZIP 附说明 AUDIO-NOT-INCLUDED.txt', bz.names.includes('minimal-ring/AUDIO-NOT-INCLUDED.txt'));
  const p409 = await get(v.port, `/portable/${encodeURIComponent(e.key)}.zip`);
  vs.portableDefault = { status: p409.status, body: p409.body.toString().slice(0, 600) };
  check('minimal-ring: /portable 默认 409（不能完整重放）', p409.status === 409, vs.portableDefault.status);
  const pOk = await get(v.port, `/portable/${encodeURIComponent(e.key)}.zip?audio-needs-local=1`);
  vs.portableAccepted = { status: pOk.status, headers: pick(pOk.headers) };
  check('minimal-ring: 确认后 /portable 200 且标 needs-local', pOk.status === 200 && pOk.headers['x-studio-portable'] === 'verified-needs-local-audio', vs.portableAccepted);
  for (const [name, q] of [['preview', 'download=1'], ['audio', 'download=1'], ['audio', 'download=1&include-local-paths=1&audio-needs-local=1']]) {
    const r = await get(v.port, `/media/${encodeURIComponent(e.key)}/${name}?${q}`);
    check(`minimal-ring: /media/${name}?${q} 拒绝下载`, r.status === 403, r.status);
  }
  const inline = await get(v.port, `/media/${encodeURIComponent(e.key)}/preview`);
  check('minimal-ring: 本机内联播放照常', inline.status === 200 && inline.headers['x-studio-audio'] === 'local-playback-local-only', pick(inline.headers));
  // 降级的便携包：画面可校验；声音需本机原版资源（本机未设置原版环境变量，也不加 --audio-vanilla）。
  const pz = unzip(pOk.body, 'minimal-ring-portable');
  const pkg = path.join(pz.dir, 'minimal-ring-portable');
  const withAudio = studio(['validate', './minimal-ring-portable', '--strict'], path.dirname(pkg), 'minimal-ring-validate-portable');
  const noAudio = studio(['validate', './minimal-ring-portable', '--strict', '--no-audio'], path.dirname(pkg), 'minimal-ring-validate-portable-no-audio');
  vs.validate = { withAudio: { status: withAudio.status, ok: withAudio.json?.ok ?? null, errors: withAudio.json?.errors?.map((x) => x.code) ?? null }, noAudio: { status: noAudio.status, ok: noAudio.json?.ok ?? null } };
  check('minimal-ring: 便携包 --no-audio 校验通过（画面可重放）', noAudio.status === 0 && noAudio.json?.ok === true, vs.validate.noAudio);
  summary.warnings.push(`minimal-ring 便携包不加 --no-audio 的 validate：退出码 ${withAudio.status}，ok=${withAudio.json?.ok}（声音依赖本机原版资源，结果视本机环境而定，见 minimal-ring-validate-portable.json）`);
  v.server.close();
} finally {
  summary.finishedAt = new Date().toISOString();
  summary.ok = summary.checks.every((c) => c.ok);
  fs.writeFileSync(path.join(EVIDENCE, 'summary.json'), `${scrub(JSON.stringify(summary, null, 2))}\n`);
  if (!keep && path.dirname(work) === WEB && path.basename(work).startsWith('.audio-qa-')) fs.rmSync(work, { recursive: true, force: true });
  console.log(`\n${summary.checks.filter((c) => c.ok).length}/${summary.checks.length} 通过；证据 ${rel(EVIDENCE)}/summary.json${keep ? `；工作目录 ${rel(work)}` : ''}`);
  process.exitCode = summary.ok ? 0 : 1;
}
