#!/usr/bin/env node
// 作品库查看器：node web/serve.mjs <渲染产物目录...> [--port 4780] [--host 127.0.0.1]
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createGalleryServer, isLoopbackHost } from './lib/server.mjs';

const HELP = `作品库查看器（只读，仅本机访问）

用法:
  node web/serve.mjs [目录...] [--port 端口] [--host 127.0.0.1|localhost|::1]

参数:
  目录      渲染产物目录，可给多个；相对路径按当前目录解析。会自动发现各级子目录里的 report.json。
            不给时默认扫描仓库根下的 out/。
  --port    端口，默认 4780；默认端口被占用时自动顺延，显式指定时不顺延。
  --host    只允许本机回环地址，默认 127.0.0.1。
`;

function parseArgs(argv) {
  const opts = { roots: [], port: null, host: '127.0.0.1' };
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (a === '-h' || a === '--help') return { help: true };
    if (a === '--port' || a === '-p') opts.port = argv[++i];
    else if (a.startsWith('--port=')) opts.port = a.slice(7);
    else if (a === '--host') opts.host = argv[++i];
    else if (a.startsWith('--host=')) opts.host = a.slice(7);
    else if (a.startsWith('-')) return { error: `不认识的参数 ${a}` };
    else opts.roots.push(a);
  }
  return opts;
}

const opts = parseArgs(process.argv.slice(2));
if (opts.help) {
  process.stdout.write(HELP);
  process.exit(0);
}
if (opts.error) {
  process.stderr.write(`${opts.error}\n\n${HELP}`);
  process.exit(2);
}
if (!isLoopbackHost(opts.host ?? '')) {
  process.stderr.write(`--host ${opts.host} 不是本机回环地址。作品库只在本机提供，不对局域网或公网开放。\n`);
  process.exit(2);
}
let port = 4780;
const explicitPort = opts.port != null;
if (explicitPort) {
  port = Number(opts.port);
  if (!Number.isInteger(port) || port < 0 || port > 65535) {
    process.stderr.write(`端口 ${opts.port} 不合法，应为 0–65535 的整数。\n`);
    process.exit(2);
  }
}

// npm --prefix 运行时 cwd 会变，INIT_CWD 保留用户原来所在的目录。
const base = process.env.INIT_CWD || process.cwd();
const roots = opts.roots.length
  ? opts.roots.map((r) => path.resolve(base, r))
  : [fileURLToPath(new URL('../out/', import.meta.url))];

const { server, rescan } = createGalleryServer({ roots, cwd: base });
const lib = await rescan();
for (const r of lib.roots) {
  if (r.ok) process.stdout.write(`扫描 ${r.path}：找到 ${r.count} 个作品版本\n`);
  else process.stdout.write(`扫描 ${r.path}：${r.problem}，页面上会给出提示\n`);
}

let attempts = 0;
server.on('error', (err) => {
  if (err.code === 'EADDRINUSE' && !explicitPort && attempts < 20) {
    attempts++;
    port++;
    server.listen(port, opts.host);
    return;
  }
  const why = err.code === 'EADDRINUSE' ? `端口 ${port} 已被占用，换一个 --port 再试。` : err.message;
  process.stderr.write(`启动失败：${why}\n`);
  process.exit(1);
});
server.on('listening', () => {
  const addr = server.address();
  const h = addr.family === 'IPv6' ? `[${addr.address}]` : addr.address;
  process.stdout.write(`作品库已启动：http://${h}:${addr.port}/   （仅本机可访问，Ctrl+C 退出）\n`);
});
server.listen(port, opts.host);

for (const sig of ['SIGINT', 'SIGTERM']) process.on(sig, () => server.close(() => process.exit(0)) && setTimeout(() => process.exit(0), 300).unref());
