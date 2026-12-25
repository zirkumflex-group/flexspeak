import { describe, expect, it } from 'vitest';
import { between, plus } from '../src/lib/format';
import { evenings } from '../src/lib/sample';
import { type UsageDay, DAY_HOURS, fullest, join, pattern, spans, streak, stretch } from '../src/lib/usage';

const company = (who: string, name: string, together: number) => ({
  who,
  name,
  together,
  watched: 0,
  viewed: 0,
});
const room = (channel: number, name: string, together: number) => ({
  server: 's',
  server_name: 'S',
  channel,
  name,
  together,
});

const DAYS: UsageDay[] = [
  // A Friday evening that goes on past midnight.
  {
    day: '2026-12-18',
    hours: {
      '23': { connected: 3600, together: 3000, crowd: 4, sitting: 3000 },
      '1': { connected: 600, crowd: 2, sitting: 3600 },
    },
    people: [company('mara', 'Mara', 3000), company('greg', 'Greg', 100)],
    rooms: [room(1, 'Lobby', 3000)],
  },
  {
    day: '2026-12-20',
    hours: { '20': { connected: 1800, together: 1800, crowd: 3 } },
    people: [company('mara', 'Mara the second', 1800)],
    rooms: [room(1, 'Lobby', 800), room(2, 'Gym', 1000)],
  },
];

describe('totals', () => {
  it('add times up and take the most of what is a record', () => {
    expect(join({ connected: 5, crowd: 3 }, { connected: 2, crowd: 2, talk: 1 })).toEqual({
      connected: 7,
      crowd: 3,
      talk: 1,
    });
    const { totals } = stretch(DAYS, '2026-12-20', 7);
    expect(totals).toEqual({ connected: 6000, together: 4800, crowd: 4, sitting: 3600 });
  });

  it('hold only the days of the stretch', () => {
    expect(stretch(DAYS, '2026-12-20', 2).totals.connected).toBe(1800);
    expect(stretch(DAYS, '2026-12-19', 7).totals.connected).toBe(4200);
    expect(stretch([], '2026-12-20', 7)).toMatchObject({ days: [], totals: {}, people: [], rooms: [] });
  });
});

describe('people and rooms', () => {
  it('come with their newest name, the most time first', () => {
    const { people, rooms } = stretch(DAYS, '2026-12-20', 7);
    expect(people.map(({ name, together }) => [name, together])).toEqual([
      ['Mara the second', 4800],
      ['Greg', 100],
    ]);
    expect(rooms.map(({ name, together }) => [name, together])).toEqual([
      ['Lobby', 3800],
      ['Gym', 1000],
    ]);
  });

  it('leave out who is blocked', () => {
    expect(stretch(DAYS, '2026-12-20', 7, new Set(['mara'])).people.map(({ who }) => who)).toEqual(['greg']);
  });
});

describe('spans', () => {
  it.each([1, 7, 30, 100, 101, 364, 420])('cover %i days without a gap, and end on the last', (length) => {
    const parts = spans('2026-12-20', length);
    expect(parts.reduce((sum, { days }) => sum + days, 0)).toBe(length);
    expect(parts[0]!.day).toBe(plus('2026-12-20', 1 - length));
    parts.slice(1).forEach(({ day }, i) => expect(between(parts[i]!.day, day)).toBe(parts[i]!.days));
    expect(parts.at(-1)!.days).toBe(length > 100 ? 7 : 1);
  });

  it('hold together what the days hold', () => {
    const days = evenings('2026-12-20', 364);
    const { spans: parts, totals } = stretch(days, '2026-12-20', 364);
    expect(parts).toHaveLength(52);
    expect(parts.reduce((sum, part) => sum + (part.totals.connected ?? 0), 0)).toBe(totals.connected);
  });
});

describe('a week', () => {
  it('begins its days at five, so a night belongs to the evening before', () => {
    const week = pattern(stretch(DAYS, '2026-12-20', 7), 'connected');
    expect(week[4]![DAY_HOURS.indexOf(23)]).toBe(3600);
    expect(week[4]![DAY_HOURS.indexOf(1)]).toBe(600);
    expect(week[6]![DAY_HOURS.indexOf(20)]).toBe(1800);
    expect(fullest(week)).toEqual({ weekday: 4, hour: 23, value: 3600 });
  });

  it('is an average over the weeks there were', () => {
    expect(pattern(stretch(DAYS, '2026-12-20', 14), 'connected')[4]![18]).toBe(1800);
  });

  it('has no fullest hour if nothing was', () => {
    expect(fullest(pattern(stretch([], '2026-12-20', 14), 'connected'))).toBeNull();
  });
});

describe('the longest run of days', () => {
  it('ends at a day that is missing', () => {
    const run = (...days: string[]) => streak(days.map((day) => ({ day })));
    expect(run('2026-02-27', '2026-02-28', '2026-03-01', '2026-03-03', '2026-03-04')).toEqual({
      from: '2026-02-27',
      days: 3,
    });
    expect(run()).toBeNull();
  });
});

describe('the made-up days', () => {
  it('are the same every time', () => {
    expect(evenings('2026-12-20', 40)).toEqual(evenings('2026-12-20', 40));
    // And don't depend on how far back they go.
    expect(evenings('2026-12-20', 10)).toEqual(
      evenings('2026-12-20', 40).filter(({ day }) => day > '2026-12-10'),
    );
  });

  it('are ones the backend would take', () => {
    for (const { hours, people = [], rooms = [] } of evenings('2026-12-20', 200)) {
      for (const totals of Object.values(hours)) {
        expect(totals.connected).toBeLessThanOrEqual(3600);
        for (const part of ['alone', 'together', 'talk_over', 'deafened', 'music', 'share', 'watch']) {
          expect(totals[part] ?? 0).toBeLessThanOrEqual(totals.connected!);
        }
        expect(totals.share_watched ?? 0).toBeLessThanOrEqual(totals.share ?? 0);
        expect(Object.values(totals).every((value) => Number.isInteger(value) && value > 0)).toBe(true);
      }
      expect(people.length).toBeLessThanOrEqual(100);
      expect(rooms.length).toBeLessThanOrEqual(30);
    }
  });
});
