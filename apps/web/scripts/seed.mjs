// Fills the database of a local backend with made-up people, for working on the stats pages.
//   node scripts/seed.mjs <its DATA_DIR>
// Sign in as jan@example.com to see a year, new@example.com for nothing yet, week@example.com
// for the first few days, and admin@example.com for the totals.
import { randomBytes } from 'node:crypto';
import { existsSync } from 'node:fs';
import { join } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { flavours } from './flavours.mjs';
import { evenings } from '../src/lib/sample.ts';
import { plus } from '../src/lib/format.ts';

const file = join(process.argv[2] ?? '.', 'flexspeak.sqlite');
if (!existsSync(file)) {
  console.error('Give the DATA_DIR of a backend that has run once, so its database is there.');
  process.exit(1);
}
const db = new DatabaseSync(file);
const strangers = db.prepare("SELECT COUNT(*) AS n FROM users WHERE email NOT LIKE '%@example.com'").get().n;
if (strangers) {
  console.error('This database has accounts that aren’t made up. Nothing was changed.');
  process.exit(1);
}

let state = 20261225;
const roll = () => {
  state = (Math.imul(state, 1664525) + 1013904223) >>> 0;
  return state / 4294967296;
};
const now = Math.floor(Date.now() / 1000);
// The last day that is over, for an app that starts its days at five in the morning.
const last = new Date((now - 5 * 3600 - 86_400) * 1000).toISOString().slice(0, 10);
const drinks = flavours();
const RARITIES = [
  ['legendary', 0.01],
  ['mythic', 0.05],
  ['rare', 0.15],
  ['uncommon', 0.42],
  ['common', 1],
];
const LIKED = ['mango-loco', 'ultra-white', 'original', 'pipeline-punch', 'ultra-paradise', 'pacific-punch'];

db.exec('PRAGMA foreign_keys = ON; BEGIN');
// With the hits, so that signing in again isn't held back.
for (const table of ['users', 'reports', 'site_downloads', 'hits', 'login_codes'])
  db.exec(`DELETE FROM ${table}`);

const add = {
  user: db.prepare(
    'INSERT INTO users (email, name, named, created_at, roll_key, handle, last_can, admin) VALUES (?, ?, 1, ?, ?, ?, ?, ?)',
  ),
  agreement: db.prepare('INSERT INTO usage_agreements (user_id, terms, agreed_at, key) VALUES (?, 1, ?, ?)'),
  day: db.prepare(
    'INSERT INTO usage_days (user_id, day, device, received_at, counted) VALUES (?, ?, ?, ?, ?)',
  ),
  can: db.prepare(
    'INSERT INTO cans (user_id, number, flavour, at, rarity, seed, created_at) VALUES (?, ?, ?, ?, ?, ?, ?)',
  ),
  settings: db.prepare('INSERT INTO settings (user_id, version, updated_at, data) VALUES (?, 1, ?, ?)'),
  session: db.prepare('INSERT INTO sessions (token_hash, user_id, expires_at) VALUES (?, ?, ?)'),
  report: db.prepare('INSERT INTO reports (device, run, received_at, data) VALUES (?, ?, ?, ?)'),
  downloads: db.prepare('INSERT INTO site_downloads (day, count) VALUES (?, ?)'),
};
const hex = (bytes) => randomBytes(bytes).toString('hex');

function person(
  email,
  name,
  { days = 0, cans = 0, admin = 0, seed = 1, since = Math.max(days, 1), left = 0 },
) {
  const { lastInsertRowid: id } = add.user.run(
    email,
    name,
    now - since * 86_400,
    randomBytes(32),
    hex(16),
    cans,
    admin,
  );
  if (days) {
    const device = hex(16);
    add.agreement.run(id, now - days * 86_400, hex(16));
    for (const day of evenings(plus(last, -left), days - left, seed)) {
      add.day.run(id, day.day, device, now, JSON.stringify(day));
    }
  }
  const when = Array.from({ length: cans }, () => now - Math.floor(roll() * since * 86_400)).sort(
    (a, b) => a - b,
  );
  when.forEach((at, i) => {
    const flavour =
      roll() < 0.62
        ? LIKED[Math.floor(roll() ** 1.6 * LIKED.length)]
        : drinks[Math.floor(roll() * drinks.length)].id;
    const luck = roll();
    add.can.run(
      id,
      i + 1,
      flavour,
      at,
      RARITIES.find(([, odds]) => luck < odds)[0],
      Math.floor(roll() * 65_536),
      at,
    );
  });
  if (!left) add.session.run(randomBytes(32), id, now + 30 * 86_400 - Math.floor(roll() ** 2 * 20 * 86_400));
  return id;
}

const jan = person('jan@example.com', 'Jan', { days: 420, cans: 64, seed: 7 });
add.settings.run(
  jan,
  now,
  JSON.stringify({
    contacts: { on: true, people: { 'old-greg-uid': { standing: 'blocked', name: 'Old Greg' } } },
  }),
);
person('week@example.com', 'Mara', { days: 5, cans: 2, seed: 5 });
person('new@example.com', 'Theo', {});
person('admin@example.com', 'Ines', { days: 160, cans: 21, admin: 1, seed: 3 });
for (let i = 0; i < 38; i++) {
  const since = 6 + Math.floor(roll() ** 1.8 * 330);
  person(`friend${i}@example.com`, `Friend ${i}`, {
    days: roll() < 0.86 ? since : 0,
    cans: roll() < 0.4 ? Math.floor(roll() * 24) : 0,
    seed: 20 + i,
    since,
    left: roll() < 0.18 ? Math.floor(since * 0.6) : 0,
  });
}

for (let i = 0; i < 120; i++) {
  const weekend = new Date((now - i * 86_400) * 1000).getUTCDay() % 6 === 0;
  const count = Math.floor(roll() * (weekend ? 9 : 5) * (1.4 - i / 120));
  if (count) add.downloads.run(new Date((now - i * 86_400) * 1000).toISOString().slice(0, 10), count);
}

const CRASHES = [
  ['webrtc.dll+0x1c9e44', '0x80000003'],
  ['stream/decode.rs:412', 'panic'],
  ['nvwgf2umx.dll+0x88a10', '0xc0000005'],
];
const PROBLEMS = [
  ['StreamWatch', ''],
  ['AudioDevice', 'os error 1167'],
  ['Connection', 'timed out'],
  ['ShareStart', '0x887a0005'],
];
const computers = Array.from({ length: 14 }, () => hex(16));
for (let i = 0; i < 74; i++) {
  const ago = Math.floor(roll() ** 1.3 * 80);
  const end = roll() < 0.2 ? 'crashed' : roll() < 0.24 ? 'vanished' : 'quit';
  const [place, code] = CRASHES[Math.floor(roll() ** 1.7 * CRASHES.length)];
  const [what, why] = PROBLEMS[Math.floor(roll() ** 1.5 * PROBLEMS.length)];
  add.report.run(
    computers[Math.floor(roll() * computers.length)],
    hex(8),
    now - ago * 86_400,
    JSON.stringify({
      day: plus(last, -ago),
      build: String(181 - Math.floor(ago / 1.5)),
      end,
      ...(end === 'crashed' ? { crash: { code, thread: 'main', place } } : {}),
      problems:
        end === 'crashed' ? [] : [{ what, codes: why ? [why] : [], times: 1 + Math.floor(roll() * 4) }],
    }),
  );
}
db.exec('COMMIT');
const { people, days, cans } = db
  .prepare(
    'SELECT (SELECT COUNT(*) FROM users) AS people, (SELECT COUNT(*) FROM usage_days) AS days, (SELECT COUNT(*) FROM cans) AS cans',
  )
  .get();
console.log(`${people} accounts, ${days} days of usage data and ${cans} cans in ${file}`);
