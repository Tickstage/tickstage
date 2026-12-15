import { fileURLToPath } from 'node:url';
import path from 'node:path';

const SDK_SRC_DIR = path.dirname(fileURLToPath(import.meta.url));
const FRAME_RE = /\(?((?:file:\/\/)?\/[^():]+\.[cm]?[jt]s):(\d+):(\d+)\)?\s*$/;

/** 在调用栈中找到第一条 SDK 外部帧，返回相对 cwd 的 file:line:col */
export function sourceFromStack(stack: string | undefined): string | undefined {
  for (const line of (stack ?? '').split('\n').slice(1)) {
    const m = FRAME_RE.exec(line);
    if (!m) continue;
    const file = m[1].startsWith('file://') ? fileURLToPath(m[1]) : m[1];
    if (path.dirname(file) === SDK_SRC_DIR) continue;
    return `${path.relative(process.cwd(), file)}:${m[2]}:${m[3]}`;
  }
  return undefined;
}
