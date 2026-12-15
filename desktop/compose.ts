/**
 * 只读合成：把 tickstage.project.json（data 项目）的某个变体 + 机位合成为 v1 场景，打印一份 JSON 到 stdout。
 * 复用 agent 的项目逻辑（与 MCP 工具同一套合成与 pointer 映射），不写任何文件。
 *
 *   node desktop/compose.ts <项目目录> [变体] [机位]
 */
import path from 'node:path';
import { realpathSync } from 'node:fs';
import { MANIFEST, Project, compileData, serializeScene, shotCamera } from '../agent/src/project.ts';

function out(v: unknown): never {
  process.stdout.write(JSON.stringify(v) + '\n');
  process.exit(0);
}

const [dirArg, variantArg, shotArg] = process.argv.slice(2);
if (!dirArg) out({ ok: false, errors: [{ code: 'usage', message: '用法：compose.ts <项目目录> [变体] [机位]' }] });

let dir: string;
try {
  dir = realpathSync(dirArg);
} catch (e) {
  out({ ok: false, errors: [{ code: 'file_missing', message: (e as Error).message }] });
}
const ws = { roots: [path.dirname(dir)], trustedScriptRoots: [] as string[] };

let p: Project;
try {
  p = Project.open(dir, ws);
} catch (e) {
  const err = e as { code?: string; message: string; details?: unknown; hint?: string };
  out({ ok: false, files: [MANIFEST], errors: [{ code: err.code ?? 'manifest_error', message: err.message, hint: err.hint, details: err.details, file: MANIFEST }] });
}

const m = p.manifest;
const variants = Object.keys(m.variants);
const shots = Object.keys(m.shots);
const defaults = (m as unknown as { defaults?: { variant?: string; shot?: string } }).defaults ?? {};
const variant = variantArg && m.variants[variantArg] ? variantArg : defaults.variant ?? variants[0];
const shot = shotArg && m.shots[shotArg] ? shotArg : defaults.shot ?? shots[0];
const base = { title: m.title, id: m.id, note: m.note, kind: m.source.kind, variants, shots, variant, shot, sceneDir: p.stateDir('scenes') };

if (m.source.kind !== 'data') {
  out({ ok: false, ...base, files: [MANIFEST, m.source.script], errors: [{ code: 'script_project', message: `这是 TS 脚本项目（${m.source.script}），需要在客户端里信任后才会运行脚本`, file: MANIFEST }] });
}

const c = compileData(p, variant);
const cam = shotCamera(p, shot, c);
const issues = [...c.issues, ...cam.issues];
const files = [MANIFEST, ...c.inputs.map((i) => i.file)];
if (cam.input) files.push(cam.input.file);
const errors = issues.filter((i) => i.severity === 'error');
if (errors.length) out({ ok: false, ...base, files, errors, warnings: issues.filter((i) => i.severity !== 'error') });

const map = [...c.map.toJSON()];
if (cam.ref) map.push({ scene: '/camera', file: cam.ref.file, pointer: cam.ref.pointer, via: `shot:${shot}` });
out({ ok: true, ...base, files, map, warnings: issues, scene: serializeScene(c.scene, cam.camera) });
