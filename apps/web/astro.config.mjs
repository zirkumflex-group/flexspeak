// @ts-check
import react from '@astrojs/react';
import tailwindcss from '@tailwindcss/vite';
import { defineConfig, fontProviders } from 'astro/config';

/** The backend the development server talks to; on the server, Caddy joins the two. */
const backend = process.env.BACKEND ?? 'http://localhost:8787';

const LATIN =
  'U+0000-00FF,U+0131,U+0152-0153,U+02BB-02BC,U+02C6,U+02DA,U+02DC,U+0304,U+0308,U+0329,U+2000-206F,U+20AC,U+2122,U+2191,U+2193,U+2212,U+2215,U+FEFF,U+FFFD';
const LATIN_EXT =
  'U+0100-02BA,U+02BD-02C5,U+02C7-02CC,U+02CE-02D7,U+02DD-02FF,U+0304,U+0308,U+0329,U+1D00-1DBF,U+1E00-1E9F,U+1EF2-1EFF,U+2020,U+20A0-20AB,U+20AD-20C0,U+2113,U+2C60-2C7F,U+A720-A7FF';

/**
 * @param {string} file @param {string} weight @param {string} range
 * @returns {{ src: [string]; weight: string; style: 'normal'; unicodeRange: [string, ...string[]] }}
 */
const variant = (file, weight, range) => ({
  src: [`./node_modules/@fontsource-variable/${file}`],
  weight,
  style: 'normal',
  unicodeRange: /** @type {[string, ...string[]]} */ (range.split(',')),
});

export default defineConfig({
  site: 'https://flexspeak.zirkumflex.io',
  integrations: [react()],
  devToolbar: { enabled: false },
  // Only the site's own scripts and styles run, known by their hashes. Things are placed with
  // style attributes, so those stay allowed. Only in a build, not in development.
  security: {
    csp: {
      directives: [
        "default-src 'none'",
        "connect-src 'self'",
        "font-src 'self'",
        "img-src 'self' data:",
        "base-uri 'none'",
        "form-action 'self'",
      ],
      styleDirective: { resources: ["'self'", { resource: "'unsafe-inline'", kind: 'attribute' }] },
    },
  },
  fonts: [
    {
      provider: fontProviders.local(),
      name: 'Inter',
      cssVariable: '--font-inter',
      fallbacks: ['Segoe UI Variable', 'Segoe UI', 'system-ui', 'sans-serif'],
      options: {
        variants: [
          variant('inter/files/inter-latin-opsz-normal.woff2', '100 900', LATIN),
          variant('inter/files/inter-latin-ext-opsz-normal.woff2', '100 900', LATIN_EXT),
        ],
      },
    },
    {
      provider: fontProviders.local(),
      name: 'Funnel Display',
      cssVariable: '--font-funnel',
      fallbacks: ['Segoe UI', 'system-ui', 'sans-serif'],
      options: {
        variants: [variant('funnel-display/files/funnel-display-latin-wght-normal.woff2', '300 800', LATIN)],
      },
    },
  ],
  vite: {
    plugins: [tailwindcss()],
    server: { proxy: { '/v1': backend, '/download': backend } },
    preview: { proxy: { '/v1': backend, '/download': backend } },
  },
});
