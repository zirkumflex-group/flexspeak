import { type KeyboardEvent, useState } from 'react';

/** One spot of a chart picked with the pointer or the arrow keys. A chart is one stop on the
 * way through the page, and says what is picked as a slider does. */
export function useScrub(length: number, columns = length) {
  const [picked, pick] = useState<number | null>(null);
  const index = picked !== null && picked < length ? picked : null;

  const onKeyDown = (event: KeyboardEvent) => {
    const step = { ArrowLeft: -1, ArrowRight: 1, ArrowUp: -columns, ArrowDown: columns }[event.key];
    if (event.key === 'Escape') pick(null);
    else if (event.key === 'Home') pick(0);
    else if (event.key === 'End') pick(length - 1);
    else if (step && (Math.abs(step) === 1 || columns < length)) {
      const next = (index ?? (step > 0 ? -step : length - 1 - step)) + step;
      if (next >= 0 && next < length) pick(next);
    } else return;
    event.preventDefault();
  };

  return { index, pick, onKeyDown, onBlur: () => pick(null), onPointerLeave: () => pick(null) };
}
