/**
 * 带位置信息的 JSON 解析：记录每个 JSON Pointer 对应的行列，用于把后端报出的 pointer 定位回源文件。
 * 语法错误时抛出 JsonSyntaxError（含行列）。
 */

export interface Pos { line: number; column: number }

export class JsonSyntaxError extends Error {
  line: number;
  column: number;
  constructor(message: string, line: number, column: number) {
    super(message);
    this.line = line;
    this.column = column;
  }
}

export interface Parsed { value: unknown; positions: Map<string, Pos> }

export function escapePointer(seg: string | number): string {
  return String(seg).replace(/~/g, '~0').replace(/\//g, '~1');
}

export function splitPointer(p: string): string[] {
  if (p === '' || p === '/') return p === '' ? [] : [''];
  if (!p.startsWith('/')) throw new Error(`JSON Pointer 必须以 / 开头：${p}`);
  return p.slice(1).split('/').map((s) => s.replace(/~1/g, '/').replace(/~0/g, '~'));
}

export function joinPointer(segs: (string | number)[]): string {
  return segs.map((s) => '/' + escapePointer(s)).join('');
}

export function parseWithPositions(text: string): Parsed {
  const positions = new Map<string, Pos>();
  let i = 0;
  let line = 1;
  let col = 1;

  const fail = (msg: string): never => { throw new JsonSyntaxError(msg, line, col); };
  const adv = () => {
    if (text[i] === '\n') { line++; col = 1; } else { col++; }
    i++;
  };
  const ws = () => { while (i < text.length && ' \t\r\n'.includes(text[i])) adv(); };

  const str = (): string => {
    if (text[i] !== '"') fail('应为字符串');
    adv();
    let out = '';
    while (i < text.length && text[i] !== '"') {
      if (text[i] === '\\') {
        adv();
        const e = text[i];
        const map: Record<string, string> = { '"': '"', '\\': '\\', '/': '/', b: '\b', f: '\f', n: '\n', r: '\r', t: '\t' };
        if (e === 'u') {
          const hex = text.slice(i + 1, i + 5);
          if (!/^[0-9a-fA-F]{4}$/.test(hex)) fail('非法的 \\u 转义');
          out += String.fromCharCode(parseInt(hex, 16));
          for (let k = 0; k < 5; k++) adv();
          continue;
        }
        if (!(e in map)) fail(`非法转义 \\${e}`);
        out += map[e];
        adv();
      } else {
        if (text.charCodeAt(i) < 0x20) fail('字符串中有未转义的控制字符');
        out += text[i];
        adv();
      }
    }
    if (text[i] !== '"') fail('字符串未闭合');
    adv();
    return out;
  };

  const val = (ptr: string): unknown => {
    ws();
    positions.set(ptr, { line, column: col });
    const c = text[i];
    if (c === '{') {
      adv();
      const obj: Record<string, unknown> = {};
      ws();
      if (text[i] === '}') { adv(); return obj; }
      for (;;) {
        ws();
        const keyPos = { line, column: col };
        const k = str();
        if (Object.prototype.hasOwnProperty.call(obj, k)) fail(`重复的键 "${k}"`);
        ws();
        if (text[i] !== ':') fail('键后应为 :');
        adv();
        const child = ptr + '/' + escapePointer(k);
        Object.defineProperty(obj, k, { value: val(child), writable: true, enumerable: true, configurable: true });
        // 字段定位到键所在位置更直观
        positions.set(child, keyPos);
        ws();
        if (text[i] === ',') { adv(); continue; }
        if (text[i] === '}') { adv(); return obj; }
        fail('对象中应为 , 或 }');
      }
    }
    if (c === '[') {
      adv();
      const arr: unknown[] = [];
      ws();
      if (text[i] === ']') { adv(); return arr; }
      for (;;) {
        arr.push(val(ptr + '/' + arr.length));
        ws();
        if (text[i] === ',') { adv(); continue; }
        if (text[i] === ']') { adv(); return arr; }
        fail('数组中应为 , 或 ]');
      }
    }
    if (c === '"') return str();
    const m = /^-?(0|[1-9]\d*)(\.\d+)?([eE][+-]?\d+)?/.exec(text.slice(i, i + 64));
    if (m && m[0].length) {
      for (let k = 0; k < m[0].length; k++) adv();
      return Number(m[0]);
    }
    for (const [lit, v] of [['true', true], ['false', false], ['null', null]] as const) {
      if (text.startsWith(lit, i)) {
        for (let k = 0; k < lit.length; k++) adv();
        return v;
      }
    }
    return fail(i >= text.length ? '意外的文件结尾' : `意外的字符 ${JSON.stringify(c)}`);
  };

  const value = val('');
  ws();
  if (i < text.length) fail('JSON 之后还有多余内容');
  return { value, positions };
}

/** 找 pointer 在文件中的位置；不存在时回退到最近的已存在祖先（missing=true）。 */
export function locate(positions: Map<string, Pos>, pointer: string): { pointer: string; pos?: Pos; missing: boolean } {
  let p = pointer;
  let missing = false;
  for (;;) {
    const pos = positions.get(p);
    if (pos) return { pointer: p, pos, missing };
    if (p === '') return { pointer: p, missing: true };
    missing = true;
    p = p.slice(0, p.lastIndexOf('/'));
  }
}
