/** What the pictures share. Every one is drawn in a space 1080 units high. */

export type Pen = CanvasRenderingContext2D | OffscreenCanvasRenderingContext2D;

/** Draws the picture as it is `t` seconds in. The space is `width` by `height`, whatever the
 * canvas's own size. */
export interface Art {
  width: number;
  height: number;
  /** A moment that looks good standing still. */
  still: number;
  draw(pen: Pen, t: number): void;
}

export type Point = readonly [number, number];

/** What the games write their numbers in. The page names its own font here. */
export const letters = { family: '"Inter Variable", Inter, sans-serif' };

export function shape(pen: Pen, fill: string | CanvasGradient, ...points: Point[]) {
  pen.fillStyle = fill;
  pen.beginPath();
  for (const [x, y] of points) pen.lineTo(x, y);
  pen.closePath();
  pen.fill();
}

/** The same number for the same input, between 0 and 1. */
export function chance(n: number, salt = 0) {
  const s = Math.sin(n * 127.1 + salt * 311.7) * 43758.5453;
  return s - Math.floor(s);
}

export const clamp = (v: number, low = 0, high = 1) => Math.min(high, Math.max(low, v));

/** 0 below `a`, 1 above `b`, and smooth in between. */
export function ease(a: number, b: number, v: number) {
  const x = clamp((v - a) / (b - a));
  return x * x * (3 - 2 * x);
}

/** The remainder that is never negative. */
export const wrap = (v: number, by: number) => ((v % by) + by) % by;

function parts(hex: string) {
  const n = Number.parseInt(hex.slice(1), 16);
  return [n >> 16, (n >> 8) & 255, n & 255] as const;
}

export function mix(a: string, b: string, t: number) {
  const [p, q] = [parts(a), parts(b)];
  return `rgb(${p.map((v, i) => Math.round(v + (q[i]! - v) * t)).join(' ')})`;
}

export function fade(hex: string, alpha: number) {
  return `rgb(${parts(hex).join(' ')} / ${alpha})`;
}

export function down(pen: Pen, from: number, to: number, ...stops: [number, string][]) {
  const g = pen.createLinearGradient(0, from, 0, to);
  for (const [at, colour] of stops) g.addColorStop(at, colour);
  return g;
}

export function glow(pen: Pen, x: number, y: number, r: number, hex: string, alpha: number) {
  const g = pen.createRadialGradient(x, y, 0, x, y, r);
  g.addColorStop(0, fade(hex, alpha));
  g.addColorStop(0.35, fade(hex, alpha * 0.42));
  g.addColorStop(1, fade(hex, 0));
  pen.fillStyle = g;
  pen.fillRect(x - r, y - r, r * 2, r * 2);
}

/** Paints once and keeps the result, at the size it is shown in. */
export function layers() {
  const kept = new Map<string, { scale: number; sheet: OffscreenCanvas }>();
  return (pen: Pen, name: string, width: number, height: number, paint: (pen: Pen) => void) => {
    const scale = pen.getTransform().a;
    let layer = kept.get(name);
    if (layer?.scale !== scale) {
      const sheet = new OffscreenCanvas(Math.ceil(width * scale), Math.ceil(height * scale));
      const on = sheet.getContext('2d')!;
      // To its very edges: a last row or column that is only partly painted would show.
      on.scale(sheet.width / width, sheet.height / height);
      paint(on);
      layer = { scale, sheet };
      kept.set(name, layer);
    }
    return layer.sheet;
  };
}
