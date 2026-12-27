import { closeSync, openSync, readFileSync, readSync, statSync } from 'node:fs';
import path from 'node:path';
import { sha256, writeJson } from './util.ts';

export const BUCKET = 50;
export const MAX_INDEX_BYTES = 1024 * 1024 * 1024;

export interface ArrayIndex { file: string; start: number; end: number; count: number; buckets: [number, number, number][] }

export interface ReplayIndex {
  format: 'studio-agent.replay-index';
  version: 2;
  replay: { file: string; sha256: string; bytes: number; format: string; version: number };
  id: string;
  seed: unknown;
  durationTicks: number;
  frames: number;
  events: number;
  actors: Record<string, unknown>[];
  eventTypes: Record<string, number>;
  eventsByActor: Record<string, Record<string, number>>;
  reasons: Record<string, number>;
  checkpoints: { tick: number; digest: string }[];
  summary: Record<string, unknown>;
  arrays: { events: ArrayIndex; frames: ArrayIndex };
  decisions?: { file: string; sha256: string; bytes: number; count: number; byActor: Record<string, number>; chosen: Record<string, number>; rejectReasons: Record<string, number>; failures: Record<string, number> };
}

const WS = new Set([0x20, 0x0a, 0x0d, 0x09]);
const QUOTE = 0x22;
const BACKSLASH = 0x5c;

function skipWs(b: Buffer, i: number): number {
  while (i < b.length && WS.has(b[i])) i++;
  return i;
}

export function skipValue(b: Buffer, i: number): number {
  const c = b[i];
  if (c === QUOTE) {
    i++;
    while (i < b.length) {
      if (b[i] === BACKSLASH) i += 2;
      else if (b[i] === QUOTE) return i + 1;
      else i++;
    }
    throw new Error('未闭合的字符串');
  }
  if (c === 0x7b || c === 0x5b) {
    let depth = 0;
    while (i < b.length) {
      const x = b[i];
      if (x === QUOTE) {
        i = skipValue(b, i);
        continue;
      }
      if (x === 0x7b || x === 0x5b) depth++;
      else if (x === 0x7d || x === 0x5d) {
        depth--;
        if (depth === 0) return i + 1;
      }
      i++;
    }
    throw new Error('未闭合的对象或数组');
  }
  while (i < b.length && b[i] !== 0x2c && b[i] !== 0x7d && b[i] !== 0x5d && !WS.has(b[i])) i++;
  return i;
}

export function topLevel(b: Buffer): Map<string, [number, number]> {
  const out = new Map<string, [number, number]>();
  let i = skipWs(b, 0);
  if (b[i] !== 0x7b) throw new Error('顶层不是对象');
  i++;
  for (;;) {
    i = skipWs(b, i);
    if (b[i] === 0x7d) break;
    const ke = skipValue(b, i);
    const key = JSON.parse(b.toString('utf8', i, ke));
    i = skipWs(b, ke);
    if (b[i] !== 0x3a) throw new Error('缺少冒号');
    i = skipWs(b, i + 1);
    const ve = skipValue(b, i);
    out.set(key, [i, ve]);
    i = skipWs(b, ve);
    if (b[i] === 0x2c) i++;
  }
  return out;
}

export function* elements(b: Buffer, start: number, end: number): Generator<[number, number]> {
  let i = start;
  for (;;) {
    while (i < end && (WS.has(b[i]) || b[i] === 0x2c)) i++;
    if (i >= end || b[i] === 0x5d) return;
    const e = skipValue(b, i);
    yield [i, e];
    i = e;
  }
}

function inc(o: Record<string, number>, k: string, n = 1): void {
  o[k] = (o[k] ?? 0) + n;
}

function eventReason(e: any): string | undefined {
  if (e.type === 'reject') return `reject:${e.code ?? e.reason}`;
  if (e.type === 'interrupt') return `interrupt:${e.reason}`;
  if (e.type === 'cancel') return `cancel:${e.reason}`;
  if (e.type === 'despawn') return `despawn:${e.reason}`;
  if (e.type === 'phase') return `phase:${e.cause}`;
  if (e.type === 'status' && e.reason) return `status:${e.reason}`;
  return undefined;
}

function indexArray(b: Buffer, file: string, range: [number, number] | undefined, visit: (x: any, idx: number) => number): ArrayIndex {
  if (!range) return { file, start: 0, end: 0, count: 0, buckets: [] };
  const [s, e] = range;
  const buckets: [number, number, number][] = [];
  let lastBucket = -1;
  let n = 0;
  for (const [a, z] of elements(b, s + 1, e)) {
    const tick = visit(JSON.parse(b.toString('utf8', a, z)), n);
    const bk = Math.floor(tick / BUCKET);
    if (bk !== lastBucket) {
      buckets.push([bk * BUCKET, a, n]);
      lastBucket = bk;
    }
    n++;
  }
  return { file, start: s + 1, end: e - 1, count: n, buckets };
}

const small = (b: Buffer, r?: [number, number]) => (r ? JSON.parse(b.toString('utf8', r[0], r[1])) : undefined);

export function buildIndex(dir: string, replayFile: string): ReplayIndex {
  const bytes = statSync(replayFile).size;
  if (bytes > MAX_INDEX_BYTES) throw new Error(`回放 ${bytes} 字节超过索引上限 ${MAX_INDEX_BYTES}`);
  const b = readFileSync(replayFile);
  const top = topLevel(b);
  const eventTypes: Record<string, number> = {};
  const eventsByActor: Record<string, Record<string, number>> = {};
  const reasons: Record<string, number> = {};
  const events = indexArray(b, path.basename(replayFile), top.get('events'), (e) => {
    inc(eventTypes, e.type);
    inc((eventsByActor[e.actor ?? (e.source === 'director' ? '(director)' : '(none)')] ??= {}), e.type);
    const why = eventReason(e);
    if (why) inc(reasons, why);
    return e.tick ?? 0;
  });
  const frames = indexArray(b, path.basename(replayFile), top.get('frames'), (f, i) => f.tick ?? i);
  const idx: ReplayIndex = {
    format: 'studio-agent.replay-index',
    version: 2,
    replay: { file: path.basename(replayFile), sha256: sha256(b), bytes, format: small(b, top.get('format')), version: small(b, top.get('version')) },
    id: small(b, top.get('id')),
    seed: small(b, top.get('seed')),
    durationTicks: small(b, top.get('durationTicks')),
    frames: frames.count,
    events: events.count,
    actors: (small(b, top.get('actors')) ?? []).map((a: any) => ({ id: a.id, team: a.team, role: a.role, name: a.name, spawnTick: a.spawnTick, removedTick: a.removedTick, owner: a.owner, template: a.template, maxHp: a.maxHp })),
    eventTypes,
    eventsByActor,
    reasons,
    checkpoints: small(b, top.get('checkpoints')) ?? [],
    summary: small(b, top.get('summary')) ?? {},
    arrays: { events, frames },
  };
  writeJson(path.join(dir, 'index.json'), idx);
  return idx;
}

export function* scan(dir: string, a: ArrayIndex, from: number, to: number): Generator<any> {
  if (!a.buckets.length) return;
  let start = a.buckets[0][1];
  for (const [t, off] of a.buckets) {
    if (t <= from) start = off;
    else break;
  }
  let end = a.end;
  for (const [t, off] of a.buckets) {
    if (t > to) {
      end = off;
      break;
    }
  }
  const fd = openSync(path.join(dir, a.file), 'r');
  try {
    const CHUNK = 512 * 1024;
    let pos = start;
    let carry = Buffer.alloc(0);
    while (pos < end || carry.length) {
      const n = Math.min(CHUNK, end - pos);
      const chunk = Buffer.alloc(n);
      if (n > 0) readSync(fd, chunk, 0, n, pos);
      pos += n;
      const buf = carry.length ? Buffer.concat([carry, chunk]) : chunk;
      let consumed = 0;
      const last = pos >= end;
      let i = 0;
      for (;;) {
        while (i < buf.length && (WS.has(buf[i]) || buf[i] === 0x2c)) i++;
        if (i >= buf.length) {
          consumed = buf.length;
          break;
        }
        let e: number;
        try {
          e = skipValue(buf, i);
        } catch {
          if (last) throw new Error(`索引区间内的元素不完整（${a.file}@${pos}）`);
          consumed = i;
          break;
        }
        yield JSON.parse(buf.toString('utf8', i, e));
        i = e;
        consumed = e;
      }
      carry = buf.subarray(consumed);
      if (last) break;
    }
  } finally {
    closeSync(fd);
  }
}

export function eventMatches(e: any, reason: string): boolean {
  const why = eventReason(e);
  if (why && (why === reason || why.split(':')[1] === reason)) return true;
  return [e.reason, e.code, e.cause, e.choice].some((v) => typeof v === 'string' && (v === reason || v.includes(reason)));
}

export type Judgment={tick:number;type:string;actor:string;value:string;target?:string;amount:number;crit:boolean};

export function judgmentReport(events:Judgment[],allies:string[]) {
  const bySkill:Record<string,number>=Object.create(null);
  const friendly=new Set(allies);
  const ticks=Math.max(1,events.at(-1)?.tick??0);
  let hits=0,misses=0,crits=0,damage=0,friendlyDamage=0,rejects=0,interrupts=0,skips=0;
  const active=new Set<string>();
  let uptimeTicks=0,previous=0;
  for (const e of events) {
    if (active.size) uptimeTicks+=e.tick-previous;
    previous=e.tick;
    if (e.type==='charge_start') active.add(e.actor);
    if (e.type==='charge_release'||e.type==='charge_cancel') active.delete(e.actor);
    if (e.type==='charge_cancel') interrupts++;
    if (e.type==='cast_reject') rejects++;
    if (e.type==='faction_skip') skips++;
    if (!friendly.has(e.actor)) continue;
    if (e.type==='hit_check') {
      if (e.amount>0) hits++;
      else misses++;
      if (e.crit && e.amount>0) crits++;
    }
    if (e.type!=='damage') continue;
    if (friendly.has(e.target??'')) friendlyDamage+=e.amount;
    damage+=e.amount;
    bySkill[e.value]=(bySkill[e.value]??0)+e.amount;
  }
  return {traceHash:sha256(JSON.stringify(events)),events,stats:{ticks,damage,dps:damage*20/ticks,bySkill,
    hits,misses,crits,interrupts,rejects,skips,friendlyDamage,chargeUptime:uptimeTicks/ticks}};
}

export function paperJudgments(log:string) {
  const events:Judgment[]=[];
  const allies=new Set<string>();
  const instances=new Map<string,string>();
  const pending=new Map<string,Judgment>();
  let first=-1,end=-1;
  for (const line of log.split('\n')) {
    const match=line.match(/\[Tickstage(Skill|Mobs|Link)\] (?:(?:Timeline (start|stop) ([\w.-]+))|([a-z_]+)) tick=(\d+) (.*)/);
    if (!match) continue;
    const [,plugin,action,timeline,kind,time,detail]=match;
    const fields=Object.fromEntries([...detail.matchAll(/(\w+)=(\S+)/g)].map(m=>[m[1],m[2]]));
    const tick=Number(time);
    if (!Number.isSafeInteger(tick)) throw new Error('无效的战斗 tick');
    if (first<0) first=tick;
    if (tick<first || tick-first>72000) throw new Error('战斗日志超过回放范围');
    if (end>=0 && tick>end) break;
    let actor=fields.from??fields.actor??fields.player??fields.id??fields.owner??'';
    let type=kind,value=fields.skill??fields.phase??fields.template??fields.result??detail;
    if (plugin==='Link') {
      type=action==='start'?'timeline_start':'timeline_cancel';
      value=timeline;
      if (action==='start') instances.set(fields.instance,actor);
      else actor=instances.get(fields.instance)??actor;
    }
    if (fields.sides?.startsWith('PLAYER_ALLY/')) allies.add(fields.from);
    if (fields.sides?.endsWith('/PLAYER_ALLY')) allies.add(fields.to);
    if (type==='bar_switch') value=detail.slice(detail.indexOf('slots=')+6);
    const event={tick:tick-first,type,actor,value,target:fields.to,amount:Number(fields.amount)||0,crit:fields.crit==='true'};
    const key=[tick,actor,fields.to].join('/');
    if (type==='damage') {
      event.value='melee';
      pending.set(key,event);
    }
    if (type==='hit_check') {
      const damage=pending.get(key);
      if (damage) {
        damage.value=value;
        damage.crit=event.crit;
        pending.delete(key);
      }
    }
    if (type==='summon_despawn' && fields.reason==='owner_DEATH') end=tick;
    events.push(event);
  }
  if (!events.length) throw new Error('缺少战斗事件');
  for (const event of pending.values()) events.push({...event,type:'hit_check'});
  events.sort((a,b)=>a.tick-b.tick);
  return judgmentReport(events,[...allies]);
}
