// Makes public/card.png, what a link to the site shows in a chat, and public/apple-touch-icon.png.
//   node scripts/pictures.mjs [the site's address, http://localhost:4321]
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { chromium } from 'playwright-core';
import sharp from 'sharp';

const site = process.argv[2] ?? 'http://localhost:4321';
const file = (name) => fileURLToPath(new URL(`../${name}`, import.meta.url));

const browser = await chromium.launch({ channel: 'chrome' });
const page = await browser.newPage({ viewport: { width: 1200, height: 630 }, colorScheme: 'dark' });
await page.goto(site, { waitUntil: 'networkidle' });
await page.addStyleTag({
  content: `
    html { scrollbar-gutter: auto !important; }
    header nav, .hero > div, .evening ol { display: none !important; }
    header { flex: none !important; height: 112px !important; width: 1072px !important; }
    .lockup svg { height: 38px !important; }
    .hero { display: block !important; width: 1072px !important; padding: 0 0 40px !important; }
    .hero h1 { font-size: 60px !important; max-width: 17ch; }
    main { flex: none !important; }
    .evening { height: auto !important; }
    .pin { width: 1072px !important; position: static !important; }
    body { height: 630px; overflow: hidden !important; }
  `,
});
// Until the skier is back on the slope.
await page.waitForTimeout(2600);
await page.screenshot({ path: file('public/card.png') });
await browser.close();

const badge = await sharp(readFileSync(file('public/favicon.svg')), { density: 600 })
  .resize(136, 136)
  .png()
  .toBuffer();
await sharp({ create: { width: 180, height: 180, channels: 3, background: '#14161c' } })
  .composite([{ input: badge, gravity: 'centre' }])
  .png()
  .toFile(file('public/apple-touch-icon.png'));
