import assert from 'node:assert/strict';
import { test } from 'node:test';
import { JsonSyntaxError, locate, parseWithPositions } from '../src/jsonpos.ts';
import { pathToPointer } from '../src/diagnose.ts';
import { resolveIdPointer } from '../src/project.ts';
import { diffImages } from '../src/png.ts';
import { resolveTick } from '../src/engine.ts';

test('jsonpos：pointer → 行列，缺失字段回退到最近祖先', () => {
  const text = '{\n  "emitters": [\n    { "id": "a",\n      "end": 140 }\n  ]\n}\n';
  const { value, positions } = parseWithPositions(text);
  assert.deepEqual((value as any).emitters[0].end, 140);
  assert.deepEqual(positions.get('/emitters/0/end'), { line: 4, column: 7 });
  const l = locate(positions, '/emitters/0/lifetime');
  assert.equal(l.missing, true);
  assert.equal(l.pointer, '/emitters/0');
  assert.equal(l.pos?.line, 3);
});

test('jsonpos：语法错误带行列', () => {
  assert.throws(() => parseWithPositions('{\n  "a": 1,\n}'), (e: unknown) => e instanceof JsonSyntaxError && e.line === 3);
  assert.throws(() => parseWithPositions('{"a":1,"a":2}'), /重复的键/);
});

test('后端 path → pointer', () => {
  assert.equal(pathToPointer('emitters[0].gravty'), '/emitters/0/gravty');
  assert.equal(pathToPointer('x-layers[2].model'), '/x-layers/2/model');
  assert.equal(pathToPointer('/camera/fov'), '/camera/fov');
});

test('@id pointer 解析', () => {
  const s = { emitters: [{ id: 'a' }, { id: 'b', motion: [{ tick: 1 }] }] };
  assert.equal(resolveIdPointer(s, '/emitters/@b/motion/0/tick'), '/emitters/1/motion/0/tick');
  const bad = resolveIdPointer(s, '/emitters/@zz/count');
  assert.ok(typeof bad === 'object' && /a, b/.test(bad.error));
});

test('时间写法', () => {
  assert.equal(resolveTick('2.5s', 120), 50);
  assert.equal(resolveTick('50%', 120), 60);
  assert.equal(resolveTick('end', 120), 120);
  assert.equal(resolveTick(7, 120), 7);
  assert.throws(() => resolveTick('10s', 120), /超出/);
});

test('像素差：相同为 0，变化处计数', () => {
  const a = { width: 2, height: 1, rgba: new Uint8Array([0, 0, 0, 255, 10, 10, 10, 255]) };
  const b = { width: 2, height: 1, rgba: new Uint8Array([0, 0, 0, 255, 200, 10, 10, 255]) };
  assert.equal(diffImages(a, a).stats.identical, true);
  const d = diffImages(a, b);
  assert.equal(d.stats.changedRatio, 0.5);
  assert.equal(d.side.width, 4);
});
