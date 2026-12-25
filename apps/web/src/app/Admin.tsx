import { useState } from 'react';
import { type Kind, type Overview, type OverviewDay, call } from '../lib/api';
import { about, count, date, many, time } from '../lib/format';
import { DAY_HOURS, spans } from '../lib/usage';
import { Account, Asked } from './Account';
import { Ranges, Tabs } from './Choice';
import { type Height, Mountains } from './Mountains';
import { Week } from './Week';
import './app.css';

type Day = OverviewDay & { broken: number };

/** `usage` comes from people's usage data: missing for days with too few of them, and later
 * than the rest. `most` takes the fullest day of a week, since the same people come back. */
const METRICS = [
  { id: 'connected', tab: 'On a server', name: 'Hours on a server', unit: 'time', usage: true },
  {
    id: 'people',
    tab: 'People a day',
    name: 'People counted in a day',
    unit: 'count',
    usage: true,
    most: true,
  },
  { id: 'share', tab: 'Live', name: 'Hours live', unit: 'time', usage: true },
  { id: 'watch', tab: 'Watching', name: 'Hours watching streams', unit: 'time', usage: true },
  { id: 'signups', tab: 'Sign-ups', name: 'New accounts', unit: 'count' },
  { id: 'downloads', tab: 'Downloads', name: 'Downloads from this site', unit: 'count' },
  { id: 'cans', tab: 'Cans', name: 'Cans opened', unit: 'count' },
  { id: 'broken', tab: 'Crashes', name: 'Runs that crashed or stopped', unit: 'count' },
] as const;
type Metric = (typeof METRICS)[number];

const overview = () => call<Overview>('GET', '/v1/site/overview');

export default function AdminPage() {
  return (
    <Account page="admin">
      {(me, out) =>
        me.admin ? (
          <Asked ask={overview} out={out}>
            {(answer) => <Totals overview={answer} />}
          </Asked>
        ) : (
          <div className="broken">
            <p>This page is for whoever runs Flexspeak. Your own numbers are under Your stats.</p>
            <a className="button" href="/stats/">
              Your stats
            </a>
          </div>
        )
      }
    </Account>
  );
}

/** A metric of one day, or null where it can't be told. */
function read(day: Day, metric: Metric): number | null {
  if (metric.id === 'connected' || metric.id === 'share' || metric.id === 'watch') {
    if (!day.people) return 0;
    return day.totals ? (day.totals[metric.id] ?? 0) : null;
  }
  return day[metric.id];
}

function heights(days: Day[], metric: Metric, { counted_to, together }: Overview): Height[] {
  const shown = 'usage' in metric ? days.filter(({ day }) => day <= counted_to) : days;
  if (!shown.length) return [];
  const known = new Map(shown.map((day) => [day.day, read(day, metric)]));
  const all = [...known.keys()];
  return spans(all.at(-1)!, all.length).map((span) => {
    const start = all.indexOf(span.day);
    const values = all.slice(start, start + span.days).map((day) => known.get(day)!);
    const told = values.filter((value) => value !== null);
    const value = 'most' in metric ? Math.max(0, ...told) : told.reduce((sum, one) => sum + one, 0);
    return { ...span, value, ...(told.length ? {} : { note: `Fewer than ${together} people` }) };
  });
}

/** Where a metric's numbers come from, and how far they go. */
function source(metric: Metric, { counted_to, together }: Overview) {
  if (metric.id === 'broken')
    return 'From problem reports, which aren’t tied to an account and are kept for 90 days.';
  if (!('usage' in metric)) return 'Up to today.';
  const to = `Usage data is in up to ${date(counted_to)}.`;
  return metric.unit === 'time'
    ? `${to} A day with fewer than ${together} people is left out, so nobody’s evening can be read from it.`
    : to;
}

function Totals({ overview: all }: { overview: Overview }) {
  const { accounts, reports, together, week, release } = all;
  const broken = new Map(reports.days.map(({ day, crashed, vanished }) => [day, crashed + vanished]));
  const days = all.days.map((day) => ({ ...day, broken: broken.get(day.day) ?? 0 }));
  const ranges = [
    { days: 30, name: '30 days' },
    { days: 90, name: '90 days' },
  ].filter(({ days: n }) => n < days.length);
  const [length, setLength] = useState(Math.min(90, days.length));
  const shown = days.slice(-length);
  // While Flexspeak is young, the first ones may have too few people in them to show anything.
  const [id, setId] = useState<Metric['id']>(
    () => METRICS.find((metric) => heights(shown, metric, all).some(({ value }) => value))?.id ?? 'connected',
  );
  const charts = METRICS.map((metric) => ({ metric, heights: heights(shown, metric, all) }));
  const chosen = charts.find(({ metric }) => metric.id === id)!;
  const total = ({ metric, heights: list }: (typeof charts)[number]) => {
    const values = list.map(({ value }) => value);
    const value = 'most' in metric ? Math.max(0, ...values) : values.reduce((sum, one) => sum + one, 0);
    if (!value && list.some(({ note }) => note)) return 'Too few';
    return metric.unit === 'time' ? about(value) : count(value);
  };

  return (
    <div className="stats admin">
      <header>
        <div>
          <h1>{many(accounts.week, 'person', 'people')} this week</h1>
          <p className="lead">
            Everyone added up. Of {many(accounts.all, 'account')}, {count(accounts.day)} were on in the last
            24 hours and {count(accounts.month)} in the last 30 days. {count(accounts.counted)} share usage
            data.
          </p>
        </div>
        <Ranges
          ranges={
            ranges.length
              ? [...ranges, { days: days.length, name: days.length > 360 ? 'A year' : 'Everything' }]
              : []
          }
          chosen={length}
          choose={setLength}
        />
      </header>

      <Tabs
        tabs={charts.map((one) => ({ id: one.metric.id, name: one.metric.tab, value: total(one) }))}
        chosen={id}
        choose={setId}
      />
      {chosen.heights.length > 0 && (
        <Mountains
          name={chosen.metric.name}
          heights={chosen.heights}
          unit={chosen.metric.unit}
          empty={
            chosen.heights.some(({ note }) => note)
              ? `No day so far had ${together} people or more`
              : 'Nothing in these days'
          }
        />
      )}
      <p className="aside">{source(chosen.metric, all)}</p>

      <div className="pair">
        <section>
          <h2>A week on Flexspeak</h2>
          {week ? (
            <Week
              name="Hours on a server over the last weeks"
              week={week.map((row) => DAY_HOURS.map((hour) => row[hour] ?? 0))}
              show={(value) => (value ? `${about(value)} in all` : time(0))}
            />
          ) : (
            <p className="aside">Shows up once usage data from {together} people is in.</p>
          )}
        </section>
        <section>
          <h2>Problems shown in the app</h2>
          <Kinds kinds={reports.problems} />
        </section>
      </div>
      <section>
        <h2>Crashes</h2>
        <Kinds kinds={reports.crashes} newest={release?.build} />
      </section>
    </div>
  );
}

/** What went wrong, the most often first. */
function Kinds({ kinds, newest }: { kinds: Kind[]; newest?: number }) {
  if (!kinds.length) return <p className="aside">None reported in the last 90 days.</p>;
  return (
    <div className="kinds">
      <table>
        <thead>
          <tr>
            <th scope="col">What</th>
            <th scope="col">Runs</th>
            <th scope="col">Computers</th>
            <th scope="col">Last in build</th>
          </tr>
        </thead>
        <tbody>
          {kinds.map(({ what, code, runs, computers, build }) => (
            <tr key={`${what} ${code}`}>
              <th scope="row">
                {what}
                {code && <small>{code}</small>}
              </th>
              <td>{count(runs)}</td>
              <td>{count(computers)}</td>
              <td>
                {build ?? 'unknown'}
                {build !== undefined && build === newest && <small>newest</small>}
              </td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}
