import assert from 'node:assert/strict';
import { spawn, spawnSync } from 'node:child_process';
import { cpSync, existsSync, mkdirSync, readFileSync, renameSync, symlinkSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import { createInterface } from 'node:readline';
import { test } from 'node:test';
import { AGENT, STUDIO, openMcp, tmpWorkspace, tool } from './helpers.ts';
import { readPng } from '../src/png.ts';

function fixture() {
  const root = tmpWorkspace('content-');
  cpSync(path.join(STUDIO, 'examples/content/forge'), root, {
    recursive: true, filter: f => path.basename(f) !== 'out',
  });
  return root;
}
const json = (file: string) => JSON.parse(readFileSync(file, 'utf8'));

test('content_schema guide needs no installed project or source checkout in the workspace', () => {
  const root = tmpWorkspace();
  const { files, state } = tool(root, 'content_schema', { topic: 'guide' }).data;
  for (const [file, content] of Object.entries<string>(files)) {
    const dest = path.join(root, file);
    mkdirSync(path.dirname(dest), { recursive: true });
    writeFileSync(dest, content);
  }
  const { data } = tool(root, 'content_build', { project: '.', preview: { state } });
  assert.ok(data.ok, JSON.stringify(data));
  assert.ok(existsSync(path.join(root, data.image)));
  assert.ok(existsSync(path.join(root, data.files[0])));
});

test('content tools discover the actual compiler and inspect stable node coordinates', () => {
  const root = fixture();
  const schema = tool(root, 'content_schema', { component: 'Button' }).data;
  assert.deepEqual(Object.keys(schema.components), ['Button']);
  assert.ok(schema.components.Button.includes('@click'));
  assert.ok(schema.css.properties.includes('gap'));
  assert.equal(tool(root, 'content_check', { project: '.' }).exitCode, 0);
  const { data } = tool(root, 'content_inspect', { project: '.', screen: 'forge.main' });
  assert.equal(data.ok, true, JSON.stringify(data));
  assert.equal(data.sourceMap.upgrade.file, 'src/screens/Forge.tick');
  assert.equal(data.provider.states.canUpgrade, 'boolean');
  assert.equal(data.screen.widgets.find((w: any) => w.id === 'upgrade').action, 'forge.upgrade');
  assert.deepEqual(data.screen.slots.map((s: any) => s.x), [71, 177]);
  assert.equal(existsSync(path.join(root, 'out')), false);
});

test('starlight variant changes only authoring files and keeps the same server action', () => {
  const root = fixture();
  const result = spawnSync('git', ['apply', 'variants/starlight.patch'], { cwd: root, encoding: 'utf8',
    env: { ...process.env, GIT_CEILING_DIRECTORIES: path.dirname(root) } });
  assert.equal(result.status, 0, result.stderr);
  const { data } = tool(root, 'content_inspect', { project: '.' });
  assert.equal(data.screen.title, '星辉锻造台');
  const upgrade = data.screen.widgets.find((w: any) => w.id === 'upgrade');
  assert.deepEqual([upgrade.x, upgrade.color, upgrade.action], [12, '#60D5EA', 'forge.upgrade']);
});

test('content_build checks all screens before emitting and isolates old output sets', () => {
  const root = fixture();
  const build = () => tool(root, 'content_build', { project: '.' }).data;
  const src = path.join(root, 'src/screens/Forge.tick');
  const extra = path.join(root, 'src/screens/Secondary.tick');
  cpSync(src, extra);
  assert.equal(build().diagnostics[0].code, 'DUPLICATE_SCREEN');
  assert.equal(existsSync(path.join(root, 'out')), false);
  writeFileSync(extra, readFileSync(src, 'utf8').replace('forge.main', 'forge.other'));
  const both = build();
  assert.equal(both.files.length, 2);
  assert.equal(tool(root, 'content_inspect', { project: '.' }).data.errors[0].code, 'select_screen');
  renameSync(extra, extra + '.disabled');
  const one = build();
  assert.notEqual(one.revision, both.revision);
  assert.equal(one.files.length, 1);
  assert.deepEqual(build(), one);
  const built = json(path.join(root, one.files[0]));
  assert.equal(built.id, 'forge.main');
  assert.ok(!Object.hasOwn(built, 'sourceMap'));
  assert.deepEqual(built, tool(root, 'content_inspect', { project: '.' }).data.screen);
});

test('content_preview rejects invalid state and changes pixels and bindings between states', () => {
  const root = fixture();
  const preview = (state: unknown) => tool(root, 'content_preview', { project: '.', state });
  const ready = json(path.join(root, 'tests/ready.json')).state;
  for (const state of [{}, { ...ready, canUpgrade: 1 }, { ...ready, unknown: true }, { ...ready, progress: 2 }]) {
    assert.equal(preview(state).data.errors[0].code, 'invalid_preview_state');
  }
  const a = preview(ready);
  const b = preview(json(path.join(root, 'tests/forged.json')).state);
  assert.equal(a.data.inGameVerified, false);
  assert.notDeepEqual(a.imageBytes, b.imageBytes);
  assert.equal(readPng(path.join(root, a.data.image)).width, 264 * 3);
  assert.equal(b.data.screen.widgets.find((w: any) => w.id === 'upgrade').enabled, false);
  assert.equal(b.data.screen.widgets.find((w: any) => w.id === 'status').text, 'MYTHIC +16');
  assert.equal(b.data.screen.widgets.find((w: any) => w.id === 'charge').progress, 1);
});

test('workspace output and indirect entry links cannot reach another project', () => {
  const root = fixture(), target = tmpWorkspace();
  symlinkSync(target, path.join(root, 'src/screens/linked'));
  assert.equal(tool(root, 'content_build', { project: '.' }).data.errors[0].code, 'unsafe_entry');
  symlinkSync(target, path.join(root, 'out'));
  assert.equal(tool(root, 'content_build', { project: '.' }).data.errors[0].code, 'unsafe_output');
});

test('CLI and stdio MCP expose the same compiled layout and PNG', async t => {
  const root = fixture();
  const { client } = await openMcp(t, { root, cwd: AGENT });
  const args = { project: '.', ...json(path.join(root, 'tests/ready.json')) };
  const result: any = await client.callTool({ name: 'content_preview', arguments: args });
  assert.equal(result.isError, false, JSON.stringify(result.structuredContent));
  const cli = spawnSync(process.execPath, [path.join(AGENT, 'src/cli.ts'), 'content_preview', '--project', '.', '--input', 'tests/ready.json'],
    { cwd: root, encoding: 'utf8', timeout: 30000 });
  assert.equal(cli.status, 0, cli.stderr);
  assert.deepEqual(JSON.parse(cli.stdout), result.structuredContent);
  assert.equal(result.content[1].type, 'image');
  assert.deepEqual(Buffer.from(result.content[1].data, 'base64'), readFileSync(path.join(root, result.structuredContent.image)));
});

test('local watcher preserves current.json through a broken edit and recovers on save', { timeout: 30000 }, async t => {
  const root = fixture();
  const child = spawn(process.execPath, [path.join(AGENT, 'src/content-dev.ts'), '--state-file', 'tests/ready.json'],
    { cwd: root, stdio: ['ignore', 'pipe', 'inherit'] });
  const lines = createInterface({ input: child.stdout });
  t.after(() => { lines.close(); child.kill(); });
  const it = lines[Symbol.asyncIterator]();
  const next = async () => JSON.parse((await it.next()).value);
  const file = path.join(root, 'out/content-dev/current.json');
  const css = path.join(root, 'src/themes/forge.css');
  const src = readFileSync(css, 'utf8');
  const first = await next();
  assert.ok(first.ok, JSON.stringify(first));
  writeFileSync(css, src + '\n#upgrade { bad: 1; }');
  assert.equal((await next()).ok, false);
  assert.deepEqual(json(file), first);
  writeFileSync(css, src.replace('#FFCC66', '#C0FFEE'));
  const fixed = await next();
  assert.ok(fixed.ok, JSON.stringify(fixed));
  assert.notEqual(fixed.revision, first.revision);
  assert.notEqual(fixed.image, first.image);
  assert.deepEqual(json(file), fixed);
});

test('rich preview uses local PNGs, clips scroll children, and skips linked textures', () => {
  const root = tmpWorkspace('armory-');
  cpSync(path.join(STUDIO,'examples/content/armory'),root,{recursive:true,filter:f=>path.basename(f)!=='out'});
  const schema = tool(root,'content_schema',{}).data;
  assert.deepEqual(schema.versions,[1,2]);
  assert.ok(schema.components.TextInput.includes('max-length'));
  assert.ok(schema.css.selectors.includes(':active'));
  const args = {project:'.',...json(path.join(root,'tests/ready.json'))};
  const render = () => tool(root,'content_preview',args).data;
  const first = render();
  const png = readPng(path.join(root,first.image));
  assert.equal(png.width,first.screen.width*3);
  const pixel = (x:number,y:number) => {
    const i = (y*png.width+x)*12;
    return Array.from(png.rgba.slice(i,i+3));
  };
  assert.ok(pixel(294,58)[0]>220);
  assert.notDeepEqual(pixel(320,184),pixel(320,205));
  const screen = path.join(root,'src/screens/armory.tick');
  const original = readFileSync(screen,'utf8');
  writeFileSync(screen,original.replace('10   Nova','10   Hidden'));
  assert.equal(render().image,first.image);
  writeFileSync(screen,original.replace('01   Aurora','01   Visible'));
  assert.notEqual(render().image,first.image);
  writeFileSync(screen,original);
  const coin = path.join(root,'assets/textures/coin.png');
  renameSync(coin,coin+'.old');
  const missing = render();
  assert.notEqual(missing.image,first.image);
  symlinkSync(coin+'.old',coin);
  assert.equal(render().image,missing.image);
});
