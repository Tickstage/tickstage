/**
 * 真实后端（studio / studio-fx / ffmpeg）上的流水线测试：缓存键、单依赖修改、版本不覆盖、源文件不被改、
 * 错误定位与修复、导出与复核、信任边界。没有 GPU/后端时相关用例跳过。
 */
import assert from 'node:assert/strict';
import { chmodSync, cpSync, existsSync, mkdirSync, readFileSync, readdirSync, writeFileSync } from 'node:fs';
import { spawnSync } from 'node:child_process';
import path from 'node:path';
import { before, describe, test } from 'node:test';
import { AGENT, STUDIO, cacheOf, canExport, canRender, dirHash, sourceHashes, tmpWorkspace, tool } from './helpers.ts';
import { combatToolchain, probeDirector } from '../src/combat-backend.ts';
import { paths as backendPaths } from '../src/backend.ts';

let ws: string;
const P = 'proj';
const T = (name: string, args: Record<string, unknown> = {}) => tool(ws, name, { project: P, ...args });

before(() => {
  ws = tmpWorkspace();
  const r = tool(ws, 'create_project', { dir: P });
  assert.equal(r.exitCode, 0, JSON.stringify(r.data));
});

describe('能力发现', () => {
  test('capabilities 列出未接入模块与三个目标的差异', () => {
    const r = tool(ws, 'capabilities');
    assert.equal(r.exitCode, 0);
    // combat/director 按真实后端探测（缺产物时为 false 的分支由 combat.test.ts 用子进程覆盖）
    const ctc = combatToolchain();
    assert.equal(r.data.modules.combat.available, ctc.java.available && ctc.core.available);
    assert.equal(r.data.modules.director.available, !!probeDirector().available);
    assert.ok(r.data.modules.combat.adapterPoint);
    assert.ok(r.data.modules.director.adapterPoint);
    assert.equal(r.data.targets.inGame.status, 'unavailable');
    assert.ok(r.data.statuses.preview && r.data.statuses.exported && r.data.statuses.unavailable);
    assert.equal(r.data.inputs.ts.trustedRoots.length, 0);
  });
  test('schema 与 examples 自描述', () => {
    assert.ok(tool(ws, 'schema').data.topics.includes('project'));
    assert.equal(tool(ws, 'schema', { topic: 'project' }).data.content.schema.properties.format.const, 'tickstage.project');
    const ex = tool(ws, 'examples').data.examples;
    assert.ok(ex.length >= 1);
    assert.ok(tool(ws, 'examples', { name: ex[0].name }).data.files['tickstage.project.json']);
  });
  test('参数校验：未知参数与缺参在 handler 之前被拒', () => {
    const r = tool(ws, 'render', { project: P, bogus: 1 });
    assert.equal(r.exitCode, 2);
    assert.equal(r.data.errors[0].code, 'invalid_argument');
  });
});

describe('写入边界', () => {
  test('不能越出项目、不能写产物目录、不能写 ts、不能覆盖非空目录', () => {
    assert.equal(T('write_file', { path: '../evil.json', content: '{}' }).data.errors[0].code, 'path_outside_project');
    assert.equal(T('write_file', { path: 'out/x.json', content: '{}' }).data.errors[0].code, 'path_reserved');
    assert.equal(T('write_file', { path: '.studio-agent/x.json', content: '{}' }).data.errors[0].code, 'path_reserved');
    assert.equal(T('write_file', { path: 'evil.ts', content: '' }).data.errors[0].code, 'write_denied');
    assert.equal(T('write_file', { path: 'run.sh', content: '' }).data.errors[0].code, 'write_denied');
    assert.equal(tool(ws, 'create_project', { dir: P }).data.errors[0].code, 'dir_not_empty');
    assert.equal(tool(ws, 'create_project', { dir: '/' }).data.errors[0].code, 'outside_workspace');
  });
});

describe('patch_json 与变体隔离', () => {
  test('remove 数组下标非数字或越界：报错且文件不变', () => {
    const f = path.join(ws, P, 'scene/embers.json');
    const before = readFileSync(f, 'utf8');
    for (const idx of ['x', '99']) {
      const r = T('patch_json', { file: 'scene/embers.json', ops: [{ op: 'remove', pointer: `/emitters/${idx}` }] });
      assert.equal(r.exitCode, 1, idx);
      assert.equal(r.data.errors[0].code, 'patch_failed');
    }
    assert.equal(readFileSync(f, 'utf8'), before);
  });
  test('同一次调用里各变体的 set 互不串改（回归：共享对象被改写）', () => {
    const v = T('validate', { variants: '*', shots: 'front' });
    const sky = Object.fromEntries(v.data.targets.map((t: any) => {
      const scene = JSON.parse(readFileSync(path.join(ws, P, t.sceneFile), 'utf8'));
      return [t.variant, JSON.stringify(scene.environment.sky)];
    }));
    const base = JSON.stringify(JSON.parse(readFileSync(path.join(ws, P, 'scene/base.json'), 'utf8')).environment.sky);
    assert.notEqual(sky.dusk, base, 'dusk 改了天空色');
    assert.equal(sky.default, base);
    assert.equal(sky.storm, base, 'storm 不应继承 dusk 的 set');
  });
});

describe('错误定位与修复', () => {
  test('片段里的越界、拼写、缺字段 → 文件:行 + 字段 + tick + 可调用 fix；应用后通过', () => {
    const f = path.join(ws, P, 'scene/bad.json');
    writeFileSync(f, JSON.stringify({ emitters: [{ id: 'oops', kind: 'ring', start: 30, end: 150, position: [0, 2, 0], color: [1, 1, 1], count: 2, radius: 1, speed: 0.1, lifetme: 20, size: 0.1, gravity: 0 }] }, null, 2));
    T('patch_json', { file: 'tickstage.project.json', ops: [{ op: 'append', pointer: '/fx/lantern-orbit/include', value: 'scene/bad.json' }] });
    const v = T('validate');
    assert.equal(v.exitCode, 1);
    const byCode = Object.fromEntries(v.data.diagnostics.map((d: any) => [d.code, d]));
    assert.equal(byCode.out_of_range.source.file, 'scene/bad.json');
    assert.equal(byCode.out_of_range.source.pointer, '/emitters/0/end');
    assert.ok(byCode.out_of_range.source.line > 1);
    assert.equal(byCode.out_of_range.tick, 150);
    assert.equal(byCode.unknown_field.fix.args.ops[1].pointer, '/emitters/0/lifetime');
    assert.equal(byCode.missing_field.fix, undefined, '缺字段由拼写引起时只保留改名修复');
    for (const d of v.data.diagnostics) if (d.fix) assert.equal(tool(ws, d.fix.tool, d.fix.args).exitCode, 0);
    const v2 = T('validate');
    assert.equal(v2.exitCode, 0, JSON.stringify(v2.data.diagnostics));
    T('patch_json', { file: 'tickstage.project.json', ops: [{ op: 'remove', pointer: '/fx/lantern-orbit/include/2' }] });
  });

  test('JSON 语法错误给出行列；变体 set 的错误定位到清单里的那条覆盖', () => {
    const f = path.join(ws, P, 'cameras/front.json');
    const good = readFileSync(f, 'utf8');
    writeFileSync(f, '{ "eye": [0, 4, 10],\n  "target": [0, 2, 0]\n  "fov": 50 }');
    const v = T('validate');
    const d = v.data.diagnostics.find((x: any) => x.code === 'json_syntax');
    assert.equal(d.source.file, 'cameras/front.json');
    assert.equal(d.source.line, 3);
    writeFileSync(f, good);
    T('patch_json', { file: 'tickstage.project.json', ops: [{ op: 'set', pointer: '/preview/fxVariants/dusk/set/~1emitters~1@embers~1count', value: 5000 }] });
    const v2 = T('validate', { variants: 'dusk' });
    const e = v2.data.diagnostics.find((x: any) => x.code === 'out_of_range');
    assert.equal(e.source.file, 'tickstage.project.json');
    assert.equal(e.source.pointer, '/preview/fxVariants/dusk/set/~1emitters~1@embers~1count');
    assert.equal(e.fix.args.ops[0].value, 1000);
    assert.equal(tool(ws, e.fix.tool, e.fix.args).exitCode, 0);
    T('patch_json', { file: 'tickstage.project.json', ops: [{ op: 'remove', pointer: '/preview/fxVariants/dusk/set/~1emitters~1@embers~1count' }] });
    assert.equal(T('validate', { variants: '*' }).exitCode, 0);
  });

  test('清单 schema 错误定位到字段', () => {
    const f = path.join(ws, P, 'tickstage.project.json');
    const good = readFileSync(f, 'utf8');
    const m = JSON.parse(good);
    m.preview.outputs.draft.fsp = 20;
    writeFileSync(f, JSON.stringify(m, null, 2));
    const v = T('validate');
    assert.equal(v.exitCode, 1);
    const e = v.data.errors[0].errors[0];
    assert.equal(e.code, 'unknown_field');
    assert.equal(e.pointer, '/preview/outputs/draft/fsp');
    assert.ok(e.line > 1);
    writeFileSync(f, good);
  });
});

describe('渲染与缓存', { skip: !canRender && '缺 studio 或 ffmpeg' }, () => {
  let firstIds: Record<string, string> = {};
  let firstHashes: Record<string, string> = {};

  test('批量 变体×机位：首跑全部渲染，重跑全部命中，源文件不变', () => {
    const before = sourceHashes(path.join(ws, P));
    const r1 = T('render', { variants: '*', shots: '*' });
    assert.equal(r1.exitCode, 0, JSON.stringify(r1.data.diagnostics));
    assert.equal(r1.data.items.length, 6);
    assert.ok(r1.data.items.every((x: any) => x.cache === 'miss' && x.status === 'preview'));
    for (const x of r1.data.items) {
      firstIds[x.target] = x.versionId;
      assert.ok(existsSync(path.join(ws, P, x.artifacts.preview)));
      assert.ok(existsSync(path.join(ws, P, x.artifacts.cover)));
      firstHashes[x.versionId] = dirHash(path.join(ws, P, 'out/versions', x.versionId));
    }
    const r2 = T('render', { variants: '*', shots: '*' });
    assert.ok(r2.data.items.every((x: any) => x.cache === 'hit'));
    assert.deepEqual(r2.data.stages.byStage.render, { hit: 6, miss: 0, always: 0 });
    assert.deepEqual(sourceHashes(path.join(ws, P)), before, '渲染不改源文件');
  });

  test('只换机位：内容与仿真统计命中，只重渲该机位', () => {
    T('patch_json', { file: 'cameras/orbit.json', ops: [{ op: 'set', pointer: '/keyframes/1/fov', value: 40 }] });
    const r = T('render', { variants: '*', shots: '*' });
    const c = cacheOf(r.data.items);
    for (const v of ['default', 'dusk', 'storm']) {
      assert.equal(c[`${v}.front.draft`], 'hit');
      assert.equal(c[`${v}.orbit.draft`], 'miss');
    }
    assert.equal(r.data.stages.byStage.content.miss, 0);
    const s = T('validate', { variants: '*', shots: 'orbit' });
    assert.equal(s.data.stages.byStage.stats.miss, 0, '仿真统计不含相机，应命中');
  });

  test('只换输出格式：只重渲，不重跑内容与校验', () => {
    T('patch_json', { file: 'tickstage.project.json', ops: [{ op: 'set', pointer: '/preview/outputs/draft/size', value: '480x270' }] });
    const r = T('render', { variants: '*', shots: 'front' });
    assert.ok(r.data.items.every((x: any) => x.cache === 'miss'));
    assert.equal(r.data.stages.byStage.content.miss, 0);
    assert.equal(r.data.stages.byStage.validate.miss, 0);
    T('patch_json', { file: 'tickstage.project.json', ops: [{ op: 'set', pointer: '/preview/outputs/draft/size', value: '640x360' }] });
    const back = T('render', { variants: '*', shots: 'front' });
    assert.ok(back.data.items.every((x: any) => x.cache === 'hit'), '改回原设置后命中原来的版本');
  });

  test('修改单个依赖（storm 独有片段）：只重渲 storm；旧版本目录逐字节不变', () => {
    T('patch_json', { file: 'variants/storm-spiral.json', ops: [{ op: 'set', pointer: '/emitters/@storm-spiral/count', value: 7 }] });
    const r = T('render', { variants: '*', shots: 'front' });
    const c = cacheOf(r.data.items);
    assert.deepEqual(c, { 'default.front.draft': 'hit', 'dusk.front.draft': 'hit', 'storm.front.draft': 'miss' });
    assert.deepEqual(r.data.stages.byStage.content, { hit: 2, miss: 1, always: 0 });
    for (const [id, h] of Object.entries(firstHashes)) assert.equal(dirHash(path.join(ws, P, 'out/versions', id)), h, `${id} 不应被改动`);
  });

  test('修改共享片段：所有变体重跑', () => {
    T('patch_json', { file: 'scene/pulse.json', ops: [{ op: 'set', pointer: '/emitters/0/count', value: 40 }] });
    const r = T('render', { variants: '*', shots: 'front' });
    assert.ok(r.data.items.every((x: any) => x.cache === 'miss'));
    assert.equal(r.data.stages.byStage.content.miss, 3);
  });

  test('frames 逐帧缓存；range 片段帧数正确', () => {
    const f1 = T('render', { mode: 'frames', ticks: [0, '50%'] });
    assert.deepEqual(f1.data.items[0].frames.map((x: any) => x.cache), ['miss', 'miss']);
    const f2 = T('render', { mode: 'frames', ticks: ['50%', 'end'] });
    assert.deepEqual(f2.data.items[0].frames.map((x: any) => x.cache), ['hit', 'miss']);
    const c = T('render', { mode: 'range', from: '1s', to: '2s' });
    assert.equal(c.exitCode, 0);
    assert.equal(c.data.items[0].range.frames, 21);
    assert.ok(existsSync(path.join(ws, P, c.data.items[0].clip)));
  });

  test('report / compare / select', () => {
    const vs = T('versions').data.versions;
    const a = vs.find((v: any) => v.variant === 'default' && v.shot === 'front').versionId;
    const b = vs.find((v: any) => v.variant === 'storm' && v.shot === 'front').versionId;
    const rep = T('report', { version: a, keyframes: true });
    assert.equal(rep.data.status, 'preview');
    assert.equal(rep.data.levels.inGameVerified, false);
    assert.ok(rep.data.keyframes.length >= 1 && rep.data.keyframes.every((k: any) => existsSync(path.join(ws, P, k.file))));
    const cmp = T('compare', { project: P, a, b });
    assert.equal(cmp.exitCode, 0);
    assert.equal(cmp.data.pixel.length, 3);
    assert.ok(cmp.data.sceneDiff.count > 0);
    assert.ok(existsSync(path.join(ws, P, cmp.data.pixel[0].heatmap)));
    const same = T('compare', { a, b: a, ticks: [10] });
    assert.equal(same.data.pixel[0].identical, true);
    assert.equal(T('select', { version: b }).data.selected, b);
  });

  test('导出：blocked → 显式确认 → exported → 复核；换机位后导出命中；篡改后复核失败', { skip: !canExport && '缺 studio-fx' }, () => {
    const e1 = T('export', { version: 'selected' });
    assert.equal(e1.data.status, 'blocked');
    assert.equal(e1.exitCode, 1);
    const tpl = structuredClone(e1.data.acceptTemplate.args);
    const placeholder = tool(ws, 'patch_json', tpl);
    assert.equal(placeholder.exitCode, 0);
    assert.equal(T('export', { version: 'selected' }).data.errors[0].code, 'manifest_invalid', '占位理由不能通过');
    for (const a of tpl.ops[0].value) a.reason = '测试：原版近似即可';
    tool(ws, 'patch_json', tpl);
    const e2 = T('export', { version: 'selected' });
    assert.equal(e2.data.status, 'exported', JSON.stringify(e2.data));
    assert.equal(e2.data.delivery.levels.inGameVerified, false);
    const v = T('verify_package', { package: e2.data.package });
    assert.equal(v.data.ok, true);
    T('patch_json', { file: 'cameras/front.json', ops: [{ op: 'set', pointer: '/eye', value: [3, 5, 9] }] });
    const e3 = T('export', { variant: 'storm' });
    assert.equal(e3.data.cache, 'hit');
    assert.equal(e3.data.package, e2.data.package);
    const zip = path.join(ws, P, e2.data.package, 'package/resourcepack.zip');
    writeFileSync(zip, Buffer.concat([readFileSync(zip), Buffer.from('x')]));
    const bad = T('verify_package', { package: e2.data.package });
    assert.equal(bad.data.ok, false);
    assert.ok(bad.data.diagnostics.some((d: any) => d.code === 'hash_mismatch'));
    // 缓存命中前会复算哈希：被改动的包不会再被当作 exported 返回
    const e4 = T('export', { variant: 'storm' });
    assert.equal(e4.data.status, 'exported');
    assert.equal(e4.data.cache, 'miss');
    assert.ok(e4.data.diagnostics.some((d: any) => d.code === 'cache_damaged'));
    assert.equal(T('verify_package', { package: e4.data.package }).data.ok, true);
    assert.ok(readdirSync(path.join(ws, P, 'out/packages')).some((n) => n.includes('.damaged-')), '被改动的包移到旁边保留');
  });

  test('渲染缓存命中前核对产物：视频被改 → 重新渲染同一版本，旧目录保留', () => {
    T('render', { variants: 'default', shots: 'orbit' });
    const r1 = T('render', { variants: 'default', shots: 'orbit' });
    assert.equal(r1.data.items[0].cache, 'hit');
    const video = path.join(ws, P, r1.data.items[0].artifacts.preview);
    writeFileSync(video, Buffer.from('broken'));
    const r2 = T('render', { variants: 'default', shots: 'orbit' });
    assert.equal(r2.data.items[0].cache, 'miss');
    assert.equal(r2.data.items[0].versionId, r1.data.items[0].versionId);
    assert.ok(r2.data.diagnostics.some((d: any) => d.code === 'cache_damaged'), JSON.stringify(r2.data.diagnostics));
    assert.notEqual(readFileSync(video, 'utf8').slice(0, 6), 'broken');
    assert.equal(T('render', { variants: 'default', shots: 'orbit' }).data.items[0].cache, 'hit');
    assert.equal(T('versions').data.versions.filter((v: any) => v.versionId === r1.data.items[0].versionId).length, 1);
  });

  test('后端工具版本进入缓存键：换一个（行为相同、哈希不同的）studio 可执行文件 → 校验与渲染键全部变化', () => {
    // 包装真实配置的 studio（STUDIO_BIN / CARGO_TARGET_DIR / STUDIO_ROOT 解析结果），不假定 target/ 在仓库里
    const real = path.resolve(backendPaths.studio);
    assert.ok(existsSync(real), `配置的 studio 不存在：${real}`);
    const wrapper = path.join(ws, 'studio-wrapper.sh');
    writeFileSync(wrapper, `#!/bin/sh\n# wrapper\nexec ${JSON.stringify(real)} "$@"\n`);
    chmodSync(wrapper, 0o755);
    const cli = (env: Record<string, string>, args: string[]) => {
      const r = spawnSync(process.execPath, [path.join(AGENT, 'src/cli.ts'), ...args], { cwd: ws, encoding: 'utf8', env: { ...process.env, ...env } });
      return JSON.parse(r.stdout);
    };
    T('render', { variants: 'default', shots: 'front' });
    const args = ['render', '--project', P, '--variants', 'default', '--shots', 'front', '--dryRun', 'true'];
    const a = cli({}, args);
    const b = cli({ STUDIO_BIN: wrapper }, args);
    assert.ok(a.items?.[0] && b.items?.[0], JSON.stringify({ a, b }).slice(0, 1500));
    assert.equal(a.items[0].wouldRender, false, JSON.stringify(a.items[0]));
    assert.equal(b.stages.byStage.validate.miss, 1, JSON.stringify(b.stages));
    assert.equal(b.stages.byStage.content.hit, 1, '内容组装不依赖 studio 二进制');
    assert.notEqual(b.items[0].versionId, a.items[0].versionId);
    assert.equal(b.items[0].wouldRender, true);
  });

  test('纯粒子场景导出后核对每个发射帧，真正的空场景仍然失败', { skip: !canExport && '缺 studio-fx' }, () => {
    // 独立工程，避免依赖前一个测试留下的导出确认或粒子数。
    const w = tmpWorkspace();
    assert.equal(tool(w, 'create_project', { dir: P }).exitCode, 0);
    const call = (name: string, args: Record<string, unknown>) => tool(w, name, { project: P, ...args });
    const remove = ['/displays/@lantern', '/emitters/@halo'];
    assert.equal(call('patch_json', { file: 'tickstage.project.json', ops: [
      { op: 'set', pointer: '/preview/fxVariants/bare', value: { remove } },
      { op: 'set', pointer: '/preview/fxVariants/empty', value: { remove: [...remove, '/emitters/@embers', '/emitters/@pulse'] } },
    ] }).exitCode, 0);
    const first = call('export', { variant: 'bare' });
    assert.equal(first.data.status, 'blocked', JSON.stringify(first.data));
    const ack = structuredClone(first.data.acceptTemplate.args);
    for (const a of ack.ops[0].value) a.reason = '本例仅验证原版粒子的发射时间与数量，允许客户端决定轨迹和寿命';
    assert.equal(tool(w, 'patch_json', ack).exitCode, 0);
    const e = call('export', { variant: 'bare' });
    assert.equal(e.exitCode, 0, JSON.stringify(e.data));
    assert.equal(e.data.status, 'exported');
    assert.deepEqual(e.data.delivery.levels, { validated: true, exported: true, packageVerified: true, inGameVerified: false });
    const dir = path.join(w, P, e.data.package, 'package');
    const manifest = JSON.parse(readFileSync(path.join(dir, 'manifest.json'), 'utf8'));
    assert.equal(manifest.effects.length, 1);
    const fxp = JSON.parse(readFileSync(path.join(dir, manifest.effects[0].playback.path), 'utf8'));
    assert.deepEqual(fxp.models, []);
    assert.deepEqual(fxp.entities, []);
    assert.equal(fxp.resourcePack.sha256, manifest.resourcePack.sha256);
    assert.deepEqual(fxp.timeline.map((frame: any) => frame.tick), Array.from({ length: 106 }, (_, i) => i + 4));
    for (const { tick, ops } of fxp.timeline) {
      const pulse = tick >= 60 && tick < 63;
      assert.equal(ops.length, pulse ? 49 : 1, 'tick ' + tick);
      assert.ok(ops.every((o: any) => o.op === 'particle' && o.particle === 'minecraft:dust_color_transition'));
      assert.equal(ops.filter((o: any) => o.count === 3).length, 1);
      assert.equal(ops.filter((o: any) => o.count === 1).length, pulse ? 48 : 0);
    }
    assert.equal(call('verify_package', { package: e.data.package }).data.ok, true);
    const empty = call('export', { variant: 'empty' });
    assert.equal(empty.exitCode, 1);
    assert.equal(empty.data.status, 'invalid');
    assert.ok(empty.data.diagnostics.some((d: any) => d.code === 'scene_empty'), JSON.stringify(empty.data.diagnostics));
    assert.ok(!empty.data.package);
  });
});

describe('x-layers 依赖进入缓存键', { skip: !canRender && '缺 studio' }, () => {
  test('改分层引用的文件（场景字节不变）→ inputsSha256 变化 → 渲染键变化', (t) => {
    const w = tmpWorkspace();
    assert.equal(tool(w, 'create_project', { dir: 'lp' }).exitCode, 0);
    const assets = path.join(w, 'lp/assets');
    mkdirSync(assets);
    const fxDir = path.join(STUDIO, 'examples/item-fx');
    cpSync(path.join(fxDir, 'crystal_ripple_pack'), path.join(assets, 'pack'), { recursive: true });
    cpSync(path.join(fxDir, 'crystal_ripple.timeline.json'), path.join(assets, 'ripple.timeline.json'));
    tool(w, 'patch_json', { project: 'lp', file: 'scene/base.json', ops: [{ op: 'set', pointer: '/x-layers', value: [{ kind: 'item-fx', id: 'ripple', pack: '../assets/pack', timeline: '../assets/ripple.timeline.json' }] }] });
    const v1 = tool(w, 'validate', { project: 'lp' });
    if (v1.exitCode !== 0) {
      // 分层接口仍在上游开发中：后端不认识时如实跳过
      t.skip(`后端不接受该分层：${JSON.stringify(v1.data.diagnostics?.[0] ?? v1.data.errors)}`);
      return;
    }
    assert.equal(v1.data.stages.byStage.validate.always, 1, '含分层时每次都由后端重新哈希依赖');
    const d1 = tool(w, 'render', { project: 'lp', dryRun: true }).data.items[0];
    const rendered = tool(w, 'render', { project: 'lp' });
    assert.equal(rendered.exitCode, 0, JSON.stringify(rendered.data.diagnostics));
    assert.equal(rendered.data.items[0].versionId, d1.versionId);
    const rec = JSON.parse(readFileSync(path.join(w, 'lp/out/versions', d1.versionId, 'version.json'), 'utf8'));
    assert.ok(rec.portable && existsSync(path.join(w, 'lp', rec.portable.manifest)), '含分层时记录后端生成的便携包');
    const tl = path.join(assets, 'ripple.timeline.json');
    const j = JSON.parse(readFileSync(tl, 'utf8'));
    j.entities[0].lifetime = (j.entities[0].lifetime ?? 6) + 1;
    writeFileSync(tl, JSON.stringify(j, null, 2));
    const v2 = tool(w, 'validate', { project: 'lp' });
    assert.equal(v2.data.targets[0].sceneSha256, v1.data.targets[0].sceneSha256, '场景字节不变');
    assert.notEqual(v2.data.targets[0].inputsSha256, v1.data.targets[0].inputsSha256);
    assert.equal(v2.data.stages.byStage.content.hit, 1);
    const d2 = tool(w, 'render', { project: 'lp', dryRun: true }).data.items[0];
    assert.notEqual(d2.versionId, d1.versionId);
    assert.equal(d2.wouldRender, true);
    // 旧版本的依赖已变：不能再用新依赖为它补渲关键帧
    const stale = tool(w, 'report', { project: 'lp', version: d1.versionId, keyframes: true });
    assert.equal(stale.data.errors?.[0]?.code, 'stale_dependencies', JSON.stringify(stale.data));
    assert.equal(tool(w, 'report', { project: 'lp', version: d1.versionId }).exitCode, 0, '不补帧时仍可读已有产物');
    if (!canExport) return;
    // 后端自报 item-fx 可导出：未确认近似项时 blocked，模板里是 item_fx.* 而不是 layer omit，不会静默丢掉
    const e1 = tool(w, 'export', { project: 'lp' });
    assert.equal(e1.data.status, 'blocked');
    assert.ok(!e1.data.diagnostics.some((d: any) => d.code === 'layer_not_exportable'), JSON.stringify(e1.data.diagnostics));
    assert.ok(e1.data.blocked.some((b: any) => b.feature.startsWith('item_fx.')));
    assert.ok(!e1.data.blocked.some((b: any) => b.feature === 'layer.item_fx'), '可导出的分层不要求 omit');
    const tpl = structuredClone(e1.data.acceptTemplate.args);
    for (const a of tpl.ops[0].value) a.reason = '测试：交付只要粒子部分';
    tool(w, 'patch_json', tpl);
    const e2 = tool(w, 'export', { project: 'lp' });
    assert.equal(e2.data.status, 'exported', JSON.stringify(e2.data.diagnostics));
    assert.ok(!e2.data.delivery.notExported.some((x: any) => x.what.includes('item-fx')), '分层已进包，不能写成省略');
    const ripple = e2.data.contents.layers.find((l: any) => l.kind === 'item-fx');
    assert.ok(ripple && ripple.decision !== 'omitted' && ripple.entities.length > 0, JSON.stringify(e2.data.contents));
    assert.ok(e2.data.diagnostics.find((d: any) => d.code === 'export_contents').layers.some((l: any) => l.decision !== 'omitted'));
    assert.equal(tool(w, 'verify_package', { project: 'lp', package: e2.data.package }).data.ok, true);
  });
});

describe('可信 TS 边界', () => {
  function tsProject(w: string): void {
    const d = path.join(w, 'tsp');
    mkdirSync(d, { recursive: true });
    const sdk = path.join(STUDIO, 'sdk/src/index.ts');
    writeFileSync(path.join(d, 'effect.ts'), `import { defineEffect, param } from ${JSON.stringify(sdk)};
export default defineEffect({
  id: 'tsp', title: 'ts 测试', durationTicks: 40,
  params: { n: param.int(4, 1, 20, '数量') },
  build(s, p) {
    s.camera({ eye: [0, 3, 8], target: [0, 1, 0], fov: 55 });
    s.environment({ sky: [0.4, 0.5, 0.7], ground: [0.3, 0.3, 0.3] });
    s.ring({ start: 0, end: 30, position: [0, 1, 0], count: p.n, color: [1, 0.8, 0.3] });
  },
});
`);
    writeFileSync(path.join(d, 'cam2.json'), JSON.stringify({ eye: [4, 3, 6], target: [0, 1, 0], fov: 50 }));
    writeFileSync(path.join(d, 'tickstage.project.json'), JSON.stringify({
      format: 'tickstage.project', version: 1, id: 'tsp', title: 'ts', namespace: 'tsp', packageVersion: '1.0.0', minecraft: '1.21.11',
      fx: { tsp: { kind: 'script', script: 'effect.ts' } },
      preview: { fxVariants: { default: {}, many: { params: { n: 12 } } }, shots: { script: 'source', side: 'cam2.json' }, outputs: { draft: { size: '320x180', fps: 10, msaa: 1 } } },
    }, null, 2));
  }

  test('未授信：脚本不运行，报 script_untrusted', () => {
    const w = tmpWorkspace();
    tsProject(w);
    const v = tool(w, 'validate', { project: 'tsp' });
    assert.equal(v.exitCode, 1);
    assert.equal(v.data.diagnostics[0].code, 'script_untrusted');
    assert.equal(v.data.stages.events[0].detail, 'untrusted');
  });

  test('授信目录内：脚本构建；换机位不重跑脚本', { skip: !canRender && '缺 studio' }, () => {
    const w = tmpWorkspace();
    tsProject(w);
    const v = tool(w, 'validate', { project: 'tsp', variants: '*', shots: '*' }, [w]);
    assert.equal(v.exitCode, 0, JSON.stringify(v.data.diagnostics));
    assert.deepEqual(v.data.stages.byStage.content, { hit: 0, miss: 2, always: 0 });
    const v2 = tool(w, 'validate', { project: 'tsp', variants: '*', shots: 'side' }, [w]);
    assert.deepEqual(v2.data.stages.byStage.content, { hit: 2, miss: 0, always: 0 });
  });
});
