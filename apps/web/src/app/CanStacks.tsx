import type { PointerEvent } from 'react';
import flavours from '../data/flavours.json';
import type { Can, Rarity } from '../lib/api';
import { date, many, plus } from '../lib/format';
import { dayOf } from '../lib/time';
import { useScrub } from './useScrub';

const KNOWN = new Map(flavours.map((flavour) => [flavour.id, flavour]));
const PLAIN = ['#16181d', '#8c95ab', '#ecedf2'];
const RARE: Rarity[] = ['legendary', 'mythic', 'rare'];

/** A can on a grid of 8 by 14, like the app's in small: `m`ain, `d`ark, `h`ighlight, `s`hade and
 * the metal at both ends. */
const PIXELS = [
  '..1111..',
  '.112221.',
  'mmmhmmms',
  'mmmhmmms',
  'mmhhmmms',
  'mmhmmmms',
  'mmhhmmms',
  'mmmhmmds',
  'mmmhmdms',
  'mdmhdmds',
  'dmhhdddx',
  'ddhddddx',
  '.332222.',
  '..3333..',
];
const FILLS: Record<string, string> = {
  m: 'var(--main)',
  d: 'color-mix(in oklab, var(--main), var(--dark) 70%)',
  h: 'var(--high)',
  s: 'color-mix(in oklab, var(--main), var(--dark) 45%)',
  x: 'var(--dark)',
  '1': 'var(--metal)',
  '2': 'var(--metal-shade)',
  '3': 'var(--metal-dark)',
};
const paths = Object.entries(FILLS).map(([key, fill]) => ({
  fill,
  d: PIXELS.flatMap((row, y) =>
    [...row.matchAll(new RegExp(`${key}+`, 'g'))].map(
      (run) => `M${run.index} ${y}h${run[0].length}v1h-${run[0].length}z`,
    ),
  ).join(''),
}));

/** Every can on a shelf, piled up by the month or week it was opened in. */
export function CanStacks({ cans, from, length }: { cans: Can[]; from: string; length: number }) {
  const placed = cans
    .map((can) => ({ ...can, day: dayOf(can.at) }))
    .filter(({ day }) => day >= from)
    .sort((a, b) => a.at - b.at);
  const { index, pick, ...scrub } = useScrub(placed.length);
  if (!placed.length) return null;

  const monthly = length > 100;
  const step = length > 14 ? 7 : 1;
  const last = [plus(from, length - 1), placed.at(-1)!.day].sort().at(-1)!;
  const piles: { from: string; name: string; cans: { can: (typeof placed)[number]; place: number }[] }[] = [];
  if (monthly) {
    for (let day = `${from.slice(0, 7)}-01`; day <= last; day = `${plus(day, 32).slice(0, 7)}-01`) {
      piles.push({ from: day, name: date(day, 'month'), cans: [] });
    }
  } else {
    for (let day = last; day > plus(from, -step); day = plus(day, -step)) {
      piles.unshift({ from: plus(day, 1 - step), name: date(plus(day, 1 - step), 'short'), cans: [] });
    }
  }
  placed.forEach((can, place) =>
    (piles.findLast((pile) => pile.from <= can.day) ?? piles[0]!).cans.push({ can, place }),
  );

  const often = new Map<string, number>();
  for (const { flavour } of placed) often.set(flavour, (often.get(flavour) ?? 0) + 1);
  const [favourite, times] = [...often].sort((a, b) => b[1] - a[1])[0]!;
  const name = (id: string) => KNOWN.get(id)?.name ?? id;
  const at = index === null ? null : placed[index]!;
  const about = (can: (typeof placed)[number]) => `${can.rarity}, ${date(can.day)}`;

  const point = (event: PointerEvent<HTMLDivElement>) => {
    const place = (event.target as HTMLElement).closest<HTMLElement>('[data-can]')?.dataset.can;
    if (place) pick(Number(place));
  };

  return (
    <figure
      className={['cans', monthly && 'monthly', piles.some((pile) => pile.cans.length > 12) && 'many']
        .filter(Boolean)
        .join(' ')}
    >
      <svg width="0" height="0" aria-hidden="true">
        <symbol id="can" viewBox="0 0 8 14" shapeRendering="crispEdges">
          {paths.map(({ fill, d }) => (
            <path key={fill} fill={fill} d={d} />
          ))}
        </symbol>
      </svg>
      <p className="said">
        {at ? name(at.flavour) : many(placed.length, 'can')}
        <span>
          {at ? about(at) : times > 1 ? `most often ${name(favourite)}, ${times}×` : 'no two alike'}
        </span>
      </p>
      <div
        className="shelf"
        role="slider"
        tabIndex={0}
        aria-label="Your cans"
        aria-valuemin={1}
        aria-valuemax={placed.length}
        aria-valuenow={(index ?? 0) + 1}
        aria-valuetext={at ? `${name(at.flavour)}, ${about(at)}` : many(placed.length, 'can')}
        onPointerMove={point}
        onPointerDown={point}
        {...scrub}
      >
        {piles.map((pile) => (
          <div key={pile.from} className="pile">
            <div>
              {pile.cans.map(({ can, place }) => {
                const [dark, main, high] = KNOWN.get(can.flavour)?.colours ?? PLAIN;
                return (
                  <i
                    key={can.id}
                    data-can={place}
                    data-on={place === index || undefined}
                    data-rarity={RARE.includes(can.rarity) ? can.rarity : undefined}
                    style={{ '--dark': dark!, '--main': main!, '--high': high! }}
                  >
                    <svg aria-hidden="true">
                      <use href="#can" />
                    </svg>
                  </i>
                );
              })}
            </div>
            <span>{pile.name}</span>
          </div>
        ))}
      </div>
      <ul className="rarities">
        {RARE.map((rarity) => {
          const found = placed.filter((can) => can.rarity === rarity).length;
          return (
            found > 0 && (
              <li key={rarity} data-rarity={rarity}>
                {found} {rarity}
              </li>
            )
          );
        })}
      </ul>
    </figure>
  );
}
