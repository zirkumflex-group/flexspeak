const two = (n: number) => String(n).padStart(2, '0');

/** The day a moment belongs to here, in Unix seconds or now. Days start at five in the morning,
 * as the app counts them. */
export function dayOf(seconds = Date.now() / 1000) {
  const then = new Date((seconds - 5 * 3600) * 1000);
  return `${then.getFullYear()}-${two(then.getMonth() + 1)}-${two(then.getDate())}`;
}
