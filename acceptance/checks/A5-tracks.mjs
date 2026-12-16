import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { existsSync, readFileSync, writeFileSync, readdirSync, mkdirSync } from 'node:fs';
import path from 'node:path';
import { inventory } from './A5-inventory.mjs';
import { fixture } from './A5-fixture.mjs';
import { exerciseGuards } from './A5-mutations.mjs';

const root = process.env.ACCEPT_REPO ?? process.cwd();
process.chdir(root);
const work = process.env.ACCEPT_WORK ?? path.resolve('out/acceptance/A5',String(process.pid));
mkdirSync(work, {recursive:true});
const result = process.env.ACCEPT_RESULT ?? path.join(work, 'result.json');
const dist = path.join(work, 'dist');
const read = file => JSON.parse(readFileSync(file));
const save = (name, value) => writeFileSync(path.join(work, name), JSON.stringify(value, null, 2) + '\n');
const steps = [];
const matrix = {};
const targets = ['studio-combat','vanilla-fx','mythicmobs','modelengine','ember'];
const playback = targets.slice(0,2);
const decisions = {exact:'exported', baked:'baked', preview_only:'preview_only', approximate:'approximated', unsupported:'omitted'};
const order = ['blocked','approximated','baked','exported','omitted','preview_only'];
const bin = path.resolve(process.env.CARGO_TARGET_DIR ?? 'target', 'debug', 'tickstage-compile');

function run(cmd, args) {
  const proc = spawnSync(cmd,args,{encoding:'utf8',maxBuffer:128*1024*1024});
  if (proc.error) throw proc.error;
  if (proc.signal) throw Error(cmd + ' killed by ' + proc.signal);
  return proc;
}
function cli(...args) {
  const p = run(bin,args);
  assert.equal(p.stdout.trim().split('\n').length,1, p.stderr);
  const v = JSON.parse(p.stdout);
  assert.equal(p.status, v.ok ? 0 : 1, args.join(' '));
  return v;
}

// Test-only policy. A newly reported loss must first get a reviewed entry.
// Never turn all acceptTemplate placeholders into approvals automatically.
const policy = {
  approximate: {
    'choreography.part_particles':'按小部件中心逐刻发射尘埃，保留其运动轨迹',
    'choreography.material':'允许部件使用量化纯色材质', 'choreography.sampling':'允许姿态逐 tick 插值',
    'choreography.viewer':'将指定视角烘焙给所有观察者', 'item_fx.brightness_pair':'单值亮度取最大值',
    'item_fx.spawn_lag':'允许展示体生成首帧滞后', 'item_fx.texture_animation':'允许贴图使用全局时钟',
    'model.additive':'替换为全亮透明材质', 'model.fullbright':'接受全亮面法线明暗', 'model.mesh_faces':'接受多边形栅格边缘',
    'model.opacity':'允许 alpha 量化', 'model.spawn_lag':'允许模型生成时的插值滞后', 'model.uv_scroll':'按像素量化滚动',
    'model.sound_alias':'用原版紫水晶音色代替未绑定声音别名', 'particle.color_end':'使用双色尘埃过渡',
    'particle.emitter_motion':'按发射时刻采样位置', 'particle.lifetime':'原版决定寿命', 'particle.motion':'使用原版重力和阻力',
    'particle.rate':'接受整数发射速率', 'particle.size_curve':'使用固定平均尺寸', 'spatial_fx.decal':'将地形投影采样成尘埃',
    'spatial_fx.ribbon':'将光带网格采样成尘埃', 'timing.subtick':'按整 tick 采样',
  },
  omit: {
    'choreography.subtick_part':'明确省略只在两个整刻之间可见的部件',
    'choreography.subtick_material':'明确省略两个整刻之间的换装状态',
    'camera.control':'保留玩家控制镜头', 'choreography.cue':'省略未绑定的标记', 'entity.blend':'省略自定义混合',
    'entity.shader':'省略边缘着色器', 'entity.skeleton':'排除原始源里的骨架占位数据', 'layer.unbound_overlay':'未知扩展只保留在报告',
    'model.cues':'不触发未绑定的模型粒子或脚本', 'particle.alpha_fade':'不控制原版寿命内透明度',
    'particle.collision':'省略反弹与摩擦参数', 'post_effects':'不控制观察者屏幕', 'scene.blocks':'不放置预览地形','scene.extension':'记录未绑定的场景扩展',
    'studio.particle_data':'去掉缺少方块数据的粒子', 'world.lights':'不改变地形光源',
  }
};

function validate(report, expected, cap, blocked) {
  assert.equal(report.implemented, cap.implemented);
  assert.equal(report.target, cap.target);
  const features = new Map(cap.features.map(f => [f.id,f.level]));
  assert.equal(features.size,cap.features.length);
  assert.equal(report.dispositions.length,expected.size, cap.target + ' inventory size');
  const seen = new Set();
  const counts = {};
  const ops = new Map();
  const warnings = new Set(report.warnings.filter(w=>w.code==='degraded').map(w=>JSON.stringify([w.logical,w.feature,w.decision,w.reason])));
  for (const o of report.occurrences) {
    const key = o.logical + '\0' + o.feature;
    assert(!ops.has(key), 'duplicate occurrence ' + key);
    ops.set(key,o);
  }
  for (const d of report.dispositions) {
    const label = cap.target + ' ' + d.logical;
    assert(!seen.has(d.logical), 'duplicate ' + label);
    seen.add(d.logical);
    const source = expected.get(d.logical);
    assert(source, 'unexpected ' + label);
    assert.equal(d.file, source.file,label);
    assert.equal(d.pointer,source.pointer,label);
    assert(d.features.length>0,label);
    const states = d.features.map(feature => {
      const level = features.get(feature) ?? (feature.startsWith('layer.') && features.has('layer.model') ? 'unsupported' : null);
      assert(level && decisions[level], label + ' unknown ' + feature);
      const key = d.logical + '\0' + feature;
      const o = ops.get(key);
      assert(o, label + ' missing occurrence ' + feature);
      ops.delete(key);
      assert.equal(o.level,level,label);
      assert.equal(o.file,d.file,label);
      assert.equal(o.pointer,d.pointer,label);
      const loss = level === 'approximate' || level === 'unsupported';
      const ack = report.accepted.find(a=>a.feature===feature);
      assert.equal(o.decision,loss && !ack ? 'blocked' : decisions[level],label);
      if (loss && ack) {
        assert.equal(ack.action,level==='approximate'?'approximate':'omit',label);
        assert(o.reason?.trim() && o.reason === ack.reason && d.reason?.includes(o.reason),label);
        assert(warnings.has(JSON.stringify([d.logical,feature,o.decision,o.reason])),label+' missing warning');
      } else if (!loss) assert(!ack,label);
      return o.decision;
    });
    assert.equal(d.decision,order.find(x=>states.includes(x)),label);
    if (!blocked) assert.notEqual(d.decision,'blocked',label);
    if (!cap.implemented) assert.equal(d.decision,'blocked',label);
    counts[d.decision] = (counts[d.decision] ?? 0)+1;
  }
  assert.equal(ops.size,0,'extra occurrences');
  for (const k of expected.keys()) assert(seen.has(k),'missing '+k);
  return counts;
}

// Join the logical FX registry to the emitted document by its playback ID.
// A filename, a slug substring or the output directory is not a source key.
function playbackId(project, key) {
  const slug=(name,n)=>name.slice(0,n).replace(/[.-]/g,'_');
  const hash=createHash('sha256').update([project.id,project.namespace,key].join('\0')).digest('hex').slice(0,16);
  return ['ts',slug(project.namespace,12),slug(project.id,14),slug(key.replace(/^fx\./,''),16),hash].join('_');
}

function assertSequence(ops, actor, ticks) {
  const spawn=ops.find(o=>o.op==='spawn' && o.entity===actor);
  assert(spawn,actor+' missing spawn');
  const swaps=ops.filter(o=>o.op==='model' && o.entity===actor);
  assert.deepEqual(swaps.map(o=>o.tick),ticks,actor+' material frames');
  if (!ticks.length) return;
  assert.notEqual(swaps[0].model,spawn.model,actor+' unchanged material');
  swaps.forEach((op,i)=>assert.equal(op.model,i%2===0?swaps[0].model:spawn.model,actor+' material at '+op.tick));
}

function inspectPerformance(project, fx, ops) {
  const source=project.readAsset(fx.base);
  const layers=source['x-layers'];
  const dance=layers.find(l=>l.kind==='choreography');
  const lamp=layers.find(l=>l.kind==='model');
  const spatial=layers.find(l=>l.kind==='spatial-fx');
  const model=project.readAsset(lamp.model);
  const seq=model.textures.find(tex=>tex.height>tex.uv_height);
  const step=seq.frame_time;
  const frames=[];
  for(let t=lamp.startTick+step;t<=source.durationTicks;t+=step) frames.push(t);
  assertSequence(ops,lamp.id+'_arm',frames);
  assert(ops.some(o=>o.op==='spawn' && o.entity.startsWith('ch0_') && o.tick===dance.startTick));
  assert(ops.some(o=>o.op==='transform' && o.entity.startsWith('ch0_')));
  assert(ops.some(o=>o.op==='model' && o.model.startsWith('crystal_ripple:')));
  const bell=project.readAsset(dance.timeline).scripts[0].steps.find(s=>s.op==='sound');
  const cue=model.animations[0].animators.effects.keyframes[0];
  const expected=[];
  for(let t=dance.startTick+bell.at;t<dance.endTick;t+=dance.loopTicks) expected.push([t,bell.sound,dance.offset]);
  expected.push([lamp.startTick+lamp.play[0].startTick+cue.time*20,cue.data_points[0].effect,lamp.offset]);
  assert.deepEqual(ops.filter(o=>o.op==='sound').map(o=>[o.tick,o.sound,o.offset]),expected.sort((a,b)=>a[0]-b[0]),'sound events');
  const space=project.readAsset(spatial.scene);
  const block=source.blocks[0];
  const ground=block.position[1]+block.size[1]/2;
  const center=space.ribbons[0].motion.center[1]+spatial.offset[1];
  const dust=ops.filter(o=>o.particle==='minecraft:dust');
  const byHeight=(y,epsilon)=>dust.filter(o=>Math.abs(o.offset[1]-y)<epsilon).map(o=>o.tick);
  const ring=Array.from({length:8},(_,i)=>Array(24).fill(spatial.startTick+2+i)).flat();
  const arc=Array.from({length:11},(_,i)=>Array(i===0||i===10?8:16).fill(spatial.startTick+3+i)).flat();
  assert.deepEqual(byHeight(ground,0.05),ring,'decal sample ticks');
  assert.deepEqual(byHeight(center,0.3),arc,'ribbon sample ticks');
  assert.equal(dust.length,ring.length+arc.length);
}

// A static, single-layer choreography can also serve as an independent
// oracle for over-budget delivery, including per-tick small part positions.
function inspectBudget(project,fx,doc,ops) {
  const source=project.readAsset(fx.source);
  const layer=source.layers?.[0];
  if (source.layers?.length!==1 || layer.kind!=='choreography' || (layer.timeScale??1)!==1) return;
  const timeline=project.readAsset(path.posix.join(path.posix.dirname(fx.source),layer.timeline));
  const actor=timeline.actors?.[0];
  const parts=timeline.models?.find(m=>m.id===actor?.model)?.parts;
  if (!(parts?.length>64) || timeline.actors.length!==1 || actor.motion.type!=='fixed') return;
  const area=p=>Math.max(...p.size.map((v,i)=>v*p.size[(i+1)%3]));
  const small=parts.slice().sort((a,b)=>area(b)-area(a)).slice(64);
  const expected=small.map(p=>p.origin.map((v,i)=>v+actor.motion.position[i]+(layer.offset?.[i]??0))).sort();
  assert.equal(doc.entities.length,64);
  assert(doc.notes.approximated.includes('choreography.part_particles'));
  const steps=timeline.scripts[0].steps;
  for(const step of steps.filter(s=>s.op==='swap_part')) {
    assert.equal(ops.filter(o=>o.op==='model' && o.tick===step.at).length,64,'budgeted model swaps');
  }
  for(let t=0;t<source.durationTicks;t++) {
    assert.deepEqual(ops.filter(o=>o.tick===t && o.particle==='minecraft:dust').map(o=>o.offset).sort(),expected,'fallback positions at '+t);
  }
}

function inspect(project, target, folder) {
  const dir = target==='vanilla-fx' ? 'effects' : 'plugins/StudioFxPlayer/effects';
  const pack = readFileSync(path.join(folder,'resourcepack.zip'));
  const hash = algo => createHash(algo).update(pack).digest('hex');
  const sha1 = hash('sha1'), sha256 = hash('sha256');
  const files = readdirSync(path.join(folder,dir)).filter(p=>p.endsWith('.fxp.json'));
  assert.equal(files.length,Object.keys(project.fx).length);
  if (target==='vanilla-fx') {
    const manifest = read(path.join(folder,'manifest.json'));
    assert.equal(manifest.effects.length,files.length);
    assert.equal(manifest.resourcePack.sha1,sha1);
    assert.equal(manifest.resourcePack.sha256,sha256);
    assert.deepEqual(manifest.effects.map(e=>e.playback.path).sort(),files.map(f=>'effects/'+f).sort());
  }
  const ids=new Map(Object.keys(project.fx).map(key=>[playbackId(project,key),key]));
  for (const file of files) {
    const doc = read(path.join(folder,dir,file));
    assert.equal(doc.effect.id+'.fxp.json',file);
    assert.deepEqual(doc.resourcePack,{sha1,sha256});
    const key=ids.get(doc.effect.id);
    assert(ids.delete(doc.effect.id),'unregistered or duplicate playback '+doc.effect.id);
    const fx=project.fx[key];
    const ops = doc.timeline.flatMap(row=>row.ops.map(o=>({...o,tick:row.tick})));
    assert(ops.length>0,file+' is empty');
    if (fx.kind==='vanilla') {
      assert.deepEqual(ops.filter(o=>o.op==='sound').map(o=>[o.tick,o.sound]),
        (fx.sounds??[]).map(o=>[0,o.sound]),key+' vanilla sounds');
    } else if (fx.kind==='source') {
      const source=project.readAsset(fx.source);
      if (!source.layers?.length) {
        assert.deepEqual(ops.filter(o=>o.op==='sound').map(o=>[o.tick,o.sound]),
          (source.sounds??[]).map(o=>[o.tick,o.sound]).sort((a,b)=>a[0]-b[0]),key+' source sounds');
        for (const entity of source.entities) {
          assert.deepEqual(ops.filter(o=>o.op==='model' && o.entity===entity.id).map(o=>[o.tick,o.model]),
            (entity.modelSwaps??[]).map(o=>[o.tick,source.namespace+':'+source.id+'/'+o.model]),entity.id+' source swaps');
        }
      }
      inspectBudget(project,fx,doc,ops);
    }
    if (project.id==='prism-choir' && key==='fx.prism_shatter') {
      const sounds = ops.filter(o=>o.op==='sound');
      if (target==='vanilla-fx') {
        assert(sounds.some(o=>o.sound==='minecraft:block.amethyst_block.chime' && o.tick===0 && o.offset[1]>1));
      } else assert.equal(sounds.length,0,'the StudioCombat sample opted out of cues');
    }
    if (project.id!=='track-audit') continue;
    if (key==='performance') {
      inspectPerformance(project,fx,ops);
      assert(doc.notes.omitted.includes('post_effects') && doc.notes.omitted.includes('camera.control'));
    } else if (key==='dust') {
      assert.deepEqual(doc.entities,[]);
      assert.deepEqual(doc.models,[]);
      assert.deepEqual(ops.map(o=>o.tick),[1,2,3,4,5,6,7,8]);
      assert(ops.every(o=>o.particle==='minecraft:dust_color_transition' && o.size===1.5 && o.count===2));
      for (const op of ops) {
        const u=op.tick/4.25;
        const x=op.tick<=4 ? u*u*(3-2*u) : 2+2*(op.tick-4.4)/3.6;
        assert(Math.abs(op.offset[0]-x)<1e-6,'particle motion at '+op.tick);
        assert.deepEqual(op.color,[1,0,0]);
        assert.deepEqual(op.toColor,[0,0.5,1]);
      }
    } else if (key==='advanced') {
      assert(ops.some(o=>o.sound==='testfx:advanced.hum' && o.tick===4));
      assert(ops.some(o=>o.op==='model'));
    } else {
      assert.equal(key,'ping');
      assert.deepEqual(ops.filter(o=>o.op==='particle').map(o=>o.particle),['minecraft:crit']);
    }
  }
}

let current = 'build';
try {
  const build=run('cargo',['build','--locked','-p','tickstage-compiler']);
  assert.equal(build.status,0,build.stderr);
  const caps = cli('capabilities');
  assert.deepEqual(caps.targets.map(c=>c.target),targets);
  save('capabilities.json',caps);
  const sample = path.join(work,'fixture');
  fixture(sample);
  for (const dir of [sample,...readdirSync('examples/projects').sort().map(n=>path.join('examples/projects',n))]) {
    const {project,tracks,scope} = inventory(dir);
    const id=project.id;
    matrix[id]={};
    for (const cap of caps.targets) {
      const t=cap.target;
      current=id+' / '+t;
      const start=performance.now();
      const expected=scope(t);
      const name=id+'-'+t;
      const out=path.join(dist,id,t);
      const args=['compile',dir,'--targets',t,'--out',dist];
      const before=cli(...args);
      const first=before.targets?.[t];
      if (!first && cap.implemented && !playback.includes(t) && expected.size===0) {
        assert.equal(before.code,'nothing_to_export');
        assert(!existsSync(out));
        matrix[id][t]=Object.fromEntries([...tracks.keys()].map(k=>[k,'out_of_scope']));
        save(name+'.blocked.json',before);
        steps.push({name:current,status:'pass',counts:{},note:'无作用域内资产'});
        continue;
      }
      assert(first, current+' '+JSON.stringify(before.error)?.slice(0,600));
      validate(first,expected,cap,!before.ok);
      const scoped = {};
      for (const [logical] of tracks) scoped[logical]=expected.has(logical)?'pending':'out_of_scope';
      if (!cap.implemented) {
        assert(!playback.includes(t),'playback target missing');
        assert.equal(before.code,'not_implemented');
        assert.equal(first.status,'blocked');
        assert(first.errors.some(e=>e.code==='not_implemented'));
        assert(cap.features.some(f=>f.id.endsWith('.not_implemented')&&f.level==='unsupported'));
        assert.deepEqual(first.acceptTemplate,[]);
        assert(!existsSync(out));
        save(name+'.blocked.json',first);
      } else if (!before.ok) {
        assert(!existsSync(out));
        save(name+'.blocked.json',first);
        if (expected.size===0 && !playback.includes(t)) {
          assert.equal(before.code,'nothing_to_export');
        } else {
          assert.equal(before.code,'capability_blocked',JSON.stringify(before.error));
          assert(before.acceptTemplate.length);
          const proposed=new Set(before.acceptTemplate.map(x=>x.split(':')[1]));
          for (const o of first.occurrences) if (o.decision==='blocked') assert(proposed.has(o.feature),o.logical);
          for (const entry of before.acceptTemplate) {
            const [target,feature,action,placeholder]=entry.split(':');
            assert.equal(target,t);
            assert.equal(placeholder,'<reason>');
            const spec=cap.features.find(f=>f.id===feature);
            if (spec) assert.equal(spec.acceptAction,action,entry);
            // Each optional backend owns its capability list. Test only its
            // advertised loss mode, with the specific consequence as reason.
            const reason=playback.includes(t) ? policy[action]?.[feature] :
              spec?.summary && ('A5 隔离导出允许'+(action==='omit'?'省略':'近似')+'该能力，影响为'+spec.summary);
            assert(reason,'A5 requires a reviewed test policy for '+entry);
            args.push('--accept',[target,feature,action,reason].join(':'));
          }
          const answer=cli(...args);
          assert(answer.ok, JSON.stringify(answer.error??answer.acceptTemplate)?.slice(0,800));
        }
      }
      const emitted=existsSync(out);
      const report=emitted?read(path.join(out,'compile-report.json')):first;
      if (cap.implemented && expected.size) assert(emitted,current+' missing output');
      const counts=validate(report,expected,cap,!emitted);
      for (const d of report.dispositions) scoped[d.logical]=d.decision;
      if (id==='track-audit' && playback.includes(t)) {
        const expectedLoss = {
          '/fx/performance/x-layers/1/scene/decals/0':'spatial_fx.decal',
          '/fx/performance/x-layers/1/scene/ribbons/0':'spatial_fx.ribbon',
          '/fx/performance/x-layers/1/scene/cameraEffects/0':'post_effects',
          '/fx/performance/x-layers/1/scene/cameraEffects/1':'camera.control',
          '/fx/performance/x-layers/4':'layer.unbound_overlay',
          '/fx/performance/x-audit-overlay':'scene.extension',
          '/fx/advanced/entities/0/shader':'entity.shader',
          '/fx/dust/emitters/0/sizeEnd':'particle.size_curve',
          '/fx/dust/emitters/0/alphaEnd':'particle.alpha_fade',
        };
        for (const [logical,feature] of Object.entries(expectedLoss)) {
          assert(report.occurrences.some(o=>o.logical===logical && o.feature===feature &&
            ['approximated','omitted'].includes(o.decision)),logical+' missing loss '+feature);
        }
        assert.equal(scoped['/fx/performance/x-layers/5'],'preview_only');
        for (const i of [0,1,2]) {
          const key='/fx/performance/x-layers/0/timeline/actors/0/motion/keys/'+i;
          assert(['baked','approximated'].includes(scoped[key]),'missing path frame '+i);
        }
      }
      matrix[id][t]=scoped;
      if (emitted) {
        assert(Object.keys(report.files).length>0, current+' empty ledger');
        if (t==='mythicmobs') assert(Object.keys(report.files).some(k=>/^Mobs\/.+\.ya?ml$/.test(k)),current+' missing mob configuration');
        assert.equal(report.status,'ok');
        const v=cli('verify',out);
        assert(v.ok,JSON.stringify(v.error));
        if (playback.includes(t)) inspect(project,t,out);
        if (dir===sample && t==='vanilla-fx') {
          exerciseGuards({work,folder:out,effectId:key=>playbackId(project,key),
            checkReport:doc=>validate(doc,expected,cap,false),
            checkBundle:folder=>inspect(project,t,folder),
            verify:folder=>cli('verify',folder)});
        }
        if (id==='track-audit' && playback.includes(t)) {
          assert(!before.ok);
          const prior=readFileSync(path.join(out,'compile-report.json'));
          const again=cli(...args.slice(0,6));
          assert.equal(again.code,'capability_blocked');
          assert.deepEqual(readFileSync(path.join(out,'compile-report.json')),prior);
        }
      }
      const note=emitted?'已核验实际产物':cap.implemented?'无作用域内资产':'明确阻断，后端尚未实现';
      steps.push({name:current,status:'pass',counts,seconds:+((performance.now()-start)/1000).toFixed(2),note});
      console.log(current,note,JSON.stringify(counts));
    }
  }
  save('matrix.json',matrix);
  const evidence={mutations:path.relative(root,path.join(work,'mutations.json')),matrix:path.relative(root,path.join(work,'matrix.json')),deliveries:path.relative(root,dist),
    unimplemented:caps.targets.filter(c=>!c.implemented).map(c=>c.target)};
  writeFileSync(result,JSON.stringify({status:'pass',reason:steps.length+' 组工程与目标逐轨核对完成，未实现目标仅验证明确阻断',steps,evidence}));
} catch(e) {
  const reason=current+' '+e.message.slice(0,1000);
  console.error(e);
  steps.push({name:current,status:'fail',note:reason});
  writeFileSync(result,JSON.stringify({status:'fail',reason,steps}));
  process.exitCode=1;
}
