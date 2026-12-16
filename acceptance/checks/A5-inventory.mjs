// Enumerate source documents independently. No compiler report, count or plan
// is an input to this walk. A missing track cannot disappear from both sides.
import { readFileSync } from 'node:fs';
import path from 'node:path';
import assert from 'node:assert/strict';

const entries = x => Object.entries(x ?? {});
const esc = key => key.replaceAll('~', '~0').replaceAll('/', '~1');
const child = (file, rel) => path.posix.join(path.posix.dirname(file), rel);
const manifest = 'tickstage.project.json';

export function inventory(root) {
  const read = file => JSON.parse(readFileSync(path.join(root, file)));
  const project = read(manifest);
  // Input-only lookup for the operation checks. Keep it out of serialized data.
  Object.defineProperty(project,'readAsset',{value:read});
  const tracks = new Map();
  function add(key, file, pointer) {
    assert(!tracks.has(key), 'Duplicate source track ' + key);
    tracks.set(key, {file, pointer});
  }
  function animations(base, file, sidecar) {
    const doc = read(file);
    for (const [i, clip] of entries(doc.animations)) {
      const p = '/animations/' + i;
      add(base + p, file, p);
      for (const [bone, animator] of entries(clip.animators)) {
        const b = p + '/animators/' + esc(bone);
        add(base + b, file, b);
        for (const j of Object.keys(animator.keyframes ?? [])) {
          const k = b + '/keyframes/' + j;
          add(base + k, file, k);
        }
      }
    }
    if (sidecar) for (const [clip, bones] of entries(read(sidecar).animations)) {
      for (const [bone, keys] of entries(bones)) keys.forEach((_, i) => {
        const p = '/animations/' + esc(clip) + '/' + esc(bone) + '/' + i;
        add(base + '/materialTracks' + p, sidecar, p);
      });
    }
  }
  for (const [id, m] of entries(project.models)) {
    const p = '/models/' + id;
    add(p, manifest, p);
    for (const [key, map] of [['actions',m.actions],['director/events',m.director?.events],['director/phases',m.director?.phases]]) {
      for (const name of Object.keys(map ?? {})) {
        const q = p + '/' + key + '/' + esc(name);
        add(q, manifest, q);
      }
    }
    animations(p, m.bbmodel, m.materialTracks);
  }
  function layer(base, file, obj) {
    if (obj.model && obj.kind === 'model') animations(base, child(file, obj.model));
    const arrays = {
      choreography: ['actors','runs','models','rigs','poses','actions','scripts','inputs'],
      'spatial-fx': ['decals','ribbons','cameraEffects'],
      'item-fx': ['entities'],
    }[obj.kind];
    for (const [field, rel, keys] of [
      ['timeline',obj.timeline,arrays], ['inputs',obj.inputs,['inputs']],
      ['scene',obj.scene,arrays], ['director/events',obj.director?.events,['events','owner_path']],
    ]) {
      if (!rel || !keys) continue;
      const resource = child(file, rel);
      const arrays = new Set(['phases','keys','steps','then','else','updates','parts','bones','path','points','keyframes','gradient']);
      function walk(node, p, record) {
        if (record) add(base + '/' + field + p, resource, p);
        if (obj.kind!=='choreography' && obj.kind!=='item-fx' && !p.startsWith('/ribbons/')) return;
        for (const [k,value] of entries(node)) {
          if (!value || typeof value!=='object') continue;
          const q=p+'/'+esc(k);
          if (!Array.isArray(value)) walk(value,q,false);
          else if (arrays.has(k)) value.forEach((v,j) => {
            if (v && typeof v==='object' && !Array.isArray(v)) walk(v,q+'/'+j,true);
          });
        }
      }
      const doc = read(resource);
      for (const k of keys) for (const [i,v] of entries(doc[k])) walk(v, '/' + k + '/' + i, true);
    }
  }
  for (const [id, fx] of entries(project.fx)) {
    const base = '/fx/' + id;
    add(base, manifest, base);
    if (fx.kind === 'model') {
      const lp = base + '/x-layers/0';
      add(lp, manifest, base);
      for (const [i] of entries(fx.play)) add(lp + '/play/' + i, manifest, base + '/play/' + i);
      animations(lp, fx.bbmodel);
      if (fx.materialTracks) for (const [clip, bones] of entries(read(fx.materialTracks).animations)) {
        for (const [bone, keys] of entries(bones)) keys.forEach((_, i) => {
          const p = '/animations/' + esc(clip) + '/' + esc(bone) + '/' + i;
          add(base + '/materialTracks' + p, fx.materialTracks, p);
        });
      }
      continue;
    }
    const files = fx.kind === 'scene' ? [fx.base, ...fx.include ?? [],
      ...project.preview?.fxVariants?.[project.preview?.defaults?.variant]?.include ?? []] : [fx.source ?? manifest];
    const offsets = {};
    const shot = project.preview?.shots?.[project.preview?.defaults?.shot];
    for (const file of files) {
      const doc = file === manifest ? fx : read(file);
      if (fx.kind==='scene') for (const key of Object.keys(doc)) {
        if (key.startsWith('x-') && key!=='x-layers') add(base+'/'+esc(key),file,'/'+esc(key));
      }
      for (const key of ['x-layers','layers','emitters','displays','blocks','entities','particles','sounds','customSounds','models','lights','postEffects']) {
        if (!Array.isArray(doc[key])) continue;
        offsets[key] ??= 0;
        doc[key].forEach((node, i) => {
          const p = (file === manifest ? base : '') + '/' + key + '/' + i;
          const q = base + '/' + key + '/' + offsets[key]++;
          add(q, file, p);
          if (key === 'x-layers' || key === 'layers') layer(q,file,node);
          for (const sub of ['play','keyframes','modelSwaps','motion']) {
            if (Array.isArray(node[sub])) node[sub].forEach((_, j) => add(q+'/'+sub+'/'+j,file,p+'/'+sub+'/'+j));
          }
          if (key==='entities') for (const sub of ['skeleton','bones','shader','blend']) {
            if (sub in node) add(q+'/'+sub,file,p+'/'+sub);
          }
          if (['emitters','particles'].includes(key)) for (const sub of ['colorEnd','toColor','alphaEnd','sizeEnd']) {
            if (sub in node) add(q+'/'+sub,file,p+'/'+sub);
          }
        });
      }
      for (const k of ['postEffects','previewCamera','previewEnvironment']) {
        if (doc[k]) add(base + '/' + k, file, '/' + k);
      }
      if (file !== files[0]) continue;
      const useShot = fx.kind === 'scene' && typeof shot === 'string' && shot !== 'source';
      const camera = useShot ? read(shot) : doc.camera;
      if (camera) {
        const record = suffix => add(base + '/camera' + suffix, useShot ? shot : file, (useShot ? '' : '/camera') + suffix);
        record('');
        for (const [i] of entries(camera.keyframes)) record('/keyframes/' + i);
      }
    }
  }
  if (project.preview) add('/preview', manifest, '/preview');

  const combat = {};
  for (const [table, files] of entries(project.combat)) {
    const list = combat[table] = [];
    for (const file of files) {
      const doc = read(file);
      for (const [n, obj] of entries(Array.isArray(doc) ? doc : [doc])) {
        const b = '/combat/' + table + '/' + list.length;
        list.push(obj);
        const walk = (node, p) => {
          add(b + p, file, (Array.isArray(doc) ? '/' + n : '') + p);
          for (const [k,v] of entries(node)) {
            const q = p + '/' + esc(k);
            if (k === 'fx') {
              if (typeof v === 'string' || v.ref) walk(null, q);
              else for (const [slot] of entries(v)) if (!slot.startsWith('x-')) walk(null, q + '/' + esc(slot));
            } else if (['actors','templates','phases','rules','effects','onTick','onEnter','onDeath','onSpawn','entries','inputs','abilities'].includes(k)) {
              if (Array.isArray(v)) v.forEach((item,i) => walk(item, q + '/' + i));
            } else if (['brain','hooks','overrides','when','modifiers','flags','bossBar','damageProfile','live'].includes(k)) walk(v,q);
          }
        };
        walk(obj, '');
      }
    }
  }
  const reachable = new Set();
  function include(table, id) {
    const index = combat[table]?.findIndex(o => o.id === id) ?? -1;
    const p = '/combat/' + table + '/' + index;
    if (index === -1 || reachable.has(p)) return;
    reachable.add(p);
    function visit(obj) {
      if (obj === null || typeof obj !== 'object') return;
      for (const [k,v] of entries(obj)) {
        const dest = {abilities:'skills',ability:'skills',primaryAbility:'skills',status:'statuses',
          targetLacksStatus:'statuses',selfHasStatus:'statuses',selfLacksStatus:'statuses',
          template:'mobs',mobRef:'mobs',drops:'drops'}[k];
        if (dest) for (const key of [v].flat()) include(dest,key);
        else if (!k.startsWith('x-')) visit(v);
      }
    }
    visit(combat[table][index]);
  }
  for (const id of project.targets?.mythicMobs?.exportMobs ?? (combat.mobs ?? []).map(m => m.id)) include('mobs',id);
  return {
    project, tracks,
    scope(target) {
      return new Map([...tracks].filter(([key]) => {
        if (target === 'studio-combat') return true;
        if (target === 'vanilla-fx') return key.startsWith('/fx/');
        if (target === 'mythicmobs') return reachable.has(key.split('/').slice(0,4).join('/'));
        if (target === 'ember' && key.startsWith('/fx/')) return project.fx[key.split('/')[2]]?.kind === 'model';
        return key.startsWith('/models/');
      }));
    }
  };
}
