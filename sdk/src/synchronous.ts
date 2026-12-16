/** A function typed as returning void can still be async in TypeScript. */
export function synchronous<T>(label: string, value: T): T {
  if (value != null && typeof (value as { then?: unknown }).then === 'function') {
    // The caller cannot await a late rejection once it has rejected the draft.
    Promise.resolve(value).catch(() => {});
    throw new Error(label + ' must be synchronous');
  }
  return value;
}
