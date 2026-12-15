/**
 * 导演层模型演员（archetype=model）与可选配音的测试：
 * - 纯函数：.bbmodel 写入校验、look_for 绑定优先级、director 诊断核对（回退 / 哈希不符 / 未确认）、web 的 inputsSha256 公式一致；
 * - 真实后端（combat/core + studio-director validate，不需要 GPU）：缺模型/sidecar 拒绝并定位、.bbmodel 受控写入、
 *   补齐后 validate 确认载入、能被 studio-model 拒绝的 sidecar 在出图前就被拦下（不会画成回退外观）、老项目依赖不变、
 *   sound 参数的用法与 dryRun 计划。
 * 工作区建在 agent/.director-asset-qa/ 下的唯一新目录，测试不删除任何文件（留作证据）。
 */
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import { before, describe, test } from 'node:test';
import { combatToolchain, probeDirector } from '../src/combat-backend.ts';
import { checkBbmodelText, lookSources, verifyActors } from '../src/combat-direct-actors.ts';
import type { ActorDepInfo } from '../src/combat-direct-actors.ts';
import { audioInputsSha256, probeSound } from '../src/combat-direct-sound.ts';
import { callTool, defaultWorkspace } from '../src/tools.ts';
const STUDIO = path.resolve(import.meta.dirname, '../..');
const AGENT = path.join(STUDIO, 'agent');

const ctc = combatToolchain();
const canPlan = ctc.java.available && ctc.core.available && !!probeDirector().available;
const skipPlan = canPlan ? false : 'combat/core 或 studio-director 缺失';
const ACTORS = path.join(STUDIO, 'examples/director/actors');

let ws: string;
const tool = (name: string, args: Record<string, unknown>) => callTool(name, args, { ws: defaultWorkspace(ws, [ws], []), cwd: ws });
const sha = (s: string | Buffer) => createHash('sha256').update(s).digest('hex');

before(() => {
  const base = path.join(AGENT, '.director-asset-qa');
  mkdirSync(base, { recursive: true });
  ws = realpathSync(mkdtempSync(path.join(base, 'test-')));
});

const tinyPng = () => {
  // 1×1 PNG（签名 + IHDR + IDAT + IEND），只用于结构校验
  return 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==';
};
const model = (over: Record<string, unknown> = {}) => JSON.stringify({
  meta: { format_version: '4.10', model_format: 'free', box_uv: false },
  resolution: { width: 16, height: 16 },
  elements: [{ name: 'body', type: 'cube', from: [-2, 0, -2], to: [2, 8, 2], origin: [0, 0, 0], faces: {} }],
  textures: [{ name: 't.png', path: '', relative_path: '', source: `data:image/png;base64,${tinyPng()}` }],
  animations: [],
  ...over,
});

describe('纯函数', () => {
  test('.bbmodel 写入校验：严格 JSON、内嵌 PNG、无外部路径、元素坐标、大小', () => {
    assert.deepEqual(checkBbmodelText(model()).issues, []);
    const codes = (t: string) => checkBbmodelText(t).issues.map((x) => x.pointer);
    assert.deepEqual(codes('{"meta":'), ['']);
    assert.deepEqual(codes('[1]'), ['']);
    assert.deepEqual(codes(model({ elements: [] })), ['/elements']);
    assert.deepEqual(codes(model({ elements: [{ from: [0, 0], to: [1, 1, 1] }] })), ['/elements/0/from']);
    assert.deepEqual(codes(model({ textures: [{ source: 'textures/a.png', path: '/abs/a.png' }] })), ['/textures/0/path', '/textures/0/source']);
    assert.deepEqual(codes(model({ textures: [{ source: 'data:image/png;base64,AAAA' }] })), ['/textures/0/source']);
    assert.deepEqual(codes(model({ textures: [{ source: `data:image/jpeg;base64,${tinyPng()}` }] })), ['/textures/0/source']);
    assert.deepEqual(codes(model({ meta: {} })), ['/meta/format_version']);
    assert.deepEqual(codes(model({ pad: 'x'.repeat(4 * 1024 * 1024) })), ['']);
    for (const n of ['kiln_tender', 'knell_reliquary', 'lumen_moth']) assert.deepEqual(checkBbmodelText(readFileSync(path.join(ACTORS, `${n}.bbmodel`), 'utf8')).issues, [], n);
  });

  test('actor-kit：原创模型可经 encounter_write 写入，绑定片段是 model 绑定；它不是遭遇项目，不在范例列表里', () => {
    const kit = path.join(STUDIO, 'examples/agent-combat/actor-kit');
    assert.deepEqual(checkBbmodelText(readFileSync(path.join(kit, 'loom_binder.bbmodel'), 'utf8')).issues, []);
    const b = JSON.parse(readFileSync(path.join(kit, 'binding.byRole.binder.json'), 'utf8')).actors.byRole.binder;
    assert.equal(b.archetype, 'model');
    assert.equal(b.model, 'actors/loom_binder.bbmodel');
    assert.notEqual(b.fallback.archetype, 'model');
    const r = tool('encounter_examples', {}) as any;
    assert.ok(!JSON.stringify(r.data).includes('actor-kit'));
  });

  test('look_for 优先级：byId → byModel → byRole → byTeam → default', () => {
    const vis = { actors: { byId: { a: {} }, byModel: { 'm:x': {} }, byRole: { r: {} }, byTeam: { t: {} } } };
    const m = lookSources(vis, [
      { id: 'a', model: 'm:x', role: 'r', team: 't' },
      { id: 'b', model: 'm:x', role: 'r', team: 't' },
      { id: 'c', model: 'm:y', role: 'r', team: 't' },
      { id: 'd', model: 'm:y', role: 'q', team: 't' },
      { id: 'e', role: 'q', team: 'u' },
    ]);
    assert.deepEqual([...m.values()], ['actors.byId.a', 'actors.byModel.m:x', 'actors.byRole.r', 'actors.byTeam.t', 'actors.default']);
  });

  test('director 诊断核对：回退、哈希不符、未确认、绑定不符都报错；一致时列出模型演员', () => {
    const h = (c: string) => c.repeat(64);
    const info: ActorDepInfo = { source: 'actors.byRole.r', ptr: '/actors/byRole/r', model: { path: 'd/m.bbmodel', sha256: h('a') }, sidecar: { path: 'd/m.fx.json', sha256: h('b') }, modelRaw: 'm.bbmodel', sidecarRaw: 'm.fx.json' };
    const looks = new Map([['x', 'actors.byRole.r'], ['y', 'actors.default']]);
    const asset = (m: string, s: string) => ({ code: 'actor.asset', level: 'info', path: 'actors.byRole.r', message: `m.bbmodel sha256=${m} sidecar=${s}` });
    const ok = verifyActors([asset(h('a'), h('b'))], looks, [info], 't');
    assert.equal(ok.ok, true);
    assert.deepEqual(ok.actors.map((r) => r.actor), ['x']);
    assert.equal(ok.procedural, 1);
    assert.deepEqual(verifyActors([asset(h('a'), h('c'))], looks, [info], 't').errors.map((e) => e.code), ['actor_asset_mismatch']);
    assert.deepEqual(verifyActors([], looks, [info], 't').errors.map((e) => e.code), ['actor_asset_unconfirmed']);
    assert.deepEqual(verifyActors([{ code: 'actor.model.fallback', level: 'warn', path: 'actors.byRole.r', message: '读取失败' }], looks, [info], 't').errors.map((e) => e.code), ['actor_model_fallback']);
    assert.deepEqual(verifyActors([asset(h('a'), h('b'))], looks, [info], 't', [{ id: 'x', look: 'actors.default' }]).errors.map((e) => e.code), ['actor_binding_mismatch']);
  });

  test('report.audio.inputsSha256 与 web/lib/portable.mjs 的复算公式一致', async () => {
    const web = await import(path.join(STUDIO, 'web/lib/portable.mjs'));
    const packs: [string, string][] = [['/packs/0', sha('pack')]];
    assert.equal(audioInputsSha256(sha('map'), false, packs), web.audioInputsSha256(sha('map'), false, packs));
    assert.equal(web.vanillaFromInputs(audioInputsSha256(sha('map'), false, packs), sha('map'), packs), false);
  });
});

describe('真实后端（validate，不需要 GPU）', () => {
  let run = '';
  const P = (name: string, args: Record<string, unknown> = {}) => tool(name, { project: 'choir', ...args });
  const visPath = () => path.join(ws, 'choir/director/visuals.json');

  test('老项目（只有事件级资产）：依赖与以前一致，没有演员绑定', { skip: skipPlan }, () => {
    const r = tool('encounter_create', { dir: 'choir', example: 'prism-trial' });
    assert.equal(r.exitCode, 0, JSON.stringify(r.data));
    assert.deepEqual(r.data.director.deps.files.map((f: any) => [f.path, f.kind]), [['choreography/star_rite.json', 'choreography'], ['models/prism_ward.bbmodel', 'model']]);
    assert.equal(r.data.director.deps.actorBindings, undefined);
    assert.deepEqual(r.data.director.deps.diagnostics, []);
    run = P('encounter_simulate', { seed: 342 }).data.runId;
    assert.ok(run);
  });

  test('缺 3 个演员模型与 sidecar：still/render 拒绝，逐个定位到 visuals 指针，不调用 GPU', { skip: skipPlan }, () => {
    const vis = JSON.parse(readFileSync(visPath(), 'utf8'));
    vis.actors.byModel = { ...vis.actors.byModel, ...JSON.parse(readFileSync(path.join(ACTORS, 'visuals.prism_choir.actors.json'), 'utf8')).actors.byModel };
    assert.equal(P('encounter_write', { path: 'director/visuals.json', content: JSON.stringify(vis, null, 1) }).exitCode, 0);
    for (const mode of ['still', 'render']) {
      const r = P('encounter_direct', { run, mode, tick: mode === 'still' ? 560 : undefined, dryRun: mode === 'render' });
      assert.equal(r.exitCode, 1, mode);
      assert.equal(r.data.status, 'invalid');
      const errs = r.data.deps.diagnostics.filter((d: any) => d.severity === 'error');
      assert.equal(errs.length, 6);
      assert.ok(errs.every((d: any) => d.code === 'dep_missing' && /\/actors\/byModel\/studio:[a-z_]+\/(model|sidecar)$/.test(d.source.pointer) && d.source.line > 0), JSON.stringify(errs));
      assert.ok(errs.some((d: any) => /encounter_write 可写 \.bbmodel/.test(d.hint)));
    }
    assert.ok(!existsSync(path.join(ws, 'choir/out/encounter/director', run, 'still.auto')), '不应有出图目录');
  });

  test('encounter_write 写 .bbmodel：不合格拒写（文件不产生），合格写入并记修订；其他扩展名仍拒绝', { skip: skipPlan }, () => {
    const bad = P('encounter_write', { path: 'director/kiln_tender.bbmodel', content: model({ textures: [{ source: 'kiln.png', path: '/Users/me/kiln.png' }] }) });
    assert.equal(bad.exitCode, 1);
    assert.equal(bad.data.errors[0].code, 'bbmodel_invalid');
    assert.ok(!existsSync(path.join(ws, 'choir/director/kiln_tender.bbmodel')));
    assert.equal(P('encounter_write', { path: 'director/kiln_tender.bbmodel', content: '{"meta":' }).data.errors[0].code, 'bbmodel_invalid');
    assert.equal(P('encounter_write', { path: 'director/x.png', content: 'x' }).data.errors[0].code, 'write_denied');
    assert.equal(P('encounter_write', { path: 'director/x.js', content: 'x' }).data.errors[0].code, 'write_denied');
    for (const n of ['kiln_tender', 'knell_reliquary', 'lumen_moth']) {
      for (const f of [`${n}.bbmodel`, `${n}.fx.json`]) {
        const w = P('encounter_write', { path: `director/${f}`, content: readFileSync(path.join(ACTORS, f), 'utf8') });
        assert.equal(w.exitCode, 0, JSON.stringify(w.data));
        assert.equal(w.data.sha256, sha(readFileSync(path.join(ACTORS, f))), f);
      }
    }
  });

  test('补齐后：依赖含演员模型与 sidecar 哈希，validate 用 director 诊断确认每个模型演员真的载入', { skip: skipPlan }, () => {
    const v = P('encounter_direct', { run, mode: 'validate' });
    assert.equal(v.exitCode, 0, JSON.stringify(v.data).slice(0, 800));
    const kinds = Object.fromEntries(v.data.deps.files.map((f: any) => [f.path, f.kind]));
    assert.equal(kinds['director/knell_reliquary.bbmodel'], 'actor-model');
    assert.equal(kinds['director/knell_reliquary.fx.json'], 'actor-sidecar');
    assert.equal(v.data.actors.ok, true);
    assert.deepEqual([...new Set(v.data.actors.models.map((m: any) => m.model))].sort(), ['director/kiln_tender.bbmodel', 'director/knell_reliquary.bbmodel', 'director/lumen_moth.bbmodel']);
    assert.ok(v.data.actors.models.some((m: any) => m.actor === 'colossus' && m.binding === 'actors.byModel.studio:prism_colossus'));
    const dry = P('encounter_direct', { run, mode: 'render', dryRun: true, focus: { tick: 1563 } });
    assert.equal(dry.exitCode, 0);
    assert.equal(dry.data.actors.ok, true);
  });

  test('改 sidecar：validate 缓存键随之变化（不返回旧诊断）', { skip: skipPlan }, () => {
    const before = P('encounter_direct', { run, mode: 'validate' });
    assert.equal(before.data.cache, 'hit');
    const fx = JSON.parse(readFileSync(path.join(ws, 'choir/director/lumen_moth.fx.json'), 'utf8'));
    fx.note = 'tweak';
    assert.equal(P('encounter_write', { path: 'director/lumen_moth.fx.json', content: JSON.stringify(fx, null, 2) }).exitCode, 0);
    assert.equal(P('encounter_direct', { run, mode: 'validate' }).data.cache, 'miss');
    assert.equal(P('encounter_simulate', { seed: 342 }).data.cache, 'hit', '改 sidecar 不重算战斗');
  });

  test('工具外被改坏的模型（非法 UTF-8，Node 宽松解码能过、studio-model 会载入失败）：静态核对就拒绝，不会画成回退外观', { skip: skipPlan }, () => {
    const f = path.join(ws, 'choir/director/lumen_moth.bbmodel');
    const good = readFileSync(f);
    const nameAt = good.indexOf('"name"');
    assert.ok(nameAt > 0);
    writeFileSync(f, Buffer.concat([good.subarray(0, nameAt + 8), Buffer.from([0xc3]), good.subarray(nameAt + 8)]));
    const r = P('encounter_direct', { run, mode: 'still', tick: 560 });
    assert.equal(r.exitCode, 1, JSON.stringify(r.data).slice(0, 600));
    assert.ok(r.data.deps.diagnostics.some((d: any) => d.code === 'dep_invalid' && /UTF-8/.test(d.message)), JSON.stringify(r.data.deps.diagnostics));
    writeFileSync(f, good);
    assert.equal(P('encounter_direct', { run, mode: 'render', dryRun: true }).data.deps.ok, true);
  });

  test('fallback 不能是 model、archetype=model 缺 model 字段：静态报错', { skip: skipPlan }, () => {
    const vis = JSON.parse(readFileSync(visPath(), 'utf8'));
    const keep = JSON.stringify(vis, null, 1);
    vis.actors.byRole.add = { archetype: 'model', fallback: { archetype: 'model', model: 'x.bbmodel' } };
    assert.equal(P('encounter_write', { path: 'director/visuals.json', content: JSON.stringify(vis, null, 1) }).exitCode, 0);
    const r = P('encounter_direct', { run, mode: 'render', dryRun: true });
    const codes = r.data.deps.diagnostics.filter((d: any) => d.severity === 'error').map((d: any) => d.code).sort();
    assert.deepEqual(codes, ['dep_actor_fallback_model', 'dep_actor_model_missing']);
    assert.equal(P('encounter_write', { path: 'director/visuals.json', content: keep }).exitCode, 0);
  });

  test('sound：只用于 render；dryRun 计划里画面未渲染时声音键待定；工具探测如实', { skip: skipPlan }, () => {
    assert.equal(P('encounter_direct', { run, mode: 'still', tick: 560, sound: true }).data.errors[0].code, 'usage');
    assert.equal(P('encounter_direct', { run, mode: 'plan', sound: true }).data.errors[0].code, 'usage');
    const sp = probeSound();
    const dry = P('encounter_direct', { run, mode: 'render', dryRun: true, focus: { tick: 1563 }, sound: true });
    if (!sp.available) {
      assert.equal(dry.data.status, 'unavailable');
      assert.equal(dry.data.errors[0].code, 'sound_unavailable');
      return;
    }
    assert.equal(dry.exitCode, 0, JSON.stringify(dry.data).slice(0, 500));
    assert.equal(dry.data.sound.requested, true);
    assert.ok(dry.data.takes.every((t: any) => t.cache === 'hit' || t.sound.cache === 'pending'));
    const badMap = P('encounter_direct', { run, mode: 'render', dryRun: true, sound: { map: '../../etc/passwd.json' } });
    assert.notEqual(badMap.exitCode, 0);
  });
});
