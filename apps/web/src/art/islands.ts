import { chance, fade, glow, layers, letters, mix, shape, type Art, type Pen, type Point } from './kit.ts';

/** A turn of a strategy game: islands made of tiles, with caret roofs, sails and firs. */

const WIDTH = 1920;
const HEIGHT = 1080;
const TILE: Point = [148, 78];
const RISE = 34;
const SIZE = 23;

/** Column, row, reach and height of each island. */
const LAND = [
  [7.6, 9.2, 4.1, 4.4],
  [14.2, 7.0, 2.7, 3.1],
  [12.4, 14.4, 3.3, 3.6],
  [5.2, 15.4, 2.1, 2.3],
  [18.0, 11.8, 2.0, 2.4],
  [9.8, 3.4, 1.8, 2.2],
] as const;

function place(i: number, j: number, up = 0): Point {
  return [WIDTH / 2 + ((i - j) * TILE[0]) / 2, -250 + ((i + j) * TILE[1]) / 2 - up * RISE];
}

/** How far a tile stands out of the sea: 0 is water, 1 beach, 2 meadow, more is rock. */
const HIGH = Array.from({ length: SIZE * SIZE }, (_, n) => {
  const [i, j] = [n % SIZE, Math.floor(n / SIZE)];
  let up = 0;
  for (const [ci, cj, reach, tall] of LAND) {
    const d = Math.hypot(i - ci, j - cj) / reach + (chance(n, 61) - 0.5) * 0.24;
    up = Math.max(up, tall * (1 - d) + 0.65);
  }
  return up < 0.7 ? 0 : Math.max(1, Math.min(4, Math.floor(up)));
});
const high = (i: number, j: number) => (i < 0 || j < 0 || i >= SIZE || j >= SIZE ? 0 : HIGH[j * SIZE + i]!);

function nearLand(i: number, j: number) {
  let best = 9;
  for (let a = -2; a <= 2; a++)
    for (let b = -2; b <= 2; b++) if (high(i + a, j + b)) best = Math.min(best, Math.hypot(a, b));
  return best;
}

const TOP = ['', '#f3dcaa', '#8ccb74', '#74b566', '#b7bdd2'];
const LEFT = ['', '#d6b57c', '#d6b57c', '#5f9a55', '#8a92ad'];
const RIGHT = ['', '#b8935a', '#b8935a', '#477c45', '#666e8d'];

function tile(pen: Pen, i: number, j: number) {
  const up = high(i, j);
  const n = j * SIZE + i;
  const [x, y] = place(i, j, up);
  const [w, h] = [TILE[0] / 2, TILE[1] / 2];
  if (!up) {
    const shore = nearLand(i, j);
    const colour =
      shore < 1.2
        ? '#6fd0c0'
        : shore < 1.6
          ? '#45b3ae'
          : shore < 2.3
            ? '#27969c'
            : mix('#177a88', '#1b8492', chance(n, 62));
    shape(pen, colour, [x, y - h - 0.6], [x + w + 1, y], [x, y + h + 0.6], [x - w - 1, y]);
    return;
  }
  const deep = up * RISE + 8;
  shape(pen, LEFT[up]!, [x - w, y], [x, y + h], [x, y + h + deep], [x - w, y + deep]);
  shape(pen, RIGHT[up]!, [x + w, y], [x, y + h], [x, y + h + deep], [x + w, y + deep]);
  if (up > 1) {
    // Earth shows under the grass.
    shape(pen, 'rgb(0 0 0 / .12)', [x - w, y + 12], [x, y + h + 12], [x, y + h + deep], [x - w, y + deep]);
    shape(pen, 'rgb(0 0 0 / .12)', [x + w, y + 12], [x, y + h + 12], [x, y + h + deep], [x + w, y + deep]);
  }
  shape(
    pen,
    mix(TOP[up]!, '#ffffff', chance(n, 63) * 0.1),
    [x, y - h - 0.6],
    [x + w + 0.6, y],
    [x, y + h + 0.6],
    [x - w - 0.6, y],
  );
}

function fir(pen: Pen, x: number, y: number, tall: number) {
  shape(
    pen,
    'rgb(20 60 50 / .22)',
    [x - tall * 0.2, y],
    [x + tall * 0.1, y - tall * 0.1],
    [x + tall * 0.62, y + tall * 0.06],
    [x + tall * 0.2, y + tall * 0.12],
  );
  for (let k = 0; k < 2; k++) {
    const foot = y - tall * k * 0.34;
    const half = tall * (0.32 - k * 0.09);
    shape(pen, '#4fa06a', [x, foot - tall * 0.66], [x - half, foot], [x + half * 0.1, foot + tall * 0.07]);
    shape(pen, '#2a6b54', [x, foot - tall * 0.66], [x + half, foot], [x + half * 0.1, foot + tall * 0.07]);
  }
}

function house(pen: Pen, x: number, y: number, s: number, light: string, dark: string) {
  shape(pen, '#f7efe0', [x - 24 * s, y - 6 * s], [x, y + 6 * s], [x, y - 24 * s], [x - 24 * s, y - 34 * s]);
  shape(pen, '#cdbfae', [x + 24 * s, y - 6 * s], [x, y + 6 * s], [x, y - 24 * s], [x + 24 * s, y - 34 * s]);
  shape(
    pen,
    light,
    [x - 30 * s, y - 30 * s],
    [x - 13 * s, y - 62 * s],
    [x + 13 * s, y - 50 * s],
    [x, y - 17 * s],
  );
  shape(pen, dark, [x + 13 * s, y - 50 * s], [x + 30 * s, y - 30 * s], [x, y - 17 * s]);
  shape(
    pen,
    '#4a3f55',
    [x - 15 * s, y - 2 * s],
    [x - 7 * s, y + 2 * s],
    [x - 7 * s, y - 15 * s],
    [x - 15 * s, y - 19 * s],
  );
}

function tower(pen: Pen, x: number, y: number, light: string, dark: string, t: number) {
  shape(pen, '#eceef8', [x - 26, y - 4], [x, y + 9], [x, y - 92], [x - 26, y - 104]);
  shape(pen, '#a9afc9', [x + 26, y - 4], [x, y + 9], [x, y - 92], [x + 26, y - 104]);
  shape(pen, light, [x - 34, y - 98], [x, y - 158], [x + 4, y - 82]);
  shape(pen, dark, [x + 34, y - 98], [x, y - 158], [x + 4, y - 82]);
  shape(pen, '#4a3f55', [x - 16, y - 52], [x - 8, y - 48], [x - 8, y - 68], [x - 16, y - 72]);
  pen.fillStyle = '#4a3f55';
  pen.fillRect(x - 1.5, y - 196, 3, 40);
  const flap = Math.sin(t * 4) * 4;
  shape(pen, light, [x + 1, y - 196], [x + 42, y - 186 + flap], [x + 1, y - 174]);
}

function boat(pen: Pen, x: number, y: number, light: string, dark: string, t: number, way: 1 | -1) {
  pen.save();
  pen.translate(x, y + Math.sin(t * 1.8 + x) * 2.5);
  pen.scale(way, 1);
  pen.fillStyle = 'rgb(255 255 255 / .28)';
  for (let k = 1; k < 4; k++) pen.fillRect(-52 - k * 22, 4 - k * 7, 17 - k * 3, 3);
  shape(pen, '#8c5a3c', [-44, -10], [46, 8], [30, 26], [-30, 10]);
  shape(pen, '#6b4029', [-30, 10], [30, 26], [24, 32], [-26, 17]);
  shape(pen, light, [0, -96], [-34, -14], [4, -4]);
  shape(pen, dark, [0, -96], [38, 2], [4, -4]);
  pen.restore();
}

export function islands(): Art {
  const keep = layers();
  const [me, them] = [
    ['#ff9a66', '#c9532b'],
    ['#b9c4ff', '#6575f0'],
  ] as const;
  const [ui, uj] = [9, 8];
  const steps: Point[] = [
    [9, 8],
    [10, 8],
    [11, 8],
    [12, 8],
  ];

  function land(pen: Pen) {
    pen.fillStyle = '#177a88';
    pen.fillRect(0, 0, WIDTH, HEIGHT);
    for (let sum = 0; sum < SIZE * 2; sum++) {
      for (let i = Math.max(0, sum - SIZE + 1); i <= Math.min(sum, SIZE - 1); i++) {
        const j = sum - i;
        const n = j * SIZE + i;
        tile(pen, i, j);
        const up = high(i, j);
        const [x, y] = place(i, j, up);
        const lot = chance(n, 64);
        if (i === ui && j === uj) continue;
        if (up === 4) {
          shape(pen, '#e9edff', [x, y - 96], [x - 50, y + 6], [x + 10, y + 22]);
          shape(pen, '#8790ad', [x, y - 96], [x + 54, y + 2], [x + 10, y + 22]);
          shape(pen, '#ffffff', [x, y - 96], [x - 24, y - 46], [x - 8, y - 54], [x + 4, y - 40]);
          shape(pen, '#c4cbe4', [x, y - 96], [x + 4, y - 40], [x + 14, y - 52], [x + 26, y - 48]);
        } else if ((up === 2 && lot < 0.42) || (up === 3 && lot < 0.6)) {
          fir(pen, x - 26, y - 2, 74);
          fir(pen, x + 22, y - 10, 62);
          fir(pen, x + 2, y + 18, 82);
        } else if (up === 2 && lot > 0.78) {
          // A field.
          for (let k = 0; k < 5; k++) {
            const [a, b] = [k * 13 - 30, k * 7 - 16];
            shape(
              pen,
              k % 2 ? '#f0c566' : '#e0ac48',
              [x + a - 27, y + b + 14],
              [x + a + 27, y + b - 14],
              [x + a + 40, y + b - 7],
              [x + a - 14, y + b + 21],
            );
          }
        }
      }
    }
    // Evening light from the left, and darker water towards the edges.
    const g = pen.createRadialGradient(860, 480, 380, 960, 540, 1180);
    g.addColorStop(0, 'rgb(8 46 66 / 0)');
    g.addColorStop(1, 'rgb(8 46 66 / .72)');
    pen.fillStyle = g;
    pen.fillRect(0, 0, WIDTH, HEIGHT);
  }

  return {
    width: WIDTH,
    height: HEIGHT,
    still: 2.6,
    draw(pen, t) {
      pen.drawImage(keep(pen, 'land', WIDTH, HEIGHT, land), 0, 0, WIDTH, HEIGHT);

      // Light on the water.
      for (let i = 0; i < 46; i++) {
        const [a, b] = [Math.floor(chance(i, 71) * SIZE), Math.floor(chance(i, 72) * SIZE)];
        if (nearLand(a, b) < 1) continue;
        const [x, y] = place(a, b);
        const on = 0.5 + 0.5 * Math.sin(t * 1.3 + i * 2.4);
        pen.fillStyle = `rgb(220 255 248 / ${0.3 * on})`;
        pen.fillRect(x - 24 + chance(i, 73) * 30, y - 6 + chance(i, 74) * 12, 18 + on * 22, 3);
      }

      // Where the chosen unit can go, and the way it is about to take.
      const pulse = 0.5 + 0.5 * Math.sin(t * 2.6);
      const tileAt = (i: number, j: number, fill: string, grow = 0) => {
        const [x, y] = place(i, j, high(i, j));
        const [w, h] = [TILE[0] / 2 - 5 + grow, TILE[1] / 2 - 3 + grow / 2];
        shape(pen, fill, [x, y - h], [x + w, y], [x, y + h], [x - w, y]);
      };
      for (const [i, j] of [
        [8, 8],
        [10, 8],
        [9, 7],
        [9, 9],
        [10, 7],
        [10, 9],
        [8, 7],
        [11, 8],
        [12, 8],
      ] as Point[]) {
        tileAt(i, j, 'rgb(255 255 255 / .2)');
      }
      tileAt(12, 8, fade('#ff9a66', 0.5 + 0.3 * pulse));
      tileAt(ui, uj, fade('#ff9a66', 0.75), pulse * 4);
      steps.slice(1).forEach(([i, j], k) => {
        const [x, y] = place(i, j, high(i, j));
        pen.fillStyle = k === steps.length - 2 ? '#ffffff' : 'rgb(255 255 255 / .85)';
        pen.beginPath();
        pen.ellipse(x, y, 10, 6, 0, 0, 7);
        pen.fill();
      });

      // Towns, then the unit, from back to front.
      const [hx, hy] = place(7, 10, high(7, 10));
      tower(pen, hx, hy, me[0], me[1], t);
      house(pen, hx - 62, hy + 34, 1.1, me[0], me[1]);
      house(pen, hx + 66, hy + 30, 1.1, me[0], me[1]);
      const [tx, ty] = place(14, 7, high(14, 7));
      tower(pen, tx, ty, them[0], them[1], t + 1);
      house(pen, tx + 70, ty + 30, 1.05, them[0], them[1]);
      const [vx, vy] = place(12, 14, high(12, 14));
      house(pen, vx - 34, vy, 1.15, them[0], them[1]);
      house(pen, vx + 34, vy + 16, 1.15, them[0], them[1]);

      const [px, py] = place(ui, uj, high(ui, uj));
      const hop = Math.abs(Math.sin(t * 2.6)) * 7;
      shape(pen, 'rgb(20 60 50 / .35)', [px - 26, py], [px, py - 12], [px + 26, py], [px, py + 12]);
      shape(pen, me[0], [px, py - 92 - hop], [px - 25, py - 10 - hop], [px + 4, py + 4 - hop]);
      shape(pen, me[1], [px, py - 92 - hop], [px + 27, py - 12 - hop], [px + 4, py + 4 - hop]);
      pen.fillStyle = '#fff3e2';
      pen.beginPath();
      pen.arc(px, py - 94 - hop, 15, 0, 7);
      pen.fill();

      const drift = Math.sin(t * 0.22);
      boat(
        pen,
        1070 + drift * 46,
        640 + drift * 24,
        them[0],
        them[1],
        t,
        drift > Math.sin(t * 0.22 - 0.02) ? 1 : -1,
      );
      boat(pen, 318 - drift * 60, 800 + drift * 31, me[0], me[1], t, -1);
      boat(pen, 1190 + t * 1.5, 176 + t * 0.8, them[0], them[1], t + 2, 1);

      // Clouds over what nobody has explored yet.
      for (let i = 0; i < 9; i++) {
        const x = [60, 330, -60, 1840, 1650, 1960, 1880, 60, 1700][i]! + Math.sin(t * 0.17 + i) * 26;
        const y = [60, -30, 250, 80, -20, 330, 1000, 1010, 1090][i]!;
        cloud(pen, x, y, 1 + chance(i, 81) * 0.7);
      }
      glow(pen, 250, 120, 900, '#ffd9a0', 0.12);
      hud(pen, t);
    },
  };
}

function cloud(pen: Pen, x: number, y: number, s: number) {
  for (const [dx, dy, r, c] of [
    [-90, 16, 74, '#cfe3ea'],
    [96, 20, 68, '#cfe3ea'],
    [0, 26, 92, '#dbeaf0'],
    [-46, -18, 78, '#f4fafb'],
    [44, -10, 70, '#f4fafb'],
  ] as const) {
    const points: Point[] = [];
    for (let k = 0; k < 8; k++) {
      const a = (k / 8) * Math.PI * 2 + 0.3;
      points.push([x + (dx + Math.cos(a) * r * 1.25) * s, y + (dy + Math.sin(a) * r * 0.62) * s]);
    }
    pen.globalAlpha = 0.93;
    shape(pen, c, ...points);
    pen.globalAlpha = 1;
  }
}

function hud(pen: Pen, t: number) {
  // A strip along the top, as such games have.
  pen.fillStyle = 'rgb(9 38 52 / .82)';
  pen.fillRect(0, 0, WIDTH, 74);
  pen.fillStyle = '#ffffff';
  pen.textBaseline = 'middle';
  pen.textAlign = 'left';
  pen.font = `650 32px ${letters.family}`;
  pen.fillText('Turn 14', 40, 39);
  pen.font = `560 26px ${letters.family}`;
  const goods: [string, string, number][] = [
    ['#f0c566', '#c08a2c', 320],
    ['#74b566', '#477c45', 145],
    ['#c4cbe4', '#7a83a3', 88],
  ];
  goods.forEach(([a, b, n], k) => {
    const x = 1420 + k * 160;
    shape(pen, a, [x, 24], [x - 15, 39], [x + 2, 54]);
    shape(pen, b, [x, 24], [x + 15, 39], [x + 2, 54]);
    pen.fillStyle = '#ffffff';
    pen.fillText(String(n + (k ? 0 : Math.floor(t / 3))), x + 26, 40);
  });
  pen.textBaseline = 'alphabetic';

  // The turn's end, bottom right.
  pen.fillStyle = '#ff9a66';
  pen.fillRect(1640, 978, 240, 66);
  pen.fillStyle = '#3a1608';
  pen.textAlign = 'center';
  pen.font = `650 27px ${letters.family}`;
  pen.fillText('End turn', 1760, 1021);
}
