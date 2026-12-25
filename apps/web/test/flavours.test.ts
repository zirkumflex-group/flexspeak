import { readFileSync } from 'node:fs';
import { expect, it } from 'vitest';
import { flavours } from '../scripts/flavours.mjs';
import saved from '../src/data/flavours.json';

it('knows every flavour the app does; if not, run node scripts/flavours.mjs', () => {
  const code = readFileSync(new URL('../../../packages/api/src/monster.rs', import.meta.url), 'utf8');
  // The function that makes one is called for nothing but the list.
  expect(saved).toHaveLength(code.match(/^\s+flavour\("/gm)!.length);
  expect(saved).toEqual(flavours());
});
