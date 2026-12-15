// 测试夹具：在独立临时根里生成合成的作品目录、studio-fx 交付包和插件 JAR（不触碰仓库里的任何文件）。
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { writeZip } from '../lib/zip.mjs';
import { sha1, sha256 } from '../lib/util.mjs';

// 夹具会合成“整体通过”的版本目录。作品库默认扫描 studio/out，并跳过点目录，所以测试根绝不能落在 studio/out 下的可见位置。
// STUDIO_RELEASE_TEST_ROOT：已存在目录的绝对路径，目录名以 . 开头；临时根建在它下面且测试后保留，供人工核验。
// 未设置时用系统临时目录并在测试后删除。两种情况都先过 resolveTestBase 的守卫。
const STUDIO_OUT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../../../out');
const KEEP_ROOT = process.env.STUDIO_RELEASE_TEST_ROOT;
const roots = [];

const visibleUnder = (base, p) => {
  const rel = path.relative(base, p);
  if (rel === '..' || rel.startsWith(`..${path.sep}`) || path.isAbsolute(rel)) return false;
  return !rel.split(path.sep).some((seg) => seg.startsWith('.'));
};
async function assertNotVisibleInGallery(p, label) {
  const outs = [STUDIO_OUT, await fs.realpath(STUDIO_OUT).catch(() => null)].filter(Boolean);
  const real = await fs.realpath(p).catch(() => null);
  for (const o of outs) for (const q of [p, real].filter(Boolean)) {
    if (visibleUnder(o, q)) throw new Error(`${label} ${p} 位于默认作品库根 ${STUDIO_OUT} 的可见位置；拒绝在这里留存带合成绿标的测试目录。`);
  }
}

// 返回实际使用的基目录（realpath）。keep=true 时要求点前缀目录名，保证保留下来的夹具不会被任何作品库扫描当成作品。
export async function resolveTestBase(value, { keep = true } = {}) {
  if (typeof value !== 'string' || !path.isAbsolute(value)) throw new Error('STUDIO_RELEASE_TEST_ROOT 必须是绝对路径');
  await assertNotVisibleInGallery(path.resolve(value), 'STUDIO_RELEASE_TEST_ROOT');
  const st = await fs.stat(value).catch(() => null);
  if (!st?.isDirectory()) throw new Error('STUDIO_RELEASE_TEST_ROOT 必须是已存在的目录');
  const real = await fs.realpath(value);
  if (keep && !path.basename(real).startsWith('.')) throw new Error(`STUDIO_RELEASE_TEST_ROOT 的目录名必须以 . 开头（实际 ${path.basename(real)}），否则保留的合成样例会被作品库扫描到`);
  return real;
}

export async function tempRoot(tag = 'release') {
  const base = KEEP_ROOT ? await resolveTestBase(KEEP_ROOT) : await resolveTestBase(await fs.realpath(os.tmpdir()), { keep: false });
  const d = await fs.mkdtemp(path.join(base, `studio-${tag}-`));
  await assertNotVisibleInGallery(d, '测试临时根');
  roots.push(d);
  return d;
}
export async function cleanupRoots() {
  if (KEEP_ROOT) { roots.length = 0; return; }
  await Promise.all(roots.splice(0).map((d) => fs.rm(d, { recursive: true, force: true })));
}

const json = (v) => Buffer.from(`${JSON.stringify(v, null, 2)}\n`);
const fileEntry = (p, b) => ({ path: p, size: b.length, sha1: sha1(b), sha256: sha256(b) });

export const PLUGIN_CONFIG = `# 测试用默认配置
allow-version-mismatch: false

resource-pack:
  # 资源包 SHA-1
  sha1: ""
  enforce-match: true
  url: ""
`;

export async function makePlugin(dir, { name = 'StudioFxPlayer', version = '0.1.0', api = '1.21.11', config = PLUGIN_CONFIG, fileName } = {}) {
  await fs.mkdir(dir, { recursive: true });
  const jar = writeZip([
    { name: 'plugin.yml', data: `name: ${name}\nversion: '${version}'\nmain: demo.Main\napi-version: '${api}'\n` },
    ...(config ? [{ name: 'config.yml', data: config }] : []),
    { name: 'demo/Main.class', data: Buffer.from([0xca, 0xfe, 0xba, 0xbe, 0, 0, 0, 65]) },
  ]);
  const file = path.join(dir, fileName ?? `studio-fx-player-${version}.jar`);
  await fs.writeFile(file, jar);
  return file;
}

// 生成一个交付包和与之配套的作品目录。opts.variant 改变场景内容（跨场景测试）。
export async function makeBundle(root, { id = 'fx_a', ns = 'demo', version = '1.0.0', variant = 'base', description = `studio-fx: ${id}@${version}`, sounds = ['minecraft:block.note_block.chime'], duration = 40, playbackPatch } = {}) {
  const bdir = path.join(root, `bundle-${id}-${version}-${variant}`);
  await fs.mkdir(path.join(bdir, 'effects'), { recursive: true });
  await fs.mkdir(path.join(bdir, 'preview'), { recursive: true });
  const rp = writeZip([
    { name: 'pack.mcmeta', data: json({ pack: { description, min_format: 75, max_format: 75 } }) },
    { name: `assets/${ns}/items/${id}/m1.json`, data: json({ model: { type: 'minecraft:model', model: `${ns}:item/${id}/m1` } }) },
    { name: `assets/${ns}/models/item/${id}/m1.json`, data: json({ parent: 'minecraft:block/block', variant }) },
  ]);
  const playback = json({
    format: 'studio-fx-playback', formatVersion: 1,
    effect: { id, version, namespace: ns },
    target: { minecraft: '1.21.11', resourcePackFormat: 75 },
    resourcePack: { sha1: sha1(rp), sha256: sha256(rp) },
    durationTicks: duration, models: [`${ns}:${id}/m1`], timeline: [{ tick: 0, ops: [] }],
    ...(playbackPatch ?? {}),
  });
  const scene = json({ version: 1, id: `${id}-export-preview`, durationTicks: duration, variant });
  await fs.writeFile(path.join(bdir, 'resourcepack.zip'), rp);
  await fs.writeFile(path.join(bdir, `effects/${id}.fxp.json`), playback);
  await fs.writeFile(path.join(bdir, `preview/${id}.scene.json`), scene);
  const manifest = {
    format: 'studio-fx-bundle', formatVersion: 1, generator: { name: 'studio-fx', version: '0.1.0' },
    target: { edition: 'java', minecraft: '1.21.11', protocol: 774, resourcePackFormat: 75, java: 21, server: 'paper', serverApi: '1.21.11-R0.1-SNAPSHOT', playerPlugin: 'StudioFxPlayer >=0.1.0 <0.2.0', playbackFormatVersion: 1 },
    resourcePack: { ...fileEntry('resourcepack.zip', rp), entries: 3, description },
    effects: [{
      id, version, namespace: ns, title: `测试效果 ${id}`, durationTicks: duration, source: { sha256: sha256(Buffer.from(`source-${id}-${variant}`)) },
      playback: fileEntry(`effects/${id}.fxp.json`, playback), preview: fileEntry(`preview/${id}.scene.json`, scene),
      itemModels: [`${ns}:${id}/m1`], sounds, ops: 1, capabilities: { status: 'ok', features: [] },
    }],
    closure: { unverifiedVanilla: [], orphans: [], itemModels: [`${ns}:${id}/m1`], customSounds: [] },
  };
  await fs.writeFile(path.join(bdir, 'manifest.json'), json(manifest));

  const wdir = path.join(root, `work-${id}-${version}-${variant}`);
  await fs.mkdir(wdir, { recursive: true });
  await fs.writeFile(path.join(wdir, 'scene.json'), scene);
  await fs.writeFile(path.join(wdir, 'preview.mp4'), Buffer.from(`fake-mp4-${id}-${variant}`));
  await fs.writeFile(path.join(wdir, 'cover.png'), Buffer.from(`fake-png-${id}-${variant}`));
  await fs.writeFile(path.join(wdir, 'report.json'), json({
    version: 1, id: `${id}-export-preview`, title: `${id}-export-preview`, status: 'preview', seed: 1,
    durationTicks: duration, fps: 30, width: 64, height: 36, sceneSha256: sha256(scene),
    source: { kind: 'scene', effect: `${ns}:${id}@${version}`, ref: `preview/${id}.scene.json` },
    render: { engine: 'test', verified: false }, stats: { frames: 61 }, warnings: [],
    artifacts: { scene: 'scene.json', preview: 'preview.mp4', cover: 'cover.png' },
  }));
  return { bundle: bdir, work: wdir, rp, playback, scene, manifest };
}

export async function rewriteManifest(bundleDir, mutate) {
  const p = path.join(bundleDir, 'manifest.json');
  const m = JSON.parse(await fs.readFile(p, 'utf8'));
  mutate(m);
  await fs.writeFile(p, json(m));
}

export async function writeEvidence(dir, name, doc, files = {}) {
  await fs.mkdir(dir, { recursive: true });
  for (const [rel, data] of Object.entries(files)) {
    await fs.mkdir(path.dirname(path.join(dir, rel)), { recursive: true });
    await fs.writeFile(path.join(dir, rel), data);
  }
  const p = path.join(dir, name);
  await fs.writeFile(p, json(doc));
  return p;
}

export async function snapshot(dir) {
  const out = {};
  async function walk(d) {
    for (const e of await fs.readdir(d, { withFileTypes: true })) {
      const p = path.join(d, e.name);
      if (e.isDirectory()) await walk(p);
      else out[path.relative(dir, p)] = sha256(await fs.readFile(p));
    }
  }
  await walk(dir);
  return out;
}

export { sha256, sha1, json };
