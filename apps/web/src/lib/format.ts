/** Numbers, times and days as people read them. */

const number = new Intl.NumberFormat('en-GB', { maximumFractionDigits: 0 });
const compact = new Intl.NumberFormat('en-GB', {
  notation: 'compact',
  maximumFractionDigits: 1,
  roundingMode: 'trunc',
});

export const count = (n: number) => (n < 10_000 ? number.format(n) : compact.format(n));

/** `1 can`, `2 cans`. */
export const many = (n: number, one: string, more = `${one}s`) => `${count(n)} ${n === 1 ? one : more}`;

/** A stretch of time from its seconds: `3 h 20 min`, `45 min`, `212 h`, `30 s`. */
export function time(seconds: number) {
  if (seconds < 60) return `${Math.round(seconds)} s`;
  const minutes = Math.round(seconds / 60);
  if (minutes < 60) return `${minutes} min`;
  const [h, m] = [Math.floor(minutes / 60), minutes % 60];
  if (h >= 100 || m === 0) return `${number.format(Math.round(minutes / 60))} h`;
  return `${h} h ${m} min`;
}

/** The same for a list of them: whole hours from ten on. */
export const about = (seconds: number) =>
  seconds < 36_000 ? time(seconds) : `${count(Math.round(seconds / 3600))} h`;

/** Days are written `2026-12-24` and have no time zone; they are handled as UTC throughout. */
export const at = (day: string) => new Date(`${day}T00:00:00Z`);
export const plus = (day: string, days: number) =>
  new Date(at(day).getTime() + days * 86_400_000).toISOString().slice(0, 10);
export const between = (from: string, to: string) =>
  Math.round((at(to).getTime() - at(from).getTime()) / 86_400_000);
/** 0 is Monday. */
export const weekday = (day: string) => (at(day).getUTCDay() + 6) % 7;

export const WEEKDAYS = ['Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday', 'Sunday'];

const formats = {
  /** 24 December */
  day: new Intl.DateTimeFormat('en-GB', { day: 'numeric', month: 'long', timeZone: 'UTC' }),
  /** 24 Dec */
  short: new Intl.DateTimeFormat('en-GB', { day: 'numeric', month: 'short', timeZone: 'UTC' }),
  /** Dec; American, because British shortens every month to three letters but September. */
  month: new Intl.DateTimeFormat('en-US', { month: 'short', timeZone: 'UTC' }),
};
export const date = (day: string, how: keyof typeof formats = 'day') => formats[how].format(at(day));

/** `Friday, 23 October`, or `week of 23 October`; with the year if that isn't this one. */
export function span(day: string, days: number, now = new Date()) {
  const year = day.startsWith(String(now.getFullYear())) ? '' : ` ${day.slice(0, 4)}`;
  return days > 1 ? `week of ${date(day)}${year}` : `${WEEKDAYS[weekday(day)]}, ${date(day)}${year}`;
}

/** `20:00` */
export const clock = (hour: number) => `${String(hour).padStart(2, '0')}:00`;

/** `Mara, Theo and Kai` */
export const list = (names: string[]) => new Intl.ListFormat('en-GB', { type: 'conjunction' }).format(names);

/** Round steps for an axis from 0 to at least `most`, four at the most. */
export function ticks(most: number, steps: number[] = COUNTS) {
  const step = steps.find((k) => k * 4 >= most) ?? steps.at(-1)!;
  const top = Math.max(1, Math.ceil(most / step));
  return Array.from({ length: top + 1 }, (_, i) => i * step);
}

const COUNTS = Array.from({ length: 9 }, (_, i) => [1, 2, 5].map((k) => k * 10 ** i)).flat();
/** The same for seconds: 5, 10, 15 and 20 minutes, then hours. */
export const TIMES = [300, 600, 900, 1200, ...COUNTS.map((k) => k * 3600)];
