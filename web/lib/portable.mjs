// 便携重放包（studio-portable/1）的只读核对，规则与 crates/cli/src/portable.rs 的 verify() 对齐：
// 路径安全、无符号链接、逐文件摘要、无清单外文件、包内场景 = 原始场景 + 清单引用改写、无未登记引用。
// 另外核对与作品 report.json 的绑定（report.portable、sceneSha256、dependencies），并扫描本机绝对路径。
import { createHash } from 'node:crypto';
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';

export const PORTABLE_DIR = 'portable';
export const MANIFEST = 'portable.json';
export const FORMAT = 'studio-portable/1';
const MAX_FILES = 4096;
const MAX_BYTES = 512 * 1024 * 1024;
const MAX_MANIFEST_BYTES = 8 * 1024 * 1024;
const MAX_SCAN_BYTES = 64 * 1024 * 1024;

// 与 portable.rs 的 REF_FIELDS 一致：各轨道里指向文件的字段（`.` 分隔嵌套）。
const REF_FIELDS = {
  choreography: ['timeline', 'inputs'],
  model: ['model', 'director.events'],
  'item-fx': ['pack', 'timeline'],
  'spatial-fx': ['scene'],
};
const LAYERS_KEY = 'x-layers';

// ---------- 保留数字字面量的 JSON：用来按 serde_json 的规则重新序列化 ----------

class Num {
  constructor(lit) { this.lit = lit; }
}

function parseRaw(text) {
  let i = 0;
  const ws = () => { while (i < text.length && ' \t\n\r'.includes(text[i])) i++; };
  const fail = (msg) => { throw new SyntaxError(`${msg}（位置 ${i}）`); };
  function value() {
    ws();
    const c = text[i];
    if (c === '{') {
      i++;
      const map = new Map();
      ws();
      if (text[i] === '}') { i++; return map; }
      for (;;) {
        ws();
        if (text[i] !== '"') fail('应为字符串键');
        const k = string();
        ws();
        if (text[i++] !== ':') fail('应为冒号');
        map.set(k, value());
        ws();
        if (text[i] === ',') { i++; continue; }
        if (text[i] === '}') { i++; return map; }
        fail('应为逗号或 }');
      }
    }
    if (c === '[') {
      i++;
      const arr = [];
      ws();
      if (text[i] === ']') { i++; return arr; }
      for (;;) {
        arr.push(value());
        ws();
        if (text[i] === ',') { i++; continue; }
        if (text[i] === ']') { i++; return arr; }
        fail('应为逗号或 ]');
      }
    }
    if (c === '"') return string();
    for (const [lit, v] of [['true', true], ['false', false], ['null', null]]) {
      if (text.startsWith(lit, i)) { i += lit.length; return v; }
    }
    const m = /^-?(0|[1-9]\d*)(\.\d+)?([eE][+-]?\d+)?/.exec(text.slice(i, i + 400));
    if (!m) fail('无法识别的值');
    i += m[0].length;
    return new Num(m[0]);
  }
  function string() {
    const start = i;
    i++;
    while (i < text.length && text[i] !== '"') i += text[i] === '\\' ? 2 : 1;
    if (i >= text.length) fail('字符串未结束');
    i++;
    return JSON.parse(text.slice(start, i));
  }
  const v = value();
  ws();
  if (i !== text.length) fail('JSON 之后还有多余内容');
  return v;
}

// serde_json 的数字输出：整数按 u64/i64 原样，超范围或带小数/指数的按 f64 最短表示。
// 格式已用 target/release/studio portable 实测对照（out/gallery-portable-qa/serde-probe）。
function formatNum(lit) {
  if (/^-?\d+$/.test(lit)) {
    const b = BigInt(lit);
    if (lit.startsWith('-') && b === 0n) return '-0.0';
    if (b >= 0n && b <= 18446744073709551615n) return b.toString();
    if (b < 0n && b >= -9223372036854775808n) return b.toString();
  }
  return formatF64(Number(lit));
}

function formatF64(v) {
  if (!Number.isFinite(v)) throw new RangeError('数字超出 f64 范围');
  if (v === 0) return Object.is(v, -0) ? '-0.0' : '0.0';
  const sign = v < 0 ? '-' : '';
  const [mant, expStr] = Math.abs(v).toExponential().split('e');
  const digits = mant.replace('.', '');
  const n = digits.length;
  const kk = Number(expStr) + 1;
  const k = kk - n;
  let s;
  if (k >= 0 && kk <= 16) s = `${digits}${'0'.repeat(k)}.0`;
  else if (kk > 0 && kk <= 16) s = `${digits.slice(0, kk)}.${digits.slice(kk)}`;
  else if (kk > -5 && kk <= 0) s = `0.${'0'.repeat(-kk)}${digits}`;
  else {
    // serde_json 1.0.157（zmij）给正指数带 +：1e+16、1.5e+300；负指数照常：1e-7。
    const e = kk - 1;
    const exp = e > 0 ? `+${e}` : String(e);
    s = n === 1 ? `${digits}e${exp}` : `${digits[0]}.${digits.slice(1)}e${exp}`;
  }
  return sign + s;
}

const byteOrder = (a, b) => Buffer.compare(Buffer.from(a, 'utf8'), Buffer.from(b, 'utf8'));

// serde_json::to_vec_pretty：两空格缩进、键按字节序（BTreeMap）、空容器写成 {} / []。
function serialize(v, ind = '') {
  if (v === null) return 'null';
  if (v === true) return 'true';
  if (v === false) return 'false';
  if (v instanceof Num) return formatNum(v.lit);
  if (typeof v === 'string') return JSON.stringify(v);
  const inner = `${ind}  `;
  if (Array.isArray(v)) {
    if (!v.length) return '[]';
    return `[\n${v.map((x) => inner + serialize(x, inner)).join(',\n')}\n${ind}]`;
  }
  if (!v.size) return '{}';
  const keys = [...v.keys()].sort(byteOrder);
  return `{\n${keys.map((k) => `${inner}${JSON.stringify(k)}: ${serialize(v.get(k), inner)}`).join(',\n')}\n${ind}}`;
}

// RFC 6901，与 serde_json::Value::pointer 相同：数组下标不接受前导 + 和前导 0。
function pointerSlot(root, pointer) {
  if (pointer === '') return { get: () => root };
  if (!pointer.startsWith('/')) return null;
  const toks = pointer.slice(1).split('/').map((t) => t.replace(/~1/g, '/').replace(/~0/g, '~'));
  let cur = root;
  for (let j = 0; j < toks.length; j++) {
    const t = toks[j];
    const last = j === toks.length - 1;
    let key;
    if (cur instanceof Map) {
      if (!cur.has(t)) return null;
      key = t;
    } else if (Array.isArray(cur)) {
      if (!/^(0|[1-9]\d*)$/.test(t) || Number(t) >= cur.length) return null;
      key = Number(t);
    } else return null;
    if (last) {
      const holder = cur;
      return {
        get: () => (holder instanceof Map ? holder.get(key) : holder[key]),
        set: (val) => (holder instanceof Map ? holder.set(key, val) : (holder[key] = val)),
      };
    }
    cur = cur instanceof Map ? cur.get(key) : cur[key];
  }
  return null;
}
const pointerGet = (root, p) => pointerSlot(root, p)?.get();

/** 包内场景 = 原始场景里的登记引用换成包内路径；没有引用时就是原始字节（portable.rs::rewrite）。 */
export function rewriteScene(originBytes, pairs) {
  if (!pairs.length) return Buffer.from(originBytes);
  const raw = parseRaw(originBytes.toString('utf8'));
  for (const [pointer, to] of pairs) {
    const slot = pointerSlot(raw, pointer);
    if (!slot?.set) throw new Error(`原始场景缺少 ${pointer}`);
    slot.set(to);
  }
  return Buffer.from(`${serialize(raw)}\n`, 'utf8');
}

/** 场景里 x-layers 的有效文件引用（启用的已知轨道），与 portable.rs::scan_refs 的 active 部分一致。 */
export function sceneRefs(raw) {
  const out = [];
  const arr = raw instanceof Map ? raw.get(LAYERS_KEY) : null;
  if (!Array.isArray(arr)) return out;
  arr.forEach((e, i) => {
    if (!(e instanceof Map)) return;
    const kind = typeof e.get('kind') === 'string' ? e.get('kind') : '';
    const fields = REF_FIELDS[kind];
    if (!fields || e.get('enabled') === false) return;
    for (const role of fields) {
      const sub = `/${role.split('.').join('/')}`;
      const value = pointerGet(e, sub);
      if (typeof value === 'string') out.push({ pointer: `/${LAYERS_KEY}/${i}${sub}`, role, value });
    }
  });
  return out;
}

// ---------- 路径与文件 ----------

/** 包内相对路径（portable.rs::safe_rel）：/ 分隔、无空段、无 . 开头的段、无反斜杠、冒号和控制字符。 */
export function safePkgRel(s) {
  return typeof s === 'string' && s.length > 0 && s.length <= 1024 && !s.startsWith('/') && !s.includes('\\')
    // eslint-disable-next-line no-control-regex
    && !/[\u0000-\u001f\u007f-\u009f]/.test(s)
    && s.split('/').every((c) => c.length > 0 && !c.startsWith('.') && !c.includes(':'));
}

const sha256 = (buf) => createHash('sha256').update(buf).digest('hex');
const short = (h) => (typeof h === 'string' && h.length > 16 ? `${h.slice(0, 12)}…` : h);

function dirDigest(pairs) {
  return sha256(Buffer.from(pairs.map(([rel, sha]) => `${rel}\0${sha}\n`).join(''), 'utf8'));
}

// 递归列出非隐藏文件；符号链接单独记下，不跟随（与 portable.rs::list_files 同口径）。
async function listFiles(root) {
  const files = [];
  const links = [];
  const others = [];
  async function walk(dir, prefix) {
    const dirents = await fs.readdir(dir, { withFileTypes: true });
    dirents.sort((a, b) => byteOrder(a.name, b.name));
    for (const d of dirents) {
      if (d.name.startsWith('.')) continue;
      const rel = prefix ? `${prefix}/${d.name}` : d.name;
      if (d.isSymbolicLink()) links.push(rel);
      else if (d.isDirectory()) await walk(path.join(dir, d.name), rel);
      else if (d.isFile()) {
        files.push(rel);
        if (files.length > MAX_FILES + 3) throw Object.assign(new Error(`文件数超过 ${MAX_FILES}`), { code: 'too_many' });
      } else others.push(rel);
    }
  }
  await walk(root, '');
  return { files, links, others };
}

// ---------- 本机路径扫描 ----------

const LOCAL_PATTERNS = [
  ['posix_home', /\/(?:Users|home)\/[^/\s"'\\]+/],
  ['mac_temp', /\/(?:private\/)?var\/folders\//],
  ['tmp', /(?:^|["'\s=:(])\/(?:private\/)?tmp\//],
  ['windows_user', /[A-Za-z]:(?:\\\\|\\|\/)(?:Users|Documents and Settings)(?:\\\\|\\|\/)/],
  ['file_url', /file:\/\/\//],
];

/** 文本内容里的本机绝对路径。只返回类别和行号，不回显路径本身，避免再次泄露。 */
export function findLocalPaths(buf, extraNeedles = []) {
  if (buf.subarray(0, 8192).includes(0)) return [];
  // 太大的文本不扫，但也不当作干净：按含本机路径处理，默认不共享。
  if (buf.length > MAX_SCAN_BYTES) return [{ kind: 'unscanned', line: null }];
  const text = buf.toString('utf8');
  const hits = [];
  const lineOf = (idx) => text.slice(0, idx).split('\n').length;
  for (const [kind, re] of LOCAL_PATTERNS) {
    const m = re.exec(text);
    if (m) hits.push({ kind, line: lineOf(m.index) });
  }
  for (const needle of extraNeedles) {
    if (!needle || needle.length < 6) continue;
    const idx = text.indexOf(needle);
    if (idx >= 0 && !hits.some((x) => x.kind === 'machine_dir')) hits.push({ kind: 'machine_dir', line: lineOf(idx) });
  }
  return hits;
}

export const LOCAL_KIND_LABEL = {
  posix_home: '家目录路径（/Users/… 或 /home/…）',
  mac_temp: '系统临时目录（/var/folders/…）',
  tmp: '临时目录（/tmp/…）',
  windows_user: 'Windows 用户目录',
  file_url: 'file:/// 链接',
  machine_dir: '本机目录（查看器所在机器的家目录或扫描根目录）',
  unscanned: `文本文件超过 ${MAX_SCAN_BYTES / 1024 / 1024} MiB，未扫描本机路径`,
};

export function machineNeedles(roots = []) {
  const out = new Set();
  const home = os.homedir();
  if (home && home !== '/') out.add(home);
  for (const r of roots) if (r && r !== '/' && r !== home) out.add(r);
  return [...out];
}

// ---------- 核对 ----------

class Errs {
  constructor(prefix) { this.list = []; this.prefix = prefix; }
  push(code, where, message, extra = {}) {
    this.list.push({ code, path: where ? `${this.prefix}${where}` : this.prefix.replace(/\/$/, ''), message, ...extra });
  }
  digest(code, where, what, expected, actual) {
    this.push(code, where, `${what}摘要不符（清单 ${short(expected) || '缺失'}，实际 ${short(actual)}）`, { expected: expected || null, actual });
  }
}

async function readInside(root, rootReal, rel, field, errs, files) {
  if (!safePkgRel(rel)) {
    errs.push('portable_bad_path', field, `包内路径 ${JSON.stringify(rel)} 不合法（须为相对路径，不能有 ..、隐藏段、反斜杠或冒号）`);
    return null;
  }
  const abs = path.join(root, rel);
  let st;
  try {
    st = await fs.lstat(abs);
  } catch {
    errs.push('portable_missing', rel, `包内缺少 ${rel}`);
    return null;
  }
  if (st.isSymbolicLink()) {
    errs.push('portable_symlink', rel, `${rel} 是符号链接，已拒绝`);
    return null;
  }
  if (!st.isFile()) {
    errs.push('portable_missing', rel, `${rel} 不是普通文件`);
    return null;
  }
  const real = await fs.realpath(abs).catch(() => null);
  if (!real || !real.startsWith(rootReal + path.sep)) {
    errs.push('portable_escape', rel, `${rel} 解析到包外`);
    return null;
  }
  try {
    const bytes = await fs.readFile(real);
    files.set(rel, { rel, abs: real, size: bytes.length, sha256: sha256(bytes), mtimeMs: Math.round(st.mtimeMs) });
    return bytes;
  } catch (err) {
    errs.push('portable_unreadable', rel, `读取 ${rel} 失败：${err.code ?? err.message}`);
    return null;
  }
}

const s = (v) => (typeof v === 'string' ? v : '');
const isObj = (v) => !!v && typeof v === 'object' && !Array.isArray(v);

/** audio.rs::from_bytes 的 inputsSha256：配置摘要 + 是否用本机原版 + 各音源包（指针、摘要，按 packs 顺序）。 */
export function audioInputsSha256(configSha256, vanilla, packs) {
  let d = `audio\0studio-scene-audio/1\0${configSha256}\nvanilla\0${vanilla}\n`;
  for (const [pointer, sha] of packs) d += `${pointer}\0${sha}\n`;
  return sha256(Buffer.from(d, 'utf8'));
}

/** 由 inputsSha256 反推是否用了本机原版：只有一种取值对得上时返回 true/false，否则 null（摘要与输入对不上）。 */
export function vanillaFromInputs(inputsSha256, configSha256, packs) {
  const hit = [false, true].filter((v) => audioInputsSha256(configSha256, v, packs) === inputsSha256);
  return hit.length === 1 ? hit[0] : null;
}

// 清单的 audio 块（portable.rs::verify_audio）：两份配置的摘要、引用指向清单资源、
// audio.json = 原始配置 + 登记的 /packs/i 改写、没有未登记的 packs。
// 查看器另外核对：引用登记的摘要 = 资源摘要；inputsSha256 能由原始配置与音源摘要推导（顺带得出是否用了本机原版）。
async function verifyAudio(root, rootReal, m, assetSha, listed, errs, files) {
  const a = m.audio;
  if (a == null) return null;
  if (!isObj(a)) {
    errs.push('portable_bad_manifest', `${MANIFEST}#/audio`, 'audio 应是对象');
    return { present: true, vanilla: null };
  }
  const cfgRel = s(a.config);
  const orgRel = s(a.origin?.config);
  listed.add(cfgRel);
  listed.add(orgRel);
  const cfg = await readInside(root, rootReal, cfgRel, 'audio.config', errs, files);
  const org = await readInside(root, rootReal, orgRel, 'audio.origin', errs, files);
  for (const [b, rel, want, what] of [[cfg, cfgRel, s(a.sha256), '包内音效配置'], [org, orgRel, s(a.origin?.sha256), '原始音效配置']]) {
    if (b && files.get(rel).sha256 !== want) errs.digest('portable_audio_tampered', rel, what, want, files.get(rel).sha256);
  }
  let cfgRaw = null;
  let orgRaw = null;
  try { if (cfg) cfgRaw = parseRaw(cfg.toString('utf8')); } catch { /* 下面报错 */ }
  try { if (org) orgRaw = parseRaw(org.toString('utf8')); } catch { /* 推导时报错 */ }
  const refs = Array.isArray(a.references) ? a.references : [];
  const pairs = [];
  const pointers = new Set();
  for (const [i, r] of refs.entries()) {
    const pointer = s(r?.pointer);
    const to = s(r?.ref);
    const original = s(r?.original);
    if (!assetSha.has(to)) errs.push('portable_bad_reference', `audio.references[${i}]`, `音源引用 ${JSON.stringify(to)} 不是清单里的资源`);
    else if (s(r?.sha256) !== assetSha.get(to)) errs.push('portable_audio_mismatch', `${MANIFEST}#/audio/references/${i}`, `音源引用登记的摘要与资源 ${to} 的摘要不同`, { expected: assetSha.get(to) || null, actual: s(r?.sha256) || null });
    if (cfgRaw && pointerGet(cfgRaw, pointer) !== to) errs.push('portable_audio_mismatch', `${cfgRel}#${pointer}`, `包内音效配置此处应为 ${JSON.stringify(to)}`);
    if (orgRaw && pointerGet(orgRaw, pointer) !== original) errs.push('portable_origin_mismatch', `${orgRel}#${pointer}`, `原始音效配置此处应为 ${JSON.stringify(original)}`);
    pointers.add(pointer);
    pairs.push([pointer, to]);
  }
  if (cfgRaw) {
    const packs = cfgRaw instanceof Map && Array.isArray(cfgRaw.get('packs')) ? cfgRaw.get('packs') : [];
    packs.forEach((_, i) => {
      if (!pointers.has(`/packs/${i}`)) errs.push('portable_unlisted_reference', `${cfgRel}#/packs/${i}`, '音效配置的音源包未在清单登记');
    });
  } else if (cfg) {
    errs.push('portable_audio_tampered', cfgRel, '包内音效配置不是合法 JSON');
  }
  if (cfg && org) {
    let derived = null;
    try { derived = rewriteScene(org, pairs); } catch { /* 视为不符 */ }
    if (!derived || !derived.equals(cfg)) errs.push('portable_audio_mismatch', cfgRel, '包内音效配置不等于“原始配置 + 清单引用改写”的结果');
  }
  const vanilla = vanillaFromInputs(s(a.inputsSha256), s(a.origin?.sha256), refs.map((r) => [s(r?.pointer), s(r?.sha256)]));
  if (vanilla === null) errs.push('portable_audio_mismatch', `${MANIFEST}#/audio/inputsSha256`, 'audio.inputsSha256 不能由原始音效配置与音源摘要推导出来（清单被改过）', { actual: s(a.inputsSha256) || null });
  const render = Array.isArray(m.replay?.render) ? m.replay.render : [];
  return {
    present: true,
    config: cfgRel,
    references: refs.length,
    inputsSha256: s(a.inputsSha256) || null,
    vanilla,
    vanillaNote: typeof a.vanilla === 'string' ? a.vanilla : null,
    renderNeedsVanilla: render.includes('--audio-vanilla'),
  };
}

/**
 * 核对一个便携包目录。prefix 用于错误位置（作品内为 "portable/"）。
 * 返回 { ok, errors, manifest, manifestBytes, files: Map<rel,{abs,size,sha256}>, order: [rel...] }。
 */
export async function verifyPackage(root, { prefix = '' } = {}) {
  const errs = new Errs(prefix);
  const files = new Map();
  const result = { ok: false, errors: errs.list, manifest: null, files, order: [] };
  let rootReal;
  try {
    const st = await fs.lstat(root);
    if (st.isSymbolicLink()) {
      errs.push('portable_symlink', '', '便携包目录本身是符号链接，已拒绝');
      return result;
    }
    if (!st.isDirectory()) throw new Error('不是目录');
    rootReal = await fs.realpath(root);
  } catch {
    errs.push('portable_missing', '', '找不到便携包目录');
    return result;
  }
  const mpath = path.join(root, MANIFEST);
  const mst = await fs.lstat(mpath).catch(() => null);
  if (!mst) {
    errs.push('portable_manifest_missing', MANIFEST, `便携包里没有 ${MANIFEST}`);
    return result;
  }
  if (mst.isSymbolicLink()) {
    errs.push('portable_symlink', MANIFEST, `${MANIFEST} 是符号链接，已拒绝`);
    return result;
  }
  if (!mst.isFile() || mst.size > MAX_MANIFEST_BYTES) {
    errs.push('portable_bad_manifest', MANIFEST, mst.isFile() ? `${MANIFEST} 超过 8 MB` : `${MANIFEST} 不是普通文件`);
    return result;
  }
  const mbytes = await readInside(root, rootReal, MANIFEST, MANIFEST, errs, files);
  if (!mbytes) return result;
  let m;
  try {
    m = JSON.parse(mbytes.toString('utf8'));
  } catch (err) {
    errs.push('portable_bad_manifest', MANIFEST, `${MANIFEST} 不是合法 JSON：${err.message}`);
    return result;
  }
  if (!m || typeof m !== 'object' || m.format !== FORMAT) {
    errs.push('portable_bad_manifest', MANIFEST, `format 应为 ${FORMAT}，得到 ${JSON.stringify(m?.format ?? null)}`);
    return result;
  }
  result.manifest = m;
  result.manifestSha256 = sha256(mbytes);

  const sceneRel = s(m.scene);
  const originRel = s(m.origin?.scene);
  const listed = new Set([MANIFEST, sceneRel, originRel]);
  const scene = await readInside(root, rootReal, sceneRel, 'scene', errs, files);
  const origin = await readInside(root, rootReal, originRel, 'origin.scene', errs, files);
  if (scene && files.get(sceneRel).sha256 !== s(m.sceneSha256)) errs.digest('portable_scene_tampered', sceneRel, '包内场景', s(m.sceneSha256), files.get(sceneRel).sha256);
  if (origin && files.get(originRel).sha256 !== s(m.origin?.sceneSha256)) errs.digest('portable_origin_tampered', originRel, '原始场景', s(m.origin?.sceneSha256), files.get(originRel).sha256);

  const assetNames = new Set();
  const assetSha = new Map();
  let total = 0;
  const assets = Array.isArray(m.assets) ? m.assets : [];
  for (const [i, a] of assets.entries()) {
    const name = s(a?.path);
    if (!name.startsWith('assets/') || !safePkgRel(name)) {
      errs.push('portable_bad_path', `assets[${i}]`, `资源路径 ${JSON.stringify(name)} 必须是 assets/ 下的安全相对路径`);
      continue;
    }
    assetNames.add(name);
    const expect = s(a.sha256);
    assetSha.set(name, expect);
    if (a.kind === 'dir') {
      const before = errs.list.length;
      const pairs = [];
      const list = Array.isArray(a.files) ? a.files : [];
      if (list.length > MAX_FILES) {
        errs.push('portable_too_large', name, `资源包目录登记了 ${list.length} 个文件，超过 ${MAX_FILES}`);
        continue;
      }
      for (const f of list) {
        const rel = `${name}/${s(f?.path)}`;
        listed.add(rel);
        const b = await readInside(root, rootReal, rel, rel, errs, files);
        if (!b) continue;
        total += b.length;
        const actual = files.get(rel).sha256;
        if (actual !== s(f.sha256)) errs.digest('portable_tampered', rel, '资源文件', s(f.sha256), actual);
        pairs.push([s(f.path), actual]);
      }
      pairs.sort((x, y) => byteOrder(x[0], y[0]));
      if (errs.list.length === before && dirDigest(pairs) !== expect) errs.digest('portable_tampered', name, '资源包目录', expect, dirDigest(pairs));
    } else {
      listed.add(name);
      const b = await readInside(root, rootReal, name, name, errs, files);
      if (b) {
        total += b.length;
        if (files.get(name).sha256 !== expect) errs.digest('portable_tampered', name, '资源文件', expect, files.get(name).sha256);
      }
    }
    if (total > MAX_BYTES) {
      errs.push('portable_too_large', '', '便携包资源总量超过 512 MiB');
      break;
    }
  }

  result.audio = await verifyAudio(root, rootReal, m, assetSha, listed, errs, files);

  try {
    const { files: all, links, others } = await listFiles(rootReal);
    for (const l of links) errs.push('portable_symlink', l, `包内不允许符号链接：${l}`);
    for (const o of others) errs.push('portable_unexpected_file', o, `${o} 不是普通文件或目录`);
    for (const f of all) if (!listed.has(f)) errs.push('portable_unexpected_file', f, `${f} 不在清单里（包被加入了未登记的文件）`);
  } catch (err) {
    errs.push(err.code === 'too_many' ? 'portable_too_large' : 'portable_unreadable', '', err.code === 'too_many' ? err.message : `遍历便携包失败（${err.code ?? '未知错误'}）`);
  }

  let sceneRaw = null;
  let originRaw = null;
  try { if (scene) sceneRaw = parseRaw(scene.toString('utf8')); } catch { /* 下面报错 */ }
  try { if (origin) originRaw = parseRaw(origin.toString('utf8')); } catch { /* 推导时报错 */ }
  const pairs = [];
  const pointers = new Set();
  const refs = Array.isArray(m.references) ? m.references : [];
  for (const [i, r] of refs.entries()) {
    const pointer = s(r?.pointer);
    const to = s(r?.ref);
    const original = s(r?.original);
    if (!assetNames.has(to)) errs.push('portable_bad_reference', `references[${i}]`, `引用 ${JSON.stringify(to)} 不是清单里的资源`);
    if (sceneRaw && pointerGet(sceneRaw, pointer) !== to) errs.push('portable_scene_mismatch', `${sceneRel}#${pointer}`, `包内场景此处应为 ${JSON.stringify(to)}`);
    if (originRaw && pointerGet(originRaw, pointer) !== original) errs.push('portable_origin_mismatch', `${originRel}#${pointer}`, `原始场景此处应为 ${JSON.stringify(original)}`);
    pointers.add(pointer);
    pairs.push([pointer, to]);
  }
  if (sceneRaw) {
    for (const site of sceneRefs(sceneRaw)) {
      if (!pointers.has(site.pointer)) errs.push('portable_unlisted_reference', `${sceneRel}#${site.pointer}`, `场景引用 ${JSON.stringify(site.value)} 未在清单登记`);
    }
  } else if (scene) {
    errs.push('portable_scene_tampered', sceneRel, '包内场景不是合法 JSON');
  }
  if (!errs.list.length && scene && origin) {
    let derived = null;
    try { derived = rewriteScene(origin, pairs); } catch { /* 视为不符 */ }
    if (!derived || !derived.equals(scene)) {
      errs.push('portable_scene_mismatch', sceneRel, '包内场景不等于“原始场景 + 清单引用改写”的结果（除登记引用外还有改动）');
    }
  }

  result.order = [...listed].filter((rel) => files.has(rel));
  result.bytes = assets.reduce((n, a) => n + (Number.isFinite(a?.bytes) ? a.bytes : 0), 0);
  result.ok = errs.list.length === 0;
  return result;
}

// ---------- 与作品绑定 ----------

const RECOVER_PACK = './tickstage portable <作品目录> --out <新目录>';
// 拼进“可复制命令”的包内字符串只允许这些字符，防止自洽的恶意包借提示注入 shell。
const SHELL_SAFE = /^[A-Za-z0-9._/@=+,-]+$/;
const shellSafe = (...parts) => parts.every((x) => typeof x === 'string' && SHELL_SAFE.test(x));
const depKey = (layer, role, sha) => `${layer}\u0000${role}\u0000${sha}`;

function relativeSource(src) {
  const ref = typeof src?.ref === 'string' ? src.ref : null;
  if (!ref || ref.startsWith('/') || /^[A-Za-z]:/.test(ref) || ref.split(/[\\/]/).includes('..')) return null;
  return ref;
}

// 便携包的音效块与作品 report 绑定：配置摘要（首次渲染 = 原始配置；由包重渲 = 包内配置）、inputsSha256、
// 每个音源包的（指针、摘要）一一对应，以及 report.portable.audio 的摘要。
function bindAudio(report, m, out, problem) {
  const ra = isObj(report.audio) ? report.audio : null;
  const ma = isObj(m.audio) ? m.audio : null;
  const pa = report.portable?.audio;
  if (!ra && !ma) {
    if (pa != null) problem('portable_audio_mismatch', 'report.json#/portable/audio', 'report.portable 登记了音效配置，但便携包和 report 都没有音效');
    return;
  }
  if (ra && !ma) {
    problem('portable_audio_missing', `${PORTABLE_DIR}/${MANIFEST}#/audio`, '作品有音效（report.audio），但便携包没有音效配置；按包重放会丢失声音');
    return;
  }
  if (!ra) {
    problem('portable_audio_mismatch', 'report.json#/audio', '便携包带音效配置，但 report.json 没有 audio 记录，无法与渲染时的声音绑定');
    return;
  }
  const cfgSha = s(ra.config?.sha256);
  out.audioBindsTo = !cfgSha ? null : cfgSha === s(ma.origin?.sha256) ? 'origin' : cfgSha === s(ma.sha256) ? 'package' : null;
  if (!out.audioBindsTo) {
    problem('portable_audio_mismatch', `${PORTABLE_DIR}/${s(ma.origin?.config) || 'origin.audio.json'}`, '便携包的原始音效配置和包内音效配置都不是这个作品渲染时用的配置（与 report.audio.config.sha256 不符）', { expected: cfgSha || null, actual: s(ma.origin?.sha256) || null });
  }
  if (s(ra.inputsSha256) !== s(ma.inputsSha256)) {
    problem('portable_dependency_drift', `${PORTABLE_DIR}/${MANIFEST}#/audio/inputsSha256`, '便携包的音效输入摘要与 report.audio.inputsSha256 不同', { expected: s(ra.inputsSha256) || null, actual: s(ma.inputsSha256) || null });
  }
  const want = new Map((Array.isArray(ra.packs) ? ra.packs : []).map((p) => [s(p?.pointer), s(p?.sha256)]));
  const refs = Array.isArray(ma.references) ? ma.references : [];
  for (const r of refs) {
    const ptr = s(r?.pointer);
    if (!want.has(ptr)) problem('portable_dependency_drift', `${PORTABLE_DIR}/${MANIFEST}#/audio/references`, `清单的音源包 ${ptr} 不在 report.audio.packs 里`, { actual: s(r?.sha256) || null });
    else if (want.get(ptr) !== s(r?.sha256)) problem('portable_dependency_drift', `${PORTABLE_DIR}/${MANIFEST}#/audio/references`, `音源包 ${ptr} 的摘要与 report.audio.packs 记录的不同`, { expected: want.get(ptr) || null, actual: s(r?.sha256) || null });
    want.delete(ptr);
  }
  for (const [ptr, sha] of want) problem('portable_dependency_drift', 'report.json#/audio/packs', `report 记录的音源包 ${ptr} 没有出现在便携包清单里`, { expected: sha || null });
  if (report.portable) {
    if (!isObj(pa)) problem('portable_audio_mismatch', 'report.json#/portable/audio', 'report.portable 没有登记音效配置，但便携包里有');
    else {
      if (pa.config !== ma.config) problem('portable_audio_mismatch', 'report.json#/portable/audio/config', 'report.portable.audio.config 与清单不符', { expected: s(pa.config) || null, actual: s(ma.config) || null });
      if (pa.inputsSha256 !== ma.inputsSha256) problem('portable_audio_mismatch', 'report.json#/portable/audio/inputsSha256', 'report.portable.audio.inputsSha256 与清单不符', { expected: s(pa.inputsSha256) || null, actual: s(ma.inputsSha256) || null });
      if (Number.isFinite(pa.references) && pa.references !== refs.length) problem('portable_audio_mismatch', 'report.json#/portable/audio/references', `report 记录 ${pa.references} 个音源引用，清单有 ${refs.length} 个`);
    }
  }
}

/**
 * 作品的独立重放状态。sceneInfo = { ok, sha256, bytes }（作品目录 scene.json）。
 * 返回的 files 带绝对路径，只在服务端使用；publicReplay() 去掉它们。
 */
export async function inspectReplay(dir, report, sceneInfo, { roots = [] } = {}) {
  const pr = report.portable;
  const deps = Array.isArray(report.dependencies) ? report.dependencies : [];
  const out = { state: 'none', label: '', problems: [], hints: [], files: null, localPaths: [], manifestSha256: null, counts: null, replay: null, audio: null };
  const hint = (text, command) => out.hints.push(command ? { text, command } : { text });
  const problem = (code, where, message, extra = {}) => out.problems.push({ code, path: where, message, ...extra });

  let sceneRaw = null;
  if (sceneInfo?.ok) {
    try { sceneRaw = parseRaw(sceneInfo.bytes.toString('utf8')); } catch { /* 下面判断 */ }
  }
  const schema = sceneRaw instanceof Map && typeof sceneRaw.get('schema') === 'string' ? sceneRaw.get('schema') : null;
  const sceneHasRefs = sceneRaw ? sceneRefs(sceneRaw).length > 0 : false;

  if (report.status === 'failed') {
    out.state = 'na';
    out.label = '渲染失败，不提供重放';
    return out;
  }

  const pkgDir = path.join(dir, PORTABLE_DIR);
  const hasDir = !!(await fs.lstat(pkgDir).catch(() => null));

  if (pr && typeof pr === 'object' && pr.status && pr.status !== 'ok') {
    out.state = 'failed';
    out.label = '便携包生成失败';
    const errs = Array.isArray(pr.errors) ? pr.errors.slice(0, 50) : [];
    for (const e of errs) problem(s(e?.code) || 'portable_failed', s(e?.path) || 'report.json#/portable', s(e?.message) || JSON.stringify(e));
    if (!errs.length) problem('portable_failed', 'report.json#/portable', `report.portable.status 为 ${JSON.stringify(pr.status)}`);
    hint('修好依赖后重新渲染，或单独补包：', RECOVER_PACK);
    return out;
  }

  if (!pr && !hasDir) {
    // 与 portable.rs::work_has_deps 一致：有音效（report.audio）也算外部依赖（音效配置与音源包）。
    if (deps.length || sceneHasRefs || report.audio != null) {
      out.state = 'missing';
      out.label = '缺便携包，不能独立重放';
      problem('portable_missing', 'portable/', deps.length
        ? `report.dependencies 登记了 ${deps.length} 个外部依赖，但作品目录里没有 portable/；离开原仓库后无法重放`
        : sceneHasRefs ? '场景通过 x-layers 引用外部文件，但作品目录里没有 portable/；离开原仓库后无法重放'
          : '作品有音效（report.audio，依赖音效配置与音源包），但作品目录里没有 portable/；离开原仓库后无法按原音源重放');
      hint('在原仓库补生成便携包（旧作品按 report.source 定位依赖并核对摘要，必要时加 --base <原场景目录>）：', RECOVER_PACK);
      hint('或重新渲染，新版 CLI 默认生成 portable/。');
      return out;
    }
    if (!sceneInfo?.ok) {
      out.state = 'na';
      out.label = '没有 scene.json，无法重放';
      return out;
    }
    if (schema || !sceneRaw) {
      out.state = 'na';
      out.label = schema ? `scene.json 是 ${schema} 记录，不是可重放的 studio 场景` : 'scene.json 不是合法 JSON，无法重放';
      if (schema) hint('这类作品的画面由交付包重新生成，见 release.json / scene.json 里的来源记录。');
      return out;
    }
    if (report.sceneSha256 && sceneInfo.sha256 !== String(report.sceneSha256).toLowerCase()) {
      out.state = 'invalid';
      out.label = 'scene.json 已改动，不能按原样重放';
      problem('portable_scene_tampered', 'scene.json', 'scene.json 的实际 sha256 与 report.sceneSha256 不一致', { expected: report.sceneSha256, actual: sceneInfo.sha256 });
      hint('从原仓库重新渲染，或找回与 report.sceneSha256 一致的场景文件。');
      return out;
    }
    out.state = 'self-contained';
    out.label = '场景自包含，作品目录可直接重放';
    hint('解压完整作品 ZIP 后在新目录校验：', './tickstage validate ./<解压出的作品目录> --strict');
    return out;
  }

  if (!pr) problem('portable_unbound', 'report.json#/portable', '作品目录里有 portable/，但 report.json 没有 portable 字段，无法与渲染记录绑定');
  else {
    if (pr.dir !== PORTABLE_DIR) problem('portable_bad_path', 'report.json#/portable/dir', `report.portable.dir 应为 "${PORTABLE_DIR}"（CLI 只认作品目录下的 portable/），当前为 ${JSON.stringify(pr.dir ?? null)}`);
    if (pr.manifest !== `${PORTABLE_DIR}/${MANIFEST}`) problem('portable_bad_path', 'report.json#/portable/manifest', `report.portable.manifest 应为 "${PORTABLE_DIR}/${MANIFEST}"`);
  }
  if (!hasDir) {
    out.state = 'missing';
    out.label = 'report 登记了便携包，但 portable/ 不存在';
    problem('portable_missing', 'portable/', '便携包目录丢失');
    hint('在原仓库重新生成：', RECOVER_PACK);
    return out;
  }

  const v = await verifyPackage(pkgDir, { prefix: `${PORTABLE_DIR}/` });
  out.problems.push(...v.errors);
  const m = v.manifest;
  out.manifestSha256 = v.manifestSha256 ?? null;
  out.audio = v.audio ?? null;
  if (m) {
    out.counts = { assets: Array.isArray(m.assets) ? m.assets.length : 0, references: Array.isArray(m.references) ? m.references.length : 0, bytes: v.bytes, files: v.order.length };
    out.replay = { validate: Array.isArray(m.replay?.validate) ? m.replay.validate.map(String) : null, render: Array.isArray(m.replay?.render) ? m.replay.render.map(String) : null };
    out.sceneSha256 = s(m.sceneSha256) || null;
    out.originSceneSha256 = s(m.origin?.sceneSha256) || null;
    const reportScene = typeof report.sceneSha256 === 'string' ? report.sceneSha256.toLowerCase() : null;
    if (pr) {
      if (pr.manifestSha256 !== v.manifestSha256) problem('portable_manifest_tampered', 'portable/portable.json', '清单与 report.portable.manifestSha256 不符（清单在渲染后被改过）', { expected: pr.manifestSha256 ?? null, actual: v.manifestSha256 });
      if (pr.sceneSha256 !== m.sceneSha256) problem('portable_scene_tampered', 'report.json#/portable/sceneSha256', 'report.portable.sceneSha256 与清单不符', { expected: pr.sceneSha256 ?? null, actual: m.sceneSha256 ?? null });
      if (pr.originSceneSha256 !== m.origin?.sceneSha256) problem('portable_origin_tampered', 'report.json#/portable/originSceneSha256', 'report.portable.originSceneSha256 与清单不符', { expected: pr.originSceneSha256 ?? null, actual: m.origin?.sceneSha256 ?? null });
      if (Number.isFinite(pr.assets) && pr.assets !== out.counts.assets) problem('portable_tampered', 'portable/portable.json#/assets', `report 记录 ${pr.assets} 个资源，清单有 ${out.counts.assets} 个`);
      if (Number.isFinite(pr.references) && pr.references !== out.counts.references) problem('portable_tampered', 'portable/portable.json#/references', `report 记录 ${pr.references} 处引用，清单有 ${out.counts.references} 处`);
      if (Number.isFinite(pr.bytes) && pr.bytes !== v.bytes) problem('portable_tampered', 'portable/portable.json#/assets', `report 记录资源共 ${pr.bytes} 字节，清单为 ${v.bytes} 字节`);
    }
    // 首次渲染：report.sceneSha256 = 原始场景；由包重渲（docs/portable.md §5）：= 包内改写后的 scene.json。
    out.bindsTo = !reportScene ? null : m.origin?.sceneSha256 === reportScene ? 'origin' : m.sceneSha256 === reportScene ? 'package' : null;
    if (reportScene && !out.bindsTo) problem('portable_origin_mismatch', 'portable/origin.scene.json', '便携包的原始场景和包内场景都不是这个作品渲染时的场景（与 report.sceneSha256 不符）', { expected: reportScene, actual: m.origin?.sceneSha256 ?? null });
    if (deps.length) {
      const want = new Map();
      for (const d of deps) {
        const k = depKey(s(d?.layer), s(d?.role), s(d?.sha256));
        want.set(k, (want.get(k) ?? 0) + 1);
      }
      const refs = Array.isArray(m.references) ? m.references : [];
      for (const r of refs) {
        const k = depKey(s(r?.layer), s(r?.role), s(r?.sha256));
        if (want.get(k)) want.set(k, want.get(k) - 1);
        else problem('portable_dependency_drift', `portable/portable.json#/references`, `清单引用 ${s(r?.layer)}/${s(r?.role)} 的摘要不在 report.dependencies 里`, { actual: s(r?.sha256) || null });
      }
      for (const [k, n] of want) if (n > 0) {
        const [layer, role, sha] = k.split('\u0000');
        problem('portable_dependency_drift', 'report.json#/dependencies', `report 记录的依赖 ${layer}/${role} 没有出现在便携包清单里`, { expected: sha });
      }
    }
    bindAudio(report, m, out, problem);
    if (sceneInfo?.ok && reportScene && sceneInfo.sha256 !== reportScene) {
      const from = [[s(m.origin?.scene), 'origin.scene.json 是渲染时的原始场景'], [s(m.scene), 'scene.json 就是这次渲染用的场景（作品由便携包重渲）']]
        .find(([rel]) => rel && v.files.get(rel)?.sha256 === reportScene);
      if (from) {
        const text = `作品目录的 scene.json 已在渲染后改动；便携包里的 ${from[1]}（sha256 与 report 一致），可以用它恢复`;
        if (shellSafe(from[0])) hint(`${text}：`, `cp ${PORTABLE_DIR}/${from[0]} scene.json`);
        else hint(`${text}（清单里的文件名含特殊字符，未生成命令）。`);
      }
    }
  }

  const needles = machineNeedles(roots);
  for (const rel of v.order) {
    const f = v.files.get(rel);
    const buf = await fs.readFile(f.abs).catch(() => null);
    if (!buf) continue;
    for (const hit of findLocalPaths(buf, needles)) out.localPaths.push({ file: `${PORTABLE_DIR}/${rel}`, kind: hit.kind, label: LOCAL_KIND_LABEL[hit.kind], line: hit.line });
  }
  for (const k of ['source']) {
    const ref = m?.origin?.[k]?.ref;
    if (typeof ref === 'string' && (ref.startsWith('/') || /^[A-Za-z]:/.test(ref)) && !out.localPaths.some((x) => x.file.endsWith(MANIFEST))) {
      out.localPaths.push({ file: `${PORTABLE_DIR}/${MANIFEST}`, kind: 'absolute_ref', label: 'origin.source.ref 是绝对路径', line: null });
    }
  }

  if (out.problems.length) {
    out.state = 'invalid';
    const codes = new Set(out.problems.map((p) => p.code));
    out.label = codes.has('portable_missing') ? '便携包缺文件，不能独立重放'
      : [...codes].some((c) => /tampered|mismatch|drift/.test(c)) ? '便携包被改动，不能独立重放'
        : '便携包核对未通过，不能独立重放';
    const src = relativeSource(report.source);
    hint('从原作品重新生成便携包（原文件不受影响）：', RECOVER_PACK);
    if (src && shellSafe(src)) hint('或从源场景重新生成：', `./tickstage portable ${src} --out <新目录>`);
    return out;
  }
  out.files = v.order.map((rel) => ({ ...v.files.get(rel), rel: `${PORTABLE_DIR}/${rel}`, pkgRel: rel }));
  if (out.localPaths.length) {
    out.state = 'private';
    out.label = '便携包含本机路径，默认不共享';
    hint('确认路径可以外传后，才用“仍然下载”取包；更稳妥的做法是在源场景里改成相对路径后重新生成。');
    return out;
  }
  out.state = 'ok';
  out.label = '可独立重放（便携包已核对）';
  hint('解压“仅便携包”ZIP 后，在新目录直接校验：', './tickstage validate ./<解压出的目录> --strict');
  if (out.replay?.render?.length) {
    if (shellSafe(...out.replay.render)) hint('在包目录下重渲（参数来自清单 replay.render）：', `./tickstage ${out.replay.render.join(' ')}`);
    else hint('清单 replay.render 含特殊字符，未生成重渲命令；请人工核对清单后再执行。');
  }
  return out;
}

export function publicReplay(r) {
  if (!r) return null;
  const { files, ...rest } = r;
  return { ...rest, fileCount: files?.length ?? 0, shareable: r.state === 'ok', downloadable: ['ok', 'private', 'needs-local'].includes(r.state) };
}

export { sha256 as sha256Hex };
