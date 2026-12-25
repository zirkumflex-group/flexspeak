import type { Company, Room, UsageDay } from './usage.ts';
import { at, plus, weekday } from './format.ts';

/** Made-up evenings: for the example on the front page, the tests and a local backend
 * (scripts/seed.mjs). The same for the same seed. */

const FRIENDS: [name: string, there: number, streams: number][] = [
  ['Mara', 0.82, 0.5],
  ['Theo', 0.64, 0.24],
  ['Ines', 0.5, 0.1],
  ['Kai', 0.42, 0.34],
  ['Noor', 0.3, 0.05],
  ['Lin', 0.22, 0.12],
  ['Sam', 0.12, 0],
  ['Old Greg', 0.05, 0],
];
const ROOMS: [number, string][] = [
  [2, 'Night shift'],
  [1, 'Lobby'],
  [7, 'Raid night'],
  [3, 'Gym'],
  [5, 'Music'],
];

function dice(seed: number) {
  let state = seed >>> 0;
  return () => {
    state = (state + 0x6d2b79f5) >>> 0;
    let t = state;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

/** `length` days up to and with `to`; the ones without an evening are left out. */
export function evenings(to: string, length: number, seed = 7): UsageDay[] {
  const days: UsageDay[] = [];
  for (let i = length - 1; i >= 0; i--) {
    const day = plus(to, -i);
    const roll = dice(seed * 7919 + Math.round(at(day).getTime() / 86_400_000));
    const evening = one(day, roll);
    if (evening) days.push(evening);
  }
  return days;
}

function one(day: string, roll: () => number): UsageDay | null {
  const date = at(day);
  const ofYear = (date.getTime() - Date.UTC(date.getUTCFullYear(), 0, 1)) / 86_400_000;
  const weekend = [4, 5, 6].includes(weekday(day));
  // Long winter evenings, a quiet summer and two weeks away in August.
  const season = 0.72 + 0.34 * Math.cos(((ofYear - 10) / 365) * Math.PI * 2);
  if (ofYear > 214 && ofYear < 229) return null;
  if (roll() > (weekend ? 0.94 : 0.7) * Math.min(1, season + 0.16)) return null;

  const long = (weekend ? 3.9 : 2.3) * season * (0.45 + 1.15 * roll()) * (roll() > 0.94 ? 1.9 : 1);
  const start = (weekend ? 18.4 : 19.6) + roll() * 1.8;
  const end = Math.min(start + Math.max(0.25, long), 28.4);
  const talkative = 0.14 + roll() * 0.12;
  // Nobody sits through a whole evening.
  const breaks = 0.5 + 0.45 * roll();
  const shares = roll() < 0.3;
  const watches = roll() < 0.62;

  const hours: UsageDay['hours'] = {};
  let sitting = 0;
  for (let h = Math.floor(start); h < end; h++) {
    const connected = Math.round((Math.min(h + 1, end) - Math.max(h, start)) * 3600);
    if (connected < 60) continue;
    const together = Math.round(connected * (0.78 + 0.2 * roll()));
    sitting += together;
    const talk = Math.round(together * talkative * (0.7 + 0.6 * roll()));
    const part = (share: number) => Math.round(connected * share * roll());
    const live = shares && h >= start + 0.6 ? Math.round(connected * (0.5 + 0.5 * roll())) : 0;
    const totals = {
      connected,
      alone: connected - together,
      together,
      sitting: Math.round(sitting * breaks),
      crowd: 2 + Math.floor(roll() * 5),
      talk,
      phrases: Math.round(talk / (3.2 + roll() * 2)),
      monologue: Math.round(18 + roll() * 70),
      talk_over: Math.round(talk * 0.14 * roll()),
      muted_talk: roll() > 0.86 ? 1 : 0,
      mutes: Math.floor(roll() * 4),
      deafens: Math.floor(roll() * 1.5),
      deafened: part(0.05),
      music: roll() > 0.7 ? part(0.8) : 0,
      shares: live && h === Math.ceil(start + 0.6) ? 1 : 0,
      share: live,
      share_watched: Math.round(live * 0.9),
      viewers: live ? 1 + Math.floor(roll() * 3) : 0,
      audience: Math.round(live * 0.9 * (1 + roll() * 0.4)),
      watches: watches ? 1 + Math.floor(roll() * 1.6) : 0,
      watch: watches ? Math.round(connected * (0.35 + 0.6 * roll())) : 0,
      messages: Math.floor(roll() * 9),
      files: roll() > 0.85 ? 1 : 0,
      pokes_sent: roll() > 0.88 ? 1 : 0,
      pokes_got: roll() > 0.86 ? 1 : 0,
      hops: roll() > 0.7 ? 1 : 0,
      drops: roll() > 0.985 ? 1 : 0,
    };
    hours[h % 24] = Object.fromEntries(Object.entries(totals).filter(([, value]) => value > 0));
  }
  const all = Object.values(hours).reduce((sum, hour) => sum + (hour.together ?? 0), 0);
  if (!all) return null;

  const people: Company[] = FRIENDS.filter(([, there]) => roll() < there).map(([name, , streams]) => {
    const together = Math.round(all * (0.35 + 0.65 * roll()));
    return {
      who: `${name.toLowerCase().replace(' ', '-')}-uid`,
      name,
      together,
      watched: watches && roll() < streams ? Math.round(together * (0.3 + 0.5 * roll())) : 0,
      viewed: shares && roll() < 0.6 ? Math.round(together * 0.3 * roll()) : 0,
    };
  });
  const main = roll() < 0.68 ? 0 : 1 + Math.floor(roll() * (ROOMS.length - 1));
  const rooms: Room[] = [main, ...(roll() > 0.6 ? [(main + 1) % ROOMS.length] : [])].map(
    (index, i, { length: n }) => ({
      server: 'zirkumflex-uid',
      server_name: 'Zirkumflex',
      channel: ROOMS[index]![0],
      name: ROOMS[index]![1],
      together: Math.round(all * (n === 1 ? 1 : i ? 0.22 : 0.78)),
    }),
  );
  return {
    day,
    hours,
    people: people.sort((a, b) => b.together - a.together),
    rooms,
  };
}
