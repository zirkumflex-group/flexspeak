import { between, plus, weekday } from './format.ts';

/** The usage data of one person, as `GET /v1/usage` gives it back to them (its rules are in
 * packages/api/src/usage.rs), and what the stats page makes of it. */

export interface Company {
  who: string;
  name: string;
  together: number;
  watched: number;
  viewed: number;
}

export interface Room {
  server: string;
  server_name: string;
  channel: number;
  name: string;
  together: number;
}

/** Totals by metric, times in seconds. What is 0 is missing. */
export type Totals = Record<string, number>;

export interface UsageDay {
  /** It starts at five in the morning, so an evening past midnight stays one day. */
  day: string;
  hours: Record<string, Totals>;
  people?: Company[];
  rooms?: Room[];
}

/** Metrics whose larger value counts when two hours or days come together. */
const MOST = new Set(['sitting', 'crowd', 'monologue', 'viewers']);

export function join(into: Totals, more: Totals) {
  for (const [metric, value] of Object.entries(more)) {
    const now = into[metric] ?? 0;
    into[metric] = MOST.has(metric) ? Math.max(now, value) : now + value;
  }
  return into;
}

/** The hours of a day in the order they pass: 5 in the morning to 4 at night. */
export const DAY_HOURS = Array.from({ length: 24 }, (_, i) => (i + 5) % 24);

/** A day, or a week of them where there are many. */
export interface Span {
  day: string;
  days: number;
  totals: Totals;
}

/** A stretch of days in one piece. */
export interface Stretch {
  from: string;
  to: string;
  length: number;
  /** The days with something in them, in order. */
  days: { day: string; hours: Record<string, Totals>; totals: Totals }[];
  totals: Totals;
  spans: Span[];
  weekly: boolean;
  /** The most time first. */
  people: Company[];
  rooms: Room[];
}

/** Cuts a stretch into days, or into weeks counted back from its end, so that the last one is
 * whole. */
export function spans(to: string, length: number): { day: string; days: number }[] {
  const step = length > 100 ? 7 : 1;
  const parts = [];
  for (let end = length; end > 0; end -= step) {
    const start = Math.max(0, end - step);
    parts.unshift({ day: plus(to, start - length + 1), days: end - start });
  }
  return parts;
}

export function stretch(
  all: UsageDay[],
  to: string,
  length: number,
  leftOut: ReadonlySet<string> = new Set(),
): Stretch {
  const from = plus(to, 1 - length);
  const parts = spans(to, length).map((span) => ({ ...span, totals: {} as Totals }));
  const totals: Totals = {};
  const people = new Map<string, Company>();
  const rooms = new Map<string, Room>();
  const days: Stretch['days'] = [];
  const inside = all.filter(({ day }) => day >= from && day <= to).sort((a, b) => a.day.localeCompare(b.day));
  for (const { day, hours, people: company = [], rooms: places = [] } of inside) {
    const sum = Object.values(hours).reduce<Totals>(join, {});
    days.push({ day, hours, totals: sum });
    join(totals, sum);
    join(parts.findLast((part) => part.day <= day)!.totals, sum);
    // In order of the days, so the newest of someone's names stays.
    for (const person of company) {
      if (leftOut.has(person.who)) continue;
      const before = people.get(person.who);
      people.set(person.who, {
        ...person,
        together: person.together + (before?.together ?? 0),
        watched: person.watched + (before?.watched ?? 0),
        viewed: person.viewed + (before?.viewed ?? 0),
      });
    }
    for (const room of places) {
      const id = `${room.server}/${room.channel}`;
      rooms.set(id, { ...room, together: room.together + (rooms.get(id)?.together ?? 0) });
    }
  }
  return {
    from,
    to,
    length,
    days,
    totals,
    spans: parts,
    weekly: length > 100,
    people: [...people.values()].sort((a, b) => b.together - a.together),
    rooms: [...rooms.values()].sort((a, b) => b.together - a.together),
  };
}

/** Average seconds by weekday, Monday first, and by place in `DAY_HOURS`. */
export function pattern({ from, length, days }: Stretch, metric: string): number[][] {
  const week = Array.from({ length: 7 }, () => Array.from({ length: 24 }, () => 0));
  for (const { day, hours } of days) {
    const row = week[weekday(day)]!;
    for (const [hour, totals] of Object.entries(hours)) row[(Number(hour) + 19) % 24]! += totals[metric] ?? 0;
  }
  const passed = Array.from({ length: 7 }, () => 0);
  for (let i = 0; i < length; i++) passed[weekday(plus(from, i))]!++;
  return week.map((row, i) => row.map((value) => (passed[i] ? value / passed[i]! : 0)));
}

/** The fullest hour of a week. */
export function fullest(week: number[][]): { weekday: number; hour: number; value: number } | null {
  let best = null;
  for (const [day, row] of week.entries()) {
    for (const [place, value] of row.entries()) {
      if (value > (best?.value ?? 0)) best = { weekday: day, hour: DAY_HOURS[place]!, value };
    }
  }
  return best;
}

/** The longest run of days in a row. */
export function streak(days: { day: string }[]): { from: string; days: number } | null {
  let best: { from: string; days: number } | null = null;
  let run: { from: string; days: number } | null = null;
  let before = '';
  for (const { day } of days) {
    run = run && between(before, day) === 1 ? { from: run.from, days: run.days + 1 } : { from: day, days: 1 };
    if (run.days > (best?.days ?? 0)) best = run;
    before = day;
  }
  return best;
}
