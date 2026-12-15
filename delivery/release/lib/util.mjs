import { createHash } from 'node:crypto';
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';

export const sha256 = (b) => createHash('sha256').update(b).digest('hex');
export const sha1 = (b) => createHash('sha1').update(b).digest('hex');
export const HEX64 = /^[0-9a-f]{64}$/;
export const ISO_TIME = /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}(:\d{2}(\.\d+)?)?(Z|[+-]\d{2}:?\d{2})$/;
export const SEMVER = /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-([0-9A-Za-z.-]+))?(?:\+[0-9A-Za-z.-]+)?$/;
export const NAME = /^[a-z0-9][a-z0-9_-]{0,63}$/;

// 统一的问题列表：每项 {code, message, path?, hint?}，与 studio-fx 的 JSON 输出风格一致。
export class Issues {
  constructor() { this.errors = []; this.warnings = []; }
  err(code, message, extra = {}) { this.errors.push({ code, message, ...extra }); }
  warn(code, message, extra = {}) { this.warnings.push({ code, message, ...extra }); }
  get ok() { return this.errors.length === 0; }
}

export class Fatal extends Error {
  constructor(code, message, extra = {}) { super(message); this.code = code; this.extra = extra; }
}

export async function readFileOr(file) {
  try { return await fs.readFile(file); } catch { return null; }
}

export function parseJson(buf) {
  try { return JSON.parse(buf.toString('utf8').replace(/^﻿/, '')); } catch { return undefined; }
}

export function isObj(v) { return v && typeof v === 'object' && !Array.isArray(v); }
export function str(v) { return typeof v === 'string' && v.trim() ? v.trim() : null; }

export async function isFile(p) {
  const st = await fs.lstat(p).catch(() => null);
  return !!st && st.isFile();
}

export async function exists(p) {
  return !!(await fs.lstat(p).catch(() => null));
}

export function stableJson(v) { return `${JSON.stringify(v, null, 2)}\n`; }

// ---------- 语义版本范围，如 "StudioFxPlayer >=0.1.0 <0.2.0" ----------

function cmpSemver(a, b) {
  const pa = SEMVER.exec(a); const pb = SEMVER.exec(b);
  if (!pa || !pb) return NaN;
  for (let i = 1; i <= 3; i++) {
    const d = Number(pa[i]) - Number(pb[i]);
    if (d) return Math.sign(d);
  }
  if (pa[4] && !pb[4]) return -1;
  if (!pa[4] && pb[4]) return 1;
  return pa[4] === pb[4] ? 0 : (pa[4] < pb[4] ? -1 : 1);
}

export function parsePluginRequirement(spec) {
  const parts = String(spec ?? '').trim().split(/\s+/).filter(Boolean);
  if (parts.length < 2) return null;
  const [name, ...ranges] = parts;
  const conds = [];
  for (const r of ranges) {
    const m = /^(>=|<=|>|<|=)?(.+)$/.exec(r);
    if (!m || !SEMVER.test(m[2])) return null;
    conds.push({ op: m[1] ?? '=', version: m[2] });
  }
  return { name, conds, text: spec };
}

export function satisfies(version, conds) {
  return conds.every(({ op, version: v }) => {
    const c = cmpSemver(version, v);
    if (Number.isNaN(c)) return false;
    return op === '>=' ? c >= 0 : op === '<=' ? c <= 0 : op === '>' ? c > 0 : op === '<' ? c < 0 : c === 0;
  });
}

// plugin.yml 只读顶层标量（name/version/main/api-version），不实现完整 YAML。
export function parsePluginYml(text) {
  const out = {};
  for (const line of text.split(/\r?\n/)) {
    const m = /^([A-Za-z][\w-]*):\s*(.*?)\s*$/.exec(line);
    if (!m || !m[2] || m[2].startsWith('#')) continue;
    out[m[1]] = m[2].replace(/^(['"])(.*)\1$/, '$2');
  }
  return out;
}

// ---------- 隐私扫描 ----------

// 公开安装包与作品库可下载文件里不允许出现本机路径、用户名、主机名等。返回命中的规则名（不回显命中内容本身）。
export function privacyPatterns() {
  const pats = [
    { rule: 'posix_home', re: /\/(Users|home)\/[^/\s"']+/ },
    { rule: 'windows_home', re: /[A-Za-z]:\\\\?(Users|Documents and Settings)\\/i },
    { rule: 'private_tmp', re: /\/(private\/)?var\/folders\// },
    { rule: 'email', re: /[A-Za-z0-9._%+-]+@(?:[A-Za-z][A-Za-z0-9-]*\.)+[A-Za-z]{2,}(?![\w.-])/ },
  ];
  const COMMON = new Set(['root', 'admin', 'user', 'users', 'node', 'runner', 'ubuntu', 'debian', 'build', 'builder', 'ci', 'docker', 'localhost', 'server', 'minecraft', 'paper', 'studio', 'player']);
  const esc = (v) => v.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  const word = (rule, v) => {
    if (!v || v.length < 4 || COMMON.has(v.toLowerCase())) return;
    pats.push({ rule, re: new RegExp(`(^|[^A-Za-z0-9_-])${esc(v)}($|[^A-Za-z0-9_-])`, 'i') });
  };
  try { const h = os.homedir(); if (h && h.length > 1) pats.push({ rule: 'home_dir', literal: h }); } catch {}
  try { word('user_name', os.userInfo().username); } catch {}
  // 主机名只在带 . 或 - 时按整串匹配（如 Someones-MacBook.local），避免 book 这类短名误伤 minecraft:item/book。
  try { const h = os.hostname(); if (/[.-]/.test(h) && h.length >= 6) pats.push({ rule: 'host_name', literal: h }); } catch {}
  return pats;
}

export function privacyHits(buf, pats = privacyPatterns()) {
  const text = buf.toString('latin1');
  const hits = [];
  for (const p of pats) {
    if (p.literal ? text.includes(p.literal) : p.re.test(text)) hits.push(p.rule);
  }
  return hits;
}

export function toPosixRel(from, to) {
  return path.relative(from, to).split(path.sep).join('/');
}
