/** How far back a page looks. */
export function Ranges({
  ranges,
  chosen,
  choose,
}: {
  ranges: { days: number; name: string }[];
  chosen: number;
  choose: (days: number) => void;
}) {
  if (ranges.length < 2) return null;
  return (
    <div className="ranges" role="group" aria-label="How far back">
      {ranges.map(({ days, name }) => (
        <button key={name} type="button" aria-pressed={days === chosen} onClick={() => choose(days)}>
          {name}
        </button>
      ))}
    </div>
  );
}

/** What the mountains show, each with its total. */
export function Tabs<Id extends string>({
  tabs,
  chosen,
  choose,
}: {
  tabs: { id: Id; name: string; value: string }[];
  chosen: Id;
  choose: (id: Id) => void;
}) {
  return (
    <div className="tabs" role="group" aria-label="What to show" style={{ '--tabs': tabs.length }}>
      {tabs.map(({ id, name, value }) => (
        <button key={id} type="button" aria-pressed={id === chosen} onClick={() => choose(id)}>
          <span>{name}</span>
          <strong>{value}</strong>
        </button>
      ))}
    </div>
  );
}
