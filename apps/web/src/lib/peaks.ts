import { at, date } from './format.ts';

/** A row of numbers as a mountain range: each a caret folded like the mark, with a light front
 * and a darker back. Drawn in a box one unit wide for each number and one unit high. */

export interface Peak {
  index: number;
  /** How far its foot goes to each side. */
  half: number;
  tall: number;
}

/** Where the fold swings to on its way down; the same for the same number. */
function swing(index: number, step: number) {
  const s = Math.sin(index * 12.9898 + step * 78.233) * 43758.5453;
  return s - Math.floor(s) - 0.5;
}

/** Both faces of a mountain one high and one wide to each side, its foot around 0 0. */
export function faces(index: number) {
  const fold = `L0 -1L${(0.1 + 0.16 * swing(index, 1)).toFixed(3)} -.66L${(0.08 + 0.2 * swing(index, 2)).toFixed(3)} -.34L.24 0`;
  return { light: `M-1 0${fold}Z`, dark: `M1 0${fold}Z` };
}

/** How far the foot of the tallest goes to each side: few stand apart, many overlap. */
const reach = (count: number) => (count > 40 ? 1.9 : count > 12 ? 1.35 : 0.8);

/** Room at both ends, so that no foot is cut off. */
export const margin = (count: number) => reach(count) - 0.5;

/** Tallest first, so the lower ones stand in front and none is hidden. */
export function range(values: number[], most: number): Peak[] {
  return values
    .map((value, index) => {
      const tall = most > 0 ? value / most : 0;
      // A low mountain is a narrow one.
      return { index, tall, half: reach(values.length) * (0.55 + 0.45 * tall) };
    })
    .filter(({ tall }) => tall > 0)
    .sort((a, b) => b.tall - a.tall);
}

export const placed = ({ index, half, tall }: Peak) =>
  `translate(${index + 0.5} 1) scale(${half.toFixed(4)} ${tall.toFixed(4)})`;

/** The names below a range: a month where it begins, or a date now and then over a short one. */
export function marks(days: string[]): { index: number; text: string }[] {
  if (days.length > 45) {
    return days.flatMap((day, index) => {
      const before = days[index - 1];
      return before && at(before).getUTCMonth() !== at(day).getUTCMonth()
        ? [{ index, text: date(day, 'month') }]
        : [];
    });
  }
  // The last one always has its name.
  const step = days.length > 10 ? 7 : days.length > 5 ? 2 : 1;
  return days
    .map((day, index) => ({ index, text: date(day, 'short') }))
    .filter(({ index }) => (days.length - 1 - index) % step === 0);
}
