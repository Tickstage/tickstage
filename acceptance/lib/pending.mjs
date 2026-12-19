import { readFileSync, writeFileSync } from 'node:fs';
import path from 'node:path';

const id = process.argv[2];
const accept = path.resolve(import.meta.dirname, '..');
const meta = JSON.parse(readFileSync(path.join(accept, 'checks.json'), 'utf8')).checks.find((c) => c.id === id);
if (!meta) {
  console.error(`checks.json 中没有 ${id}`);
  process.exit(2);
}
const reason = `未实现，归属 ${meta.owner}${meta.coOwners.length ? `（协同 ${meta.coOwners.join('、')}）` : ''}。`;
const result = { status: 'unimplemented', reason };
if (process.env.ACCEPT_RESULT) writeFileSync(process.env.ACCEPT_RESULT, JSON.stringify(result, null, 2) + '\n');
console.log(`${id} ${meta.title}：${reason}`);
process.exit(3);
