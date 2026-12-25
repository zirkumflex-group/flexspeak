import { describe, expect, it } from 'vitest';
import { faces, margin, marks, placed, range } from '../src/lib/peaks';
import { spans } from '../src/lib/usage';

describe('a mountain range', () => {
  it('is as high as its numbers, and leaves out the empty ones', () => {
    const peaks = range([5, 0, 10, 2], 10);
    expect(peaks.map(({ index, tall }) => [index, tall])).toEqual([
      [2, 1],
      [0, 0.5],
      [3, 0.2],
    ]);
    expect(range([0, 0], 0)).toEqual([]);
  });

  it('stays inside its margins', () => {
    for (const count of [7, 30, 52, 90]) {
      for (const { index, half } of range(
        Array.from({ length: count }, () => 1),
        1,
      )) {
        expect(index + 0.5 - half).toBeGreaterThanOrEqual(-margin(count) - 1e-9);
        expect(index + 0.5 + half).toBeLessThanOrEqual(count + margin(count) + 1e-9);
      }
    }
  });

  it('has a summit at the middle of its place', () => {
    expect(faces(3).light).toContain('M-1 0L0 -1');
    expect(placed({ index: 3, half: 1.5, tall: 0.5 })).toBe('translate(3.5 1) scale(1.5000 0.5000)');
  });
});

describe('the names below it', () => {
  const names = (length: number) =>
    marks(spans('2026-12-20', length).map(({ day }) => day)).map(({ text }) => text);

  it('are the months of a year', () => {
    expect(names(364)).toEqual([
      'Jan',
      'Feb',
      'Mar',
      'Apr',
      'May',
      'Jun',
      'Jul',
      'Aug',
      'Sep',
      'Oct',
      'Nov',
      'Dec',
    ]);
    expect(names(90)).toEqual(['Oct', 'Nov', 'Dec']);
  });

  it('are dates over a short one, the last always among them', () => {
    expect(names(30)).toEqual(['22 Nov', '29 Nov', '6 Dec', '13 Dec', '20 Dec']);
    expect(names(7)).toEqual(['14 Dec', '16 Dec', '18 Dec', '20 Dec']);
  });
});
