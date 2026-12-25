// Writes src/data/flavours.json from the list the app and the backend share.
//   node scripts/flavours.mjs
import { readFileSync, writeFileSync } from 'node:fs';

const SOURCE = new URL('../../../packages/api/src/monster.rs', import.meta.url);
const RESULT = new URL('../src/data/flavours.json', import.meta.url);

/** Id, name, line and the four colours: a dark base, the main one, a highlight and a second one. */
export function flavours() {
  const code = readFileSync(SOURCE, 'utf8');
  const list = code.slice(code.indexOf('pub const FLAVOURS'));
  const found = list.matchAll(/^ {4}flavour\("([^"]+)", "([^"]+)", "([^"]+)", \[([^\]]+)\]\)/gm);
  return [...found].map(([, id, name, line, palette]) => ({
    id,
    name,
    line,
    colours: palette.split(',').map((colour) => `#${colour.trim().slice(2)}`),
  }));
}

if (process.argv[1]?.endsWith('flavours.mjs')) {
  const list = flavours();
  writeFileSync(RESULT, `[\n${list.map((flavour) => `  ${JSON.stringify(flavour)}`).join(',\n')}\n]\n`);
  console.log(`${list.length} flavours`);
}
