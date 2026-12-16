#!/usr/bin/env node
// A2 只串联正式工具，遭遇和回放都由本次运行生成。
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { mkdirSync, mkdtempSync, readFileSync, realpathSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import { createRunner, failureOf, relativize } from '../lib/steps.mjs';

const DEFAULT = 'examples/projects/prism-choir';
const DIGEST = 'cef5ebfe7646514d';
const TIMEOUT = 60 * 60 * 1000;
const json = file => JSON.parse(readFileSync(file, 'utf8'));

export function selectInputs({ ok, manifest, combat }) {
  assert.equal(ok, true);
  const encounter = combat.encounters[0]?.id;
  assert.ok(encounter, '工程没有可模拟的遭遇');
  const { director, defaults } = manifest.preview ?? {};
  assert.ok(director, '工程缺少 preview.director');
  const shot = (defaults?.shot && director.shots[defaults.shot]) ?? Object.values(director.shots)[0];
  assert.ok(shot, '工程没有导演镜头');
  return { encounter, visuals: director.visuals, stage: director.stage, shot };
}

export function checkReplay(sim, replay, encounter, expectedDigest) {
  assert.ok(sim.ok === true && sim.id === encounter, '模拟未成功或遭遇 ID 不符');
  const { winner, reason, durationTicks, seed, digest } = sim.outcome;
  assert.ok(reason === 'victory' ? typeof winner === 'string' && winner.length > 0
    : ['wipe', 'timeout'].includes(reason) && winner === null, '战斗胜方与结束原因不符');
  assert.ok(Number.isSafeInteger(durationTicks) && durationTicks > 0, '战斗时长无效');
  assert.equal(seed, 7);
  assert.match(digest, /^[0-9a-f]{16}$/);
  if (expectedDigest) assert.equal(digest, expectedDigest, '默认工程 seed 7 摘要变化');
  assert.ok(replay.format === 'studio.replay' && replay.version === 1 && replay.id === encounter
    && replay.seed === seed && replay.durationTicks === durationTicks, '回放与模拟不符');
  assert.deepEqual(replay.summary, sim.outcome, '回放摘要与模拟结果不符');
  assert.ok(Array.isArray(replay.frames) && replay.frames.length === sim.frames && sim.frames === durationTicks
    && replay.frames.every((frame, tick) => frame.tick === tick && Array.isArray(frame.actors) && frame.actors.length > 0),
    '回放缺帧、缺角色或 tick 不连续');
  return { winner, reason, durationTicks, seed, digest, frames: sim.frames };
}

export function checkImage(png, gray, { width = 1280, height = 720 } = {}) {
  assert.equal(png.subarray(0, 16).toString('hex'), '89504e470d0a1a0a0000000d49484452', '缺少 PNG 文件头或 IHDR');
  assert.equal(png.readUInt32BE(16), width, 'PNG 宽度与镜头不符');
  assert.equal(png.readUInt32BE(20), height, 'PNG 高度与镜头不符');
  assert.equal(gray.length, width * height, '解码像素数量不符');
  let sum = 0, squares = 0;
  for (const y of gray) {
    sum += y;
    squares += y * y;
  }
  const std = Math.sqrt(squares / gray.length - (sum / gray.length) ** 2);
  assert.ok(std > 2, `画面近乎纯色，灰度标准差 ${std}`);
  return { width, height, grayStdDev: std };
}

// 只在当前遭遇的角色、模板和所引用的怪物中找技能，跳过扩展元数据。
export function breakSkill({ combat, sourceMap }, broken) {
  const encounter = combat.encounters[0];
  const ids = new Set(combat.skills.map(s => s.id));
  let missing = 'a2_missing_skill';
  while (ids.has(missing)) missing += '_';
  const mobs = new Set([...encounter.actors.map(a => a.mobRef), ...(encounter.templates ?? [])]);
  const sources = combat.mobs.flatMap((m, i) => mobs.has(m.id) ? [sourceMap[`/combat/mobs/${i}`]] : []);
  sources.push(sourceMap['/combat/encounters/0']);

  function replace(node, pointer) {
    if (!node || typeof node !== 'object') return;
    const index = node.abilities?.findIndex(id => ids.has(id)) ?? -1;
    if (index >= 0) {
      const original = node.abilities[index];
      node.abilities[index] = missing;
      return { original, missing, pointer: `${pointer}/abilities/${index}` };
    }
    for (const key of ['actors', 'templates', 'phases']) {
      for (const [i, child] of (node[key] ?? []).entries()) {
        const hit = replace(child, `${pointer}/${key}/${i}`);
        if (hit) return hit;
      }
    }
    return replace(node.overrides, `${pointer}/overrides`);
  }

  for (const { file, pointer } of sources) {
    const dest = path.join(broken, file);
    const doc = json(dest);
    // 定义文件可以是单个对象，也可以是数组。sourceMap 指到该定义的根。
    const hit = replace(pointer ? doc[pointer.slice(1)] : doc, pointer);
    if (hit) {
      writeFileSync(dest, JSON.stringify(doc, null, 2) + '\n');
      return { file, ...hit };
    }
  }
  throw new Error('当前遭遇中没有可改坏的技能引用');
}

export function checkDiagnostic(report, { file, pointer }) {
  const location = `${file}:${pointer}`;
  assert.ok(report.ok === false && report.errors.some(e =>
    e.code === 'unknown_skill_ref' && e.file === file && e.pointer === pointer),
    `未在 ${location} 报告 unknown_skill_ref`);
  return location;
}

async function main() {
  const repo = realpathSync(process.env.ACCEPT_REPO ?? path.resolve(import.meta.dirname, '../..'));
  const work = path.resolve(process.env.ACCEPT_WORK ?? path.join(repo, 'out/acceptance/A2'));
  const result = process.env.ACCEPT_RESULT ?? path.join(work, 'result.json');
  const logs = path.join(work, 'logs');
  mkdirSync(logs, { recursive: true });
  const run = createRunner({ repo, logs, timeoutMs: TIMEOUT, tag: 'A2' });
  for (const [sig, n] of [['SIGTERM', 15], ['SIGINT', 2], ['SIGHUP', 1]]) {
    process.on(sig, () => { run.killAll(); process.exit(128 + n); });
  }

  const steps = [], evidence = {};
  async function step(name, cmd, verify = () => '完成', expectedCode = 0) {
    const r = await run(name, cmd);
    const entry = { name, command: r.command, code: r.code, log: r.log, seconds: r.seconds, status: 'fail' };
    steps.push(entry);
    if (r.timedOut || r.error || r.code !== expectedCode) {
      entry.details = r.text.trim().split('\n').slice(-5).map(line => line.slice(0, 400));
      throw new Error(failureOf(r, TIMEOUT) || `退出码 ${r.code}，期望 ${expectedCode}`);
    }
    entry.note = verify(r.stdout);
    entry.status = 'pass';
    console.log(`[A2] ${name} 退出码 ${r.code}，${entry.note}`);
  }

  try {
    const project = realpathSync(path.resolve(repo, process.env.ACCEPT_PROJECT ?? DEFAULT));
    evidence.project = project;
    const expected = project === path.join(repo, DEFAULT) ? DIGEST : undefined;
    const cli = 'target/debug/tickstage-project';
    const director = 'target/debug/studio-director';
    const build = ['cargo', 'build', '--locked', '--target-dir', 'target', '--config', 'profile.dev.debug=0', '--config', 'profile.dev.incremental=false'];
    await step('build-project', [...build, '-p', 'tickstage-project', '--bin', 'tickstage-project']);
    await step('validate', [cli, 'validate', project], stdout => {
      const report = JSON.parse(stdout);
      assert.equal(report.ok, true);
      assert.deepEqual(report.errors, []);
      return `ok=true，错误 0，警告 ${report.warnings.length}`;
    });
    let description, inputs;
    await step('describe', [cli, 'describe', project], stdout => {
      description = JSON.parse(stdout);
      inputs = selectInputs(description);
      evidence.inputs = inputs;
      return `遭遇 ${inputs.encounter}，镜头 ${inputs.shot}`;
    });

    const encounter = path.join(work, 'encounter.json');
    const replay = path.join(work, 'replay.json');
    const frame = path.join(work, 'frame.png');
    const gray = path.join(work, 'frame.gray');
    await step('materialize', [cli, 'materialize', project, '--encounter', inputs.encounter, '--out', encounter], stdout => {
      const report = JSON.parse(stdout), doc = json(encounter);
      assert.ok(report.ok === true && report.out === encounter && doc.format === 'studio.encounter'
        && doc.version === 1 && doc.id === inputs.encounter, '物化遭遇与所选工程不符');
      evidence.encounter = encounter;
      return `${doc.id}，角色 ${doc.actors.length}，技能 ${doc.abilities.length}`;
    });
    await step('simulate', ['combat/core/combat', 'simulate', encounter, '--seed', '7', '--no-explain', '--out', replay], stdout => {
      const sim = JSON.parse(stdout);
      assert.equal(sim.replay, replay);
      evidence.outcome = checkReplay(sim, json(replay), inputs.encounter, expected);
      evidence.replay = replay;
      const { winner, reason, durationTicks, digest } = evidence.outcome;
      return `seed 7，${winner ?? reason}，${durationTicks} tick，摘要 ${digest}`;
    });

    const tick = Math.floor(evidence.outcome.durationTicks / 2);
    const shot = path.join(project, inputs.shot);
    await step('build-director', [...build, '--manifest-path', 'combat/director/Cargo.toml', '--bin', 'studio-director']);
    await step('still', [director, 'still', '--replay', replay, '--visuals', path.join(project, inputs.visuals),
      '--stage', path.join(project, inputs.stage), '--shot', shot, '--tick', String(tick), '--out', frame], () => {
      evidence.frame = frame;
      evidence.tick = tick;
      return `tick ${tick}，frame.png`;
    });
    await step('pixels', ['ffmpeg', '-v', 'error', '-xerror', '-err_detect', 'crccheck+explode', '-c:v', 'png',
      '-i', frame, '-frames:v', '1', '-pix_fmt', 'gray', '-f', 'rawvideo', '-y', gray], () => {
      evidence.image = checkImage(readFileSync(frame), readFileSync(gray), json(shot).output);
      const { width, height, grayStdDev } = evidence.image;
      return `${width}×${height}，灰度标准差 ${grayStdDev.toFixed(3)}`;
    });

    // 按 CLI 的输入清单复制真实文件，副本不会经符号链接写回原工程。
    const broken = mkdtempSync(path.join(work, 'broken-'));
    for (const [file, hash] of Object.entries(description.inputHashes)) {
      const bytes = readFileSync(path.join(project, file));
      assert.equal(createHash('sha256').update(bytes).digest('hex'), hash, `验收期间工程文件发生变化 ${file}`);
      const dest = path.join(broken, file);
      mkdirSync(path.dirname(dest), { recursive: true });
      writeFileSync(dest, bytes);
    }
    const change = breakSkill(description, broken);
    await step('validate-broken', [cli, 'validate', broken], stdout => {
      const location = checkDiagnostic(JSON.parse(stdout), change);
      evidence.negative = { broken, location, original: change.original, missing: change.missing };
      return `unknown_skill_ref @ ${location}（${change.original} → ${change.missing}）`;
    }, 1);
  } catch (error) {
    const failed = steps.at(-1);
    if (failed?.status === 'fail') failed.note = error.message;
    else steps.push({ name: failed ? 'prepare-broken' : 'project', status: 'fail', note: error.message });
    console.error(error.message);
    process.exitCode = 1;
  }
  const last = steps.at(-1);
  const reason = last.status === 'fail' ? `${last.name} 失败，${last.note}`
    : `${evidence.inputs.encounter} 摘要 ${evidence.outcome.digest}，渲染与技能引用反例通过`;
  writeFileSync(result, JSON.stringify(relativize({ status: last.status, reason, steps, evidence }, repo), null, 2) + '\n');
}

if (process.argv[1] === import.meta.filename) await main();
