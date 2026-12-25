import { type PointerEvent, useMemo } from 'react';
import { TIMES, count, span, ticks, time } from '../lib/format';
import { faces, margin, marks, placed, range } from '../lib/peaks';
import { Table } from './Table';
import { useScrub } from './useScrub';
import { useTween } from './useTween';

export interface Height {
  day: string;
  days: number;
  value: number;
  /** Said in place of the value where that isn't known. */
  note?: string;
}

interface Props {
  /** What the heights are, such as `Time with others`. */
  name: string;
  heights: Height[];
  unit: 'time' | 'count';
  /** Said where there is no mountain at all. */
  empty?: string;
}

/** The hours, or whatever else, of each day or week as a mountain range. */
export function Mountains({ name, heights, unit, empty = 'Nothing in these days' }: Props) {
  const show = unit === 'time' ? time : count;
  const most = Math.max(0, ...heights.map(({ value }) => value));
  const top = most || 1;
  const lines = ticks(most, unit === 'time' ? TIMES : undefined).filter((line) => line > 0 && line <= most);
  const target = useMemo(() => heights.map(({ value }) => value / top), [heights, top]);
  const drawn = useTween(target);
  const { index, pick, ...scrub } = useScrub(heights.length);

  const highest = heights.findIndex(({ value }) => value === most);
  const at = index ?? (most > 0 ? highest : null);
  const said = at === null ? null : heights[at]!;
  const side = margin(heights.length);
  const wide = heights.length + 2 * side;
  const across = (i: number) => `${((i + 0.5 + side) / wide) * 100}%`;

  const point = (event: PointerEvent<HTMLDivElement>) => {
    const { left, width } = event.currentTarget.getBoundingClientRect();
    const i = Math.floor(((event.clientX - left) / width) * wide - side);
    pick(Math.min(heights.length - 1, Math.max(0, i)));
  };

  return (
    <figure className="mountains">
      <div
        className="plot"
        role="slider"
        tabIndex={0}
        aria-label={`${name} by ${heights[0]!.days > 1 ? 'week' : 'day'}`}
        aria-valuemin={0}
        aria-valuemax={heights.length - 1}
        aria-valuenow={at ?? 0}
        aria-valuetext={said ? `${span(said.day, said.days)}: ${said.note ?? show(said.value)}` : empty}
        onPointerMove={point}
        onPointerDown={point}
        {...scrub}
      >
        <div className="area">
          {lines.map((line) => (
            <div key={line} className="line" style={{ bottom: `${(line / top) * 100}%` }}>
              <span>{show(line)}</span>
            </div>
          ))}
          <svg
            viewBox={`${-side} 0 ${wide} 1`}
            preserveAspectRatio="none"
            aria-hidden="true"
            data-picked={index === null ? undefined : ''}
          >
            {range(drawn, 1).map((peak) => {
              const { light, dark } = faces(peak.index);
              return (
                <g key={peak.index} transform={placed(peak)} data-on={peak.index === index || undefined}>
                  <path className="edge" d={light} />
                  <path className="edge" d={dark} />
                  <path className="front" d={light} />
                  <path className="back" d={dark} />
                </g>
              );
            })}
          </svg>
          {said && index !== null && (
            <div className="needle" style={{ left: across(index), bottom: `${(said.value / top) * 100}%` }} />
          )}
        </div>
        {most === 0 && !said && <p className="empty">{empty}</p>}
        {said && (
          <p className="said" style={{ left: `clamp(68px, ${across(at!)}, calc(100% - 68px))` }}>
            {said.note ?? show(said.value)}
            <span>{span(said.day, said.days)}</span>
          </p>
        )}
      </div>
      <ol className="marks" aria-hidden="true">
        {marks(heights.map(({ day }) => day)).map(({ index: i, text }) => (
          <li key={i} style={{ left: across(i) }}>
            {text}
          </li>
        ))}
      </ol>
      <Table
        head={[heights[0]!.days > 1 ? 'Week' : 'Day', name]}
        rows={heights.map(({ day, days, value, note }) => [span(day, days), note ?? show(value)])}
      />
    </figure>
  );
}
