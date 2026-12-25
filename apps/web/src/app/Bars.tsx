import { useState } from 'react';
import { about } from '../lib/format';

/** Names with their time, the most first. */
export function Bars({ items }: { items: { id: string; name: string; note?: string; value: number }[] }) {
  const [all, setAll] = useState(false);
  const most = items[0]?.value ?? 0;
  const shown = all ? items : items.slice(0, 8);
  return (
    <>
      <ol className="bars">
        {shown.map(({ id, name, note, value }) => (
          <li key={id}>
            <span className="name">
              {name}
              {note && <small>{note}</small>}
            </span>
            <span className="value">{about(value)}</span>
            <span className="bar" style={{ '--full': most ? value / most : 0 }} />
          </li>
        ))}
      </ol>
      {items.length > shown.length && (
        <button type="button" className="more" onClick={() => setAll(true)}>
          Show all {items.length}
        </button>
      )}
    </>
  );
}
