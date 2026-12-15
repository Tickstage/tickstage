/**
 * 回放索引：后端写出的 replay.json / decisions.json 原样保留，不复制。建索引时按字节扫描一遍，
 * 记下 events / frames / decisions 数组里每个 tick 桶第一个元素的字节偏移，只解析单个元素与小的顶层字段（不整体 JSON.parse）。
 * 查询只读取相关 tick 段的字节，不把整份回放装进内存或塞进 MCP 结果。
 */
import { closeSync, openSync, readFileSync, readSync, statSync } from 'node:fs';
import path from 'node:path';
import { sha256, writeJson } from './util.ts';

export const BUCKET = 50;
/** 拒绝为过大的回放建索引（建索引时整文件读入一次 Buffer）。 */
export const MAX_INDEX_BYTES = 1024 * 1024 * 1024;

/** 数组在原文件中的位置与按 tick 分桶的元素偏移：[桶起始 tick, 元素字节偏移, 元素序号]。 */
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
  arrays: { events: ArrayIndex; frames: ArrayIndex; decisions?: ArrayIndex };
  decisions?: { file: string; sha256: string; bytes: number; count: number; byActor: Record<string, number>; chosen: Record<string, number>; rejectReasons: Record<string, number>; failures: Record<string, number> };
}

const WS = new Set([0x20, 0x0a, 0x0d, 0x09]);
const QUOTE = 0x22;
const BACKSLASH = 0x5c;

function skipWs(b: Buffer, i: number): number {
  while (i < b.length && WS.has(b[i])) i++;
  return i;
}

/** 返回从 i 开始的一个 JSON 值的结束位置（不含）。UTF-8 多字节不会等于引号/反斜杠，按字节扫描安全。 */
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

/** 顶层对象各字段值的字节区间。 */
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

/** 遍历 [start, end) 内以逗号分隔的元素（start 处于元素开头或数组左括号之后）。 */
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

/** 遍历数组元素、逐个解析，记录 tick 桶偏移。 */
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

export function buildIndex(dir: string, replayFile: string, decisionsFile?: string): ReplayIndex {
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
  if (decisionsFile) {
    const db = readFileSync(decisionsFile);
    const dtop = topLevel(db);
    const byActor: Record<string, number> = {};
    const chosen: Record<string, number> = {};
    const rejectReasons: Record<string, number> = {};
    const failures: Record<string, number> = {};
    idx.arrays.decisions = indexArray(db, path.basename(decisionsFile), dtop.get('decisions'), (x) => {
      inc(byActor, x.actor);
      if (x.chosen?.option) inc(chosen, `${x.actor}:${x.chosen.option}`);
      for (const c of x.rejected ?? []) if (c.rejectReason) inc(rejectReasons, c.rejectReason);
      for (const f of x.failures ?? []) inc(failures, typeof f === 'string' ? f : String(f?.code ?? f?.reason ?? JSON.stringify(f)));
      return x.tick ?? 0;
    });
    idx.decisions = { file: path.basename(decisionsFile), sha256: sha256(db), bytes: db.length, count: idx.arrays.decisions.count, byActor, chosen, rejectReasons, failures };
  }
  writeJson(path.join(dir, 'index.json'), idx);
  return idx;
}

/** 读 [from, to] tick 段涉及的数组元素：只读取相关字节区间，逐个解析。 */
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
    // 分块读取：每块只解析完整元素，剩余字节拼到下一块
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

/** 决策追踪的紧凑形状（完整 ranked/considerations 不默认返回）。 */
export function compactDecision(x: any): Record<string, unknown> {
  const c = x.chosen;
  return {
    tick: x.tick,
    actor: x.actor,
    policy: x.policy,
    duty: x.duty,
    perceivedTick: x.perceivedTick,
    chosen: c ? { option: c.option, target: c.target, intent: c.intent, score: round(c.score) } : null,
    runnerUp: x.ranked?.[1] ? { option: x.ranked[1].option, target: x.ranked[1].target, score: round(x.ranked[1].score) } : undefined,
    rejected: (x.rejected ?? []).slice(0, 5).map((r: any) => ({ option: r.option, target: r.target, reason: r.rejectReason, detail: r.rejectDetail, score: round(r.score) })),
    rejectedTotal: x.rejectedTotal,
    counterfactuals: (x.counterfactuals ?? []).slice(0, 3),
    failures: x.failures?.length ? x.failures : undefined,
    perception: x.perception ? { enemiesVisible: x.perception.enemiesVisible, hazards: (x.perception.hazards ?? []).length } : undefined,
  };
}

function round(n: unknown): unknown {
  return typeof n === 'number' ? Math.round(n * 1000) / 1000 : n;
}

export function decisionMatches(x: any, reason: string): boolean {
  if (x.chosen?.option === reason || x.chosen?.intent?.startsWith?.(reason)) return true;
  if ((x.rejected ?? []).some((r: any) => r.rejectReason === reason)) return true;
  if ((x.failures ?? []).some((f: any) => (typeof f === 'string' ? f : JSON.stringify(f)).includes(reason))) return true;
  return (x.counterfactuals ?? []).some((c: any) => c.blockedBy === reason || c.kind === reason);
}

export function eventMatches(e: any, reason: string): boolean {
  const why = eventReason(e);
  if (why && (why === reason || why.split(':')[1] === reason)) return true;
  return [e.reason, e.code, e.cause, e.choice].some((v) => typeof v === 'string' && (v === reason || v.includes(reason)));
}
