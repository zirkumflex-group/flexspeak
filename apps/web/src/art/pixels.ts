import { chance, wrap, type Art, type Pen } from './kit.ts';

/** A platformer out of an old console: 320 by 240 dots, so a 4:3 picture. */

const WIDTH = 320;
const HEIGHT = 240;
const DOT = 4.5;
const T = 16;

const INK: Record<string, string> = {
  k: '#140f33',
  d: '#2a2585',
  b: '#4f4fc4',
  l: '#9fb2ff',
  w: '#f4f1ff',
  o: '#e2683a',
  y: '#ffd166',
  r: '#d65d9c',
  g: '#39b58d',
  G: '#1d7a68',
  s: '#ffcfa3',
};

const HERO = [
  [
    '....rrrr....',
    '...rrrrrr...',
    '..rrrrrrrr..',
    '..kssksskk..',
    '..ksskssk...',
    '...sssss....',
    '..owwwoo....',
    '.ooowwooo...',
    '.sooooooos..',
    '..oooooo....',
    '..kkkkkk....',
    '..kk..kk....',
    '..kk...kk...',
    '.kkk...kkk..',
  ],
  [
    '....rrrr....',
    '...rrrrrr...',
    '..rrrrrrrr..',
    '..kssksskk..',
    '..ksskssk...',
    '...sssss....',
    '...owwoo....',
    '..oowwooo...',
    '..soooooos..',
    '..oooooo....',
    '...kkkkk....',
    '...kkkk.....',
    '....kkk.....',
    '....kkkk....',
  ],
];
const JUMP = [
  '....rrrr....',
  '...rrrrrr...',
  '..rrrrrrrr..',
  's.kssksskk.s',
  '.sksskssk.s.',
  '..osssssoo..',
  '..owwwooo...',
  '...owwoo....',
  '...ooooo....',
  '..oooooo....',
  '..kkkkkk....',
  '.kkk..kkk...',
  '.kk....kk...',
  '............',
];
const SLIME = [
  [
    '............',
    '............',
    '....gggg....',
    '..gggggggg..',
    '.gggwggwggg.',
    '.gggkggkggg.',
    'gggggggggggg',
    'GGGGGGGGGGGG',
  ],
  [
    '............',
    '....gggg....',
    '...gggggg...',
    '..gggggggg..',
    '..gwggwggg..',
    '..gkggkggg..',
    '.gggggggggg.',
    '.GGGGGGGGGG.',
  ],
];
const HEART = ['.rr.rr.', 'rwrrrrr', 'rrrrrrr', '.rrrrr.', '..rrr..', '...r...'];

/** Digits and letters, 3 by 5 dots, a row a digit in octal. */
const FONT: Record<string, string> = {
  '0': '75557',
  '1': '26227',
  '2': '71747',
  '3': '71717',
  '4': '55711',
  '5': '74717',
  '6': '74757',
  '7': '71122',
  '8': '75757',
  '9': '75717',
  S: '74717',
  T: '72222',
  A: '75755',
  G: '74557',
  E: '74647',
  x: '05250',
};

function sprite(pen: Pen, rows: string[], x: number, y: number, flip = false) {
  rows.forEach((row, j) => {
    for (let i = 0; i < row.length; i++) {
      const c = row[flip ? row.length - 1 - i : i]!;
      if (c === '.') continue;
      pen.fillStyle = INK[c]!;
      pen.fillRect(Math.round(x) + i, Math.round(y) + j, 1, 1);
    }
  });
}

function type(pen: Pen, text: string, x: number, y: number, colour: string, size = 2) {
  pen.fillStyle = colour;
  for (const c of text) {
    const rows = FONT[c];
    if (rows)
      [...rows].forEach((row, j) => {
        for (let i = 0; i < 3; i++)
          if ((Number(row) >> (2 - i)) & 1) pen.fillRect(x + i * size, y + j * size, size, size);
      });
    x += 4 * size;
  }
}

/** The level: a height in tiles for each column, 0 a gap; and ledges in the air. */
const LAP = 48;
const FLOOR = [
  2, 2, 2, 2, 2, 2, 3, 3, 3, 2, 2, 0, 0, 2, 2, 2, 2, 4, 4, 4, 4, 2, 2, 2, 2, 0, 0, 0, 2, 2, 3, 3, 4, 4, 5, 5,
  2, 2, 2, 2, 2, 0, 0, 3, 3, 3, 2, 2,
];
const LEDGES = [
  [3, 6, 3],
  [10, 5, 4],
  [23, 6, 5],
  [37, 7, 4],
] as const;
const GOLD = [
  [3, 7.4],
  [4, 7.4],
  [5, 7.4],
  [10.5, 7],
  [11.5, 7.6],
  [12.5, 7],
  [24, 7.4],
  [25, 7.4],
  [26, 7.4],
  [30.5, 5],
  [32.5, 6],
  [34.5, 7],
  [38, 8.4],
  [39, 8.4],
  [40, 8.4],
] as const;

const floor = (column: number) => FLOOR[wrap(Math.floor(column), LAP)]!;

/** How high the runner's feet are, in dots, at a place in the level. */
function feet(x: number) {
  const at = wrap(x / T, LAP);
  // Leaps: from, to, and how high.
  for (const [a, b, up] of [
    [4.6, 6.4, 18],
    [9.7, 13.9, 34],
    [15.4, 17.5, 22],
    [23.8, 28.9, 40],
    [29.1, 30.4, 14],
    [31, 32.4, 14],
    [33, 34.4, 14],
    [39.6, 43.9, 36],
  ] as const) {
    if (at < a || at > b) continue;
    const k = (at - a) / (b - a);
    const [from, to] = [floor(a) * T, floor(b) * T];
    return { y: from + (to - from) * k + 4 * up * k * (1 - k), air: true };
  }
  return { y: floor(at) * T, air: false };
}

export function pixels(): Art {
  let sheet: OffscreenCanvas | undefined;
  return {
    width: WIDTH * DOT,
    height: HEIGHT * DOT,
    still: 7.05,
    draw(pen, t) {
      sheet ??= new OffscreenCanvas(WIDTH, HEIGHT);
      const on = sheet.getContext('2d')!;
      frame(on, t);
      pen.imageSmoothingEnabled = false;
      pen.drawImage(sheet, 0, 0, WIDTH * DOT, HEIGHT * DOT);
      pen.imageSmoothingEnabled = true;
    },
  };
}

function frame(pen: Pen, t: number) {
  // Sky in bands, each dithered into the next.
  const bands = ['#1a1440', '#2a1d5e', '#43287a', '#6b3590', '#98469c', '#c95f9e'];
  bands.forEach((colour, i) => {
    const top = i * 30;
    pen.fillStyle = colour;
    pen.fillRect(0, top, WIDTH, HEIGHT);
    for (let k = 0; k < 3; k++)
      for (let x = (k % 2) + 0; x < WIDTH; x += 2 + k * 2) if (i) pen.fillRect(x, top - 2 - k * 2, 1, 1);
  });
  for (let i = 0; i < 46; i++) {
    pen.fillStyle = chance(i, 1) > 0.5 ? '#ffffff' : '#c3cdff';
    if (Math.sin(t * 2 + i * 5) > -0.6)
      pen.fillRect(Math.floor(chance(i, 2) * WIDTH), Math.floor(chance(i, 3) * 96), 1, 1);
  }
  // The moon.
  const moon = [226, 58, 27] as const;
  for (let y = -moon[2]; y <= moon[2]; y++) {
    const half = Math.floor(Math.sqrt(moon[2] ** 2 - y * y));
    pen.fillStyle = '#ffe7b0';
    pen.fillRect(moon[0] - half, moon[1] + y, half * 2, 1);
  }
  pen.fillStyle = '#f2cf8e';
  for (const [x, y, r] of [
    [-9, -6, 5],
    [8, 7, 7],
    [4, -13, 3],
    [-13, 9, 3],
  ] as const)
    pen.fillRect(moon[0] + x - r / 2, moon[1] + y - r / 2, r, r * 0.8);

  const x = 60 + t * 62;
  const cam = Math.round(x - 118);
  // Mountains as carets, two rows, each slower than the ground.
  for (const [speed, base, tall, wide, light, dark] of [
    [0.16, 176, 74, 104, '#7a4aa6', '#5a3690'],
    [0.32, 192, 48, 70, '#4b3a9c', '#33277a'],
  ] as const) {
    const shift = Math.round(cam * speed);
    for (let i = Math.floor(shift / wide) - 1; i * wide - shift < WIDTH + wide; i++) {
      const h = tall * (0.6 + 0.4 * chance(wrap(i, 40), 5));
      const mid = i * wide - shift + wide / 2;
      for (let y = 0; y < h; y += 2) {
        const half = Math.round((y / h) * wide * 0.62);
        pen.fillStyle = light;
        pen.fillRect(mid - half, base - h + y, half + Math.round(y * 0.1), 2);
        pen.fillStyle = dark;
        pen.fillRect(mid + Math.round(y * 0.1), base - h + y, half, 2);
      }
      pen.fillStyle = dark;
    }
    pen.fillStyle = dark;
    pen.fillRect(0, base, WIDTH, HEIGHT);
  }

  // The level's blocks.
  for (let c = Math.floor(cam / T); c * T < cam + WIDTH; c++) {
    const px = c * T - cam;
    const rows = floor(c);
    for (let r = 0; r < rows; r++) block(pen, px, HEIGHT - (r + 1) * T, r === rows - 1, c * 7 + r);
    for (const [from, up, long] of LEDGES) {
      const at = wrap(c, LAP);
      if (at < from || at >= from + long) continue;
      const y = HEIGHT - (up + 1) * T;
      pen.fillStyle = INK.k!;
      pen.fillRect(px, y, T, 10);
      pen.fillStyle = INK.o!;
      pen.fillRect(px + 1, y + 1, T - 2, 7);
      pen.fillStyle = INK.y!;
      pen.fillRect(px + 1, y + 1, T - 2, 2);
    }
  }
  // Coins turn; the ones he has passed are gone.
  let gold = 0;
  for (let lap = Math.floor(cam / T / LAP) - 1; lap <= Math.floor((cam + WIDTH) / T / LAP); lap++) {
    for (const [c, up] of GOLD) {
      const cx = (lap * LAP + c) * T + 8;
      if (cx < x + 6) {
        gold++;
        continue;
      }
      const w = [6, 4, 2, 4][Math.floor(t * 7 + c) % 4]!;
      const [px, y] = [cx - cam, HEIGHT - up * T - 10];
      pen.fillStyle = INK.k!;
      pen.fillRect(px - w / 2 - 1, y - 1, w + 2, 10);
      pen.fillStyle = INK.y!;
      pen.fillRect(px - w / 2, y, w, 8);
      pen.fillStyle = INK.w!;
      pen.fillRect(px - w / 2, y + 1, 1, 5);
    }
    for (const c of [8, 21.5, 38.5, 46]) {
      const sx = (lap * LAP + c) * T + Math.sin(t * 1.2 + c) * 10;
      sprite(pen, SLIME[Math.floor(t * 4 + c) % 2]!, sx - cam, HEIGHT - floor(c) * T - 8);
    }
  }

  const { y, air } = feet(x);
  const me = air ? JUMP : HERO[Math.floor(t * 9) % 2]!;
  sprite(pen, me, x - cam - 6, HEIGHT - y - 14);
  if (!air) {
    pen.fillStyle = 'rgb(255 255 255 / .55)';
    for (let k = 0; k < 3; k++)
      pen.fillRect(Math.round(x - cam - 10 - k * 5 - wrap(t * 30, 5)), HEIGHT - y - 2 - k, 2, 2);
  }

  for (let i = 0; i < 3; i++) sprite(pen, HEART, 12 + i * 10, 12);
  type(pen, 'STAGE 3', 132, 11, '#ffffff');
  pen.fillStyle = INK.y!;
  pen.fillRect(264, 11, 6, 10);
  pen.fillStyle = INK.w!;
  pen.fillRect(265, 13, 1, 6);
  type(pen, `x${String(40 + (gold % 60)).padStart(3, '0')}`, 274, 11, '#ffffff');
}

function block(pen: Pen, x: number, y: number, top: boolean, seed: number) {
  pen.fillStyle = INK.k!;
  pen.fillRect(x, y, T, T);
  pen.fillStyle = INK.d!;
  pen.fillRect(x + 1, y + 1, T - 1, T - 1);
  pen.fillStyle = INK.b!;
  pen.fillRect(x + 1, y + 1, T - 2, 1);
  pen.fillRect(x + 1, y + 1, 1, T - 2);
  pen.fillStyle = '#3a349f';
  if (chance(seed, 9) > 0.4) pen.fillRect(x + 4 + Math.floor(chance(seed, 10) * 6), y + 6, 4, 3);
  if (!top) return;
  pen.fillStyle = INK.g!;
  pen.fillRect(x, y, T, 4);
  pen.fillStyle = INK.G!;
  for (let k = 0; k < 4; k++)
    pen.fillRect(x + k * 4 + (k % 2), y + 4, 2, 1 + Math.floor(chance(seed, k) * 3));
  pen.fillStyle = '#8ff0c4';
  pen.fillRect(x, y, T, 1);
}
