import { WEEKDAYS, about, clock, count, list, many, time } from './format.ts';
import { type Stretch, fullest, pattern } from './usage.ts';

/** `214 days, 612 hours` */
export function headline({ days, totals }: Stretch) {
  const { together = 0, connected = 0 } = totals;
  // Someone who was always alone still was there.
  const spent = together || connected;
  return `${many(days.length, 'day')}, ${spent < 36_000 ? time(spent) : `${count(Math.round(spent / 3600))} hours`}`;
}

/** `Usually on Fridays around 21:00, mostly with Mara and Theo, in Night shift.` */
export function summary(stretch: Stretch) {
  const { people, rooms, days } = stretch;
  const usual = days.length >= 5 ? fullest(pattern(stretch, 'together')) : null;
  const parts = [
    usual && `usually on ${WEEKDAYS[usual.weekday]}s around ${clock(usual.hour)}`,
    people.length && `mostly with ${list(people.slice(0, 2).map(({ name }) => name))}`,
    rooms.length && `in ${rooms[0]!.name}`,
  ].filter(Boolean);
  const text = parts.join(', ');
  return text && `${text[0]!.toUpperCase()}${text.slice(1)}.`;
}

export type Fact = [what: string, value: string];

/** What else is worth telling, in three lists. What never happened isn't in them. */
export function facts({ totals: t, days }: Stretch, run: number): { title: string; facts: Fact[] }[] {
  const get = (metric: string) => t[metric] ?? 0;
  const spent = (what: string, metric: string): Fact[] => (get(metric) ? [[what, about(get(metric))]] : []);
  const times = (what: string, metric: string): Fact[] =>
    get(metric) ? [[what, `${count(get(metric))}×`]] : [];
  const number = (what: string, metric: string): Fact[] => (get(metric) ? [[what, count(get(metric))]] : []);
  const longest = Math.max(0, ...days.map(({ totals }) => totals.together ?? 0));
  const share = get('together') ? get('talk') / get('together') : 0;
  return [
    {
      title: 'Talking',
      facts: [
        ...spent('You talked for', 'talk'),
        ...(share >= 0.005
          ? ([['Share of the time with others', `${Math.round(share * 100)}%`]] as Fact[])
          : []),
        ...spent('Longest without a pause', 'monologue'),
        ...spent('While someone else talked too', 'talk_over'),
        ...times('Into a muted microphone', 'muted_talk'),
        ...times('Muted yourself', 'mutes'),
        ...times('Deafened yourself', 'deafens'),
      ],
    },
    {
      title: 'Streams',
      facts: [
        ...spent('You watched for', 'watch'),
        ...number('Streams opened', 'watches'),
        ...spent('You were live for', 'share'),
        ...times('Went live', 'shares'),
        ...spent('With a camera', 'camera'),
        ...number('Most viewers at once', 'viewers'),
        ...spent('Watched by others, added up', 'audience'),
      ],
    },
    {
      title: 'Evenings',
      facts: [
        ...(longest ? ([['Longest day with others', about(longest)]] as Fact[]) : []),
        ...spent('Longest without a break', 'sitting'),
        ...(run > 1 ? ([['Days in a row', count(run)]] as Fact[]) : []),
        ...number('Most people in your channel', 'crowd'),
        ...number('Messages sent', 'messages'),
        ...times('Poked someone', 'pokes_sent'),
        ...times('Lost the connection', 'drops'),
      ],
    },
  ].filter(({ facts: found }) => found.length);
}
