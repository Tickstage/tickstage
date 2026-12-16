// Corrupt private copies of a real bundle and renew its ledgers. Coverage
// and operation checks must catch the losses without relying on stale hashes.
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { cpSync, readFileSync, writeFileSync } from 'node:fs';
import path from 'node:path';

const read = file => JSON.parse(readFileSync(file));
const save = (file, data) => writeFileSync(file, JSON.stringify(data, null, 2) + '\n');
function hashes(file) {
  const bytes = readFileSync(file);
  const hash = algo => createHash(algo).update(bytes).digest('hex');
  return {size:bytes.length, sha1:hash('sha1'), sha256:hash('sha256')};
}

export function exerciseGuards({work, folder, effectId, checkReport, checkBundle, verify}) {
  const cases = [
    ['disposition', 1],
    ['warning', 1],
    ['second bell', 1, 'performance', (o,t) => t===10 && o.sound==='minecraft:block.note_block.bell'],
    ['ribbon', 160, 'performance', o => o.particle==='minecraft:dust' && o.offset[1]>2.5],
    ['emission frame', 1, 'dust', (_,t) => t===6],
    ['all material swaps', 5, 'performance', o => o.op==='model' && o.entity==='lamp_arm'],
    ['one material state', 3, 'performance', (o,t) => o.op==='model' && o.entity==='lamp_arm' && [4,10,16].includes(t)],
    ['vanilla sound', 1, 'ping', o => o.op==='sound'],
    ['first decal frame', 24, 'performance', (o,t) => t===3 && o.particle==='minecraft:dust' && o.offset[1]<2],
  ];
  const results = [];
  for (const [name,count,asset,drop] of cases) {
    const dir = path.join(work,'mutations',name.replaceAll(' ','-'));
    cpSync(folder,dir,{recursive:true});
    const reportPath = path.join(dir,'compile-report.json');
    const report = read(reportPath);
    let removed = 0;
    if (!asset) {
      const rows = name==='warning' ? report.warnings : report.dispositions;
      const i = rows.findIndex(row=>name==='warning' ? row.feature==='spatial_fx.decal' : row.assetKind==='ribbon');
      assert(i>=0,name);
      removed = rows.splice(i,1).length;
    } else {
      const manifestPath = path.join(dir,'manifest.json');
      const manifest = read(manifestPath);
      const effect = manifest.effects.find(e=>e.id===effectId(asset));
      const file = path.join(dir,effect.playback.path);
      const playback = read(file);
      for (const row of playback.timeline) {
        const kept = row.ops.filter(o=>!drop(o,row.tick));
        removed += row.ops.length-kept.length;
        row.ops = kept;
      }
      playback.timeline = playback.timeline.filter(row=>row.ops.length);
      save(file,playback);
      effect.ops -= removed;
      if (asset==='ping') effect.sounds=[];
      Object.assign(effect.playback,hashes(file));
      save(manifestPath,manifest);
      report.files[effect.playback.path]=hashes(file);
      report.files['manifest.json']=hashes(manifestPath);
    }
    assert.equal(removed,count,name);
    save(reportPath,report);
    writeFileSync(path.join(dir,'compile-report.sha256'),hashes(reportPath).sha256+'\n');
    const verified=verify(dir);
    assert.throws(()=>asset ? checkBundle(dir) : checkReport(read(reportPath)),assert.AssertionError,name);
    results.push({name,removed,verify:verified.ok?'ok':verified.code,detected:true});
  }
  save(path.join(work,'mutations.json'),results);
}
