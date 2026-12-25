// Makes the website's pictures of the app out of the app itself.
//
//   cargo build --release --locked --features tooling      (from the repository's root)
//   node scripts/shots.mjs [--tool <flexspeak.exe>] [--only <part of a name>]
//
// It draws the four stream pictures (src/art), has the app's preview tool render its scenes with
// them, and works out where a stream shows through, so the page can play the same pictures live
// behind the window. Everything lands in src/assets/shots, and the places of the streams in
// src/data/shots.json. Needs Chrome.

import { execFile } from 'node:child_process';
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { stripTypeScriptTypes } from 'node:module';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { parseArgs, promisify } from 'node:util';
import { chromium } from 'playwright-core';
import sharp from 'sharp';

const web = path.join(path.dirname(fileURLToPath(import.meta.url)), '..');
const target = process.env.CARGO_TARGET_DIR ?? path.join(web, '../../target');
const { values: args } = parseArgs({
  options: {
    tool: { type: 'string', default: path.join(target, 'release/flexspeak.exe') },
    only: { type: 'string', default: '' },
  },
});

const WIDE = '1280x643'; // A 16:9 stream fills the stage from edge to edge.
const NARROW = '760x560'; // The smallest window the app has.
const LIGHT = { scheme: 'light' };
const dark = (theme) => ({ scheme: 'dark', dark_theme: theme });
const extra = (theme, scheme = 'dark') => ({ scheme, [`${scheme}_theme_id`]: theme });

/** The evening's steps, and the window in other themes. `live` ones get holes for the streams. */
const SHOTS = [
  ...['talking', 'share-open', 'chat-open', 'four'].flatMap((step) => [
    { name: `${step}-wide-dark`, scene: `evening-${step}`, size: WIDE, live: true },
    { name: `${step}-wide-light`, scene: `evening-${step}`, size: WIDE, live: true, look: LIGHT },
    { name: `${step}-narrow-dark`, scene: `evening-${step}`, size: NARROW, live: true },
    { name: `${step}-narrow-light`, scene: `evening-${step}`, size: NARROW, live: true, look: LIGHT },
  ]),
  ...Object.entries({
    flexspeak: dark('flexspeak'),
    grove: dark('grove'),
    ocean: dark('ocean'),
    ember: dark('ember'),
    iris: dark('iris'),
    'tokyo-night': extra('tokyo-night-night'),
    mocha: extra('catppuccin-mocha'),
    gruvbox: extra('omarchy-gruvbox'),
    nord: extra('omarchy-nord'),
    'rose-pine': extra('omarchy-rose-pine', 'light'),
    everforest: extra('omarchy-everforest'),
    daylight: LIGHT,
  }).map(([name, look]) => ({ name: `theme-${name}`, scene: 'evening', size: WIDE, live: true, look })),
  // One line of the flavours page. The shelves are dark in every theme.
  { name: 'shelf', scene: 'monster-flavours', size: '1180x1500', crop: [44, 1306, 1092, 168] },
].filter(({ name }) => name.includes(args.only));

const PICTURES = ['ridge', 'drive', 'islands', 'pixels'];
// A flat colour for each stream, to find where it is shown.
const FLAT = ['#ff0000', '#00ff00', '#0000ff', '#ffff00'];

const work = mkdtempSync(path.join(tmpdir(), 'flexspeak-shots-'));
const shots = path.join(web, 'src/assets/shots');
const placesFile = path.join(web, 'src/data/shots.json');
mkdirSync(shots, { recursive: true });

const browser = await chromium.launch({ channel: 'chrome' });
const page = await browser.newPage();
page.on('pageerror', (error) => {
  throw error;
});
await page.route('http://shots.test/**', async (route) => {
  const file = new URL(route.request().url()).pathname;
  if (file === '/') {
    return route.fulfill({
      contentType: 'text/html',
      body: '<!doctype html><style>@font-face{font-family:"Inter Variable";font-weight:100 900;src:url(/font)}</style>',
    });
  }
  if (file === '/font') {
    const font = 'node_modules/@fontsource-variable/inter/files/inter-latin-opsz-normal.woff2';
    return route.fulfill({ contentType: 'font/woff2', body: readFileSync(path.join(web, font)) });
  }
  if (file.startsWith('/work/')) {
    return route.fulfill({ contentType: 'image/png', body: readFileSync(path.join(work, file.slice(6))) });
  }
  const source = readFileSync(path.join(web, 'src/art', file), 'utf8');
  return route.fulfill({ contentType: 'text/javascript', body: stripTypeScriptTypes(source) });
});
await page.goto('http://shots.test/');
await page.evaluate(() => {
  globalThis.packed = async (canvas, type, quality) => {
    const blob = await canvas.convertToBlob({ type, quality });
    const bytes = new Uint8Array(await blob.arrayBuffer());
    let text = '';
    for (let i = 0; i < bytes.length; i += 32768)
      text += String.fromCharCode(...bytes.subarray(i, i + 32768));
    return btoa(text);
  };
  globalThis.pixels = async (file) => {
    const bitmap = await createImageBitmap(await (await fetch(file)).blob(), {
      colorSpaceConversion: 'none',
    });
    const canvas = new OffscreenCanvas(bitmap.width, bitmap.height);
    const pen = canvas.getContext('2d', { willReadFrequently: true });
    pen.drawImage(bitmap, 0, 0);
    return {
      width: bitmap.width,
      height: bitmap.height,
      data: pen.getImageData(0, 0, bitmap.width, bitmap.height).data,
    };
  };
});
const bytes = (packed) => Buffer.from(packed, 'base64');
const save = (file, packed) => writeFileSync(file, bytes(packed));
// Flat panels and text: without loss they are smaller than with it.
const saveShot = (name, packed) =>
  sharp(bytes(packed))
    .webp({ lossless: true, effort: 6 })
    .toFile(path.join(shots, `${name}.webp`));

// The pictures: as the app shows them, and once each in black, in white and in their flat colour.
for (const set of ['still', 'black', 'white', 'flat']) mkdirSync(path.join(work, set));
await Promise.all(
  PICTURES.map(async (name, slot) => {
    const { png, webp, black, white, flat } = await page.evaluate(
      async ({ name, flat }) => {
        await document.fonts.load('600 20px "Inter Variable"');
        const art = (await import(`/${name}.ts`))[name]();
        const canvas = new OffscreenCanvas(art.width, art.height);
        const pen = canvas.getContext('2d');
        art.draw(pen, art.still);
        const [png, webp] = [await packed(canvas, 'image/png'), await packed(canvas, 'image/webp', 0.9)];
        const plain = async (colour) => {
          pen.fillStyle = colour;
          pen.fillRect(0, 0, art.width, art.height);
          return packed(canvas, 'image/png');
        };
        return { png, webp, black: await plain('#000'), white: await plain('#fff'), flat: await plain(flat) };
      },
      { name, flat: FLAT[slot] },
    );
    for (const [set, data] of Object.entries({ still: png, black, white, flat }))
      save(path.join(work, set, `${slot + 1}.png`), data);
    if (!args.only) save(path.join(shots, `still-${name}.webp`), webp);
  }),
);

async function render(shot, set) {
  const file = `${shot.name}-${set}.png`;
  await promisify(execFile)(
    args.tool,
    ['--snap', path.join(work, file), '--scene', shot.scene, '--size', shot.size],
    {
      env: {
        ...process.env,
        NATIVE_VOICE_SETTINGS: path.join(work, 'settings.json'),
        NATIVE_VOICE_LOGS: path.join(work, 'logs'),
        FLEXSPEAK_DEMO_PICTURES: path.join(work, set),
        ...(shot.look && { FLEXSPEAK_DEMO_APPEARANCE: JSON.stringify(shot.look) }),
      },
      maxBuffer: 1 << 26,
    },
  );
  return `/work/${file}`;
}

let places = {};
let themes = {};
try {
  ({ places, themes } = JSON.parse(readFileSync(placesFile, 'utf8')));
} catch {}

async function take(shot) {
  if (!shot.live) {
    const still = await render(shot, 'still');
    const png = await page.evaluate(
      async ({ still, crop: [x, y, w, h], width }) => {
        const all = await createImageBitmap(await (await fetch(still)).blob());
        const scale = all.width / width;
        const canvas = new OffscreenCanvas(w * scale, h * scale);
        canvas.getContext('2d').drawImage(all, -x * scale, -y * scale);
        return packed(canvas, 'image/png');
      },
      { still, crop: shot.crop, width: Number.parseInt(shot.size, 10) },
    );
    return saveShot(shot.name, png);
  }
  const [black, white, flat] = await Promise.all(['black', 'white', 'flat'].map((set) => render(shot, set)));
  const { png, slots, look } = await page.evaluate(
    async ({ black, white, flat, colours }) => {
      const [b, w, f] = await Promise.all([black, white, flat].map(pixels));
      const { width, height } = b;
      const out = new ImageData(width, height);
      const boxes = colours.map(() => [width, height, -1, -1]);
      const wanted = colours.map((hex) => [1, 3, 5].map((i) => Number.parseInt(hex.slice(i, i + 2), 16)));
      for (let i = 0; i < b.data.length; i += 4) {
        // What black and white make different is the stream's; the rest is the window's.
        const through =
          (w.data[i] - b.data[i] + w.data[i + 1] - b.data[i + 1] + w.data[i + 2] - b.data[i + 2]) / 3;
        const alpha = Math.min(255, Math.max(0, 255 - through));
        for (let c = 0; c < 3; c++)
          out.data[i + c] = alpha < 1 ? 0 : Math.min(255, (b.data[i + c] * 255) / alpha);
        out.data[i + 3] = alpha;
        if (alpha > 6) continue;
        const slot = wanted.findIndex((rgb) => rgb.every((v, c) => Math.abs(v - f.data[i + c]) < 12));
        if (slot < 0) continue;
        const [x, y, box] = [(i / 4) % width, Math.floor(i / 4 / width), boxes[slot]];
        box[0] = Math.min(box[0], x);
        box[1] = Math.min(box[1], y);
        box[2] = Math.max(box[2], x + 1);
        box[3] = Math.max(box[3], y + 1);
      }
      const canvas = new OffscreenCanvas(width, height);
      canvas.getContext('2d').putImageData(out, 0, 0);
      const part = (v, whole) => Math.round((v / whole) * 1e5) / 1e3;
      // The theme's ground and accent, off an empty place in the sidebar and the volume slider.
      const colour = (x, y) => {
        const i = (Math.round((y / 1286) * height) * width + Math.round((x / 2560) * width)) * 4;
        return `#${Array.from(b.data.slice(i, i + 3), (v) => v.toString(16).padStart(2, '0')).join('')}`;
      };
      return {
        look: [colour(60, 820), colour(1390, 1224)],
        png: await packed(canvas, 'image/png'),
        slots: boxes.map(([x0, y0, x1, y1]) =>
          x1 < 0 ? null : [part(x0, width), part(y0, height), part(x1 - x0, width), part(y1 - y0, height)],
        ),
      };
    },
    { black, white, flat, colours: FLAT },
  );
  await saveShot(shot.name, png);
  while (slots.at(-1) === null) slots.pop();
  places[shot.name] = slots;
  if (shot.name.startsWith('theme-')) themes[shot.name.slice(6)] = look;
}

const left = [...SHOTS];
await Promise.all(
  Array.from({ length: 3 }, async () => {
    for (let shot = left.shift(); shot; shot = left.shift()) {
      await take(shot);
      console.log(shot.name);
    }
  }),
);

// The same places for every look of a scene, so one entry is enough.
const kept = {};
for (const [name, slots] of Object.entries(places).sort(([a], [b]) => a.localeCompare(b))) {
  kept[name.startsWith('theme-') ? 'theme' : name.replace(/-(dark|light)$/, '')] = slots;
}
const lines = (of) =>
  Object.entries(of)
    .map(([name, value]) => `    ${JSON.stringify(name)}: ${JSON.stringify(value)}`)
    .join(',\n');
writeFileSync(
  placesFile,
  `{\n  "places": {\n${lines(kept)}\n  },\n  "themes": {\n${lines(themes)}\n  }\n}\n`,
);
await browser.close();
rmSync(work, { recursive: true, force: true });
