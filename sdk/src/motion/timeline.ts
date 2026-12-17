import { finite, invalid } from './check.ts';

/**
 * 共用的命名整刻。marks 直接写入粒子或技能，range 可传 clip.sample 或展开给 progress。
 * events 按时间列出 [start,end) 内的标记，同刻按对象键顺序，省略边界时返回全部。
 */
export function timeline<K extends string>(input: Record<K, number>) {
  const marks = Object.freeze({ ...input });
  const ordered = (Object.keys(marks) as K[]).map(name => {
    const tick = marks[name];
    if (!name.trim() || !Number.isSafeInteger(tick) || tick < 0) {
      invalid(`timeline.${name}`, '标记需要非空名称和非负整 tick');
    }
    return Object.freeze({ name, tick });
  }).sort((a, b) => a.tick - b.tick);

  function range(from: K, to: K): [number, number] {
    if (!Object.hasOwn(marks, from) || !Object.hasOwn(marks, to) || marks[to] <= marks[from]) {
      invalid(`timeline.range(${from},${to})`, '需要两个存在且时间递增的标记');
    }
    return [marks[from], marks[to]];
  }

  function events(start = 0, end?: number) {
    finite('timeline.start', start);
    if (end !== undefined && finite('timeline.end', end) < start) invalid('timeline.end', '终点不能早于起点');
    return ordered.filter(e => e.tick >= start && (end === undefined || e.tick < end));
  }
  return { marks, range, events };
}
