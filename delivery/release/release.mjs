#!/usr/bin/env node
// studio-release：把作品报告 + studio-fx 交付包 + 播放插件发布成可安装、可追溯的版本目录，并导入实机验收证据。
// stdout 只输出一个 JSON 对象；退出码 0 成功，1 校验失败，2 用法错误，3 IO/内部错误。
import fs from 'node:fs/promises';
import { publish, TOOL } from './lib/publish.mjs';
import { attachEvidence } from './lib/acceptance.mjs';
import { attachPrecheck, listReleases, refresh, verifyRelease } from './lib/verify.mjs';
import { Fatal } from './lib/util.mjs';

const HELP = `${TOOL.name} ${TOOL.version}

用法（相对路径按当前目录解析）:
  release.mjs publish --target-preview --bundle <交付包目录> --plugin <插件.jar> --out <发布根目录>
                      [--effect <效果 id>] [--client-jar <1.21.11 客户端 jar，只读>] [--studio-fx-preview <路径>]
                      [--preview-size WxH] [--preview-fps n] [--preview-time night|day|0..24000] [--preview-ticks a,b,..]
                      [--preview-gamma 0..1] [--particle-seed n]
                      [--preview-eye x,y,z] [--preview-target x,y,z] [--preview-fov deg] [--anchor-yaw deg] [--keep-work]
                      [--name] [--version] [--source] [--studio-fx] [--no-deep-verify]
                      推荐入口：发布工具用 studio-fx-preview 从已核对的交付包字节渲染真实模型的目标预览并绑定。
  release.mjs publish --report <作品目录|report.json> --bundle <交付包目录> --plugin <插件.jar> --out <发布根目录>
                      [--name <发布名>] [--version <语义版本>] [--source <fx 源.json>] [--studio-fx <路径>] [--no-deep-verify]
                      旧入口：发布交付包 preview/*.scene.json（包围盒草图）的渲染结果。
  release.mjs attach  --release <版本目录> --evidence <结论.json> [--supersede]
  release.mjs verify  --release <版本目录> [--require-accepted] [--no-gallery]
  release.mjs refresh --release <版本目录>
  release.mjs list    --out <发布根目录>
所有命令都可用 --input <参数.json | -> 传入同名参数（驼峰键，如 {"report": "...", "noDeepVerify": true}）。
详见 studio/docs/release.md。`;

const SPEC = {
  publish: {
    values: ['report', 'bundle', 'plugin', 'out', 'name', 'version', 'source', 'studio-fx', 'effect', 'client-jar', 'studio-fx-preview', 'preview-size', 'preview-fps', 'preview-time', 'preview-ticks', 'preview-eye', 'preview-target', 'preview-fov', 'anchor-yaw', 'preview-gamma', 'particle-seed'],
    flags: ['no-deep-verify', 'target-preview', 'keep-work'],
    required: ['bundle', 'plugin', 'out'],
  },
  attach: { values: ['release', 'evidence'], flags: ['supersede'], required: ['release', 'evidence'] },
  verify: { values: ['release'], flags: ['require-accepted', 'no-gallery'], required: ['release'] },
  refresh: { values: ['release'], flags: [], required: ['release'] },
  list: { values: ['out'], flags: [], required: ['out'] },
};
const camel = (s) => s.replace(/-([a-z])/g, (_, c) => c.toUpperCase());

function emit(code, obj) {
  process.stdout.write(`${JSON.stringify(obj, null, 2)}\n`);
  process.exitCode = code;
}
function usage(command, message) {
  emit(2, { ok: false, command: command ?? null, errors: [{ code: 'usage', message, hint: HELP }], warnings: [] });
}

async function parse(argv) {
  const [command, ...rest] = argv;
  if (!command || command === '-h' || command === '--help') return { help: true };
  const spec = SPEC[command];
  if (!spec) return { command, error: `不认识的命令 ${command}，可用：${Object.keys(SPEC).join('、')}` };
  const opts = {};
  for (let i = 0; i < rest.length; i++) {
    let a = rest[i];
    let val;
    if (a.startsWith('--') && a.includes('=')) [a, val] = [a.slice(0, a.indexOf('=')), a.slice(a.indexOf('=') + 1)];
    const key = a.slice(2);
    if (a === '--input') {
      const text = (val ?? rest[++i]) === '-' ? await readStdin() : await fs.readFile(val ?? rest[i], 'utf8').catch(() => null);
      let obj;
      try { obj = JSON.parse(text ?? ''); } catch { return { command, error: '--input 不是合法的 JSON 对象' }; }
      if (!obj || typeof obj !== 'object' || Array.isArray(obj)) return { command, error: '--input 必须是 JSON 对象' };
      for (const [k, v] of Object.entries(obj)) {
        const kebab = k.replace(/[A-Z]/g, (c) => `-${c.toLowerCase()}`);
        if (spec.values.includes(kebab) && (typeof v === 'string' || (typeof v === 'number' && Number.isFinite(v)))) opts[camel(kebab)] = String(v);
        else if (spec.flags.includes(kebab) && typeof v === 'boolean') opts[camel(kebab)] = v;
        else return { command, error: `--input 里的 ${k} 不是 ${command} 的参数或类型不对` };
      }
    } else if (spec.values.includes(key)) {
      const v = val ?? rest[++i];
      if (v == null || v.startsWith('--')) return { command, error: `${a} 需要一个值` };
      opts[camel(key)] = v;
    } else if (spec.flags.includes(key) && val == null) opts[camel(key)] = true;
    else return { command, error: `${command} 不接受参数 ${a}` };
  }
  if (command === 'publish' && !!opts.report === !!opts.targetPreview) return { command, error: 'publish 需要且只能选一种作品来源：--target-preview（推荐，由发布工具渲染目标预览）或 --report <作品目录>（旧入口）' };
  const missing = spec.required.filter((k) => !opts[camel(k)]);
  if (missing.length) return { command, error: `缺少参数 ${missing.map((m) => `--${m}`).join('、')}` };
  return { command, opts };
}

async function readStdin() {
  const chunks = [];
  for await (const c of process.stdin) chunks.push(c);
  return Buffer.concat(chunks).toString('utf8');
}

async function main() {
  const p = await parse(process.argv.slice(2));
  if (p.help) { process.stdout.write(`${HELP}\n`); return; }
  if (p.error) return usage(p.command, p.error);
  const { command, opts } = p;
  let r;
  if (command === 'publish') {
    r = await publish({ ...opts, skipDeepVerify: !!opts.noDeepVerify });
  } else if (command === 'attach') {
    const integrity = await attachPrecheck(opts.release);
    const { iss, batch, state, verification } = await attachEvidence(opts.release, opts.evidence, { supersede: !!opts.supersede, integrity });
    r = { ok: iss.ok, errors: iss.errors, warnings: iss.warnings };
    if (iss.ok) Object.assign(r, { batch: { id: batch.id, binding: batch.binding.mode, records: batch.records.map(({ id, kind, file, private: pr }) => ({ id, kind, file, private: pr })) }, acceptance: { overall: state.overall, label: state.overallLabel, reasons: state.reasons, dimensions: Object.fromEntries(Object.entries(state.dimensions).map(([d, v]) => [d, v.status])) }, galleryPassed: verification.passed });
  } else if (command === 'verify') {
    r = await verifyRelease(opts.release, { gallery: !opts.noGallery });
    if (r.ok && opts.requireAccepted && r.acceptance?.overall !== 'passed') {
      r.ok = false;
      r.errors.push({ code: 'not_accepted', message: `未整体验收：${r.acceptance?.label ?? '无验收记录'}。`, hint: (r.acceptance?.reasons ?? []).join('；') });
    }
  } else if (command === 'refresh') r = await refresh(opts.release);
  else r = await listReleases(opts.out);
  emit(r.ok ? 0 : 1, { command, ...r });
}

main().catch((e) => {
  emit(e instanceof Fatal ? 1 : 3, { ok: false, errors: [{ code: e instanceof Fatal ? e.code : (e.code ?? 'internal'), message: e.message }], warnings: [] });
});
