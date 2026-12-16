/** Only "stage make <entry.ts>" launches this process. This is trusted local code, not a sandbox. */
import { writeFileSync } from 'node:fs';
import { pathToFileURL } from 'node:url';

function jsonData(this: unknown, key: string, value: unknown) {
  if (typeof value === 'number' && !Number.isFinite(value)) throw new Error('Non-finite number at ' + key);
  if (['function','symbol','bigint'].includes(typeof value) || (value === undefined && Array.isArray(this))) {
    throw new Error('Not JSON data at ' + key);
  }
  if (value && typeof value === 'object' && !Array.isArray(value)) {
    const proto = Object.getPrototypeOf(value);
    if (proto !== null && proto !== Object.prototype) throw new Error('Not a plain object at ' + key);
  }
  return value;
}

try {
  const entry = await import(pathToFileURL(process.argv[2]).href);
  const draft = entry.default;
  if (!draft || typeof draft !== 'object' || typeof draft.id !== 'string') {
    throw Object.assign(new Error('Entry must export default project({id, ...})'), { code: 'invalid_entry' });
  }
  // Keep author console output separate from the data protocol.
  writeFileSync(3, JSON.stringify({ ok: true, draft }, jsonData));
} catch (error: any) {
  const location = String(error?.stack ?? '').split('\n').find(s => s.includes('/src/') && !s.includes('stage-worker.ts'));
  writeFileSync(3, JSON.stringify({ ok: false, code: error?.code ?? 'author_error',
    message: String(error?.message ?? error), details: error?.details, location: location?.trim() }));
  process.exitCode = 1;
}
