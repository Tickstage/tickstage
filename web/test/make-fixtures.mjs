#!/usr/bin/env node
// 测试夹具：用 studio/out/acceptance/native-01/demo.mp4 在临时目录里生成一组符合 report.json 规范的作品版本。
// 仅用于测试和截图，不是内置作品。用法：node studio/web/test/make-fixtures.mjs <输出目录> [源视频]
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const out = process.argv[2];
if (!out) {
  process.stderr.write('用法：node make-fixtures.mjs <输出目录> [源视频]\n');
  process.exit(2);
}
const source = process.argv[3] ?? fileURLToPath(new URL('../../out/acceptance/native-01/demo.mp4', import.meta.url));
if (!fs.existsSync(source)) {
  process.stderr.write(`找不到源视频 ${source}\n`);
  process.exit(1);
}
const ff = (args) => execFileSync('ffmpeg', ['-v', 'error', '-y', ...args]);
const sha = (buf) => createHash('sha256').update(buf).digest('hex');

function makeVersion(rel, { title, work, seed = 7, filter, trim, status = 'preview', warnings = [], verify, pkg, extra = {}, artifacts, stats, sceneTweak = '', variant = 'default', params = {} }) {
  const dir = path.join(out, rel);
  fs.mkdirSync(dir, { recursive: true });
  const id = path.basename(rel);
  const scene = Buffer.from(JSON.stringify({ version: 1, id, seed, durationTicks: trim ? trim * 20 : 100, note: sceneTweak }, null, 2));
  fs.writeFileSync(path.join(dir, 'scene.json'), scene);
  const sceneSha = sha(scene);
  let duration = 5;
  if (status !== 'failed') {
    const vf = [filter].filter(Boolean).join(',');
    const args = ['-i', source];
    if (trim) args.push('-t', String(trim));
    if (vf) args.push('-vf', vf, '-c:v', 'libx264', '-pix_fmt', 'yuv420p', '-crf', '20', '-movflags', '+faststart');
    else args.push('-c', 'copy', '-movflags', '+faststart');
    ff([...args, '-an', path.join(dir, 'preview.mp4')]);
    duration = trim ?? 5;
    const pv = path.join(dir, 'preview.mp4');
    ff(['-ss', String(duration / 2), '-i', pv, '-frames:v', '1', '-vf', 'scale=640:-2', path.join(dir, 'cover.png')]);
    ff(['-i', pv, '-vf', `fps=8/${duration},scale=240:-2,tile=8x1`, '-frames:v', '1', path.join(dir, 'filmstrip.png')]);
  }
  const arts = artifacts ?? (status === 'failed'
    ? { scene: 'scene.json' }
    : { preview: 'preview.mp4', cover: 'cover.png', filmstrip: 'filmstrip.png', scene: 'scene.json' });
  let pkgInfo = null;
  if (pkg) {
    const dist = path.join(dir, 'dist');
    fs.mkdirSync(dist, { recursive: true });
    ff(['-f', 'lavfi', '-i', 'color=c=black:s=16x16', '-frames:v', '1', path.join(dist, 'pack.png')]);
    const mkPack = (version) => {
      fs.writeFileSync(path.join(dist, 'pack.mcmeta'), JSON.stringify({ pack: { pack_format: 46, description: `${title} ${version}` } }));
      const zipPath = path.join(dist, `${id}-pack.zip`);
      fs.rmSync(zipPath, { force: true });
      execFileSync('zip', ['-q', '-j', zipPath, path.join(dist, 'pack.mcmeta'), path.join(dist, 'pack.png'), path.join(dir, 'scene.json')]);
      fs.rmSync(path.join(dist, 'pack.mcmeta'));
      const manifest = Buffer.from(JSON.stringify({ name: id, version, sha256: sha(fs.readFileSync(zipPath)), dependencies: [{ name: 'minecraft', version: '1.21.4' }] }, null, 2));
      fs.writeFileSync(`${zipPath}.manifest.json`, manifest);
      return { artifact: 'package', file: `dist/${id}-pack.zip`, sha256: sha(fs.readFileSync(zipPath)), version, manifestSha256: sha(manifest), dependencies: ['minecraft@1.21.4'] };
    };
    pkgInfo = mkPack('1.0.0');
    // 同名换版本：证据记的是 1.0.0，随后同一路径被 1.1.0 覆盖。
    if (verify === 'swapped') mkPack('1.1.0');
    fs.rmSync(path.join(dist, 'pack.png'));
    arts.package = `dist/${id}-pack.zip`;
  }
  if (verify) writeEvidence(dir, verify, sceneSha, pkgInfo);
  const report = {
    version: 1, id, title, ...(work ? { work } : {}), seed, fps: 30, width: 1280, height: 720,
    durationTicks: Math.round(duration * 20), sceneSha256: sceneSha, artifacts: arts, warnings, status,
    source: { effect: id.split('-s')[0], variant, params },
    render: { engine: 'studio-render', note: '离线 GPU 预览（测试夹具）', verified: false },
    stats: stats ?? {
      frames: Math.round(duration * 30), peakParticles: 1840 + seed * 3, emitters: 6,
      video: { codec: 'h264', fps: 30 },
      filmstrip: status === 'failed' ? undefined : { ticks: Array.from({ length: 8 }, (_, i) => Math.round(((i + 0.5) * duration * 20) / 8)) },
    },
    ...extra,
  };
  fs.writeFileSync(path.join(dir, 'report.json'), JSON.stringify(report, null, 2));
}

// 实机验证证据（测试夹具，非真实验证）：ok 为完整正例；stale 对应旧场景；swapped 的包被同名换版本，且只附了视频、没有 passed。
function writeEvidence(dir, mode, sceneSha, pkgInfo) {
  fs.mkdirSync(path.join(dir, 'evidence'), { recursive: true });
  const log = Buffer.from('[fixture] 进入测试世界，触发效果 3 次，未见报错。\n');
  fs.writeFileSync(path.join(dir, 'evidence', 'run.log'), log);
  const records = mode === 'swapped'
    ? [{ kind: 'video', file: 'preview.mp4' }, { kind: 'video', file: 'evidence/capture.mp4' }]
    : [{ kind: 'log', file: 'evidence/run.log', sha256: sha(log) }];
  if (mode === 'swapped') fs.copyFileSync(path.join(dir, 'preview.mp4'), path.join(dir, 'evidence', 'capture.mp4'));
  fs.writeFileSync(path.join(dir, 'verification.json'), JSON.stringify({
    schema: 'mcmodels.verification/1',
    ...(mode === 'swapped' ? {} : { passed: true }),
    method: '测试客户端实机回放并人工目视确认',
    verifiedAt: '2026-12-14T10:20:00Z',
    executor: 'fixture',
    client: 'Minecraft Java 1.21.4 测试客户端',
    target: { environment: 'Minecraft Java 版 · 原版服务器', version: '1.21.4' },
    scope: ['效果能在游戏中正常播放', '无报错'],
    scene: { sha256: mode === 'stale' ? sha(Buffer.from('older scene')) : sceneSha },
    ...(pkgInfo ? { packages: [pkgInfo] } : {}),
    records,
    note: '测试夹具生成，非真实验证',
  }, null, 2));
}

fs.mkdirSync(out, { recursive: true });
makeVersion('frost-bloom/frost-bloom-s7', { title: '霜花绽放', work: '霜花绽放', params: { petals: 12, chill: 0.4 }, warnings: ['粒子峰值 1861，接近 2000 预算'] });
makeVersion('frost-bloom/frost-bloom-s7-cold', {
  title: '霜花绽放', work: '霜花绽放', filter: 'hue=h=150:s=1.15', verify: 'ok', pkg: true, sceneTweak: 'cold palette', variant: 'cold', params: { petals: 12, chill: 0.9 },
});
makeVersion('copper-bell/storm/copper-bell-storm-s3', {
  title: '铜钟风暴', seed: 3, variant: 'storm', params: { bpm: 120, embers: 20 }, filter: 'eq=contrast=1.15:saturation=1.3,hue=h=-25', trim: 3, verify: 'stale',
  warnings: [{ code: 'fog_clipped', message: '远景雾在第 40 tick 截断' }, '相机关键帧 2 与 3 间隔过短'],
});
makeVersion('ember-gate-s5', { title: '余烬之门', seed: 5, filter: 'hue=h=-60', trim: 2, pkg: true, verify: 'swapped', params: { flames: 8 } });
makeVersion('nebula-rite-s9', {
  title: '星云仪式', seed: 9, status: 'failed', warnings: ['渲染器回退到 mpeg4 编码'],
  extra: { error: { stage: 'render', exitCode: 1, errors: [{ code: 'gpu_lost', message: 'GPU 设备丢失：Metal 命令缓冲区超时（第 88 帧）', path: 'frames[88]' }] } },
});
makeVersion('lantern-drift-s2', {
  title: '灯笼漂流', seed: 2, filter: 'hue=h=40,eq=brightness=0.04',
  artifacts: { preview: 'preview.mp4', cover: 'cover.png', filmstrip: 'missing-strip.png', scene: 'scene.json', leak: '../../../etc/hosts' },
});
fs.mkdirSync(path.join(out, 'archive'), { recursive: true });
fs.cpSync(path.join(out, 'frost-bloom', 'frost-bloom-s7'), path.join(out, 'archive', 'frost-bloom-s7'), { recursive: true });
fs.rmSync(path.join(out, 'lantern-drift-s2', 'filmstrip.png'));
fs.writeFileSync(path.join(out, 'lantern-drift-s2', 'private-notes.txt'), '不应被查看器提供的无关文件');
fs.mkdirSync(path.join(out, 'broken-report'), { recursive: true });
fs.writeFileSync(path.join(out, 'broken-report', 'report.json'), '{ "version": 1, "id": "broken", ');
process.stdout.write(`夹具已生成：${path.resolve(out)}\n`);
