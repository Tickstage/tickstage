import { createHash } from 'node:crypto';
import { createReadStream, constants as fsc } from 'node:fs';
import fs from 'node:fs/promises';
import http from 'node:http';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { crc32 } from 'node:zlib';
import { applyAudioToReplay, blockAllSound, isAudioFile, isVideoFile, workAudio } from './audio.mjs';
import { inspectReplay } from './portable.mjs';
import { publicEntry, scanLibrary } from './scan.mjs';

const PUBLIC_DIR = fileURLToPath(new URL('../public/', import.meta.url));
const STATIC = {
  '/': ['index.html', 'text/html; charset=utf-8'],
  '/app.js': ['app.js', 'text/javascript; charset=utf-8'],
  '/style.css': ['style.css', 'text/css; charset=utf-8'],
  '/favicon.svg': ['favicon.svg', 'image/svg+xml'],
};
const MIME = {
  '.mp4': 'video/mp4', '.m4v': 'video/mp4', '.webm': 'video/webm', '.mov': 'video/quicktime',
  '.png': 'image/png', '.jpg': 'image/jpeg', '.jpeg': 'image/jpeg', '.webp': 'image/webp', '.gif': 'image/gif',
  '.json': 'application/json; charset=utf-8', '.zip': 'application/zip', '.jar': 'application/java-archive',
  '.txt': 'text/plain; charset=utf-8', '.log': 'text/plain; charset=utf-8',
  '.wav': 'audio/wav', '.ogg': 'audio/ogg', '.oga': 'audio/ogg', '.opus': 'audio/ogg', '.mp3': 'audio/mpeg', '.flac': 'audio/flac', '.m4a': 'audio/mp4', '.aac': 'audio/aac',
};
const ZIP_SAFE = (s) => String(s).replace(/[^\w.\-\u4e00-\u9fff]+/g, '_').replace(/^[._]+/, '') || 'work';
const LOOPBACK_HOSTS = new Set(['127.0.0.1', 'localhost', '[::1]', '::1']);

// 展示用路径：当前目录下给相对路径，家目录下用 ~ 缩写。
export function displayPath(abs, cwd = process.cwd(), home = os.homedir()) {
  const rel = path.relative(cwd, abs);
  if (rel === '') return '.';
  if (!rel.startsWith('..') && !path.isAbsolute(rel)) return rel.split(path.sep).join('/');
  if (home && (abs === home || abs.startsWith(home + path.sep))) return `~${abs.slice(home.length).split(path.sep).join('/')}`;
  return abs;
}

export function isLoopbackHost(host) {
  return LOOPBACK_HOSTS.has(host);
}

function hostAllowed(header) {
  if (!header) return false;
  const m = /^(\[[^\]]+\]|[^:]+)(?::\d+)?$/.exec(header.trim().toLowerCase());
  return !!m && LOOPBACK_HOSTS.has(m[1]);
}

function contentDisposition(type, filename) {
  const ascii = filename.replace(/[^\x20-\x7e]|["\\]/g, '_');
  return `${type}; filename="${ascii}"; filename*=UTF-8''${encodeURIComponent(filename)}`;
}

function baseHeaders(extra = {}) {
  return {
    'X-Content-Type-Options': 'nosniff',
    'Referrer-Policy': 'no-referrer',
    'Cross-Origin-Resource-Policy': 'same-origin',
    ...extra,
  };
}

function sendJson(res, status, body) {
  const data = Buffer.from(JSON.stringify(body));
  res.writeHead(status, baseHeaders({ 'Content-Type': 'application/json; charset=utf-8', 'Content-Length': data.length, 'Cache-Control': 'no-store' }));
  res.end(data);
}

function sendText(res, status, text) {
  res.writeHead(status, baseHeaders({ 'Content-Type': 'text/plain; charset=utf-8', 'Cache-Control': 'no-store' }));
  res.end(text);
}

// 解析单段 Range；多段请求退化为整文件。
export function parseRange(header, size) {
  if (!header) return null;
  const m = /^bytes=(\d*)-(\d*)$/.exec(header.trim());
  if (!m || (m[1] === '' && m[2] === '')) return null;
  let start;
  let end;
  if (m[1] === '') {
    const n = Number(m[2]);
    if (n === 0) return 'invalid';
    start = Math.max(0, size - n);
    end = size - 1;
  } else {
    start = Number(m[1]);
    end = m[2] === '' ? size - 1 : Math.min(Number(m[2]), size - 1);
  }
  if (start >= size || start > end) return 'invalid';
  return { start, end };
}

async function sendFile(req, res, file, { download, filename }) {
  const st = await fs.stat(file.abs).catch(() => null);
  if (!st || !st.isFile()) return sendText(res, 404, '文件已不存在，可能刚被删除或重新渲染，请刷新作品库。');
  const size = st.size;
  const type = MIME[path.extname(file.abs).toLowerCase()] ?? 'application/octet-stream';
  const headers = baseHeaders({
    'Content-Type': type,
    'Accept-Ranges': 'bytes',
    'Cache-Control': 'no-cache',
    'Last-Modified': st.mtime.toUTCString(),
    'Content-Disposition': contentDisposition(download ? 'attachment' : 'inline', filename),
  });
  const range = parseRange(req.headers.range, size);
  if (range === 'invalid') {
    res.writeHead(416, baseHeaders({ 'Content-Range': `bytes */${size}`, 'Content-Type': 'text/plain; charset=utf-8' }));
    return res.end('请求的字节范围超出文件大小。');
  }
  let status = 200;
  let start = 0;
  let end = size - 1;
  if (range) {
    status = 206;
    ({ start, end } = range);
    headers['Content-Range'] = `bytes ${start}-${end}/${size}`;
  }
  headers['Content-Length'] = size === 0 ? 0 : end - start + 1;
  res.writeHead(status, headers);
  if (req.method === 'HEAD' || size === 0) return res.end();
  const stream = createReadStream(file.abs, { start, end });
  stream.on('error', () => res.destroy());
  res.on('close', () => stream.destroy());
  stream.pipe(res);
}

// 存储式 ZIP（不压缩，带数据描述符），边读边写，内存占用与文件大小无关。
// 带 sha256 的文件在写出时逐字节核对：与核对时不同（下载途中被改）就中断连接，不交付半个或被改过的包。
async function sendZip(res, files, zipName, extraHeaders = {}) {
  res.writeHead(200, baseHeaders({
    'Content-Type': 'application/zip',
    'Cache-Control': 'no-store',
    'Content-Disposition': contentDisposition('attachment', zipName),
    ...extraHeaders,
  }));
  const folder = zipName.replace(/\.zip$/, '');
  const central = [];
  let offset = 0;
  const write = (buf) => new Promise((resolve, reject) => {
    offset += buf.length;
    if (res.write(buf)) return resolve();
    const onDrain = () => { res.off('close', onClose); resolve(); };
    const onClose = () => { res.off('drain', onDrain); reject(new Error('closed')); };
    res.once('drain', onDrain);
    res.once('close', onClose);
  });
  const dosTime = (d) => ((d.getHours() << 11) | (d.getMinutes() << 5) | (d.getSeconds() >> 1)) & 0xffff;
  const dosDate = (d) => (((d.getFullYear() - 1980) << 9) | ((d.getMonth() + 1) << 5) | d.getDate()) & 0xffff;
  try {
    for (const f of files) {
      const name = Buffer.from(`${folder}/${f.rel}`, 'utf8');
      const mtime = new Date(f.mtimeMs);
      const headerOffset = offset;
      const local = Buffer.alloc(30);
      local.writeUInt32LE(0x04034b50, 0);
      local.writeUInt16LE(20, 4);
      local.writeUInt16LE(0x0808, 6);
      local.writeUInt16LE(0, 8);
      local.writeUInt16LE(dosTime(mtime), 10);
      local.writeUInt16LE(dosDate(mtime), 12);
      local.writeUInt16LE(name.length, 26);
      await write(Buffer.concat([local, name]));
      let crc = 0;
      let size = 0;
      const hash = f.sha256 ? createHash('sha256') : null;
      if (f.data) {
        // 查看器生成的说明文件（不来自作品目录）。
        crc = crc32(f.data);
        size = f.data.length;
        hash?.update(f.data);
        await write(f.data);
      } else {
        const fh = await fs.open(f.abs, fsc.O_RDONLY | (fsc.O_NOFOLLOW ?? 0));
        try {
          for await (const chunk of fh.createReadStream({ autoClose: false })) {
            crc = crc32(chunk, crc);
            size += chunk.length;
            hash?.update(chunk);
            await write(chunk);
          }
        } finally {
          await fh.close();
        }
      }
      if (size >= 0xffffffff) throw new Error('文件过大');
      if (hash && hash.digest('hex') !== f.sha256) throw new Error(`${f.rel} 在下载途中被改动`);
      const desc = Buffer.alloc(16);
      desc.writeUInt32LE(0x08074b50, 0);
      desc.writeUInt32LE(crc >>> 0, 4);
      desc.writeUInt32LE(size, 8);
      desc.writeUInt32LE(size, 12);
      await write(desc);
      const cd = Buffer.alloc(46);
      cd.writeUInt32LE(0x02014b50, 0);
      cd.writeUInt16LE(20, 4);
      cd.writeUInt16LE(20, 6);
      cd.writeUInt16LE(0x0808, 8);
      cd.writeUInt16LE(dosTime(mtime), 12);
      cd.writeUInt16LE(dosDate(mtime), 14);
      cd.writeUInt32LE(crc >>> 0, 16);
      cd.writeUInt32LE(size, 20);
      cd.writeUInt32LE(size, 24);
      cd.writeUInt16LE(name.length, 28);
      cd.writeUInt32LE(headerOffset, 42);
      central.push(Buffer.concat([cd, name]));
    }
    const cdStart = offset;
    const cdBuf = Buffer.concat(central);
    await write(cdBuf);
    const eocd = Buffer.alloc(22);
    eocd.writeUInt32LE(0x06054b50, 0);
    eocd.writeUInt16LE(central.length, 8);
    eocd.writeUInt16LE(central.length, 10);
    eocd.writeUInt32LE(cdBuf.length, 12);
    eocd.writeUInt32LE(cdStart, 16);
    res.end(eocd);
  } catch {
    res.destroy();
  }
}

const hashFile = (f) => new Promise((resolve, reject) => {
  const h = createHash('sha256');
  createReadStream(f.abs).on('data', (c) => h.update(c)).on('end', () => resolve(h.digest('hex'))).on('error', reject);
});
async function readSmallJson(abs) {
  const st = await fs.stat(abs);
  if (st.size > 2 * 1024 * 1024) throw new Error('too_large');
  return JSON.parse((await fs.readFile(abs, 'utf8')).replace(/^\ufeff/, ''));
}

// 下载时重新读取 report.json 和 scene.json，把便携包逐文件核对一遍，并重新核对声音，不用扫描时的结果。
async function freshWork(e, roots) {
  if (!e.dirAbs || !e.files?.report?.ok) return { replay: e.replay ?? null, audio: blockAllSound(e.files, '无法重新读取 report.json，声音来源无法核实', { code: 'report_unreadable', path: 'report.json', message: 'report.json 已无法读取' }) };
  let report;
  try {
    report = await readSmallJson(e.files.report.abs);
    if (!report || typeof report !== 'object' || Array.isArray(report)) throw new Error('not_object');
  } catch {
    return {
      replay: { state: 'invalid', label: 'report.json 已无法读取', problems: [{ code: 'report_unreadable', path: 'report.json', message: 'report.json 已无法读取或不是合法 JSON，请刷新作品库' }], hints: [], localPaths: [] },
      audio: blockAllSound(e.files, 'report.json 已无法读取，声音来源无法核实', { code: 'report_unreadable', path: 'report.json', message: 'report.json 已无法读取' }),
    };
  }
  const sceneInfo = { ok: false };
  if (e.files.scene?.ok) {
    const bytes = await fs.readFile(e.files.scene.abs).catch(() => null);
    if (bytes) Object.assign(sceneInfo, { ok: true, bytes, sha256: createHash('sha256').update(bytes).digest('hex') });
  }
  const replay = await inspectReplay(e.dirAbs, report, sceneInfo, { roots });
  const audio = await workAudio(report, e.files, replay.audio, { hash: hashFile, readJson: readSmallJson });
  applyAudioToReplay(replay, audio);
  return { replay, audio };
}

const AUDIO_HEADER = (a, excluded) => (!a?.present ? 'none' : excluded ? `excluded-${a.state}` : a.state === 'original' ? 'included-verified' : `none-${a.state}`);

function audioNotice(e, audio, excluded, replay) {
  const lines = [
    `作品 ${e.id}：下面这些带声音的文件没有放进这个 ZIP。`,
    `原因：${audio.label}。`,
    ...excluded.map((f) => `- ${f.rel}`),
    '',
    audio.distribution === 'local-only'
      ? '它们含 Minecraft 原版声音，只能在渲染它们的机器上试听，不可公开、分享或复制到默认作品库。'
      : '在声音来源核实（或用原创音源重新渲染）之前，它们不随作品导出。',
  ];
  if (replay?.state === 'needs-local') {
    lines.push('', 'portable/ 里的便携包已逐文件核对，但不含这些声音：画面可以重放，声音不能完整重放。',
      audio.distribution === 'local-only' ? '要重现声音，接手方需要本机 Minecraft assets（STUDIO_AUDIO_ASSETS_ROOT / STUDIO_AUDIO_ASSET_INDEX）并加 --audio-vanilla；没有时只能加 --no-audio 重放画面。' : '在核实声音来源之前，只能加 --no-audio 重放画面。');
  }
  return Buffer.from(`${lines.join('\n')}\n`, 'utf8');
}

function problemText(r) {
  const lines = [`${r.label}。`];
  for (const p of r.problems ?? []) lines.push(`- [${p.code}] ${p.path}：${p.message}`);
  for (const l of r.localPaths ?? []) lines.push(`- [local_path] ${l.file}${l.line ? ` 第 ${l.line} 行` : ''}：${l.label}`);
  for (const h of r.hints ?? []) lines.push(`提示：${h.text}${h.command ? ` ${h.command}` : ''}`);
  return `${lines.join('\n')}\n`;
}

export function createGalleryServer({ roots, cwd = process.cwd() }) {
  const realRoots = roots.map((r) => path.resolve(r));
  let library = null;
  let index = new Map();
  let scanning = null;

  async function rescan() {
    if (!scanning) {
      scanning = scanLibrary(roots).then((lib) => {
        library = lib;
        index = new Map(lib.entries.map((e) => [e.key, e]));
        return lib;
      }).finally(() => { scanning = null; });
    }
    return scanning;
  }

  async function lookup(key) {
    if (!library) await rescan();
    let e = index.get(key);
    if (!e) {
      await rescan();
      e = index.get(key);
    }
    return e ?? null;
  }

  async function handle(req, res) {
    if (!hostAllowed(req.headers.host)) return sendText(res, 403, '只接受通过 127.0.0.1 或 localhost 访问。');
    if (req.method !== 'GET' && req.method !== 'HEAD') return sendText(res, 405, '作品库是只读的。');
    let url;
    try {
      url = new URL(req.url, 'http://localhost');
    } catch {
      return sendText(res, 400, '地址格式不正确。');
    }
    const p = url.pathname;

    if (STATIC[p]) {
      const [file, type] = STATIC[p];
      const data = await fs.readFile(path.join(PUBLIC_DIR, file));
      res.writeHead(200, baseHeaders({
        'Content-Type': type,
        'Cache-Control': 'no-cache',
        'Content-Security-Policy': "default-src 'self'; img-src 'self' data:; media-src 'self'; style-src 'self'; script-src 'self'; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'",
      }));
      return res.end(req.method === 'HEAD' ? undefined : data);
    }

    if (p === '/api/library') {
      const lib = url.searchParams.has('refresh') || !library ? await rescan() : library;
      return sendJson(res, 200, {
        scannedAt: lib.scannedAt,
        roots: lib.roots.map(({ index: i, input, path: abs, ok, problem, count }) => ({ index: i, input: displayPath(path.resolve(input), cwd), path: abs, ok, problem: problem ?? null, count: count ?? 0 })),
        issues: lib.issues.map((x) => x.text),
        entries: lib.entries.map(publicEntry),
      });
    }

    if (p === '/api/entry') {
      const e = await lookup(url.searchParams.get('key') ?? '');
      if (!e) return sendJson(res, 404, { error: '找不到这个作品版本，可能已被移走或删除。' });
      return sendJson(res, 200, publicEntry(e));
    }

    // /media/<key>/<artifact>  只提供索引里登记过的文件
    let m = /^\/media\/([^/]+)\/([\w.-]{1,64})$/.exec(p);
    if (m) {
      let key;
      try {
        key = decodeURIComponent(m[1]);
      } catch {
        return sendText(res, 400, '地址格式不正确。');
      }
      const e = await lookup(key);
      if (!e) return sendText(res, 404, '找不到这个作品版本。');
      const f = e.files?.[m[2]];
      if (!f || !f.ok) return sendText(res, 404, '这个作品没有该文件。');
      const download = url.searchParams.has('download');
      // 带声音的文件：本机内联播放照常；下载按当前文件重新核对声音，非原创 / 无法核实 / 与记录不符时拒绝。
      if (isAudioFile(f.rel) || isVideoFile(f.rel)) {
        const audio = download ? (await freshWork(e, realRoots)).audio : e.audio;
        if (audio?.blockedAbs?.has(f.abs)) {
          const why = audio.blocked.find((b) => b.rel === f.rel)?.reason ?? audio.label;
          if (download) return sendText(res, 403, `不提供下载：${f.rel} ${why}。\n${audio.label}。可以在作品库页面里本机试听；要分享，请用原创音源重新渲染（./tickstage render <场景> --audio <原创音效配置>）。\n`);
          res.setHeader('X-Studio-Audio', `local-playback-${audio.state}`);
        }
      }
      const filename = download ? `${e.id}-${path.basename(f.rel)}` : path.basename(f.rel);
      return sendFile(req, res, f, { download, filename });
    }

    // /bundle/<key>.zip：完整作品（白名单文件 + 核对通过的便携包）；/portable/<key>.zip：只有便携包。
    m = /^\/(bundle|portable)\/([^/]+)\.zip$/.exec(p);
    if (m) {
      let key;
      try {
        key = decodeURIComponent(m[2]);
      } catch {
        return sendText(res, 400, '地址格式不正确。');
      }
      const e = await lookup(key);
      if (!e) return sendText(res, 404, '找不到这个作品版本。');
      const allowLocal = url.searchParams.get('include-local-paths') === '1';
      const acceptNeedsLocal = url.searchParams.get('audio-needs-local') === '1';
      const portableOnly = m[1] === 'portable';
      const { replay: r, audio } = await freshWork(e, realRoots);
      const needsLocalAudio = !!(audio?.present && audio.replayNeedsLocal);
      const pkgUsable = r && (r.state === 'ok' || r.state === 'needs-local' || (r.state === 'private' && allowLocal));
      const pkgFiles = pkgUsable ? r.files : [];
      const audioSuffix = needsLocalAudio ? '-needs-local-audio' : '';

      if (portableOnly) {
        if (!r || !['ok', 'private', 'needs-local'].includes(r.state)) {
          const why = !r ? '这个作品没有便携包。' : problemText(r);
          return sendText(res, r && ['invalid', 'failed'].includes(r.state) ? 409 : 404, `不提供便携包下载：${why}`);
        }
        if (!pkgUsable) return sendText(res, 409, `便携包含本机绝对路径，默认不共享。确认可以外传后，在地址后加 ?include-local-paths=1 再下载。\n${problemText(r)}`);
        if (needsLocalAudio && !acceptNeedsLocal) {
          return sendText(res, 409, `这个便携包不能完整重放：${audio.label}。\n包本身已逐文件核对，不含原版声音；画面可以重放，声音需要本机资源。确认按“画面可重放、声音需本机资源”交接后，在地址后加 ?audio-needs-local=1 再下载。\n${problemText(r)}`);
        }
        const zipName = `${ZIP_SAFE(e.id)}-portable.zip`;
        const headers = { 'X-Studio-Portable': `${r.state === 'private' ? 'verified-local-paths' : 'verified'}${audioSuffix}`, 'X-Studio-Audio': audio?.present ? `sources-only-${audio.state}` : 'none' };
        if (req.method === 'HEAD') {
          res.writeHead(200, baseHeaders({ 'Content-Type': 'application/zip', 'Content-Disposition': contentDisposition('attachment', zipName), ...headers }));
          return res.end();
        }
        return sendZip(res, pkgFiles.map((f) => ({ ...f, rel: f.pkgRel })), zipName, headers);
      }

      // 带声音的文件只在核对为原创且与记录逐字节相符时进 ZIP（写出时按记录的 sha256 再比对）；其余拦下并附说明。
      const blocked = audio?.blockedAbs ?? new Set();
      const excluded = [];
      const workFiles = Object.values(e.files ?? {}).filter((f) => f.ok).filter((f) => !(blocked.has(f.abs) && excluded.push(f)))
        .map((f) => (audio?.pinned?.has(f.abs) ? { ...f, sha256: audio.pinned.get(f.abs) } : f));
      const seen = new Set();
      const files = [...workFiles, ...pkgFiles]
        .filter((f) => !seen.has(f.abs) && !seen.has(`rel:${f.rel}`) && seen.add(f.abs) && seen.add(`rel:${f.rel}`));
      if (files.length === 0) return sendText(res, 404, '这个作品没有可打包的文件。');
      if (excluded.length) files.push({ rel: 'AUDIO-NOT-INCLUDED.txt', data: audioNotice(e, audio, excluded, r), mtimeMs: Date.now() });
      const zipName = `${ZIP_SAFE(e.id)}.zip`;
      const portableHeader = pkgUsable ? `${r.state === 'private' ? 'included-local-paths' : 'included'}${audioSuffix}`
        : r?.state === 'private' ? 'excluded-local-paths'
          : ['invalid', 'missing', 'failed'].includes(r?.state) ? `excluded-${r.state}` : (r?.state ?? 'none');
      const headers = { 'X-Studio-Portable': portableHeader, 'X-Studio-Audio': AUDIO_HEADER(audio, excluded.length > 0) };
      if (req.method === 'HEAD') {
        res.writeHead(200, baseHeaders({ 'Content-Type': 'application/zip', 'Content-Disposition': contentDisposition('attachment', zipName), ...headers }));
        return res.end();
      }
      return sendZip(res, files, zipName, headers);
    }

    return sendText(res, 404, '没有这个页面。');
  }

  const server = http.createServer((req, res) => {
    handle(req, res).catch((err) => {
      if (!res.headersSent) sendText(res, 500, `查看器内部错误：${err.message}`);
      else res.destroy();
    });
  });
  return { server, rescan };
}
