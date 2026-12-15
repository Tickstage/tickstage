// 测试用的 studio-fx-preview 替身：按真实工具的输出约定写 report.json / layers.json / frames / preview.mp4。
// STUB_MODE 控制异常：wrong_playback、wrong_effect、unfaithful、mutate_snapshot、leak、random_video。
// 通过 makeStubTool() 生成带 shebang 的可执行入口（合成交付包过不了真实工具的 bundle::verify）。
import { createHash, randomBytes } from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import { encodePngRgb } from '../lib/png.mjs';

const sha256 = (b) => createHash('sha256').update(b).digest('hex');
const mode = process.env.STUB_MODE ?? 'ok';
const args = process.argv.slice(2);
const opt = (k, d) => { const i = args.indexOf(k); return i >= 0 ? args[i + 1] : d; };
const bundle = args[0];
const out = opt('--out');
const effectId = opt('--effect');
const [W, H] = opt('--size', '128x72').split('x').map(Number);
const fps = Number(opt('--fps', '30'));

const manifest = JSON.parse(fs.readFileSync(path.join(bundle, 'manifest.json'), 'utf8'));
const eff = manifest.effects.find((e) => e.id === effectId);
if (!eff) { process.stderr.write('no effect\n'); process.exit(2); }
const playbackBuf = fs.readFileSync(path.join(bundle, eff.playback.path));
const dur = eff.durationTicks;
const ticks = opt('--ticks') ? opt('--ticks').split(',').map(Number) : [0.06, 0.3, 0.45, 0.62, 0.8, 0.94].map((f) => Math.round(dur * f));
const edir = path.join(out, effectId);
fs.mkdirSync(path.join(edir, 'frames'), { recursive: true });
fs.writeFileSync(path.join(out, '.studio-fx-preview'), 'studio-fx-preview output\n');
if (mode === 'mutate_snapshot') fs.appendFileSync(path.join(bundle, eff.playback.path), ' ');
if (mode === 'mutate_tool') fs.appendFileSync(process.env.STUB_TOOL_PATH, '# rebuilt\n');

const frames = ticks.map((t, i) => {
  const data = Buffer.alloc(W * H * 4);
  for (let p = 0; p < W * H; p++) data.set([(t * 3) & 255, (p * 7) & 255, (i * 40) & 255, 255], p * 4);
  const file = `frames/tick_${t}.png`;
  fs.writeFileSync(path.join(edir, file), encodePngRgb({ width: W, height: H, data }));
  return { tick: t, file, entities: 1, triangles: 12 * (i === 2 ? 3 : 1), particles: i };
});
const mp4 = Buffer.concat([Buffer.from([0, 0, 0, 24]), Buffer.from('ftypisom'), mode === 'random_video' ? randomBytes(64) : Buffer.from(`stub-video-${sha256(playbackBuf)}-${fps}-${W}x${H}`)]);
fs.writeFileSync(path.join(edir, 'preview.mp4'), mp4);
const layers = {
  format: 'studio-fx-preview-layers', formatVersion: 1,
  effect: { namespace: eff.namespace, id: effectId, version: eff.version, playback: eff.playback.path, playbackSha256: mode === 'wrong_playback' ? sha256(Buffer.from('other')) : sha256(playbackBuf) },
  resourcePack: { dir: '../pack', sha256: manifest.resourcePack.sha256, sha1: manifest.resourcePack.sha1 },
  anchor: { position: [0, 0, 0], yaw: 0 },
  sounds: (eff.sounds ?? []).map((s) => ({ sound: s, tick: 0 })),
};
fs.writeFileSync(path.join(edir, 'layers.json'), JSON.stringify(layers));
fs.writeFileSync(path.join(edir, 'itemfx.timeline.json'), JSON.stringify({ effect: effectId }));
fs.writeFileSync(path.join(edir, 'particles.json'), JSON.stringify({ events: [] }));
const report = {
  format: 'studio-fx-target-preview-report', formatVersion: 1, bundle,
  effect: mode === 'wrong_effect' ? `${eff.namespace}:other@${eff.version}` : `${eff.namespace}:${effectId}@${eff.version}`,
  faithfulModels: mode !== 'unfaithful',
  verify: { ok: true, summary: { vanillaCheck: { clientJar: 'not_provided', unverified: [] } } },
  resourcePack: { extractedTo: 'pack', files: 3, sha256: manifest.resourcePack.sha256, vanillaOverlay: [] },
  models: Object.fromEntries((eff.itemModels ?? []).map((m) => [m, { missing: false, layers: [{ model: m, triangles: 12 }] }])),
  diagnostics: { assets: mode === 'unfaithful' ? [{ severity: 'error', message: '模型缺失' }] : [], timeline: [] },
  particles: { events: 3, instances: 3, kinds: ['dust'], sprites: 'none（纯色）' },
  sounds: layers.sounds.length,
  notes: [{ kind: 'approximated', code: 'camera', message: mode === 'leak' ? '相机估计，见 /Users/someone/private/cam.json' : '相机为估计值' }],
  render: { size: [W, H], camera: { eye: [0, 2, 5], target: [0, 1, 0], fovY: 70, auto: true }, time: opt('--time', 'night'), frames, sheet: 'sheet.png', video: { file: 'preview.mp4', frames: 10, fps, seconds: 0.3, codec: 'stub', coversTicks: [0, dur + 5] } },
};
fs.writeFileSync(path.join(edir, 'report.json'), JSON.stringify(report, null, 2));
process.stdout.write(`${JSON.stringify({ ok: mode !== 'unfaithful', bundle, renderer: 'stub-renderer' })}\n`);
process.exit(mode === 'unfaithful' ? 1 : 0);
