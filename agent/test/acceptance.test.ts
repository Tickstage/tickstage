/** 协议测试。STUDIO_ROOT 强制指向空夹具目录，永远不调用仓库实机脚本。 */
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, renameSync, symlinkSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import { test } from 'node:test';
import { setTimeout as delay } from 'node:timers/promises';
import { Client } from '@modelcontextprotocol/sdk/client/index.js';
import { StdioClientTransport } from '@modelcontextprotocol/sdk/client/stdio.js';
import { AGENT, STUDIO, backendEnv, canExport, dirHash, tool } from './helpers.ts';
import { paths } from '../src/backend.ts';
import { writePng } from '../src/png.ts';

const entry = path.join(AGENT, 'src/acceptance.ts');
const allow = '--allow-final-acceptance';
const mock = `
from pathlib import Path
import hashlib, json, os, sys, time
root = Path(__file__).parent
def arg(name):
    return sys.argv[sys.argv.index("--" + name) + 1]
bundle = Path(arg("bundle"))
offline = Path(arg("offline"))
def digest(p):
    return hashlib.sha256(p.read_bytes()).hexdigest()
identity = dict(manifestSha256=digest(bundle / "manifest.json"))
profile = dict(effect=json.loads((bundle/"manifest.json").read_text())["effects"][0]["id"], size=[320,180],
               offlineReportSha256=digest(offline / "report.json"), layersSha256=digest(offline / "layers.json"),
               frames=[dict(path=f["file"], sha256=digest(offline/f["file"]), tick=f["tick"])
                       for f in json.loads((offline/"report.json").read_text())["render"]["frames"]])
if sys.argv[1] == "check":
    print(json.dumps(dict(ok=True, operation="check", profile=profile, bundle=identity, gameStarted=False)))
    sys.exit(0)
assert sys.argv[1] == "capture" and "--final-acceptance" in sys.argv
assert Path(arg("plugin")) == root.parent.parent / "fixture.jar"
assert Path(arg("paper-runtime")) == Path(arg("client-cache")) == root.parent.parent
out = Path(arg("out"))
out.mkdir()
def publish(name):
    tmp = out / "writing"
    tmp.write_text(json.dumps(doc))
    tmp.replace(out / name)
doc = dict(schemaVersion=1, backend="minecraft-client", runId=out.parent.name, state="capturing", ok=False, frames=[],
           bundle=identity, profile=profile, cleanup=dict(stopped=True),
           runtime=dict(pluginSha256=hashlib.sha256(Path(os.environ["TICKSTAGE_FX_PLUGIN"]).read_bytes()).hexdigest()))
mode = (root / "mode").read_text()
if mode == "missing": sys.exit(1)
for i, tick in enumerate((0, 5.25)):
    name = str(i)+".png"
    data = (root / "fixture.png").read_bytes()
    (out / name).write_bytes(data)
    doc["frames"].append(dict(tick=tick, path=name, sample=dict(runId=doc["runId"]), width=320, height=180, sha256=hashlib.sha256(data).hexdigest()))
    publish("status.json")
    if not i and mode == "hold":
        for _ in range(200):
            if (root / "resume").exists(): break
            time.sleep(.05)
doc.update(state="complete", ok=True)
publish("status.json")
publish("report.json")
review = out / "review"
review.mkdir()
pairs = []
for f, offline_frame in zip(doc["frames"], profile["frames"]):
    (review/f["path"]).write_bytes((root/"pair.png").read_bytes())
    pairs.append(dict(tick=f["tick"], gameSha256=f["sha256"], offlineSha256=offline_frame["sha256"],
                      path=f["path"], sha256=digest(review/f["path"])))
(review / "review.json").write_text(json.dumps(dict(runId=doc["runId"], pairs=pairs, captureReportSha256=digest(out/"report.json"))))
print(json.dumps(doc))
sys.exit(1 if mode == "nonzero" else 0)
`;

test('独立最终验收 CLI / stdio MCP（离线协议替身）', { skip: !canExport || !existsSync(paths.studio), timeout: 90000 }, async t => {
  const out = path.join(STUDIO, 'out');
  mkdirSync(out, { recursive: true });
  const cwd = mkdtempSync(path.join(out, 'acceptance-protocol-'));
  const fake = path.join(cwd, 'fixture-host');
  const scriptDir = path.join(fake, 'delivery/live-preview');
  mkdirSync(scriptDir, { recursive: true });
  const p = path.join(cwd, 'p');
  const plugin = path.join(fake, 'fixture.jar');
  const env = { ...backendEnv(), STUDIO_ROOT: fake, STUDIO_BIN: paths.studio, STUDIO_FX_BIN: paths.studioFx,
    TICKSTAGE_FX_PLUGIN: plugin, TICKSTAGE_PAPER_RUNTIME: fake, TICKSTAGE_CLIENT_CACHE: fake };
  const cli = (...args: string[]) => {
    const r = spawnSync(process.execPath, [entry, ...args], { cwd, env, encoding: 'utf8', timeout: 15000 });
    assert.equal(r.stderr, '');
    return { code: r.status, data: JSON.parse(r.stdout) };
  };
  const mcp = async (enabled: boolean) => {
    const client = new Client({ name: 'acceptance-fixture', version: '1' });
    const transport = new StdioClientTransport({ command: process.execPath, args: [entry, ...(enabled ? [allow] : []), 'mcp'], cwd, env });
    await client.connect(transport);
    t.after(() => client.close());
    return client;
  };
  assert.equal(tool(cwd, 'create_project', { dir: 'p' }).exitCode, 0);
  const blocked = tool(cwd, 'export', { project: 'p' }).data;
  const accepted = blocked.acceptTemplate.args;
  for (const x of accepted.ops[0].value) x.reason = '协议测试夹具允许近似和省略';
  assert.equal(tool(cwd, 'patch_json', accepted).exitCode, 0);
  const pkg = tool(cwd, 'export', { project: 'p' }).data;
  assert.equal(pkg.status, 'exported');
  assert.equal(tool(cwd, 'final_start').data.errors[0].code, 'unknown_tool');
  const off = await mcp(false);
  const on = await mcp(true);
  assert.deepEqual((await off.listTools()).tools.map(t => t.name), ['final_plan', 'final_status']);
  assert.deepEqual((await on.listTools()).tools.map(t => t.name), cli(allow, 'tools').data.tools.map((t: any) => t.name));
  assert.equal((await on.listTools()).tools.find(t => t.name === 'final_start')?.annotations?.idempotentHint, false);
  const call = (name: string, args: any = {}, client = on) => client.callTool({ name, arguments: { project: 'p', ...args } }) as Promise<any>;
  const data = async (name: string, args: any = {}) => (await call(name, args)).structuredContent;
  const offline = path.join(p, 'out/target-preview/lantern_orbit_default');
  mkdirSync(path.join(offline, 'frames'), { recursive: true });
  writeFileSync(path.join(offline, 'layers.json'), '{}');
  const frames = [0, 5.25].map((tick, i) => ({ tick, file: `frames/${i}.png` }));
  const report = JSON.stringify({ render: { frames } });
  writeFileSync(path.join(offline, 'report.json'), report);
  for (const f of frames) writePng(path.join(offline, f.file), { width: 320, height: 180, rgba: new Uint8Array(320 * 180 * 4) });
  const snap = dirHash(p);
  assert.equal(cli('final_plan', '--project', 'p').data.status, 'disabled');
  assert.equal((await call('final_start', {}, off)).structuredContent.errors[0].code, 'unknown_tool');
  assert.equal((await data('final_plan')).status, 'unavailable');
  assert.equal((await data('final_plan', { project: '..' })).errors[0].code, 'outside_workspace');
  for (const args of [{ server: '/' }, { command: 'test' }, { package: 'out/foo' }, { ticks: [5, 2] }, { ticks: [999] }, { size: '1x1' }])
    assert.equal((await data('final_plan', args)).status, 'usage');
  assert.equal((await data('final_status', { runId: '../other' })).status, 'usage');
  writeFileSync(plugin, 'fixture');
  writeFileSync(path.join(scriptDir, 'live.py'), mock);
  writePng(path.join(scriptDir, 'fixture.png'), { width: 320, height: 180, rgba: new Uint8Array(320 * 180 * 4) });
  writePng(path.join(scriptDir, 'pair.png'), { width: 640, height: 212, rgba: new Uint8Array(640 * 212 * 4) });
  const mode = (x: string) => writeFileSync(path.join(scriptDir, 'mode'), x);
  mode('hold');
  const plan = cli(allow, 'final_plan', '--project', 'p').data;
  assert.equal(plan.status, 'planned', JSON.stringify(plan));
  assert.equal(plan.identity.package, pkg.package);
  assert.equal((await data('final_plan', { offline: 'out/../../other' })).errors[0].code, 'unsafe_path');
  writeFileSync(path.join(offline, 'report.json'), report + ' ');
  assert.equal((await data('final_start', plan.startArgs)).errors[0].code, 'stale_plan');
  writeFileSync(path.join(offline, 'report.json'), report);
  writeFileSync(plugin, 'changed');
  assert.equal((await data('final_start', plan.startArgs)).errors[0].code, 'stale_plan');
  writeFileSync(plugin, 'fixture');
  assert.equal(dirHash(p), snap);
  const started = cli(allow, 'final_start', '--json', JSON.stringify(plan.startArgs)).data;
  assert.equal(started.status, 'preparing', JSON.stringify(started));
  const { runId } = started;
  const wait = async (id: string, wanted: string) => {
    for (let i = 0; i < 100; i++) {
      const r = await data('final_status', { runId: id });
      if (r.status === wanted || !r.ok) return r;
      await delay(50);
    }
    assert.fail('测试替身超时');
  };
  const progress = await wait(runId, 'capturing');
  assert.equal(progress.frames.length, 1);
  assert.equal((await data('final_start', plan.startArgs)).status, 'busy');
  writeFileSync(path.join(scriptDir, 'resume'), 'go');
  const complete = await wait(runId, 'complete');
  assert.equal(complete.status, 'complete', JSON.stringify(complete));
  assert.equal(complete.visualReview, 'pending');
  assert.equal(complete.inGameVerified, false);
  assert.deepEqual(complete.frames.map((f: any) => f.tick), [0, 5.25]);
  assert.equal(complete.review.pairs.length, 2);
  assert.equal(complete.review.left, 'offline');
  assert.equal(complete.review.right, 'minecraft-client');
  const beforeRead = dirHash(p);
  const read = await call('final_status', { runId, images: true }, off);
  assert.equal(read.content.filter((x: any) => x.type === 'image').length, 2);
  assert.equal(cli('final_status', '--project', 'p', '--run-id', runId).data.status, 'complete');
  assert.equal(dirHash(p), beforeRead);
  writeFileSync(path.join(offline, 'report.json'), report + ' ');
  assert.equal((await data('final_status', { runId })).errors[0].code, 'stale_capture');
  writeFileSync(path.join(offline, 'report.json'), report);
  writeFileSync(plugin, 'different');
  assert.equal((await data('final_status', { runId })).status, 'invalid');
  writeFileSync(plugin, 'fixture');
  const frame = path.join(p, complete.frames[0].path);
  renameSync(frame, frame + '.old');
  symlinkSync(path.join(scriptDir, 'fixture.png'), frame);
  assert.equal((await data('final_status', { runId, images: true })).errors[0].code, 'unsafe_path');
  renameSync(frame + '.old', frame);
  writeFileSync(frame, 'not PNG');
  assert.equal((await data('final_status', { runId })).errors[0].code, 'invalid_frame');
  for (const x of ['nonzero', 'missing']) {
    mode(x);
    const next = await data('final_start', plan.startArgs);
    assert.notEqual(next.runId, runId);
    assert.equal((await wait(next.runId, 'failed')).status, 'failed');
  }
  const delivery = path.join(p, pkg.package, 'delivery.json');
  const orig = readFileSync(delivery, 'utf8');
  const forged = JSON.parse(orig);
  forged.files[0].path = '../../../../fixture-host/fixture.jar';
  writeFileSync(delivery, JSON.stringify(forged));
  assert.equal((await data('final_plan')).errors[0].code, 'unsafe_path');
  assert.equal((await data('final_status', { runId })).errors[0].code, 'stale_capture');
  writeFileSync(delivery, orig);
  assert.equal(tool(cwd, 'patch_json', { project: 'p', file: 'scene/base.json', ops: [{ op: 'set', pointer: '/seed', value: 999 }] }).exitCode, 0);
  assert.equal((await data('final_start', plan.startArgs)).errors[0].code, 'stale_export');
  assert.equal((await data('final_status', { runId })).errors[0].code, 'stale_export');
  assert.ok(readdirSync(path.join(p, 'out/final-acceptance')).length >= 3);
});
