import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { cpSync, existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { test } from 'node:test';
import { toolchain } from '../src/backend.ts';
import { combatToolchain } from '../src/combat-backend.ts';
import { init } from '../src/stage-init.ts';
import { compileScreen } from '../src/content/compiler.ts';

const repo = path.resolve(import.meta.dirname,'../..');
const example = path.join(repo,'examples/content/expedition');
function installExample(root: string) {
  for (const dir of ['src','providers','tickstage.content.json']) cpSync(path.join(example,dir),path.join(root,dir),{recursive:true});
}

const native = toolchain();
const combat = combatToolchain();
const ready = native.project.available && native.compiler.available && combat.java.available && combat.core.available &&
  existsSync(path.join(repo,'sdk/node_modules/typescript/bin/tsc'));

test('expedition can compile its Paper screen without any native binaries or execution of author scripts',t=>{
  const root = mkdtempSync(path.join(tmpdir(),'expedition-static-'));
  t.after(()=>rmSync(root,{recursive:true,force:true}));
  installExample(root);
  writeFileSync(path.join(root,'src/main.ts'),'throw new Error("trusted author code must not run")');
  const result = compileScreen(root,'src/screens/Foundry.tick');
  assert.deepEqual(result.diagnostics,[]);
  assert.equal(result.screen!.id,'expedition.foundry');
  assert.equal(result.screen!.widgets.find(w=>w.kind==='BUTTON')!.action,'forge.upgrade');
  assert.equal(JSON.stringify(result.screen).includes('hammer'),false);
});

test('trusted expedition compiles the existing studio-combat target reproducibly alongside its Link content',
  {skip: ready ? false : '需要原生工程编译器、Java core、SDK TypeScript'},t=>{
    const root = mkdtempSync(path.join(tmpdir(),'expedition-author-'));
    t.after(()=>rmSync(root,{recursive:true,force:true}));
    init(root);
    installExample(root);
    const stage = spawnSync(process.execPath, [path.join(repo,'agent/src/stage.ts'),'make',path.join(root,'src/main.ts'),
      '--repro','--check','--targets','studio-combat','--emit'], {encoding:'utf8',cwd:repo,timeout:120_000});
    assert.equal(stage.status,0,stage.stderr + stage.stdout.slice(0,1200));
    const result = JSON.parse(stage.stdout);
    assert.equal(result.typecheck,'passed');
    assert.equal(result.rebuilt,true);
    assert.equal(result.delivery.verification.ok,true);
    assert.equal(result.delivery.targets['studio-combat'].status,'ok');
    assert.equal(result.delivery.inGameVerified,false);
    const read = (file:string) => JSON.parse(readFileSync(path.join(result.project,file),'utf8'));
    const guard = read('combat/mobs/smith.json');
    const attack = read('combat/skills/' + guard.abilities[0] + '.json');
    assert.equal(attack.id,'hammer');
    assert.equal(read('tickstage.project.json').fx[attack.fx.release].kind,'vanilla');
    assert.equal(read('combat/encounters/foundry.json').actors[1].mobRef,guard.id);
    assert.equal(compileScreen(root,'src/screens/Foundry.tick').screen?.provider,'forge');
  });
