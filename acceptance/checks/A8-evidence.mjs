import { isDeepStrictEqual as equal } from 'node:util';
import { requireThat as check } from './A8-io.mjs';

export function checkPlayback(bytes, offline, compare, sid, skill) {
  check(bytes.equals(offline) && compare.byteEqual === true && compare.firstDifference === null, '实机与离线复演不一致');
  const r = JSON.parse(bytes), summary = r.summary;
  const baseline = sid === 'bench';
  check(r.format === 'studio.replay' && r.version === 1 && r.seed === 7 && r.tickRate === 20
    && r.id === (baseline ? 'prism-choir' : 'accept_live') && summary.seed === 7
    && summary.reason === 'victory' && summary.winner === 'party' && /^[a-f0-9]{16}$/.test(summary.digest)
    && (!baseline || summary.digest === 'cef5ebfe7646514d' && r.durationTicks === 1599)
    && summary.durationTicks === r.durationTicks && r.durationTicks === r.frames.length && r.durationTicks > 0
    && r.frames.every((f, i) => f.tick === i && f.actors.length > 0
      && f.actors.every(a => a.id && Number.isFinite(a.hp) && a.pos?.length === 3))
    && r.events.every(e => Number.isInteger(e.tick) && e.tick >= 0 && e.tick < r.durationTicks), '复演文件不是完整有效的本局回放');
  for (const key of ['winner', 'reason', 'digest', 'ticks']) {
    const expected = key === 'ticks' ? r.durationTicks : summary[key];
    check(equal(compare[key], [expected, expected]), '复演结算与比较报告不符');
  }
  const phases = r.events.filter(e => e.type === 'phase').map(e => [e.tick, e.actor, e.from, e.phase]);
  const casts = r.events.filter(e => e.type === 'cast').map(e => [e.tick, e.actor, e.ability]);
  check(phases.length && casts.length && (baseline || phases.some(([, a]) => a === 'boss')
    && casts.some(([, a, k]) => a === 'boss' && k === skill))
    && ['paper', 'offline'].every(k => equal(compare.phase[k], phases) && equal(compare.cast[k], casts)),
    '回放缺少真实的 Boss 施法、阶段事件或与比较报告不符');
}

export function checkMechanics(evidence, log) {
  const { mechanics, casts } = evidence;
  check(mechanics && equal(Object.keys(mechanics).sort(), [...casts].sort()), 'A6 缺少实测机制');
  const lines = log.split(/\r?\n/);
  // A6 的 windowLine 从 spawn 前截取的日志窗口开始计数。所有证明必须共享同一窗口起点。
  let starts;
  for (const cast of casts) {
    const { path, mechanic, windowLine } = mechanics[cast];
    check(Array.isArray(path) && path.length >= 2 && path[0] === cast && path.every(n => typeof n === 'string' && n)
      && typeof mechanic === 'string' && mechanic && !['skill', 'variablesubtract'].includes(mechanic)
      && Number.isInteger(windowLine) && windowLine > 0, 'A6 机制路径或行号不符');
    const offsets = new Set();
    let step = 0;
    for (const [i, line] of lines.entries()) {
      if (step < path.length && line.includes('Running Skill ' + path[step] + ' ')) step++;
      if (step !== path.length || !line.includes('Executing SkillMechanic ')) continue;
      const raw = /\(line: (.+)\)$/.exec(line)?.[1].replaceAll('<&da>', '-');
      if (raw?.split('{', 1)[0] !== mechanic) continue;
      const start = i + 1 - windowLine;
      if (start >= 0 && (!starts || starts.has(start))) offsets.add(start);
    }
    check(offsets.size, 'A6 施法机制未对应本轮服务器日志');
    starts = offsets;
  }
}

export function checkModelEngine(evidence, me, mm, input, image, log) {
  const { content: c, hashes } = input;
  const model = me.output.models[c.model], visual = evidence.visual;
  check(mm.plan.modelHook === 'model_engine' && me.plan.modelHook === 'model_engine'
    && evidence.model === c.model && evidence.source === model.source && hashes[model.source] === c.modelHash
    && model.animations.includes('idle') && evidence.loaded.models.includes(c.model) && evidence.displays > 0,
    'A12 加载的模型与工程或联合编译报告不符');
  check(evidence.states.some(([, clip, length]) => length > 0 && !['idle', 'walk', 'death', 'transition', 'spawn'].includes(clip)
    && model.animations.includes(clip) && log.includes('state{mid=' + c.model + ';s=' + clip + ';')),
    'A12 缺少本模型的动态施法记录');
  check(/^fight-\d+\.png$/.test(visual.strongest) && visual.foreground > 140 && visual.idleDelta > 0
    && visual.castDelta[visual.strongest] > Math.max(visual.idleDelta * 1.1, visual.foreground * 0.04),
    'A12 缺少施法轮廓变化证据');
  const shots = ['before', 'idle-0', 'idle-1', 'idle-2', visual.strongest.slice(0, -4)];
  const [empty, ...frames] = shots.map(name => image(evidence['A12/' + name]));
  const attack = frames.pop();
  check(new Set(frames).size > 1 && !frames.includes(attack) && !frames.includes(empty) && attack !== empty,
    'A12 空场、待机或施法截图像素重复');
}
