# Notes for the website

[`README.md`](README.md) says how to run it and where things are.

## What would go wrong otherwise

- `.light` and `.dark` are the brand tokens' theme switches. Anything inside an element with one of those classes changes its colours, so use other names for "the light side of a peak".
- Astro drops the line break between text and a `{…}` that follows it: `95` and `flavours` become `95flavours`. Write such a paragraph as one string.
- Files under `src/lib` that Node also runs directly (`sample.ts`, `format.ts`) import each other with the `.ts` ending.
- The page's scripts run under a content security policy that only a build has. No inline event handlers, nothing from other servers; `style` attributes are fine.
- `astro dev` and `astro preview` each run once per project. On Windows a stopped `pnpm` can leave its server behind: `pnpm astro dev stop`, `pnpm astro preview stop`.
- Pictures of the app come out of the app (`scripts/shots.mjs`). Don't draw or edit one by hand.

## Numbers

- The backend decides which totals exist: never over fewer than three people, and on the front page only once a number is worth showing (`packages/backend/src/totals.rs`). Don't add a page or a call that says what a single person did to anyone but them.
- A day starts at five in the morning, as in the app (`src/lib/time.ts`).
- Every chart can be read by keyboard and has its table under **As a table**.

## Words

- Only what the app does today. It is for Windows, and it is free, not open source: the repository has no licence.
- No names of real games or people in the pictures.
- The drinks are named as products, because that is what someone logged. The brand is in no heading, title, description, social picture or button, and the fine print says there is no connection. Keep it so. `src/components/Cans.astro` can go without touching anything else but `index.astro`.
- `LEGAL` in `src/lib/site.ts` is filled in by whoever runs the site. Never make up its contents.

## Look at it

Take pictures of what you changed with `playwright-core` and the installed Chrome (`channel: 'chrome'`): 1440 px and 390 px wide, dark and light, and with `reducedMotion: 'reduce'` where something moves. Use a made-up account, never a real one.

No page may scroll sideways, at any width from 320 px: `document.documentElement.scrollWidth` stays at or below `clientWidth`. A child of a grid or flex box that has `overflow: clip` needs `min-w-0` as well, or what it cuts off still widens the page.
