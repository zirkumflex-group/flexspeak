import { describe, expect, it } from 'vitest';
import { TIMES, about, count, span, ticks, time } from '../src/lib/format';
import { about as release, sentences } from '../src/lib/numbers';
import { stretch } from '../src/lib/usage';
import { facts, headline, summary } from '../src/lib/words';
import { evenings } from '../src/lib/sample';

const said = (numbers: Parameters<typeof sentences>[0]) =>
  sentences(numbers).map((pieces) => pieces.map(([text]) => text).join(''));

describe('the numbers on the front page', () => {
  it('say what there is, and nothing about what is missing', () => {
    expect(said({ people: 25, hours: 500, cans: 129, builds: 160 })).toEqual([
      '25+ people have spent 500+ hours on Flexspeak.',
      '129 cans opened and 160 builds released since October 2026.',
    ]);
    expect(said({ people: 30 })).toEqual(['30+ people use Flexspeak.']);
    expect(said({ hours: 1200 })).toEqual(['1,200+ hours have been spent on Flexspeak.']);
    expect(said({ builds: 160 })).toEqual(['160 builds released since October 2026.']);
    expect(said({ cans: 129 })).toEqual(['129 cans opened.']);
    expect(said({})).toEqual([]);
  });

  it('mark only the figures', () => {
    expect(sentences({ people: 25 })[0]!.filter(([, number]) => number)).toEqual([['25+', true]]);
  });

  it('name the newest build with what is known of it', () => {
    expect(release({ tag: 't', build: 181, at: '2026-12-25T12:00:00Z', bytes: 43_204_096 })).toBe(
      'Build 181 from 25 December, 43 MB',
    );
    expect(release({ tag: 't', build: 181 })).toBe('Build 181');
  });
});

describe('times', () => {
  it('are as exact as they are short', () => {
    expect([0, 42, 60, 2700, 3600, 12_000, 763_200].map(time)).toEqual([
      '0 s',
      '42 s',
      '1 min',
      '45 min',
      '1 h',
      '3 h 20 min',
      '212 h',
    ]);
    // Never `1 h 60 min`.
    expect(time(7199)).toBe('2 h');
    expect([12_000, 95_000].map(about)).toEqual(['3 h 20 min', '26 h']);
  });

  it('of a day or a week carry the year if it is another one', () => {
    const now = new Date(2026, 11, 25);
    expect(span('2026-12-18', 1, now)).toBe('Friday, 18 December');
    expect(span('2026-12-18', 7, now)).toBe('week of 18 December');
    expect(span('2025-12-18', 7, now)).toBe('week of 18 December 2025');
  });
});

describe('a scale', () => {
  it.each([1, 3, 7, 40, 99, 1234])('reaches %i in four steps at the most', (most) => {
    const steps = ticks(most);
    expect(steps[0]).toBe(0);
    expect(steps.at(-1)).toBeGreaterThanOrEqual(most);
    expect(steps.length).toBeLessThanOrEqual(5);
  });

  it('counts time in minutes, then in hours', () => {
    expect(ticks(3000, TIMES)).toEqual([0, 900, 1800, 2700, 3600]);
    expect(ticks(78_000, TIMES)).toEqual([0, 36_000, 72_000, 108_000]);
  });
});

describe('a stretch in words', () => {
  const year = stretch(evenings('2026-12-20', 364), '2026-12-20', 364);

  it('has its days, hours, usual time and company', () => {
    expect(headline(year)).toMatch(/^\d+ days, \d+ hours$/);
    expect(summary(year)).toMatch(
      /^Usually on \w+days around \d\d:00, mostly with Mara and \w+, in Night shift\.$/,
    );
  });

  it('says less where there is less', () => {
    const day = { day: '2026-12-20', hours: { '20': { connected: 1500 } } };
    const alone = stretch([day], '2026-12-20', 7);
    expect(headline(alone)).toBe('1 day, 25 min');
    expect(summary(alone)).toBe('');
    expect(facts(alone, 1)).toEqual([]);
    expect(headline(stretch([], '2026-12-20', 7))).toBe('0 days, 0 s');
  });

  it('tells nothing that never happened', () => {
    const lists = facts(year, 12);
    expect(lists.map(({ title }) => title)).toEqual(['Talking', 'Streams', 'Evenings']);
    const values = lists.flatMap(({ facts: list }) => list.map(([, value]) => value));
    expect(values.filter((value) => /^0\b|NaN|undefined/.test(value))).toEqual([]);
  });

  it('writes large counts short, and never as more than they are', () => {
    expect([999, 3320, 12_399, 129_990].map(count)).toEqual(['999', '3,320', '12.3k', '129.9k']);
  });
});
