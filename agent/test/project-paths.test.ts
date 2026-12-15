import assert from 'node:assert/strict';
import { test } from 'node:test';
import { PROJECT_SCHEMA } from '../src/project.ts';
import { tmpWorkspace, tool } from './helpers.ts';

// Same rules as tickstage-project's load::safe: non-empty segments, no "." or "..", no "\", ":" or NUL.
const CASES: [string, boolean][] = [
  ['scene/base.json', true],
  ['.hidden/a.json', true],
  ['...', true],
  ['..b/x', true],
  ['a//b', false],
  ['./a', false],
  ['a/.', false],
  ['a/', false],
  ['/a', false],
  ['a/../b', false],
  ['..', false],
  ['a:b', false],
  ['C:/x', false],
  ['a\\b', false],
  ['a\u0000b', false],
  ['a\n/../b', false],
  ['', false],
];

test('项目 schema 的路径规则与 tickstage-project 一致', () => {
  const re = new RegExp(PROJECT_SCHEMA.$defs.Fx.oneOf[0].properties.base.pattern, 'u');
  for (const [p, ok] of CASES) assert.equal(re.test(p), ok, JSON.stringify(p));
});

test('validate 拒绝非规范路径 scene//base.json，并定位到 fx.base', () => {
  const ws = tmpWorkspace('paths-');
  assert.equal(tool(ws, 'create_project', { dir: 'p', example: 'lantern-orbit' }).exitCode, 0);
  const patch = tool(ws, 'patch_json', { project: 'p', file: 'tickstage.project.json', ops: [{ op: 'set', pointer: '/fx/lantern-orbit/base', value: 'scene//base.json' }] });
  assert.equal(patch.exitCode, 0, JSON.stringify(patch.data));
  const r = tool(ws, 'validate', { project: 'p' });
  assert.notEqual(r.exitCode, 0);
  const [err] = r.data.errors;
  assert.equal(err.code, 'manifest_invalid', JSON.stringify(r.data));
  assert.ok(err.errors.some((e: any) => e.pointer === '/fx/lantern-orbit/base' && /pattern/.test(e.message)), JSON.stringify(err.errors));
});
