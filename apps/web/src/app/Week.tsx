import type { PointerEvent } from 'react';
import { WEEKDAYS, clock, time } from '../lib/format';
import { DAY_HOURS } from '../lib/usage';
import { Table } from './Table';
import { useScrub } from './useScrub';

/** A week by its hours, each as bright as it is full. A day begins at five in the morning. */
export function Week({
  name,
  week,
  show = time,
}: {
  name: string;
  week: number[][];
  show?: (value: number) => string;
}) {
  const all = week.flat();
  const most = Math.max(...all);
  const { index, pick, ...scrub } = useScrub(all.length, 24);
  const at = index ?? all.indexOf(most);
  const [day, hour] = [Math.floor(at / 24), DAY_HOURS[at % 24]!];
  const said = `${WEEKDAYS[day]}s from ${clock(hour)} to ${clock((hour + 1) % 24)}`;

  const point = (event: PointerEvent<HTMLDivElement>) => {
    const cell = (event.target as HTMLElement).dataset.cell;
    if (cell) pick(Number(cell));
  };

  return (
    <figure className="week">
      <p className="said">
        {show(all[at]!)}
        <span>{said}</span>
      </p>
      <div
        className="cells"
        role="slider"
        tabIndex={0}
        aria-label={name}
        aria-valuemin={0}
        aria-valuemax={all.length - 1}
        aria-valuenow={at}
        aria-valuetext={`${said}: ${show(all[at]!)}`}
        onPointerMove={point}
        onPointerDown={point}
        {...scrub}
      >
        {week.map((row, i) => (
          <div key={i} className="row">
            <span>{WEEKDAYS[i]!.slice(0, 3)}</span>
            {row.map((value, j) => (
              <i
                key={j}
                data-cell={i * 24 + j}
                data-on={i * 24 + j === at || undefined}
                style={{ '--full': most ? value / most : 0 }}
              />
            ))}
          </div>
        ))}
        <div className="row hours" aria-hidden="true">
          <span />
          {DAY_HOURS.map((h) => (
            <span key={h}>{h % 6 === 0 ? String(h).padStart(2, '0') : ''}</span>
          ))}
        </div>
      </div>
      <Table
        head={['', ...DAY_HOURS.map(clock)]}
        rows={week.map((row, i) => [WEEKDAYS[i]!, ...row.map((value) => (value ? show(value) : ''))])}
      />
    </figure>
  );
}
