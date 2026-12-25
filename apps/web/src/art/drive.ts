import {
  chance,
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

/** A drive along the coast at night, after rain. */

const WIDTH = 1920;
const HEIGHT = 1080;
const HORIZON = 452;
/** World units a second, and how far a point has to be to lie at half height. */
const SPEED = 46;
const NEAR = 5.2;

/** Where the road's middle is on screen at a depth, and how large things are there. */
function road(z: number, bend: number) {
  const k = NEAR / (z + NEAR);
  return { k, x: WIDTH / 2 + bend * (1 - k) ** 2 * 1500, y: HORIZON + (HEIGHT - HORIZON + 90) * k };
}

function skyline(pen: Pen) {
  const height = 330;
  for (const [row, colour, lit] of [
    [0, '#1d5263', 0.16],
    [1, '#123c4d', 0.3],
  ] as const) {
    for (let i = 0; i < 46; i++) {
      const w = 34 + chance(i, 31 + row) * 62;
      const x = i * 62 + chance(i, 32 + row) * 30 - 60;
      const tall = (row ? 46 : 70) + chance(i, 33 + row) ** 2.2 * (row ? 150 : 236);
      shape(
        pen,
        colour,
        [x, height],
        [x, height - tall],
        [x + w * 0.5, height - tall - w * 0.18 * chance(i, 34)],
        [x + w, height - tall],
        [x + w, height],
      );
      for (let wx = x + 7; wx < x + w - 8; wx += 11) {
        for (let wy = height - tall + 12; wy < height - 8; wy += 13) {
          if (chance(wx * 3 + wy, row) > lit) continue;
          pen.fillStyle = chance(wx + wy, 9) > 0.3 ? 'rgb(255 201 122 / .85)' : 'rgb(170 232 236 / .7)';
          pen.fillRect(wx, wy, 5, 6);
        }
      }
    }
  }
  pen.globalCompositeOperation = 'source-atop';
  pen.fillStyle = down(pen, 120, height, [0, fade('#3f8c93', 0)], [1, fade('#3f8c93', 0.6)]);
  pen.fillRect(0, 0, 2800, height);
  pen.globalCompositeOperation = 'source-over';
}

function lamp(pen: Pen, z: number, side: number, bend: number) {
  const { k, x, y } = road(z, bend);
  const foot = x + side * k * 1180;
  const tall = 900 * k;
  const arm = foot - side * 250 * k;
  const top = y - tall;
  pen.strokeStyle = mix('#0a2430', '#2b6470', Math.min(1, z / 60));
  pen.lineWidth = Math.max(1.4, 17 * k);
  pen.beginPath();
  pen.moveTo(foot, y);
  pen.lineTo(foot, top + 60 * k);
  pen.lineTo(foot - side * 60 * k, top);
  pen.lineTo(arm, top);
  pen.stroke();
  glow(pen, arm, top + 8 * k, 330 * k + 14, '#ffab57', 0.62);
  shape(
    pen,
    '#fff0cf',
    [arm - 46 * k, top - 4 * k],
    [arm + 46 * k, top - 4 * k],
    [arm + 34 * k, top + 12 * k],
    [arm - 34 * k, top + 12 * k],
  );
  // Its light on the wet road.
  const g = pen.createLinearGradient(0, y - 30 * k, 0, y + 330 * k);
  g.addColorStop(0, 'rgb(255 178 92 / .24)');
  g.addColorStop(1, 'rgb(255 178 92 / 0)');
  shape(
    pen,
    g,
    [arm - 30 * k, y - 20 * k],
    [arm + 30 * k, y - 20 * k],
    [arm + 95 * k, y + 330 * k],
    [arm - 95 * k, y + 330 * k],
  );
}

function rear(
  pen: Pen,
  x: number,
  y: number,
  s: number,
  tilt: number,
  body: string,
  light: string,
  dark: string,
) {
  pen.save();
  pen.translate(x, y);
  pen.rotate(tilt);
  pen.scale(s, s);
  // Tail lights, mirrored in the road.
  const wet = down(pen, 0, 230, [0, 'rgb(255 92 80 / .5)'], [1, 'rgb(255 92 80 / 0)']);
  shape(pen, wet, [-206, 0], [-96, 0], [-70, 230], [-250, 230]);
  shape(pen, wet, [206, 0], [96, 0], [70, 230], [250, 230]);
  shape(pen, 'rgb(2 12 18 / .75)', [-236, 6], [236, 6], [262, 26], [-262, 26]);
  shape(pen, '#07141b', [-226, -74], [-150, -74], [-150, 12], [-218, 12]);
  shape(pen, '#07141b', [226, -74], [150, -74], [150, 12], [218, 12]);
  // Cabin and glass.
  shape(pen, dark, [-150, -152], [-104, -238], [104, -238], [150, -152]);
  shape(pen, '#0d2c39', [-126, -156], [-92, -226], [92, -226], [126, -156]);
  shape(pen, '#2c6c78', [-126, -156], [-92, -226], [-22, -226], [-74, -156]);
  // Body: a light plane, the fold, a dark one.
  shape(pen, light, [-232, -112], [-150, -160], [150, -160], [232, -112], [214, -96], [-214, -96]);
  shape(pen, body, [-236, -112], [-214, -96], [214, -96], [236, -112], [228, -40], [-228, -40]);
  shape(pen, dark, [-228, -40], [228, -40], [204, -8], [-204, -8]);
  shape(pen, '#0b1f29', [-86, -58], [86, -58], [78, -22], [-78, -22]);
  shape(pen, dark, [-190, -168], [-196, -182], [196, -182], [190, -168]);
  shape(pen, light, [-196, -182], [196, -182], [190, -190], [-190, -190]);
  // Lights.
  shape(pen, '#ff5a4f', [-222, -92], [-104, -88], [-110, -70], [-218, -72]);
  shape(pen, '#ff5a4f', [222, -92], [104, -88], [110, -70], [218, -72]);
  shape(pen, '#ffb3a3', [-212, -86], [-150, -84], [-152, -77], [-210, -78]);
  shape(pen, '#ffb3a3', [212, -86], [150, -84], [152, -77], [210, -78]);
  glow(pen, -164, -80, 150, '#ff5a4f', 0.5);
  glow(pen, 164, -80, 150, '#ff5a4f', 0.5);
  shape(pen, '#e8f1ee', [-40, -52], [40, -52], [40, -30], [-40, -30]);
  pen.fillStyle = '#123c4d';
  pen.font = `700 20px ${letters.family}`;
  pen.textAlign = 'center';
  pen.fillText('F 181', 0, -34);
  pen.restore();
}

export function drive(): Art {
  const keep = layers();
  return {
    width: WIDTH,
    height: HEIGHT,
    still: 3.3,
    draw(pen, t) {
      const far = t * SPEED;
      const bend = 0.3 * Math.sin(t * 0.21 + 0.5) + 0.1 * Math.sin(t * 0.47);
      const sway = Math.sin(t * 0.21 + 0.8);

      const sky = keep(pen, 'sky', WIDTH, HEIGHT, (on) => {
        on.fillStyle = down(on, 0, HORIZON, [0, '#071722'], [0.55, '#0f3b4c'], [1, '#3f8c93']);
        on.fillRect(0, 0, WIDTH, HEIGHT);
        for (let i = 0; i < 60; i++) {
          on.fillStyle = `rgb(220 245 245 / ${0.1 + chance(i, 4) * 0.45})`;
          on.fillRect(chance(i, 1) * WIDTH, chance(i, 2) ** 1.6 * 300, 2, 2);
        }
      });
      pen.drawImage(sky, 0, 0, WIDTH, HEIGHT);
      // The moon hangs still while the road bends away from it.
      const moon = 560 - bend * 420;
      glow(pen, moon, 168, 260, '#9fe0dd', 0.3);
      pen.fillStyle = '#e8f7ee';
      pen.beginPath();
      pen.arc(moon, 168, 46, 0, 7);
      pen.fill();

      const town = keep(pen, 'town', 2800, 330, skyline);
      pen.drawImage(town, -440 - bend * 620, HORIZON - 326, 2800, 330);

      // Sea on the left, a dark slope on the right.
      pen.fillStyle = down(pen, HORIZON, HEIGHT, [0, '#2f7a84'], [0.25, '#124456'], [1, '#081c27']);
      pen.fillRect(0, HORIZON, WIDTH, HEIGHT);
      for (let i = 0; i < 34; i++) {
        const y = HORIZON + 4 + (i / 34) ** 2 * 420;
        const w = 40 + chance(i, 12) * 150 + (i / 34) * 160;
        const x = wrap(chance(i, 13) * 1100 + Math.sin(t * 0.8 + i) * 22 - bend * 240, 1100) - 160;
        pen.fillStyle = `rgb(159 224 221 / ${0.1 + 0.16 * chance(i, 14)})`;
        pen.fillRect(x, y, w, 2 + (i / 34) * 4);
      }

      // The road, and the ground beside it, strip by strip.
      const strips = 64;
      const at = (i: number) => (i === 0 ? 190 : (NEAR * strips) / i - NEAR);
      for (let i = 0; i < strips; i++) {
        const [a, b] = [road(at(i), bend), road(Math.max(-0.4, at(i + 1)), bend)];
        const edge = (p: typeof a, off: number): Point => [p.x + off * p.k, p.y];
        const mist = Math.max(0, 1 - i / 15);
        shape(
          pen,
          mix('#0a2430', '#2f7a84', mist * 0.9),
          edge(a, 1010),
          [WIDTH + 20, a.y],
          [WIDTH + 20, b.y + 1],
          [b.x + 1010 * b.k, b.y + 1],
        );
        shape(
          pen,
          mix('#132833', '#2f7a84', mist * 0.86),
          edge(a, -1010),
          edge(a, 1010),
          [b.x + 1010 * b.k, b.y + 1],
          [b.x - 1010 * b.k, b.y + 1],
        );
        shape(
          pen,
          mix('#d8efe9', '#2f7a84', mist * 0.8),
          edge(a, -930),
          edge(a, -900),
          [b.x - 900 * b.k, b.y + 1],
          [b.x - 930 * b.k, b.y + 1],
        );
        shape(
          pen,
          mix('#d8efe9', '#2f7a84', mist * 0.8),
          edge(a, 900),
          edge(a, 930),
          [b.x + 930 * b.k, b.y + 1],
          [b.x + 900 * b.k, b.y + 1],
        );
      }
      // Lane marks.
      for (const lane of [-300, 300]) {
        for (let n = 0; n < 26; n++) {
          const z = n * 8 - wrap(far, 8);
          if (z < -3.4) continue;
          const [a, b] = [road(z + 3.4, bend), road(z, bend)];
          shape(
            pen,
            mix('#e9f5ef', '#2f7a84', ease(20, 150, z)),
            [a.x + (lane - 11) * a.k, a.y],
            [a.x + (lane + 11) * a.k, a.y],
            [b.x + (lane + 11) * b.k, b.y],
            [b.x + (lane - 11) * b.k, b.y],
          );
        }
      }
      // Guard rail along the sea.
      for (const [low, high, colour] of [
        [96, 146, '#7fb4b4'],
        [146, 158, '#d8efe9'],
      ] as const) {
        const top: Point[] = [];
        const foot: Point[] = [];
        for (let i = 1; i <= strips; i++) {
          const p = road(Math.max(-1.6, at(i)), bend);
          top.push([p.x - 1060 * p.k, p.y - high * p.k]);
          foot.unshift([p.x - 1060 * p.k, p.y - low * p.k]);
        }
        shape(pen, colour, ...top, ...foot);
      }
      for (let n = 26; n >= 0; n--) {
        const z = n * 5 - wrap(far, 5);
        if (z < -2.2) continue;
        const p = road(z, bend);
        shape(
          pen,
          '#4d8389',
          [p.x - 1068 * p.k, p.y],
          [p.x - 1068 * p.k, p.y - 120 * p.k],
          [p.x - 1052 * p.k, p.y - 120 * p.k],
          [p.x - 1052 * p.k, p.y],
        );
      }

      // Lamps from far to near, on both sides in turn.
      for (let n = 9; n >= 0; n--) {
        const z = n * 17 - wrap(far, 34);
        if (z > -3.2) lamp(pen, z, n % 2 ? 1 : -1, bend);
      }

      // One rival ahead, drifting between the lanes.
      const gap = 11 + 4.5 * Math.sin(t * 0.33);
      const rival = road(gap, bend);
      rear(
        pen,
        rival.x + (330 + 260 * Math.sin(t * 0.5 + 1)) * rival.k,
        rival.y,
        1.62 * rival.k,
        0,
        '#e9b949',
        '#ffe19a',
        '#8f6a1e',
      );

      const mine = 900 - 120 * Math.sin(t * 0.5);
      const steer = Math.cos(t * 0.5) * -0.012 - sway * 0.01;
      rear(pen, mine, 1000 + Math.sin(t * 17) * 0.8, 1.16, steer, '#e2683a', '#ffa978', '#8d3517');

      // Rain that hasn't quite stopped.
      pen.strokeStyle = 'rgb(200 240 240 / .22)';
      pen.lineWidth = 2;
      pen.beginPath();
      for (let i = 0; i < 70; i++) {
        const px = chance(i, 41) * (WIDTH + 200) - 60;
        const py = wrap(chance(i, 42) * 1200 + t * (1500 + 700 * chance(i, 43)), 1200) - 60;
        const out = (px - WIDTH / 2) * 0.045;
        pen.moveTo(px, py);
        pen.lineTo(px + out, py + 34);
      }
      pen.stroke();

      hud(pen, t);
    },
  };
}

function hud(pen: Pen, t: number) {
  const speed = 168 + 14 * Math.sin(t * 0.6) + 4 * Math.sin(t * 2.3);
  pen.fillStyle = '#ffffff';
  pen.textAlign = 'left';
  pen.textBaseline = 'alphabetic';
  pen.font = `650 46px ${letters.family}`;
  pen.fillText('2nd', 56, 92);
  pen.font = `560 25px ${letters.family}`;
  pen.globalAlpha = 0.78;
  const lap = 68.4 + t;
  pen.fillText(`${Math.floor(lap / 60)}:${(lap % 60).toFixed(2).padStart(5, '0')}`, 58, 130);
  pen.globalAlpha = 1;

  // Speed as an arc.
  const [cx, cy, r] = [1748, 906, 104];
  pen.lineWidth = 13;
  pen.strokeStyle = 'rgb(255 255 255 / .22)';
  pen.beginPath();
  pen.arc(cx, cy, r, Math.PI * 0.8, Math.PI * 2.2);
  pen.stroke();
  pen.strokeStyle = '#ffc97a';
  pen.beginPath();
  pen.arc(cx, cy, r, Math.PI * 0.8, Math.PI * (0.8 + 1.4 * (speed / 230)));
  pen.stroke();
  pen.textAlign = 'center';
  pen.font = `650 62px ${letters.family}`;
  pen.fillText(String(Math.round(speed)), cx, cy + 18);
  pen.font = `560 23px ${letters.family}`;
  pen.globalAlpha = 0.78;
  pen.fillText('km/h', cx, cy + 54);
  pen.globalAlpha = 1;
}
