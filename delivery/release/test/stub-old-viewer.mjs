// 受控的旧版查看方替身：只核对 scene.json 的哈希，然后直接相信 verification.json 的 passed，不看视频、封面、胶片条。
// 用来独立验证 verify 的 gallery_false_green 能拦住“查看方仍显示通过”，不依赖真实作品库是否有这个缺陷。
import { createHash } from 'node:crypto';
import fs from 'node:fs/promises';
import path from 'node:path';

const sha256 = (b) => createHash('sha256').update(b).digest('hex');
const readJson = async (p) => { try { return JSON.parse(await fs.readFile(p, 'utf8')); } catch { return null; } };
const exists = async (p) => !!(await fs.stat(p).catch(() => null))?.isFile();

export async function scanLibrary(roots) {
  const entries = [];
  for (const dir of roots) {
    const report = await readJson(path.join(dir, 'report.json'));
    const release = await readJson(path.join(dir, 'release.json'));
    if (!report || !release) continue;
    const scene = await fs.readFile(path.join(dir, 'scene.json')).catch(() => null);
    const sceneShaActual = scene ? sha256(scene) : null;
    const v = await readJson(path.join(dir, 'verification.json'));
    const verified = v?.passed === true && sceneShaActual === report.sceneSha256;
    const pkgFile = release.package.file;
    const zip = await fs.readFile(path.join(dir, pkgFile)).catch(() => null);
    const files = {};
    for (const name of ['scene.json', 'report.json', 'preview.mp4', 'cover.png', 'filmstrip.png', 'verification.json']) {
      if (await exists(path.join(dir, name))) files[name] = { rel: name, ok: true };
    }
    entries.push({
      rel: '.', key: 'stub-old-viewer:.', state: 'preview', hasPreview: !!files['preview.mp4'], exported: !!zip, verified,
      keyframeTicks: report.stats?.filmstrip?.ticks ?? null, sceneSha256: report.sceneSha256 ?? null, sceneShaActual, render: report.render ?? null,
      packageInfo: zip ? { [pkgFile]: { file: pkgFile, sha256: sha256(zip), shell: false, fileEntries: null, manifest: { version: release.version, dependencies: release.dependencies ?? null } } } : {},
      verification: { present: !!v, verified, reasons: verified ? [] : ['verification.json 未写 passed: true'], scope: v?.scope ?? [], records: [] },
      files, notes: ['旧版查看方替身：不核对预览视频、封面、胶片条'],
    });
  }
  return { entries };
}

export const publicEntry = (e) => e;
