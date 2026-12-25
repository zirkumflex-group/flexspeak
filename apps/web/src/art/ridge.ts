import {
  chance,
  clamp,
  down,
  ease,
  fade,
  glow,
  layers,
  letters,
  mix,
  shape,
  wrap,
  type Art,
  type Pen,
  type Point,
} from './kit.ts';

/** A ski run at dusk. Every peak and fir is a caret folded like the mark: a light front leg and
 * a darker back one. */

const WIDTH = 1920;
const HEIGHT = 1080;
const SPEED = 560;
/** The skier's place on the screen. */
const AT: Point = [690, 742];
const TILT = 0.17;
const SUN: Point = [1300, 505];

// The ground repeats after this many units.
const LAP = 7680;
const STEP = 8;
/** Where the kickers end, and whether the jump off them is big enough for a flip. */
const KICKERS = [
  { lip: 2280, rise: 64, flip: false },
  { lip: 5560, rise: 104, flip: true },
];

function wave(x: number) {
  const a = (Math.PI * 2 * x) / LAP;
  return 74 * Math.sin(a * 2 + 1) + 34 * Math.sin(a * 5 + 2.1) + 11 * Math.sin(a * 11 + 0.4);
}

function ground(x: number) {
  const at = wrap(x, LAP);
  let y = wave(at);
  for (const { lip, rise } of KICKERS) {
    if (at <= lip) y -= rise * ease(lip - 460, lip + 70, at) ** 1.4;
    else if (at < lip + 60) y -= rise * 0.87 * (1 - (at - lip) / 60);
  }
  return y;
}

/** The skier's way over one lap: on the snow, or through the air after a kicker. */
const way = (() => {
  const n = LAP / STEP;
  const y = new Float32Array(n);
  const lean = new Float32Array(n);
  const air = new Float32Array(n);
  const spin = new Float32Array(n);
  for (let i = 0; i < n; i++) {
    const x = i * STEP;
    y[i] = ground(x);
    lean[i] = Math.atan((ground(x + 26) - ground(x - 26)) / 52 + TILT);
  }
  for (const { lip, flip } of KICKERS) {
    const from = Math.floor(lip / STEP);
    const slope = (y[from]! - y[from - 5]!) / (5 * STEP) - (flip ? 0.36 : 0.1);
    const flight: number[] = [];
    for (let i = from + 1; i < n; i++) {
      const far = (i - from) * STEP;
      const at = y[from]! + slope * far + 0.00052 * far * far;
      if (at >= ground(i * STEP)) break;
      flight.push(at);
    }
    flight.forEach((at, k) => {
      const i = from + 1 + k;
      const done = (k + 1) / flight.length;
      const start = lean[from - 2]!;
      const end = lean[from + flight.length + 4]!;
      y[i] = at;
      air[i] = done;
      lean[i] = start + (end - start) * done - 0.12 * Math.sin(Math.PI * done);
      if (flip) spin[i] = -Math.PI * 2 * ease(0.1, 0.86, done);
    });
  }
  return (x: number) => {
    const f = wrap(x, LAP) / STEP;
    const i = Math.floor(f) % n;
    const j = (i + 1) % n;
    const k = f - Math.floor(f);
    const between = (of: Float32Array) => of[i]! + (of[j]! - of[i]!) * k;
    return { y: between(y), lean: between(lean), air: air[i]!, spin: air[j] ? between(spin) : 0 };
  };
})();

/** The camera follows the slope, not each bump of it. */
function level(x: number) {
  let sum = 0;
  for (let i = -6; i <= 6; i++) sum += wave(x + 80 + i * 95);
  return sum / 13;
}

interface Range {
  lap: number;
  peaks: number;
  tall: [number, number];
  wide: [number, number];
  foot: number;
  light: string;
  dark: string;
  haze: string;
  seed: number;
}

function range(pen: Pen, r: Range, height: number) {
  const peaks = Array.from({ length: r.peaks }, (_, i) => {
    const tall = r.tall[0] + (r.tall[1] - r.tall[0]) * chance(i, r.seed) ** 1.5;
    return {
      x: ((i + 0.1 + chance(i, r.seed + 1) * 0.8) * r.lap) / r.peaks,
      tall,
      left: tall * (r.wide[0] + chance(i, r.seed + 2) * (r.wide[1] - r.wide[0])),
      right: tall * (r.wide[0] + chance(i, r.seed + 3) * (r.wide[1] - r.wide[0])),
      i,
    };
  }).sort((a, b) => b.tall - a.tall);
  for (const shift of [-r.lap, 0, r.lap]) {
    for (const p of peaks) {
      const x = p.x + shift;
      const top = r.foot - p.tall;
      if (x + p.right < 0 || x - p.left > r.lap) continue;
      // The fold: down from the top, swinging to one side and back.
      const fold: Point[] = [[x, top]];
      for (let k = 1; k <= 5; k++) {
        const swing = (chance(p.i * 7 + k, r.seed + 5) - 0.42) * 0.34 * (k / 5);
        fold.push([x + p.tall * (swing + 0.05 * k), top + (p.tall * k) / 5]);
      }
      const foot = r.foot;
      shape(pen, r.dark, ...fold, [x + p.right, foot]);
      shape(pen, r.light, ...[...fold].reverse(), [x - p.left, foot]);
      // Two facets, so a face isn't one flat piece.
      const at = (k: number, side: number): Point => [
        x + side * (side < 0 ? p.left : p.right) * k,
        top + p.tall * k,
      ];
      pen.globalAlpha = 0.34;
      shape(pen, r.dark, at(0.3, -1), at(0.62, -1), [x - p.tall * 0.06, top + p.tall * 0.72]);
      shape(pen, r.light, at(0.42, 1), at(0.78, 1), [x + p.tall * 0.2, top + p.tall * 0.86]);
      pen.globalAlpha = 1;
    }
  }
  pen.globalCompositeOperation = 'source-atop';
  pen.fillStyle = down(
    pen,
    r.foot - r.tall[1],
    r.foot,
    [0, fade(r.haze, 0)],
    [0.35, fade(r.haze, 0.1)],
    [1, r.haze],
  );
  pen.fillRect(0, 0, r.lap, height);
  pen.globalCompositeOperation = 'source-over';
}

const FAR: Range = {
  lap: 2600,
  peaks: 9,
  tall: [150, 330],
  wide: [0.7, 1.15],
  foot: 420,
  light: '#c98fc0',
  dark: '#8f6ab8',
  haze: '#f6a883',
  seed: 3,
};
const MID: Range = {
  lap: 3100,
  peaks: 9,
  tall: [210, 430],
  wide: [0.62, 1.05],
  foot: 520,
  light: '#a9a2ee',
  dark: '#5a53c0',
  haze: '#c97fae',
  seed: 11,
};
const NEAR: Range = {
  lap: 3600,
  peaks: 12,
  tall: [120, 300],
  wide: [0.8, 1.35],
  foot: 420,
  light: '#7480ea',
  dark: '#332d96',
  haze: '#6a58b8',
  seed: 23,
};

function fir(pen: Pen, x: number, y: number, tall: number, light: string, dark: string) {
  shape(
    pen,
    dark,
    [x - tall * 0.03, y - tall * 0.2],
    [x + tall * 0.03, y - tall * 0.2],
    [x + tall * 0.03, y + tall * 0.1],
    [x - tall * 0.03, y + tall * 0.1],
  );
  for (let k = 0; k < 3; k++) {
    const foot = y - tall * (0.1 + k * 0.24);
    const top = foot - tall * (0.5 - k * 0.055);
    const half = tall * (0.27 - k * 0.062);
    shape(pen, light, [x, top], [x - half, foot], [x + half * 0.14, foot - tall * 0.035]);
    shape(pen, dark, [x, top], [x + half, foot], [x + half * 0.14, foot - tall * 0.035]);
  }
}

function hut(pen: Pen, x: number, y: number) {
  glow(pen, x + 10, y - 40, 210, '#ffb86b', 0.5);
  shape(pen, '#1d1960', [x - 62, y + 40], [x - 62, y - 62], [x + 62, y - 62], [x + 62, y + 40]);
  shape(pen, '#2f2a8c', [x - 62, y + 40], [x - 62, y - 62], [x, y - 116], [x + 8, y + 40]);
  shape(pen, '#ffd59a', [x - 42, y - 6], [x - 42, y - 44], [x - 14, y - 44], [x - 14, y - 6]);
  shape(pen, '#ffc27a', [x + 24, y - 6], [x + 24, y - 44], [x + 46, y - 44], [x + 46, y - 6]);
  shape(pen, '#dfe4ff', [x - 92, y - 46], [x, y - 132], [x + 6, y - 106], [x - 70, y - 36]);
  shape(pen, '#8d9af4', [x, y - 132], [x + 92, y - 46], [x + 70, y - 36], [x + 6, y - 106]);
}

function skier(pen: Pen, x: number, y: number, me: ReturnType<typeof way>, t: number) {
  const { air } = me;
  pen.save();
  pen.translate(x, y - 3);
  pen.rotate(me.lean);
  pen.scale(1.34, 1.34);
  // A flip turns round his middle, not his feet.
  pen.translate(0, -52);
  pen.rotate(me.spin);
  pen.translate(0, 52);
  const tuck = air > 0 ? 6 * Math.sin(Math.PI * air) : 0;
  const bob = air > 0 ? 0 : Math.sin(t * 9) * 1.4;
  // The scarf, streaming behind.
  const scarf: Point[] = [];
  const back: Point[] = [];
  for (let i = 0; i <= 8; i++) {
    const sx = -4 - i * 13;
    const sy = -82 + tuck + bob + Math.sin(t * 11 - i * 0.75) * (1.2 + i * 1.25) - i * 1.1;
    scarf.push([sx, sy - 5 + i * 0.3]);
    back.unshift([sx, sy + 5 - i * 0.3]);
  }
  shape(pen, '#ff8a5c', ...scarf, ...back);
  // Skis, the tips turned up.
  shape(pen, '#fff3e2', [-58, -5], [62, -5], [82, -17], [86, -15], [66, 1], [-58, 1]);
  // Legs, bent.
  shape(
    pen,
    '#16124a',
    [-16, -4],
    [10, -4],
    [22, -26 + bob],
    [2, -46 + tuck],
    [-20, -44 + tuck],
    [4, -25 + bob],
  );
  shape(
    pen,
    '#241f74',
    [-2, -4],
    [12, -4],
    [24, -27 + bob],
    [8, -44 + tuck],
    [-2, -40 + tuck],
    [12, -26 + bob],
  );
  // Jacket, leaning into the wind.
  shape(
    pen,
    '#e2683a',
    [-22, -42 + tuck],
    [8, -40 + tuck],
    [28, -74 + tuck + bob],
    [6, -86 + tuck + bob],
    [-14, -72 + tuck],
  );
  shape(pen, '#ffa06b', [8, -40 + tuck], [28, -74 + tuck + bob], [6, -86 + tuck + bob], [2, -62 + tuck]);
  // Arm and pole.
  pen.strokeStyle = '#fff3e2';
  pen.lineWidth = 3;
  pen.beginPath();
  pen.moveTo(40, -52 + tuck + bob);
  pen.lineTo(-44, -22 + tuck);
  pen.stroke();
  shape(
    pen,
    '#c9532b',
    [6, -76 + tuck + bob],
    [18, -72 + tuck + bob],
    [44, -54 + tuck + bob],
    [38, -46 + tuck + bob],
    [10, -58 + tuck],
  );
  // Head with goggles.
  shape(
    pen,
    '#fff3e2',
    [7, -89 + tuck + bob],
    [12, -107 + tuck + bob],
    [28, -113 + tuck + bob],
    [42, -103 + tuck + bob],
    [38, -86 + tuck + bob],
    [22, -79 + tuck + bob],
  );
  shape(
    pen,
    '#d9d4f5',
    [7, -89 + tuck + bob],
    [12, -107 + tuck + bob],
    [20, -96 + tuck + bob],
    [22, -79 + tuck + bob],
  );
  shape(
    pen,
    '#241f74',
    [25, -104 + tuck + bob],
    [43, -101 + tuck + bob],
    [40, -90 + tuck + bob],
    [26, -92 + tuck + bob],
  );
  pen.restore();
}

export function ridge(): Art {
  const keep = layers();

  function strip(pen: Pen, name: string, r: Range, y: number, x: number) {
    const height = r.foot;
    const sheet = keep(pen, name, r.lap, height, (on) => range(on, r, height));
    const from = -wrap(x, r.lap);
    // Each piece reaches a little over the next, or the sky shows between them as a line.
    const seam = 2 / pen.getTransform().a;
    for (let at = from; at < WIDTH; at += r.lap) pen.drawImage(sheet, at, y, r.lap + seam, height);
    // The valley below, so a range doesn't end in a line.
    pen.fillStyle = r.haze;
    pen.fillRect(0, y + height - seam, WIDTH, HEIGHT);
  }

  return {
    width: WIDTH,
    height: HEIGHT,
    still: 7.6,
    draw(pen, t) {
      const x = 1900 + t * SPEED;
      const cam = x - AT[0];
      const base = level(x);
      const surface = (at: number) => AT[1] + ground(at) - base + TILT * (at - x);

      const sky = keep(pen, 'sky', WIDTH, HEIGHT, (on) => {
        on.fillStyle = down(
          on,
          0,
          760,
          [0, '#1b1950'],
          [0.3, '#433a98'],
          [0.55, '#9a5cae'],
          [0.75, '#ec7f78'],
          [1, '#ffc58a'],
        );
        on.fillRect(0, 0, WIDTH, HEIGHT);
        for (let i = 0; i < 70; i++) {
          on.fillStyle = `rgb(255 255 255 / ${0.15 + chance(i, 4) * 0.55})`;
          const r = 1 + chance(i, 5) * 1.5;
          on.fillRect(chance(i, 1) * WIDTH, chance(i, 2) ** 1.7 * 420, r, r);
        }
        on.globalCompositeOperation = 'screen';
        glow(on, SUN[0], SUN[1], 820, '#c2527a', 0.55);
        glow(on, SUN[0], SUN[1], 430, '#ff9a5e', 0.8);
        on.globalCompositeOperation = 'source-over';
        on.fillStyle = '#fff4dc';
        on.beginPath();
        on.arc(SUN[0], SUN[1], 68, 0, 7);
        on.fill();
      });
      pen.drawImage(sky, 0, 0, WIDTH, HEIGHT);

      const lift = (wave(x) - base) * 0.05;
      strip(pen, 'far', FAR, 292 + lift, cam * 0.018);
      strip(pen, 'mid', MID, 250 + lift * 2, cam * 0.05);
      strip(pen, 'near', NEAR, 470 + lift * 3, cam * 0.13);

      // Firs and the hut stand behind the edge of the snow.
      const cell = 74;
      for (let i = Math.floor((cam - 200) / cell); i * cell < cam + WIDTH + 200; i++) {
        const n = wrap(i, Math.round((LAP / cell) * 3));
        const at = i * cell + chance(n, 1) * 60;
        const local = wrap(at, LAP);
        if (KICKERS.some((k) => local > k.lip - 460 && local < k.lip + 160)) continue;
        if (chance(n, 2) > 0.62) continue;
        const tall = 74 + chance(n, 3) ** 2 * 190;
        fir(pen, at - cam, surface(at) + 8, tall, mix('#4a49b8', '#8d93ee', chance(n, 4) * 0.5), '#221d72');
      }
      const home = Math.round((x - 3900) / LAP) * LAP + 3900;
      if (Math.abs(home - x) < WIDTH) hut(pen, home - cam, surface(home) - 6);

      // The snow, lit along its edge.
      const edge: Point[] = [];
      for (let at = -40; at <= WIDTH + 40; at += 20) edge.push([at, surface(at + cam)]);
      const snow = down(
        pen,
        560,
        HEIGHT,
        [0, '#d5dbff'],
        [0.3, '#98a4f6'],
        [0.68, '#4f4fc4'],
        [1, '#221d72'],
      );
      shape(pen, snow, ...edge, [WIDTH + 40, HEIGHT], [-40, HEIGHT]);
      const fold = 340;
      pen.save();
      pen.clip();
      for (let i = Math.floor((cam - fold) / fold); i * fold < cam + WIDTH + fold; i++) {
        const n = wrap(i, 900);
        const a = i * fold + chance(n, 6) * 120;
        const deep = 120 + chance(n, 7) * 190;
        const p: Point = [a - cam, surface(a) + 3];
        const q: Point = [a + fold * 1.1 - cam, surface(a + fold * 1.1) + 3];
        const low: Point = [a + fold * (0.2 + chance(n, 8) * 0.6) - cam, Math.max(p[1], q[1]) + deep];
        shape(pen, chance(n, 9) > 0.5 ? 'rgb(255 255 255 / .10)' : 'rgb(34 29 114 / .12)', p, q, low);
      }
      pen.restore();
      pen.strokeStyle = '#f7f4ff';
      pen.lineWidth = 5;
      pen.beginPath();
      for (const [px, py] of edge) pen.lineTo(px, py + 2);
      pen.stroke();

      const me = way(x);
      const [sx, sy] = [AT[0], AT[1] + me.y - base];

      // His track, and the shadow under a jump.
      pen.strokeStyle = 'rgb(79 79 196 / .5)';
      pen.lineWidth = 4;
      pen.beginPath();
      let on = false;
      for (let at = x - 760; at <= x; at += 14) {
        if (way(at).air > 0) {
          on = false;
          continue;
        }
        const [px, py] = [at - cam, surface(at) + 9];
        if (on) pen.lineTo(px, py);
        else pen.moveTo(px, py);
        on = true;
      }
      pen.stroke();
      if (me.air > 0) {
        pen.fillStyle = 'rgb(34 29 114 / .28)';
        pen.beginPath();
        pen.ellipse(sx + 8, surface(x) + 8, 52, 7, TILT, 0, 7);
        pen.fill();
      }

      // Snow thrown up behind the skis.
      for (let i = 0; i < 90; i++) {
        const age = wrap(t * 1.9 + i / 90, 1);
        const born = x - age * 0.52 * SPEED;
        const then = way(born);
        if (then.air > 0) continue;
        const n = i + Math.floor(t * 1.9 + i / 90) * 91;
        const px = born - cam - 62 - age * 60 * chance(n, 1);
        const py =
          surface(born) - Math.sin(Math.PI * clamp(age * 1.15)) * (12 + 96 * chance(n, 2) ** 1.6) + 2;
        pen.fillStyle = `rgb(255 252 246 / ${(1 - age) * 0.85})`;
        const r = 2 + chance(n, 3) ** 2 * 8 * (1 - age * 0.3);
        pen.beginPath();
        pen.arc(px, py, r, 0, 7);
        pen.fill();
      }

      skier(pen, sx, sy, me, t);

      // Flakes near the lens.
      for (let i = 0; i < 40; i++) {
        const near = 0.35 + chance(i, 1) * 0.9;
        const px = WIDTH + 60 - wrap(chance(i, 2) * 2100 + t * SPEED * near * 0.9, WIDTH + 120);
        const py = wrap(chance(i, 3) * 1180 + t * (50 + 70 * near), 1180) - 50;
        pen.fillStyle = `rgb(255 255 255 / ${0.16 + near * 0.3})`;
        pen.beginPath();
        pen.arc(px, py, near * 3.6, 0, 7);
        pen.fill();
      }

      // A few dark firs right in front, passing fast.
      for (let i = Math.floor((cam * 1.7 - 500) / 3100); i * 3100 < cam * 1.7 + WIDTH + 500; i++) {
        const px = i * 3100 + chance(wrap(i, 97), 22) * 1300 - cam * 1.7;
        fir(pen, px, HEIGHT + 150, 430 + chance(wrap(i, 97), 23) * 160, '#1d1960', '#120f42');
      }

      hud(pen, x, me.air, t);
    },
  };
}

function hud(pen: Pen, x: number, air: number, t: number) {
  pen.fillStyle = '#ffffff';
  pen.textBaseline = 'alphabetic';
  pen.textAlign = 'left';
  pen.font = `650 46px ${letters.family}`;
  pen.fillText(`${Math.floor(x / 9.2).toLocaleString('en-GB')} m`, 56, 92);
  pen.font = `560 25px ${letters.family}`;
  pen.globalAlpha = 0.78;
  pen.fillText(`${Math.round(66 + 9 * Math.sin(t * 0.7) + 6 * air)} km/h`, 58, 130);
  pen.globalAlpha = 1;

  // How far down the run, as a line with him on it.
  const done = wrap(x, LAP * 3) / (LAP * 3);
  pen.fillStyle = 'rgb(255 255 255 / .32)';
  pen.fillRect(1500, 74, 364, 5);
  pen.fillStyle = '#ffffff';
  pen.fillRect(1500, 74, 364 * done, 5);
  shape(pen, '#ffffff', [1500 + 364 * done - 13, 64], [1500 + 364 * done, 42], [1500 + 364 * done + 13, 64]);
}
