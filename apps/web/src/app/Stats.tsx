import { useState } from 'react';
import { type Can, type Usage, blocked, call } from '../lib/api';
import { about, between, plus, time } from '../lib/format';
import { dayOf } from '../lib/time';
import { type UsageDay, pattern, streak, stretch } from '../lib/usage';
import { facts, headline, summary } from '../lib/words';
import { Account, Asked } from './Account';
import { Bars } from './Bars';
import { CanStacks } from './CanStacks';
import { Ranges, Tabs } from './Choice';
import { Horizon } from './Horizon';
import { Mountains } from './Mountains';
import { Week } from './Week';
import './app.css';

const METRICS = [
  { id: 'together', tab: 'With others', name: 'Time with others' },
  { id: 'connected', tab: 'On a server', name: 'Time on a server' },
  { id: 'talk', tab: 'Talking', name: 'Time you talked' },
  { id: 'watch', tab: 'Watching', name: 'Time you watched streams' },
  { id: 'share', tab: 'Live', name: 'Time you were live' },
] as const;
type Metric = (typeof METRICS)[number]['id'];

/** 52 whole weeks. */
const YEAR = 364;

interface Data {
  usage: Usage;
  cans: Can[];
  leftOut: ReadonlySet<string>;
}

const everything = async (): Promise<Data> => {
  const [usage, { cans }, leftOut] = await Promise.all([
    call<Usage>('GET', '/v1/usage'),
    call<{ cans: Can[] }>('GET', '/v1/cans'),
    blocked(),
  ]);
  return { usage, cans, leftOut };
};

export default function StatsPage() {
  return (
    <Account page="stats">
      {(_, out) => (
        <Asked ask={everything} out={out}>
          {({ usage, cans, leftOut }) =>
            usage.days.length ? (
              <Counted all={usage.days} cans={cans} leftOut={leftOut} />
            ) : (
              <Nothing usage={usage} cans={cans} />
            )
          }
        </Asked>
      )}
    </Account>
  );
}

function Counted({ all, cans, leftOut }: { all: UsageDay[]; cans: Can[]; leftOut: ReadonlySet<string> }) {
  const [first, newest] = [all[0]!.day, all.at(-1)!.day];
  // Today comes in tomorrow.
  const yesterday = plus(dayOf(), -1);
  const to = newest > yesterday ? newest : yesterday;
  const whole = Math.max(7, between(first, to) + 1);
  const ranges = [
    { days: 30, name: '30 days' },
    { days: 90, name: '90 days' },
    { days: YEAR, name: 'A year' },
  ].filter(({ days }) => days < whole);
  const [length, setLength] = useState(Math.min(YEAR, whole));
  const [metric, setMetric] = useState<Metric>('together');

  const shown = stretch(all, to, length, leftOut);
  const { totals, spans, people, rooms, days } = shown;
  const tabs = METRICS.filter((one) => totals[one.id] || one.id === 'together' || one.id === 'connected');
  const chosen = tabs.find((one) => one.id === metric) ?? tabs[0]!;
  const { id } = chosen;
  const heights = spans.map(({ day, days: n, totals: sum }) => ({ day, days: n, value: sum[id] ?? 0 }));
  const servers = new Set(rooms.map(({ server }) => server));

  return (
    <div className="stats">
      <header>
        <div>
          <h1>{days.length ? headline(shown) : 'Nothing in these days'}</h1>
          <p className="lead">{summary(shown)}</p>
        </div>
        <Ranges
          ranges={ranges.length ? [...ranges, { days: whole, name: 'Everything' }] : []}
          chosen={length}
          choose={setLength}
        />
      </header>

      <Tabs
        tabs={tabs.map((one) => ({ id: one.id, name: one.tab, value: about(totals[one.id] ?? 0) }))}
        chosen={id}
        choose={setMetric}
      />
      <Mountains name={chosen.name} heights={heights} unit="time" />

      {days.length > 0 && (
        <div className="pair">
          <div>
            <section>
              <h2>Your week</h2>
              <Week
                name={`${chosen.name} in an average week`}
                week={pattern(shown, id)}
                show={(value) => `${time(value)} on average`}
              />
            </section>
            {rooms.length > 0 && (
              <section>
                <h2>Channels</h2>
                <Bars
                  items={rooms.map(({ server, server_name, channel, name, together }) => ({
                    id: `${server}/${channel}`,
                    name,
                    note: servers.size > 1 ? server_name : undefined,
                    value: together,
                  }))}
                />
              </section>
            )}
          </div>
          {people.length > 0 && (
            <section>
              <h2>People</h2>
              <Bars items={people.map(({ who, name, together }) => ({ id: who, name, value: together }))} />
              <Watched people={people} />
            </section>
          )}
        </div>
      )}

      <div className="facts">
        {facts(shown, streak(days)?.days ?? 0).map(({ title, facts: list }) => (
          <section key={title}>
            <h2>{title}</h2>
            <dl>
              {list.map(([what, value]) => (
                <div key={what}>
                  <dt>{what}</dt>
                  <dd>{value}</dd>
                </div>
              ))}
            </dl>
          </section>
        ))}
      </div>

      <Shelf cans={cans} from={shown.from} length={length} />
      <Stored />
    </div>
  );
}

/** Whose streams were watched the longest, and who watched back. */
function Watched({ people }: { people: { name: string; watched: number; viewed: number }[] }) {
  const most = (of: 'watched' | 'viewed') =>
    people.reduce((top, person) => (person[of] > top[of] ? person : top));
  const [streamer, viewer] = [most('watched'), most('viewed')];
  if (!streamer.watched && !viewer.viewed) return null;
  return (
    <p className="aside">
      {streamer.watched > 0 &&
        `You watched ${streamer.name}’s streams the longest, ${about(streamer.watched)}. `}
      {viewer.viewed > 0 && `Yours were watched the longest by ${viewer.name}, ${about(viewer.viewed)}.`}
    </p>
  );
}

function Shelf({ cans, from, length }: { cans: Can[]; from: string; length: number }) {
  if (!cans.some(({ at }) => dayOf(at) >= from)) return null;
  return (
    <section>
      <h2>Cans</h2>
      <CanStacks cans={cans} from={from} length={length} />
    </section>
  );
}

function Stored() {
  return (
    <section className="data">
      <h2>Your data</h2>
      <p>
        Only you see this page. Days come in once they are over, for as long as usage data is on in the app’s
        settings under Account. Delete Data there removes all of it.
      </p>
      <a className="link" href="/v1/usage" download="flexspeak-usage.json">
        Save it as a file
      </a>
    </section>
  );
}

function Nothing({ usage, cans }: { usage: Usage; cans: Can[] }) {
  const oldest = cans.length ? dayOf(Math.min(...cans.map(({ at }) => at))) : null;
  return (
    <div className="stats">
      <header>
        <div>
          <h1>Nothing here yet</h1>
          <p className="lead">
            {usage.agreement
              ? 'Your first day shows up tomorrow. Flexspeak sends a day once it is over, at five in the morning.'
              : 'Flexspeak isn’t counting for this account. Turn on usage data in the app’s settings under Account, and your evenings show up here.'}
          </p>
        </div>
      </header>
      {oldest ? <Shelf cans={cans} from={oldest} length={between(oldest, dayOf()) + 1} /> : <Horizon />}
    </div>
  );
}
