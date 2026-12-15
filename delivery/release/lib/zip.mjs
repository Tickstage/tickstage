// 最小 ZIP 读写：读取时逐条校验 CRC，拒绝加密、ZIP64、穿越路径；写出确定性归档（固定时间戳、条目排序、无扩展字段）。
import zlib from 'node:zlib';

const LOCAL = 0x04034b50;
const CENTRAL = 0x02014b50;
const EOCD = 0x06054b50;
const DOS_DATE_1980 = (0 << 9) | (1 << 5) | 1;
const MAX_TOTAL = 512 * 1024 * 1024;

export class ZipError extends Error {}

export function readZip(buf, { maxTotal = MAX_TOTAL } = {}) {
  if (buf.length < 22) throw new ZipError('文件太短，不是 ZIP 归档');
  let eocd = -1;
  for (let i = buf.length - 22; i >= Math.max(0, buf.length - 22 - 65535); i--) {
    if (buf.readUInt32LE(i) === EOCD) { eocd = i; break; }
  }
  if (eocd < 0) throw new ZipError('找不到 ZIP 目录结尾（EOCD）');
  const total = buf.readUInt16LE(eocd + 10);
  const cdSize = buf.readUInt32LE(eocd + 12);
  const cdOff = buf.readUInt32LE(eocd + 16);
  if (total === 0xffff || cdSize === 0xffffffff || cdOff === 0xffffffff) throw new ZipError('不支持 ZIP64');
  if (cdOff + cdSize > buf.length) throw new ZipError('中央目录越界');
  const entries = [];
  const seen = new Set();
  let pos = cdOff;
  let sum = 0;
  for (let i = 0; i < total; i++) {
    if (pos + 46 > buf.length || buf.readUInt32LE(pos) !== CENTRAL) throw new ZipError(`第 ${i + 1} 个中央目录条目损坏`);
    const flags = buf.readUInt16LE(pos + 8);
    const method = buf.readUInt16LE(pos + 10);
    const crc = buf.readUInt32LE(pos + 16);
    const csize = buf.readUInt32LE(pos + 20);
    const usize = buf.readUInt32LE(pos + 24);
    const nameLen = buf.readUInt16LE(pos + 28);
    const extraLen = buf.readUInt16LE(pos + 30);
    const commentLen = buf.readUInt16LE(pos + 32);
    const localOff = buf.readUInt32LE(pos + 42);
    const name = buf.toString('utf8', pos + 46, pos + 46 + nameLen);
    pos += 46 + nameLen + extraLen + commentLen;
    if (flags & 1) throw new ZipError(`条目 ${name} 已加密`);
    if (!safeEntryName(name)) throw new ZipError(`条目名 ${JSON.stringify(name)} 不安全（绝对路径、.. 或反斜杠）`);
    if (seen.has(name)) throw new ZipError(`条目 ${name} 重复`);
    seen.add(name);
    sum += usize;
    if (sum > maxTotal) throw new ZipError('解压后总大小超过上限');
    if (localOff + 30 > buf.length || buf.readUInt32LE(localOff) !== LOCAL) throw new ZipError(`条目 ${name} 的本地头损坏`);
    const dataOff = localOff + 30 + buf.readUInt16LE(localOff + 26) + buf.readUInt16LE(localOff + 28);
    if (dataOff + csize > buf.length) throw new ZipError(`条目 ${name} 数据越界`);
    const raw = buf.subarray(dataOff, dataOff + csize);
    let data;
    if (method === 0) data = Buffer.from(raw);
    else if (method === 8) {
      try { data = zlib.inflateRawSync(raw, { maxOutputLength: Math.max(usize, 1) }); } catch (e) { throw new ZipError(`条目 ${name} 解压失败：${e.message}`); }
    } else throw new ZipError(`条目 ${name} 使用不支持的压缩方法 ${method}`);
    if (data.length !== usize) throw new ZipError(`条目 ${name} 大小与目录不符`);
    if ((zlib.crc32(data) >>> 0) !== crc) throw new ZipError(`条目 ${name} CRC 校验失败`);
    entries.push({ name, dir: name.endsWith('/'), data });
  }
  return entries;
}

export function safeEntryName(name) {
  if (!name || name.length > 512 || name.includes('\\') || name.includes('\0')) return false;
  if (name.startsWith('/') || /^[a-zA-Z]:/.test(name)) return false;
  return !name.split('/').some((s) => s === '..' || s === '.');
}

const STORE_EXT = /\.(zip|jar|png|jpg|jpeg|webp|mp4|ogg|gz)$/i;

// files: [{ name, data }]；按名称排序写出，时间戳固定为 1980-01-01 00:00。
export function writeZip(files) {
  const sorted = [...files].sort((a, b) => (a.name < b.name ? -1 : a.name > b.name ? 1 : 0));
  const locals = [];
  const centrals = [];
  let offset = 0;
  for (const f of sorted) {
    if (!safeEntryName(f.name)) throw new ZipError(`条目名 ${f.name} 不安全`);
    const nameBuf = Buffer.from(f.name, 'utf8');
    const data = Buffer.isBuffer(f.data) ? f.data : Buffer.from(f.data);
    const crc = zlib.crc32(data) >>> 0;
    let method = 0;
    let body = data;
    if (!STORE_EXT.test(f.name) && data.length > 0) {
      const d = zlib.deflateRawSync(data, { level: 9 });
      if (d.length < data.length) { method = 8; body = d; }
    }
    const lh = Buffer.alloc(30);
    lh.writeUInt32LE(LOCAL, 0);
    lh.writeUInt16LE(20, 4);
    lh.writeUInt16LE(0x0800, 6);
    lh.writeUInt16LE(method, 8);
    lh.writeUInt16LE(0, 10);
    lh.writeUInt16LE(DOS_DATE_1980, 12);
    lh.writeUInt32LE(crc, 14);
    lh.writeUInt32LE(body.length, 18);
    lh.writeUInt32LE(data.length, 22);
    lh.writeUInt16LE(nameBuf.length, 26);
    lh.writeUInt16LE(0, 28);
    const ch = Buffer.alloc(46);
    ch.writeUInt32LE(CENTRAL, 0);
    ch.writeUInt16LE(20, 4);
    ch.writeUInt16LE(20, 6);
    ch.writeUInt16LE(0x0800, 8);
    ch.writeUInt16LE(method, 10);
    ch.writeUInt16LE(0, 12);
    ch.writeUInt16LE(DOS_DATE_1980, 14);
    ch.writeUInt32LE(crc, 16);
    ch.writeUInt32LE(body.length, 20);
    ch.writeUInt32LE(data.length, 24);
    ch.writeUInt16LE(nameBuf.length, 28);
    ch.writeUInt32LE(0, 38);
    ch.writeUInt32LE(offset, 42);
    locals.push(lh, nameBuf, body);
    centrals.push(ch, nameBuf);
    offset += 30 + nameBuf.length + body.length;
  }
  const cd = Buffer.concat(centrals);
  const end = Buffer.alloc(22);
  end.writeUInt32LE(EOCD, 0);
  end.writeUInt16LE(sorted.length, 8);
  end.writeUInt16LE(sorted.length, 10);
  end.writeUInt32LE(cd.length, 12);
  end.writeUInt32LE(offset, 16);
  return Buffer.concat([...locals, cd, end]);
}
