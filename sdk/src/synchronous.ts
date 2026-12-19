export function synchronous<T>(label: string, value: T): T {
  if (value != null && typeof (value as { then?: unknown }).then === 'function') {
    Promise.resolve(value).catch(() => {});
    throw new Error(label + ' must be synchronous');
  }
  return value;
}
