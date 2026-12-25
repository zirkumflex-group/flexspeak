# Flexspeak's website

A front page that shows the app and offers the download, a page where people see their own stats, and one where admins see everyone's totals. The pages are static, made with [Astro](https://docs.astro.build) and Tailwind; the two signed-in ones are React. The website has no server or database of its own: accounts, passkeys and every number come from the [backend](../../packages/backend/README.md#the-website).

## Running it

You need Node 22.23 or newer and [pnpm](https://pnpm.io).

```sh
cd apps/web
pnpm install
pnpm dev
```

The front page is complete without a backend. For its numbers, the download button and the signed-in pages, run one beside it:

```sh
cd packages/backend
DEV_CODE=123456 PASSKEYS=off PUBLIC_URL=http://localhost:8787 SITE_URL=http://localhost:4321 DATA_DIR=./data cargo run
```

Then fill it with made-up people, from `apps/web`:

```sh
node scripts/seed.mjs ../../packages/backend/data
```

| Sign in as | To see |
| --- | --- |
| `jan@example.com` | More than a year of stats |
| `week@example.com` | The first few days |
| `new@example.com` | An account with nothing in it |
| `admin@example.com` | The totals |

The code is always `123456`. The script empties the database first, and refuses one with any other address in it. The backend keeps its sums for five minutes; restart it to see new ones at once. `BACKEND=http://localhost:8790 pnpm dev` uses a backend on another port.

## Checks

```sh
pnpm lint && pnpm exec oxfmt --check && pnpm check && pnpm test && pnpm build
```

`pnpm format` puts the formatting right. `pnpm preview` serves what `pnpm build` made. Look at that one before a release: only a build has the content security policy.

## Where things are

| Folder | Holds |
| --- | --- |
| `src/pages/` | The pages. `[legal].astro` makes the imprint and the privacy page, once `LEGAL` in `src/lib/site.ts` is filled in |
| `src/components/` | The front page's sections, in the order `index.astro` names them |
| `src/app/` | The signed-in pages and their charts |
| `src/lib/` | Everything without markup: the backend's calls (`api.ts`), what the stats add up to (`usage.ts`) and say (`words.ts`), the streams behind the window (`stage.ts`) |
| `src/art/` | The four games on the streams, drawn on a canvas. They are made up, for this site |
| `src/brand/` | Colours, mark and lockup, copied from the group's brand kit at 2b249b6. Change them there first |
| `deploy/` | The Caddy site, the install script and [how to put it on the server](deploy/README.md) |

## Pictures and lists that are made

- `node scripts/shots.mjs` has the app draw its own window for the front page. Run it after a visible change to the app's main window. It needs a build of the app with its preview tool and says how at the top.
- `node scripts/pictures.mjs` makes `card.png`, which links to the site show, and the icon for phones. It needs `pnpm dev`.
- `node scripts/flavours.mjs` takes the list of drinks out of [`monster.rs`](../../packages/api/src/monster.rs). A test fails when the two differ.
